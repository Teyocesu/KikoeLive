//! KikoeLive desktop backend (Tauri 2).
//!
//! The frontend can only call the commands registered below; each validates its
//! input (language codes, catalog model ids, existing file paths) and none of them
//! runs shell commands or opens network listeners. The only process KikoeLive
//! starts is its own bundled translation worker (`kikoe-mt`), from a fixed path.

mod models;
mod session;
mod settings;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kikoe_asr::{SileroVad, WhisperAsr, WhisperConfig};
use kikoe_core::audio::{CaptureError, SourceInfo};
use kikoe_core::clock::PipelineClock;
use kikoe_core::lang::{LanguageControl, TargetLanguage};
use kikoe_core::models::{DEFAULT_VAD_ID, ModelKind, default_translator};
use kikoe_core::pipeline::{Engines, EventSink, PipelineConfig, PipelineEvent, PipelineHandle};
use kikoe_core::translate::{GlossaryEntry, PromptStyle, sanitize_glossary};
use kikoe_core::worker::{WorkerConfig, WorkerModel, WorkerTranslator};
use serde::{Deserialize, Serialize};
use tauri::menu::{MenuBuilder, MenuItemBuilder, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

use crate::models::ModelState;
use crate::session::{Phase, PhaseNotice, SessionMachine};
use crate::settings::{LogicalRect, OverlaySettings, Settings};

const EVT_PIPELINE: &str = "kikoe://pipeline";
const EVT_APP: &str = "kikoe://app";

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AppEvent {
    Phase { phase: Phase, detail: Option<String> },
    Download { id: String, state: String, downloaded: u64, total: u64, bytes_per_sec: f64, error: Option<String> },
    Models { models: Vec<ModelState> },
    Settings { settings: Settings },
    Language { lang: TargetLanguage, epoch: u64 },
}

struct Inner {
    settings: Settings,
    session: SessionMachine,
    pipeline: Option<PipelineHandle>,
    downloads: HashMap<String, Arc<AtomicBool>>,
    verifying: HashMap<String, Arc<AtomicBool>>,
    bounds_save_pending: Arc<AtomicBool>,
}

pub struct AppState {
    inner: Mutex<Inner>,
    lang: Arc<LanguageControl>,
}

fn emit_app(app: &AppHandle, e: AppEvent) {
    let _ = app.emit(EVT_APP, e);
}

fn emit_phase(app: &AppHandle, (phase, detail): PhaseNotice) {
    emit_app(app, AppEvent::Phase { phase, detail });
}

fn set_phase_for_session(app: &AppHandle, sid: u64, phase: Phase, detail: Option<String>) -> bool {
    let st = app.state::<AppState>();
    let mut g = st.inner.lock().unwrap();
    let Some(ev) = g.session.set_phase_for_session(sid, phase, detail) else {
        return false;
    };
    emit_phase(app, ev);
    true
}

fn emit_models(app: &AppHandle) {
    let st = app.state::<AppState>();
    let models = models::inventory(&st.inner.lock().unwrap().settings);
    emit_app(app, AppEvent::Models { models });
}

#[derive(Serialize)]
struct Snapshot {
    version: &'static str,
    phase: Phase,
    detail: Option<String>,
    settings: Settings,
    models: Vec<ModelState>,
    lang: TargetLanguage,
    epoch: u64,
    gpu_backend: &'static str,
    worker_found: bool,
    models_dir: String,
    /// Catalog id of the translator the backend uses for each language.
    translator_for: HashMap<TargetLanguage, &'static str>,
}

fn worker_exe() -> PathBuf {
    let name = if cfg!(windows) { "kikoe-mt.exe" } else { "kikoe-mt" };
    std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join(name))).unwrap_or_else(|| PathBuf::from(name))
}

#[tauri::command]
fn get_snapshot(state: State<'_, AppState>) -> Snapshot {
    let g = state.inner.lock().unwrap();
    let (lang, epoch) = state.lang.current();
    Snapshot {
        version: env!("CARGO_PKG_VERSION"),
        phase: g.session.phase(),
        detail: g.session.detail().map(str::to_string),
        settings: g.settings.clone(),
        models: models::inventory(&g.settings),
        lang,
        epoch,
        gpu_backend: kikoe_asr::gpu_backend_compiled(),
        worker_found: worker_exe().exists(),
        models_dir: models::models_dir().to_string_lossy().into_owned(),
        translator_for: TargetLanguage::ALL.iter().map(|l| (*l, default_translator(*l).id)).collect(),
    }
}

