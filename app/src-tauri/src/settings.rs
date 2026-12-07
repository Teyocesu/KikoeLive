//! Local settings (one JSON file in the user's config directory). Nothing here
//! leaves the machine. Transcripts and audio are never stored.

use std::collections::HashMap;
use std::path::PathBuf;

use kikoe_core::lang::TargetLanguage;
use kikoe_core::models::{CPU_ASR_ID, DEFAULT_ASR_ID, VerifiedRecord};
use kikoe_core::translate::{GlossaryEntry, sanitize_glossary};
use serde::{Deserialize, Serialize};

pub const MAX_GLOSSARY_FILE_BYTES: u64 = 64 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlaySettings {
    pub visible: bool,
    /// Background opacity 0.0 - 1.0.
    pub opacity: f32,
    /// Translated line size in px; the Japanese line is drawn at 60 %.
    pub font_size: u32,
    /// Pass mouse clicks through the overlay so streams/games underneath aren't interrupted.
    pub click_through: bool,
    /// Last saved logical window position and size (validated against monitors on startup).
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
}

impl Default for OverlaySettings {
    fn default() -> Self {
        Self {
            visible: true,
            opacity: 0.72,
            font_size: 30,
            click_through: false,
            x: None,
            y: None,
            width: None,
            height: None,
        }
    }
}