/// Runs on a worker thread: device enumeration must not depend on (or change)
/// the COM apartment of Tauri's UI thread.
#[tauri::command]
async fn list_sources() -> Result<Vec<SourceInfo>, String> {
    std::thread::spawn(|| kikoe_capture::list_sources().map_err(|e| e.to_string()))
        .join()
        .map_err(|_| "device enumeration failed".to_string())?
}

fn set_language_inner(app: &AppHandle, lang: TargetLanguage) -> u64 {
    let state = app.state::<AppState>();
    state.lang.set(lang);
    let (_, epoch) = state.lang.current();
    let settings = {
        let mut g = state.inner.lock().unwrap();
        g.settings.target_language = lang;
        let _ = g.settings.save();
        g.settings.clone()
    };
    emit_app(app, AppEvent::Language { lang, epoch });
    emit_app(app, AppEvent::Settings { settings });
    epoch
}

#[tauri::command]
fn set_language(app: AppHandle, lang: String) -> Result<u64, String> {
    let lang = TargetLanguage::parse(&lang).ok_or_else(|| format!("unsupported language {lang:?}"))?;
    Ok(set_language_inner(&app, lang))
}

#[derive(Deserialize)]
struct SettingsPatch {
    show_japanese: Option<bool>,
    source_id: Option<Option<String>>,
    use_gpu: Option<bool>,
    asr_model: Option<String>,
    overlay: Option<OverlaySettings>,
    glossary: Option<Vec<GlossaryEntry>>,
}

#[tauri::command]
fn update_settings(app: AppHandle, state: State<'_, AppState>, patch: SettingsPatch) -> Result<Settings, String> {
    let settings = {
        let mut g = state.inner.lock().unwrap();
        let mut next = g.settings.clone();
        let mut overlay_changed = false;
        let mut glossary_changed = false;
        if let Some(v) = patch.show_japanese {
            next.show_japanese = v;
        }
        if let Some(v) = patch.source_id {
            next.source_id = v.filter(|s| !s.trim().is_empty());
        }
        if let Some(v) = patch.use_gpu {
            next.use_gpu = v;
        }
        if let Some(id) = patch.asr_model {
            let spec = models::spec_for(&id)?;
            if spec.kind != ModelKind::Asr {
                return Err("not a speech recognition model".into());
            }
            next.asr_model = id;
        }
        if let Some(o) = patch.overlay {
            next.overlay.visible = o.visible;
            if o.opacity.is_finite() {
                next.overlay.opacity = o.opacity.clamp(0.0, 1.0);
            }
            next.overlay.font_size = o.font_size.clamp(14, 72);
            next.overlay.click_through = o.click_through;
            overlay_changed = true;
        }
        if let Some(entries) = patch.glossary {
            next.glossary = sanitize_glossary(&entries);
            glossary_changed = true;
        }
        // Persist before mutating live state so a failed save never leaves memory/pipeline diverged.
        next.save()?;
        g.settings = next.clone();
        if overlay_changed && let Some(w) = app.get_webview_window("overlay") {
            let _ = w.set_ignore_cursor_events(g.settings.overlay.click_through);
            let _ = if g.settings.overlay.visible { w.show() } else { w.hide() };
        }
        if glossary_changed && let Some(p) = g.pipeline.as_ref() {
            p.set_glossary(g.settings.glossary.clone());
        }
        next
    };
    emit_app(&app, AppEvent::Settings { settings: settings.clone() });
    Ok(settings)
}

/// Export the current glossary to a user-approved destination chosen via a
/// backend-owned native Save dialog (never accepting an arbitrary path from JS).
#[tauri::command]
async fn export_glossary(app: AppHandle) -> Result<Option<usize>, String> {
    let entries = app.state::<AppState>().inner.lock().unwrap().settings.glossary.clone();
    if entries.is_empty() {
        return Ok(None);
    }
    let app_for_dialog = app.clone();
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app_for_dialog
            .dialog()
            .file()
            .set_title("Export glossary profile")
            .set_file_name("kikoelive-glossary.json")
            .add_filter("JSON", &["json"])
            .blocking_save_file()
    })
    .await
    .map_err(|e| e.to_string())?;
    let Some(file_path) = picked else {
        return Ok(None);
    };
    let path = file_path.into_path().map_err(|e| e.to_string())?;
    settings::save_glossary_file(&path, &entries).map(Some)
}