/// Logical monitor bounds `(x, y, width, height)` used to ensure a restored
/// overlay window is never stranded off-screen after display changes.
#[derive(Clone, Copy, Debug)]
pub struct LogicalRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl OverlaySettings {
    /// Returns validated `(x, y, width, height)` only if the saved overlay has a
    /// sensible size and at least 80x40 logical px intersect an active monitor.
    pub fn validated_bounds(&self, monitors: &[LogicalRect]) -> Option<LogicalRect> {
        let (x, y, w, h) = (self.x?, self.y?, self.width?, self.height?);
        if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() {
            return None;
        }
        if !(320.0..=3840.0).contains(&w) || !(80.0..=1200.0).contains(&h) {
            return None;
        }
        let visible = monitors.iter().any(|m| {
            let ix = (x + w).min(m.x + m.width) - x.max(m.x);
            let iy = (y + h).min(m.y + m.height) - y.max(m.y);
            ix >= 80.0 && iy >= 40.0
        });
        visible.then_some(LogicalRect { x, y, width: w, height: h })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub target_language: TargetLanguage,
    pub show_japanese: bool,
    /// `None` follows the OS default output.
    pub source_id: Option<String>,
    pub asr_model: String,
    pub use_gpu: bool,
    pub overlay: OverlaySettings,
    /// User-defined Japanese -> target-language terms (creator names, game terms, etc.).
    pub glossary: Vec<GlossaryEntry>,
    /// Model files the user pointed at (already on disk elsewhere); used only after verification.
    pub model_paths: HashMap<String, String>,
    pub verified: Vec<VerifiedRecord>,
}

impl Default for Settings {
    fn default() -> Self {
        let has_gpu_backend = cfg!(feature = "cuda") || cfg!(feature = "metal");
        Self {
            target_language: TargetLanguage::En,
            show_japanese: true,
            source_id: None,
            asr_model: if has_gpu_backend { DEFAULT_ASR_ID } else { CPU_ASR_ID }.into(),
            use_gpu: has_gpu_backend,
            overlay: OverlaySettings::default(),
            glossary: Vec::new(),
            model_paths: HashMap::new(),
            verified: Vec::new(),
        }
    }
}

pub fn app_dir() -> PathBuf {
    dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("KikoeLive")
}

fn path() -> PathBuf {
    app_dir().join("settings.json")
}

impl Settings {
    pub fn load() -> Self {
        let p = path();
        match std::fs::read_to_string(&p) {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(s) => s,
                Err(e) => {
                    log::warn!("settings unreadable ({e}); keeping a copy and using defaults");
                    let _ = std::fs::copy(&p, p.with_extension("json.bad"));
                    Settings::default()
                }
            },
            Err(_) => Settings::default(),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let p = path();
        std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum GlossaryFile {
    List(Vec<GlossaryEntry>),
    Wrapped { glossary: Vec<GlossaryEntry> },
}

/// Parse a JSON glossary file (plain array or `{ "glossary": [...] }`, with
/// optional UTF-8 BOM) and sanitize all entries through `sanitize_glossary`.
pub fn parse_glossary_json(raw: &str) -> Result<Vec<GlossaryEntry>, String> {
    let parsed: GlossaryFile =
        serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|e| format!("invalid glossary JSON: {e}"))?;
    let raw_entries = match parsed {
        GlossaryFile::List(v) => v,
        GlossaryFile::Wrapped { glossary } => glossary,
    };
    Ok(sanitize_glossary(&raw_entries))
}

pub fn load_glossary_file(path: &std::path::Path) -> Result<Vec<GlossaryEntry>, String> {
    if !path.is_absolute() || !path.is_file() {
        return Err("choose an existing JSON glossary file".into());
    }
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() > MAX_GLOSSARY_FILE_BYTES {
        return Err(format!("glossary file is too large (max {} KB)", MAX_GLOSSARY_FILE_BYTES / 1024));
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read glossary file: {e}"))?;
    parse_glossary_json(&text)
}

pub fn save_glossary_file(path: &std::path::Path, entries: &[GlossaryEntry]) -> Result<usize, String> {
    if !path.is_absolute() {
        return Err("choose an absolute destination path".into());
    }
    let clean = sanitize_glossary(entries);
    let json = serde_json::to_string_pretty(&clean).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| format!("cannot write glossary file: {e}"))?;
    Ok(clean.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_bounds_when_visible_on_monitor() {
        let mon = [LogicalRect { x: 0.0, y: 0.0, width: 1920.0, height: 1080.0 }];
        let o = OverlaySettings { x: Some(400.0), y: Some(850.0), width: Some(900.0), height: Some(150.0), ..Default::default() };
        assert!(o.validated_bounds(&mon).is_some());
    }

    #[test]
    fn rejects_offscreen_overlay_after_monitor_disconnect() {
        let mon = [LogicalRect { x: 0.0, y: 0.0, width: 1920.0, height: 1080.0 }];
        let o = OverlaySettings { x: Some(2500.0), y: Some(300.0), width: Some(900.0), height: Some(150.0), ..Default::default() };
        assert!(o.validated_bounds(&mon).is_none());
    }

    #[test]
    fn rejects_degenerate_or_nan_bounds() {
        let mon = [LogicalRect { x: 0.0, y: 0.0, width: 1920.0, height: 1080.0 }];
        let tiny = OverlaySettings { x: Some(100.0), y: Some(100.0), width: Some(120.0), height: Some(150.0), ..Default::default() };
        assert!(tiny.validated_bounds(&mon).is_none());
        let nan = OverlaySettings { x: Some(f64::NAN), y: Some(100.0), width: Some(900.0), height: Some(150.0), ..Default::default() };
        assert!(nan.validated_bounds(&mon).is_none());
    }

    #[test]
    fn glossary_json_roundtrip_bom_and_legacy_scope() {
        use kikoe_core::translate::GlossaryScope;
        let dir = std::env::temp_dir().join(format!("kikoe-gloss-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("profile.json");
        let entries = vec![
            GlossaryEntry { source: "時オカ".into(), target: "Ocarina of Time".into(), lang: GlossaryScope::Both },
            GlossaryEntry { source: "切り抜き".into(), target: "recorte".into(), lang: GlossaryScope::Es },
            GlossaryEntry { source: "切り抜き".into(), target: "clip".into(), lang: GlossaryScope::En },
        ];
        assert_eq!(save_glossary_file(&file, &entries).unwrap(), 3);
        let loaded = load_glossary_file(&file).unwrap();
        assert_eq!(loaded, entries);

        // BOM + wrapped settings format + legacy entry without `lang` field defaults to `both`.
        let legacy = "\u{feff}{\"glossary\":[{\"source\":\"ぺこら\",\"target\":\"Pekora\"}]}";
        let parsed = parse_glossary_json(legacy).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].lang, GlossaryScope::Both);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn glossary_import_rejects_oversized_and_corrupt_files() {
        let dir = std::env::temp_dir().join(format!("kikoe-gloss-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let big = dir.join("big.json");
        std::fs::write(&big, vec![b' '; (MAX_GLOSSARY_FILE_BYTES + 16) as usize]).unwrap();
        assert!(load_glossary_file(&big).is_err());

        let bad = dir.join("bad.json");
        std::fs::write(&bad, "{not json").unwrap();
        assert!(load_glossary_file(&bad).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