/// Import a glossary from a user-approved file chosen via a backend-owned native
/// Open dialog. Persists settings before updating in-memory state or the live pipeline.
#[tauri::command]
async fn import_glossary(app: AppHandle, merge: bool) -> Result<Option<Settings>, String> {
    let app_for_dialog = app.clone();
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app_for_dialog
            .dialog()
            .file()
            .set_title("Import glossary JSON")
            .add_filter("JSON", &["json"])
            .blocking_pick_file()
    })
    .await
    .map_err(|e| e.to_string())?;
    let Some(file_path) = picked else {
        return Ok(None);
    };
    let path = file_path.into_path().map_err(|e| e.to_string())?;
    let incoming = settings::load_glossary_file(&path)?;
    let settings = {
        let state = app.state::<AppState>();
        let mut g = state.inner.lock().unwrap();
        let combined = if merge {
            let mut v = g.settings.glossary.clone();
            v.extend(incoming);
            sanitize_glossary(&v)
        } else {
            incoming
        };
        let mut next = g.settings.clone();
        next.glossary = combined.clone();
        // Persist first: if saving fails, neither `g.settings` nor the live translator changes.
        next.save()?;
        g.settings = next.clone();
        if let Some(pipe) = g.pipeline.as_ref() {
            pipe.set_glossary(combined);
        }
        next
    };
    emit_app(&app, AppEvent::Settings { settings: settings.clone() });
    Ok(Some(settings))
}

fn reset_overlay_inner(app: &AppHandle) -> Result<(), String> {
    let w = app.get_webview_window("overlay").ok_or("overlay window missing")?;
    let state = app.state::<AppState>();
    // Reset is also the recovery path for a hidden, locked, or off-screen overlay.
    let settings = {
        let mut g = state.inner.lock().unwrap();
        g.settings.overlay.visible = true;
        g.settings.overlay.click_through = false;
        g.settings.overlay.x = None;
        g.settings.overlay.y = None;
        g.settings.overlay.width = None;
        g.settings.overlay.height = None;
        let _ = g.settings.save();
        g.settings.clone()
    };
    emit_app(app, AppEvent::Settings { settings });
    let _ = w.set_ignore_cursor_events(false);
    let _ = w.set_size(tauri::LogicalSize::new(900.0, 150.0));
    if let Ok(Some(m)) = w.primary_monitor() {
        let scale = m.scale_factor();
        let size = m.size().to_logical::<f64>(scale);
        let pos = m.position().to_logical::<f64>(scale);
        let _ = w.set_position(tauri::LogicalPosition::new(pos.x + (size.width - 900.0) / 2.0, pos.y + size.height - 230.0));
    }
    w.show().map_err(|e| e.to_string())?;
    w.set_always_on_top(true).map_err(|e| e.to_string())
}

#[tauri::command]
fn reset_overlay_position(app: AppHandle) -> Result<(), String> {
    reset_overlay_inner(&app)
}

fn toggle_overlay_visible(app: &AppHandle) {
    let state = app.state::<AppState>();
    let settings = {
        let mut g = state.inner.lock().unwrap();
        g.settings.overlay.visible = !g.settings.overlay.visible;
        if let Some(w) = app.get_webview_window("overlay") {
            let _ = if g.settings.overlay.visible { w.show() } else { w.hide() };
        }
        let _ = g.settings.save();
        g.settings.clone()
    };
    emit_app(app, AppEvent::Settings { settings });
}

fn toggle_overlay_click_through(app: &AppHandle) {
    let state = app.state::<AppState>();
    let settings = {
        let mut g = state.inner.lock().unwrap();
        g.settings.overlay.click_through = !g.settings.overlay.click_through;
        if let Some(w) = app.get_webview_window("overlay") {
            let _ = w.set_ignore_cursor_events(g.settings.overlay.click_through);
        }
        let _ = g.settings.save();
        g.settings.clone()
    };
    emit_app(app, AppEvent::Settings { settings });
}

fn show_main_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn restore_overlay_bounds(w: &tauri::WebviewWindow, overlay: &OverlaySettings) {
    let Ok(monitors) = w.available_monitors() else { return };
    let rects: Vec<LogicalRect> = monitors
        .into_iter()
        .map(|m| {
            let scale = m.scale_factor();
            let pos = m.position().to_logical::<f64>(scale);
            let size = m.size().to_logical::<f64>(scale);
            LogicalRect { x: pos.x, y: pos.y, width: size.width, height: size.height }
        })
        .collect();
    if let Some(b) = overlay.validated_bounds(&rects) {
        let _ = w.set_size(tauri::LogicalSize::new(b.width, b.height));
        let _ = w.set_position(tauri::LogicalPosition::new(b.x, b.y));
    }
}

fn record_overlay_bounds(window: &tauri::Window) {
    // Ignore hidden, minimized, or Windows offscreen-minimized (-32000) coordinates.
    if !window.is_visible().unwrap_or(false) || window.is_minimized().unwrap_or(false) {
        return;
    }
    let Ok(scale) = window.scale_factor() else { return };
    let (Ok(pos), Ok(size)) = (window.outer_position(), window.outer_size()) else { return };
    let lpos = pos.to_logical::<f64>(scale);
    let lsize = size.to_logical::<f64>(scale);
    if lsize.width < 320.0 || lsize.height < 80.0 || lpos.x <= -10_000.0 || lpos.y <= -10_000.0 {
        return;
    }
    let app = window.app_handle().clone();
    let st = app.state::<AppState>();
    let pending = {
        let mut g = st.inner.lock().unwrap();
        g.settings.overlay.x = Some(lpos.x.round());
        g.settings.overlay.y = Some(lpos.y.round());
        g.settings.overlay.width = Some(lsize.width.round());
        g.settings.overlay.height = Some(lsize.height.round());
        g.bounds_save_pending.clone()
    };
    // Debounce disk writes during continuous dragging/resizing to one flush per 400 ms,
    // serialized under the state mutex so concurrent saves never collide on settings.json.tmp.
    if pending.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok() {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            pending.store(false, Ordering::Release);
            let st = app.state::<AppState>();
            let g = st.inner.lock().unwrap();
            let _ = g.settings.save();
        });
    }
}

#[tauri::command]
fn subtitle_rendered(state: State<'_, AppState>, seg_id: u64, lang: String) {
    if let Some(l) = TargetLanguage::parse(&lang)
        && let Some(p) = state.inner.lock().unwrap().pipeline.as_ref()
    {
        p.record_ui_ack(seg_id, l);
    }
}

// ------------------------------------------------------------------ models

#[tauri::command]
fn download_model(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<(), String> {
    let spec = models::spec_for(&id)?;
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut g = state.inner.lock().unwrap();
        if g.downloads.contains_key(&id) {
            return Err("already downloading".into());
        }
        g.downloads.insert(id.clone(), cancel.clone());
    }
    let app2 = app.clone();
    std::thread::spawn(move || {
        let prog = |p: models::DownloadProgress| {
            emit_app(
                &app2,
                AppEvent::Download { id: spec.id.into(), state: "running".into(), downloaded: p.downloaded, total: p.total, bytes_per_sec: p.bytes_per_sec, error: None },
            )
        };
        let result = models::download(spec, cancel.clone(), prog);
        let st = app2.state::<AppState>();
        let (state_s, error) = match result {
            Ok(path) => match kikoe_core::models::VerifiedRecord::capture(spec.id, &path, spec.sha256.to_string()) {
                Ok(rec) => {
                    let mut g = st.inner.lock().unwrap();
                    g.settings.verified.retain(|r| r.model_id != spec.id || Path::new(&r.path) != path);
                    g.settings.verified.push(rec);
                    g.settings.model_paths.remove(spec.id);
                    let _ = g.settings.save();
                    ("done", None)
                }
                Err(e) => ("failed", Some(e.to_string())),
            },
            Err(e) if e == "cancelled" => ("cancelled", None),
            Err(e) => ("failed", Some(e)),
        };
        st.inner.lock().unwrap().downloads.remove(spec.id);
        emit_app(&app2, AppEvent::Download { id: spec.id.into(), state: state_s.into(), downloaded: 0, total: spec.size_bytes, bytes_per_sec: 0.0, error });
        emit_models(&app2);
    });
    Ok(())
}

#[tauri::command]
fn cancel_download(state: State<'_, AppState>, id: String) {
    let g = state.inner.lock().unwrap();
    if let Some(c) = g.downloads.get(&id) {
        c.store(true, Ordering::Release);
    }
    if let Some(c) = g.verifying.get(&id) {
        c.store(true, Ordering::Release);
    }
}

/// Use a model file that already exists elsewhere on disk (no copy is made).
#[tauri::command]
fn use_existing_model(app: AppHandle, state: State<'_, AppState>, id: String, path: String) -> Result<(), String> {
    let spec = models::spec_for(&id)?;
    let p = PathBuf::from(path.trim().trim_matches('"'));
    if !p.is_absolute() || !p.is_file() {
        return Err("choose an existing model file (absolute path)".into());
    }
    kikoe_core::models::quick_check(&p, spec).map_err(|e| format!("{}: {e}", spec.display_name))?;
    start_verification(app, &state, spec, p);
    Ok(())
}

fn start_verification(app: AppHandle, state: &AppState, spec: &'static kikoe_core::models::ModelSpec, path: PathBuf) {
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut g = state.inner.lock().unwrap();
        if g.verifying.contains_key(spec.id) {
            return;
        }
        g.verifying.insert(spec.id.into(), cancel.clone());
    }
    std::thread::spawn(move || {
        let total = spec.size_bytes;
        let mut last = std::time::Instant::now();
        let res = models::verify(spec, &path, &cancel, |done| {
            if last.elapsed() > Duration::from_millis(250) {
                last = std::time::Instant::now();
                emit_app(&app, AppEvent::Download { id: spec.id.into(), state: "verifying".into(), downloaded: done, total, bytes_per_sec: 0.0, error: None });
            }
        });
        let st = app.state::<AppState>();
        let (s, err) = match res {
            Ok(rec) => {
                let mut g = st.inner.lock().unwrap();
                g.settings.verified.retain(|r| !(r.model_id == spec.id && Path::new(&r.path) == path));
                g.settings.verified.push(rec);
                if path != models::app_path(spec) {
                    g.settings.model_paths.insert(spec.id.into(), path.to_string_lossy().into_owned());
                }
                let _ = g.settings.save();
                ("done", None)
            }
            Err(_) if cancel.load(Ordering::Acquire) => ("cancelled", None),
            Err(e) => ("failed", Some(format!("{}: {e}", spec.display_name))),
        };
        st.inner.lock().unwrap().verifying.remove(spec.id);
        emit_app(&app, AppEvent::Download { id: spec.id.into(), state: s.into(), downloaded: total, total, bytes_per_sec: 0.0, error: err });
        emit_models(&app);
    });
}

// ------------------------------------------------------------------ session

fn start_inner(app: AppHandle) -> Result<(), String> {
    let (sid, cancel) = {
        let state = app.state::<AppState>();
        let mut g = state.inner.lock().unwrap();
        let has_pipeline = g.pipeline.is_some();
        let (sid, cancel, ev) = g.session.begin_start(has_pipeline).map_err(str::to_string)?;
        emit_phase(&app, ev);
        (sid, cancel)
    };
    let app_for_thread = app.clone();
    let cancel_for_thread = cancel.clone();
    if let Err(e) = std::thread::Builder::new().name("kikoe-start".into()).spawn(move || {
        let res = start_session(&app_for_thread, sid, &cancel_for_thread);
        {
            let st = app_for_thread.state::<AppState>();
            let mut g = st.inner.lock().unwrap();
            let has_pipeline = g.pipeline.is_some();
            if let Some(ev) = g.session.finish_start_thread(&cancel_for_thread, has_pipeline) {
                emit_phase(&app_for_thread, ev);
            }
        }
        if let Err((phase, msg)) = res
            && !cancel_for_thread.load(Ordering::Acquire)
        {
            set_phase_for_session(&app_for_thread, sid, phase, Some(msg));
        }
    }) {
        let state = app.state::<AppState>();
        let mut g = state.inner.lock().unwrap();
        if let Some(ev) = g.session.rollback_spawn_failed(sid, &cancel) {
            emit_phase(&app, ev);
        }
        return Err(e.to_string());
    }
    Ok(())
}

#[tauri::command]
fn start(app: AppHandle) -> Result<(), String> {
    start_inner(app)
}

fn set_loading(app: &AppHandle, sid: u64, cancel: &AtomicBool, detail: &str) -> bool {
    if cancel.load(Ordering::Acquire) {
        return false;
    }
    set_phase_for_session(app, sid, Phase::Loading, Some(detail.to_string()))
}

fn start_session(app: &AppHandle, sid: u64, cancel: &AtomicBool) -> Result<(), (Phase, String)> {
    let st = app.state::<AppState>();
    let settings = st.inner.lock().unwrap().settings.clone();
    let err = |m: String| (Phase::Error, m);
    if !set_loading(app, sid, cancel, "Checking models…") {
        return Ok(());
    }
    let asr_spec = models::spec_for(&settings.asr_model).map_err(err)?;
    let vad_spec = models::spec_for(DEFAULT_VAD_ID).map_err(err)?;
    let mut missing = Vec::new();
    let asr_path = models::resolve(asr_spec, &settings);
    let vad_path = models::resolve(vad_spec, &settings);
    if asr_path.is_none() {
        missing.push(asr_spec.display_name);
    }
    if vad_path.is_none() {
        missing.push(vad_spec.display_name);
    }
    let mut worker_models = HashMap::new();
    for l in TargetLanguage::ALL {
        let spec = default_translator(l);
        match models::resolve(spec, &settings) {
            Some(p) => {
                worker_models.insert(l, WorkerModel { path: p, style: spec.prompt_style.unwrap_or(PromptStyle::ChatMlNoThink), label: spec.display_name.into() });
            }
            None if l == st.lang.current().0 => missing.push(spec.display_name),
            None => {}
        }
    }
    if !missing.is_empty() {
        missing.dedup();
        return Err(err(format!("Install the required models first: {}", missing.join(", "))));
    }
    let exe = worker_exe();
    if !exe.exists() {
        return Err(err(format!("Translation worker not found next to the app ({exe:?}). Reinstall KikoeLive.")));
    }

    if !set_loading(app, sid, cancel, "Loading speech recognition…") {
        return Ok(());
    }
    let use_gpu = settings.use_gpu && (cfg!(feature = "cuda") || cfg!(feature = "metal"));
    let logical_cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(8);
    let asr_threads = if use_gpu {
        (logical_cpus / 2).clamp(2, 8) as i32
    } else {
        // Leave headroom for concurrent CPU MT worker to avoid thrashing physical cores.
        (logical_cpus / 2).clamp(2, 6) as i32
    };
    let mt_threads = if use_gpu { 0 } else { (logical_cpus / 2).clamp(2, 6) as i32 };
    let asr = WhisperAsr::load(WhisperConfig {
        model_path: asr_path.unwrap(),
        use_gpu,
        threads: asr_threads,
        beam_size: 1,
        initial_prompt: None,
    })
    .map_err(err)?;
    if cancel.load(Ordering::Acquire) {
        return Ok(());
    }
    let vad = SileroVad::load(&vad_path.unwrap(), 16).map_err(err)?;
    if cancel.load(Ordering::Acquire) {
        return Ok(());
    }
    let translator = WorkerTranslator::new(WorkerConfig {
        exe,
        models: worker_models,
        gpu_layers: if use_gpu { 999 } else { 0 },
        n_ctx: 1024,
        threads: mt_threads,
        request_timeout: Duration::from_secs(if use_gpu { 20 } else { 35 }),
        load_timeout: Duration::from_secs(180),
    });

    if !set_loading(app, sid, cancel, "Opening system audio…") {
        return Ok(());
    }
    let clock = PipelineClock::new();
    let capture = match kikoe_capture::open_system_capture(settings.source_id.as_deref(), clock) {
        Ok(c) => c,
        Err(CaptureError::PermissionDenied(m)) => return Err((Phase::WaitingPermission, m)),
        Err(e) => return Err(err(e.to_string())),
    };
    if cancel.load(Ordering::Acquire) {
        return Ok(());
    }
    let label = capture.source().label.clone();
    let app2 = app.clone();
    let sink: EventSink = Arc::new(move |e: PipelineEvent| {
        if let PipelineEvent::Error { stage, message, recoverable: false } = &e {
            log::error!("{stage}: {message}");
        }
        let _ = app2.emit(EVT_PIPELINE, &e);
    });
    let glossary = st.inner.lock().unwrap().settings.glossary.clone();
    let mut cfg = if use_gpu { PipelineConfig::default() } else { PipelineConfig::for_cpu() };
    cfg.glossary = glossary;
    let handle = PipelineHandle::start(
        cfg,
        clock,
        capture,
        Engines { vad: Box::new(vad), asr: Box::new(asr), translator: Box::new(translator) },
        st.lang.clone(),
        sink,
    );
    let detail = Some(format!("Listening to {label}"));
    let aborted = {
        let mut g = st.inner.lock().unwrap();
        if let Some(ev) = g.session.commit_running(sid, cancel, detail) {
            g.pipeline = Some(handle);
            emit_phase(app, ev);
            None
        } else {
            Some(handle)
        }
    };
    if let Some(h) = aborted {
        let _ = h.stop();
        return Ok(());
    }
    Ok(())
}

fn stop_inner(app: AppHandle) -> Result<(), String> {
    let (handle, stop_sid) = {
        let state = app.state::<AppState>();
        let mut g = state.inner.lock().unwrap();
        let h = g.pipeline.take();
        let Some((sid, ev)) = g.session.begin_stop(h.is_some()) else {
            return Ok(());
        };
        emit_phase(&app, ev);
        (h, sid)
    };
    let Some(handle) = handle else {
        return Ok(());
    };
    std::thread::spawn(move || {
        let report = handle.stop();
        let detail = Some(format!("Stopped in {:.0} ms", report.stop_ms));
        let st = app.state::<AppState>();
        let mut g = st.inner.lock().unwrap();
        let has_pipeline = g.pipeline.is_some();
        if let Some(ev) = g.session.finish_stop_thread(stop_sid, has_pipeline, detail) {
            emit_phase(&app, ev);
        }
    });
    Ok(())
}

#[tauri::command]
fn stop(app: AppHandle) -> Result<(), String> {
    stop_inner(app)
}

fn stop_blocking(app: &AppHandle) {
    let handle = {
        let st = app.state::<AppState>();
        let mut g = st.inner.lock().unwrap();
        g.session.begin_stop_blocking();
        let _ = g.settings.save();
        g.pipeline.take()
    };
    if let Some(h) = handle {
        let r = h.stop();
        log::info!("pipeline stopped on exit in {:.0} ms", r.stop_ms);
    }
}

fn verify_present_models(app: &AppHandle) {
    let st = app.state::<AppState>();
    let settings = st.inner.lock().unwrap().settings.clone();
    for m in models::inventory(&settings) {
        if m.status == "needs_verification"
            && let (Ok(spec), Some(p)) = (models::spec_for(m.id), m.path.clone())
        {
            start_verification(app.clone(), &st, spec, PathBuf::from(p));
        }
    }
}

fn shortcut_overlay() -> Shortcut {
    Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyO)
}

fn shortcut_click_through() -> Shortcut {
    Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyL)
}

fn setup_shortcuts(app: &AppHandle) {
    for (name, sc) in [("toggle overlay", shortcut_overlay()), ("toggle click-through", shortcut_click_through())] {
        if let Err(e) = app.global_shortcut().register(sc) {
            log::warn!("could not register global shortcut for {name}: {e}");
        }
    }
}

fn setup_tray(app: &AppHandle) {
    let show = MenuItemBuilder::with_id("tray_show", "Show KikoeLive").build(app);
    let toggle_run = MenuItemBuilder::with_id("tray_toggle_run", "Start / Stop").build(app);
    let lang_en = MenuItemBuilder::with_id("tray_lang_en", "English").build(app);
    let lang_es = MenuItemBuilder::with_id("tray_lang_es", "Español").build(app);
    let toggle_ov = MenuItemBuilder::with_id("tray_toggle_ov", "Show / Hide overlay (Ctrl+Alt+O)").build(app);
    let toggle_lock = MenuItemBuilder::with_id("tray_toggle_lock", "Toggle click-through (Ctrl+Alt+L)").build(app);
    let reset_ov = MenuItemBuilder::with_id("tray_reset_ov", "Reset overlay position").build(app);
    let quit = MenuItemBuilder::with_id("tray_quit", "Quit").build(app);
    let (Ok(show), Ok(toggle_run), Ok(lang_en), Ok(lang_es), Ok(toggle_ov), Ok(toggle_lock), Ok(reset_ov), Ok(quit)) =
        (show, toggle_run, lang_en, lang_es, toggle_ov, toggle_lock, reset_ov, quit)
    else {
        return;
    };
    let (Ok(s1), Ok(s2), Ok(s3)) = (
        PredefinedMenuItem::separator(app),
        PredefinedMenuItem::separator(app),
        PredefinedMenuItem::separator(app),
    ) else {
        return;
    };
    let Ok(menu) = MenuBuilder::new(app)
        .items(&[&show, &s1, &toggle_run, &lang_en, &lang_es, &s2, &toggle_ov, &toggle_lock, &reset_ov, &s3, &quit])
        .build()
    else {
        return;
    };
    let mut builder = TrayIconBuilder::with_id("kikoe-tray")
        .tooltip("KikoeLive")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "tray_show" => show_main_window(app),
            "tray_toggle_run" => {
                let running = {
                    let st = app.state::<AppState>();
                    let g = st.inner.lock().unwrap();
                    g.session.is_active_or_loading(g.pipeline.is_some())
                };
                if running {
                    let _ = stop_inner(app.clone());
                } else if let Err(e) = start_inner(app.clone()) {
                    log::warn!("tray start failed: {e}");
                }
            }
            "tray_lang_en" => {
                set_language_inner(app, TargetLanguage::En);
            }
            "tray_lang_es" => {
                set_language_inner(app, TargetLanguage::Es);
            }
            "tray_toggle_ov" => toggle_overlay_visible(app),
            "tray_toggle_lock" => toggle_overlay_click_through(app),
            "tray_reset_ov" => {
                let _ = reset_overlay_inner(app);
            }
            "tray_quit" => {
                stop_blocking(app);
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    if let Err(e) = builder.build(app) {
        log::warn!("could not create system tray icon: {e}");
    }
}

pub fn run() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    kikoe_asr::install_logging();
    let settings = Settings::load();
    let lang = LanguageControl::new(settings.target_language);
    let overlay_init = settings.overlay.clone();
    let sc_overlay = shortcut_overlay();
    let sc_lock = shortcut_click_through();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, shortcut, event| {
                    if event.state() != ShortcutState::Pressed {
                        return;
                    }
                    if *shortcut == sc_overlay {
                        toggle_overlay_visible(app);
                    } else if *shortcut == sc_lock {
                        toggle_overlay_click_through(app);
                    }
                })
                .build(),
        )
        .manage(AppState {
            inner: Mutex::new(Inner {
                settings,
                session: SessionMachine::new(),
                pipeline: None,
                downloads: HashMap::new(),
                verifying: HashMap::new(),
                bounds_save_pending: Arc::new(AtomicBool::new(false)),
            }),
            lang,
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            list_sources,
            set_language,
            update_settings,
            export_glossary,
            import_glossary,
            reset_overlay_position,
            subtitle_rendered,
            download_model,
            cancel_download,
            use_existing_model,
            start,
            stop
        ])
        .setup(move |app| {
            if let Some(w) = app.get_webview_window("overlay") {
                restore_overlay_bounds(&w, &overlay_init);
                let _ = w.set_always_on_top(true);
                let _ = w.set_ignore_cursor_events(overlay_init.click_through);
                if overlay_init.visible {
                    let _ = w.show();
                }
            }
            setup_tray(app.handle());
            setup_shortcuts(app.handle());
            verify_present_models(app.handle());
            Ok(())
        })
        .on_window_event(|window, event| match (window.label(), event) {
            ("main", tauri::WindowEvent::CloseRequested { .. }) => {
                let app = window.app_handle().clone();
                stop_blocking(&app);
                app.exit(0);
            }
            ("overlay", tauri::WindowEvent::CloseRequested { api, .. }) => {
                // Never destroy the overlay window (e.g. Alt+F4); hide it and keep settings in sync.
                api.prevent_close();
                let _ = window.hide();
                let app = window.app_handle().clone();
                let st = app.state::<AppState>();
                let settings = {
                    let mut g = st.inner.lock().unwrap();
                    g.settings.overlay.visible = false;
                    let _ = g.settings.save();
                    g.settings.clone()
                };
                emit_app(&app, AppEvent::Settings { settings });
            }
            ("overlay", tauri::WindowEvent::Moved(_) | tauri::WindowEvent::Resized(_)) => {
                record_overlay_bounds(window);
            }
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("error while building KikoeLive")
        .run(|app, event| {
            if let tauri::RunEvent::ExitRequested { .. } = event {
                stop_blocking(app);
            }
        });
}
