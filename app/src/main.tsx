import { StrictMode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { open, save } from "@tauri-apps/plugin-dialog";
import {
  api, formatBytes, LANG_LABEL, onApp, onPipeline,
  type AppEvent, type GlossaryScope, type Lang, type ModelState, type Phase, type PipelineEvent, type PipelineState,
  type PipelineStats, type Settings, type Snapshot, type SourceInfo,
} from "./api";
import { entryScope, removeGlossaryEntry, upsertGlossary } from "./glossary";
import {
  applyTranslation, formatLineForCopy, markLanguageSwitch, markSkipped,
  pruneHistory, pushTranscript, type HistoryLine,
} from "./history";
import "./styles.css";

interface Dl { state: string; downloaded: number; total: number; bps: number; error: string | null }
type PanelTab = "overlay" | "glossary" | "models" | "diagnostics";

function statusOf(phase: Phase, ps: PipelineState | null, detail: string | null): { label: string; tone: string; hint?: string } {
  switch (phase) {
    case "idle": return { label: "Idle", tone: "idle", hint: detail ?? undefined };
    case "loading": return { label: "Loading", tone: "busy", hint: detail ?? undefined };
    case "waiting_permission": return { label: "Waiting for permission", tone: "warn", hint: detail ?? undefined };
    case "stopping": return { label: "Stopping", tone: "busy" };
    case "error": return { label: "Error", tone: "bad", hint: detail ?? undefined };
    case "running":
      switch (ps) {
        case "processing": return { label: "Processing", tone: "busy" };
        case "falling_behind": return { label: "Falling behind", tone: "warn", hint: "Skipping older audio to stay live." };
        case "recovering": return { label: "Recovering", tone: "warn", hint: "Restarting translator process…" };
        case "failed": return { label: "Capture stopped", tone: "bad", hint: "Stop and start again." };
        default: return { label: "Listening", tone: "ok" };
      }
  }
}

const KIND_LABEL: Record<ModelState["kind"], string> = {
  asr: "Speech",
  vad: "Voice activity",
  translator: "Translation",
};

function App() {
  const [snap, setSnap] = useState<Snapshot | null>(null);
  const [phase, setPhase] = useState<Phase>("idle");
  const [detail, setDetail] = useState<string | null>(null);
  const [ps, setPs] = useState<PipelineState | null>(null);
  const [settings, setSettings] = useState<Settings | null>(null);
  const [models, setModels] = useState<ModelState[]>([]);
  const [lang, setLang] = useState<Lang>("en");
  const [sources, setSources] = useState<SourceInfo[]>([]);
  const [lines, setLines] = useState<HistoryLine[]>([]);
  const [copiedSeg, setCopiedSeg] = useState<number | null>(null);
  const [level, setLevel] = useState(0);
  const [stats, setStats] = useState<PipelineStats | null>(null);
  const [mt, setMt] = useState<string | null>(null);
  const [dls, setDls] = useState<Record<string, Dl>>({});
  const [notice, setNotice] = useState<string | null>(null);
  const [tab, setTab] = useState<PanelTab>("overlay");
  const [glossSrc, setGlossSrc] = useState("");
  const [glossDst, setGlossDst] = useState("");
  const [glossScope, setGlossScope] = useState<GlossaryScope>("both");
  const initTabSet = useRef(false);
  const langRef = useRef<Lang>("en");

  const refresh = useCallback(async () => {
    const s = await api.snapshot();
    setSnap(s); setPhase(s.phase); setDetail(s.detail); setSettings(s.settings); setModels(s.models);
    setLang(s.lang); langRef.current = s.lang;
    api.sources().then(setSources).catch((e) => setNotice(String(e)));
  }, []);

  const applyLanguage = useCallback((l: Lang) => {
    setLang(l);
    langRef.current = l;
    setLines((ls) => markLanguageSwitch(ls, l, LANG_LABEL[l], Date.now()));
  }, []);

  useEffect(() => {
    const timer = window.setInterval(() => {
      setLines((ls) => (ls.length > 0 ? pruneHistory(ls, Date.now()) : ls));
    }, 30_000);
    return () => window.clearInterval(timer);
  }, []);

  useEffect(() => {
    void refresh();
    const subs = [
      onApp((e: AppEvent) => {
        if (e.kind === "phase") { setPhase(e.phase); setDetail(e.detail); if (e.phase !== "running") setPs(null); }
        else if (e.kind === "models") setModels(e.models);
        else if (e.kind === "settings") setSettings(e.settings);
        else if (e.kind === "language") applyLanguage(e.lang);
        else if (e.kind === "download") {
          setDls((d) => ({ ...d, [e.id]: { state: e.state, downloaded: e.downloaded, total: e.total, bps: e.bytes_per_sec, error: e.error } }));
        }
      }),
      onPipeline((e: PipelineEvent) => {
        switch (e.kind) {
          case "state":
            setPs(e.state);
            if (e.state === "stopped") setLines([]);
            break;
          case "level": setLevel(e.in_speech ? Math.max(0.35, e.speech_prob) : e.speech_prob * 0.5); break;
          case "stats": setStats(e.stats); break;
          case "model_status":
            setMt(e.status.status === "loading" ? `Loading ${LANG_LABEL[e.lang]} translator…`
              : e.status.status === "failed" ? `Translator failed: ${e.status.message}` : null);
            break;
          case "transcript":
            setLines((l) => pushTranscript(l, e.seg_id, e.ja, Date.now()));
            break;
          case "translation":
            if (e.lang !== langRef.current) break; // never show a line under the wrong language
            setLines((l) => applyTranslation(l, e.seg_id, e.text, e.lang, Date.now()));
            break;
          case "translation_skipped":
            if (e.lang !== langRef.current) break;
            setLines((l) => markSkipped(l, e.seg_id, Date.now()));
            break;
          case "error":
            if (!e.recoverable) setNotice(`${e.stage}: ${e.message}`);
            break;
        }
      }),
    ];
    return () => { subs.forEach((p) => p.then((u) => u())); };
  }, [refresh, applyLanguage]);

  const running = phase === "running";
  const loading = phase === "loading";
  const stopping = phase === "stopping";
  const canStop = running || loading;
  const busy = loading || stopping;
  const status = statusOf(phase, ps, detail);

  const required = useMemo(() => {
    if (!settings || !snap) return [];
    const translatorId = snap.translator_for[lang];
    return models.filter((m) => m.id === settings.asr_model || m.kind === "vad" || m.id === translatorId);
  }, [models, settings, lang, snap]);
  const missing = required.filter((m) => m.status !== "installed");

  useEffect(() => {
    if (!initTabSet.current && snap && settings) {
      initTabSet.current = true;
      if (missing.length > 0) setTab("models");
    }
  }, [snap, settings, missing.length]);

  const toggle = async () => {
    setNotice(null);
    try { canStop ? await api.stop() : await api.start(); } catch (e) { setNotice(String(e)); }
  };
  const chooseLang = async (l: Lang) => {
    if (l === lang) return;
    applyLanguage(l);
    try { await api.setLanguage(l); } catch (e) { setNotice(String(e)); }
  };
  const patch = async (p: Parameters<typeof api.updateSettings>[0]) => {
    try { setSettings(await api.updateSettings(p)); } catch (e) { setNotice(String(e)); }
  };
  const addGlossary = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!settings) return;
    const next = upsertGlossary(settings.glossary, glossSrc, glossDst, glossScope);
    if (!next) return;
    setGlossSrc("");
    setGlossDst("");
    await patch({ glossary: next });
  };
  const removeGlossary = async (source: string, scope: GlossaryScope) => {
    if (!settings) return;
    await patch({ glossary: removeGlossaryEntry(settings.glossary, source, scope) });
  };
  const exportGlossaryFile = async () => {
    if (!settings || settings.glossary.length === 0) return;
    const dest = await save({
      title: "Export glossary profile",
      defaultPath: "kikoelive-glossary.json",
      filters: [{ name: "JSON", extensions: ["json"] }],
    });
    if (typeof dest === "string") {
      try {
        await api.exportGlossary(dest);
      } catch (e) {
        setNotice(String(e));
      }
    }
  };
  const importGlossaryFile = async () => {
    const picked = await open({
      multiple: false,
      directory: false,
      title: "Import glossary JSON (merges with current list)",
      filters: [{ name: "JSON", extensions: ["json"] }],
    });
    if (typeof picked === "string") {
      try {
        setSettings(await api.importGlossary(picked, true));
      } catch (e) {
        setNotice(String(e));
      }
    }
  };
  const useExisting = async (m: ModelState) => {
    const picked = await open({
      multiple: false,
      directory: false,
      title: `Choose ${m.display_name}`,
      filters: [{ name: "Model", extensions: [m.id.startsWith("qwen") ? "gguf" : "bin"] }],
    });
    if (typeof picked === "string") {
      try { await api.useExisting(m.id, picked); } catch (e) { setNotice(String(e)); }
    }
  };

  const copyLine = async (line: HistoryLine) => {
    if (!settings) return;
    try {
      await navigator.clipboard.writeText(formatLineForCopy(line, settings.show_japanese));
      setCopiedSeg(line.seg);
      window.setTimeout(() => setCopiedSeg((cur) => (cur === line.seg ? null : cur)), 1200);
    } catch (e) {
      setNotice(`Clipboard unavailable: ${String(e)}`);
    }
  };

  if (!snap || !settings) {
    return <div className="window boot">Starting…</div>;
  }

  const translatorFor = (l: Lang) => models.find((m) => m.id === snap.translator_for[l]);
  const visibleModels = models.filter(
    (m) => m.kind !== "translator" || required.some((r) => r.id === m.id) || m.status === "installed"
  );
  const effectiveGpu = settings.use_gpu && snap.gpu_backend !== "cpu";
  const smallAsr = models.find((m) => m.id === "whisper-small-q5_1");
  const cpuHeavyAsr = !effectiveGpu && settings.asr_model === "whisper-large-v3-turbo-q5_0";
  const activeAsrName = models.find((m) => m.id === settings.asr_model)?.display_name ?? settings.asr_model;
  const outputSources = sources.filter((s) => s.kind !== "application_loopback");
  const appSources = sources.filter((s) => s.kind === "application_loopback");
  const selectedMissingApp =
    settings.source_id?.startsWith("app:") && !appSources.some((s) => s.id === settings.source_id)
      ? settings.source_id
      : null;

  const [latest, ...history] = lines;
  const opacityPct = Math.round(settings.overlay.opacity * 100);
  const sizePct = Math.round(((settings.overlay.font_size - 16) / (60 - 16)) * 100);

  return (
    <div className="window">
      {/* Header */}
      <header className="topbar">
        <div className="title">
          <span className="mark" aria-hidden="true">聞</span>
          <h1>KikoeLive</h1>
        </div>
        <div className={`state ${status.tone}`} role="status">
          <span className="state-dot" aria-hidden="true" />
          <span>{status.label}</span>
        </div>
      </header>

      {/* Operational Alerts (rendered only when active) */}
      {(status.hint || mt || notice || !snap.worker_found) && (
        <div className="alerts">
          {status.hint && <p className={`alert ${status.tone}`}>{status.hint}</p>}
          {mt && <p className="alert busy">{mt}</p>}
          {!snap.worker_found && (
            <p className="alert bad" role="alert">Missing translation worker (kikoe-mt).</p>
          )}
          {notice && (
            <div className="alert bad alert-row" role="alert">
              <span>{notice}</span>
              <button type="button" className="text-btn" onClick={() => setNotice(null)}>Dismiss</button>
            </div>
          )}
        </div>
      )}

      {/* Controls Zone */}
      <section className="controls" aria-label="Controls">
        <div className="action-row">
          <div className="lang-group" role="radiogroup" aria-label="Subtitle language">
            {(["en", "es"] as Lang[]).map((l) => (
              <button
                key={l}
                type="button"
                role="radio"
                aria-checked={lang === l}
                className={lang === l ? "lang-btn is-selected" : "lang-btn"}
                onClick={() => void chooseLang(l)}
              >
                {LANG_LABEL[l]}
              </button>
            ))}
          </div>

          <button
            type="button"
            className={`run-btn ${canStop ? "is-running" : ""}`}
            disabled={stopping || (!canStop && missing.length > 0)}
            onClick={() => void toggle()}
          >
            {canStop ? (
              <>
                <span className="glyph-stop" aria-hidden="true" />
                <span>Stop</span>
              </>
            ) : stopping ? (
              <span>…</span>
            ) : (
              <>
                <svg className="glyph-play" viewBox="0 0 12 12" fill="currentColor" aria-hidden="true">
                  <path d="M2.5 1.8L10.2 6L2.5 10.2V1.8Z" />
                </svg>
                <span>Start</span>
              </>
            )}
          </button>
        </div>

        {!running && missing.length > 0 && (
          <div className="missing-row">
            <span>{missing.length} required {missing.length === 1 ? "model" : "models"} missing</span>
            <button type="button" className="text-btn" onClick={() => setTab("models")}>Install</button>
          </div>
        )}

        {cpuHeavyAsr && !running && (
          <div className="missing-row cpu-tip">
            <span>CPU mode: Whisper small is ~4× faster than large-v3-turbo.</span>
            {smallAsr?.status === "installed" ? (
              <button type="button" className="text-btn" onClick={() => void patch({ asr_model: "whisper-small-q5_1" })}>
                Switch to small
              </button>
            ) : (
              <button type="button" className="text-btn" onClick={() => setTab("models")}>
                Models
              </button>
            )}
          </div>
        )}

        <div className="output-row">
          <label className="field-label" htmlFor="src">Source</label>
          <div className="output-control">
            <select
              id="src"
              disabled={running || busy}
              value={settings.source_id ?? ""}
              onChange={(e) => void patch({ source_id: e.target.value || null })}
            >
              <option value="">
                Default{outputSources.find((s) => s.is_default) ? ` — ${outputSources.find((s) => s.is_default)!.label}` : ""}
              </option>
              {outputSources.length > 0 && (
                <optgroup label="Audio outputs (system-wide)">
                  {outputSources.map((s) => (
                    <option key={s.id} value={s.id}>{s.label}</option>
                  ))}
                </optgroup>
              )}
              {(appSources.length > 0 || selectedMissingApp) && (
                <optgroup label="Running apps (Windows 11)">
                  {appSources.map((s) => (
                    <option key={s.id} value={s.id}>{s.label}</option>
                  ))}
                  {selectedMissingApp && (
                    <option value={selectedMissingApp}>
                      {selectedMissingApp.slice(4)} (not playing)
                    </option>
                  )}
                </optgroup>
              )}
            </select>
            <div
              className="level-rail"
              role="meter"
              aria-label="Speech activity"
              aria-valuemin={0}
              aria-valuemax={100}
              aria-valuenow={Math.round((running ? level : 0) * 100)}
            >
              <div className="level-fill" style={{ width: `${Math.round((running ? level : 0) * 100)}%` }} />
            </div>
          </div>
          <button
            type="button"
            className="refresh-btn"
            title="Refresh output devices"
            aria-label="Refresh output devices"
            disabled={running}
            onClick={() => api.sources().then(setSources).catch((e) => setNotice(String(e)))}
          >
            <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
              <path d="M13.2 8a5.2 5.2 0 1 1-1.3-3.5" />
              <path d="M13.2 3.3v2.5h-2.5" />
            </svg>
          </button>
        </div>
      </section>

      {/* Main Stage: Focal Live Subtitle + Quiet Chronological History */}
      <section className="stream" aria-label="Subtitles">
        <div className="stream-bar">
          <span className="section-title">Japanese → {LANG_LABEL[lang]}</span>
          <div className="stream-actions">
            {lines.length > 0 && (
              <button type="button" className="text-btn" title="Clear recent history (max 10 min in memory)" onClick={() => setLines([])}>
                Clear
              </button>
            )}
            <label className="check-control">
              <input
                type="checkbox"
                checked={settings.show_japanese}
                onChange={(e) => void patch({ show_japanese: e.target.checked })}
              />
              <span className="check-box" aria-hidden="true">
                <svg viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round">
                  <path d="M2.5 6.2L5 8.6L9.5 3.4" />
                </svg>
              </span>
              <span>Original Japanese</span>
            </label>
          </div>
        </div>

        {!latest ? (
          <div className="empty-wrap">
            <p className="empty-state">{running ? "Listening for Japanese speech…" : "Idle"}</p>
          </div>
        ) : (
          <>
            {/* Active Current Utterance */}
            <div className="stage-current" key={`cur-${latest.seg}-${latest.lang ?? "p"}`}>
              <div className="cur-head">
                {settings.show_japanese ? <div className="cur-ja" lang="ja">{latest.ja}</div> : <span />}
                <button type="button" className="copy-btn" onClick={() => void copyLine(latest)}>
                  {copiedSeg === latest.seg ? "Copied" : "Copy"}
                </button>
              </div>
              <div className={`cur-tr ${latest.note ? "stale" : ""}`}>
                {latest.text ?? <span className="pending">{latest.note ?? "Translating…"}</span>}
                {latest.text && latest.note && <span className="stale-note">→ {latest.note}</span>}
              </div>
            </div>

            {/* Quiet Scrollable History (bounded to last 10 min, in memory only) */}
            <div className="history-wrap">
              {history.length > 0 && (
                <ol className="history-list">
                  {history.map((l) => (
                    <li key={l.seg}>
                      <div className="hist-copy">
                        {settings.show_japanese && <div className="hist-ja" lang="ja">{l.ja}</div>}
                        <div className={`hist-tr ${l.note ? "stale" : ""}`}>
                          {l.text ?? <span className="pending">{l.note ?? "…"}</span>}
                          {l.text && l.note && <span className="stale-note">→ {l.note}</span>}
                        </div>
                      </div>
                      <button
                        type="button"
                        className="copy-btn"
                        aria-label={`Copy segment ${l.seg}`}
                        onClick={() => void copyLine(l)}
                      >
                        {copiedSeg === l.seg ? "Copied" : `#${String(l.seg).padStart(2, "0")}`}
                      </button>
                    </li>
                  ))}
                </ol>
              )}
            </div>
          </>
        )}
      </section>

      {/* Bottom Configuration Area */}
      <section className="settings" aria-label="Settings">
        <nav className="tabs" role="tablist">
          <button
            type="button"
            role="tab"
            aria-selected={tab === "overlay"}
            className={tab === "overlay" ? "tab is-active" : "tab"}
            onClick={() => setTab("overlay")}
          >
            Overlay
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === "glossary"}
            className={tab === "glossary" ? "tab is-active" : "tab"}
            onClick={() => setTab("glossary")}
          >
            Glossary{settings.glossary.length > 0 ? ` (${settings.glossary.length})` : ""}
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === "models"}
            className={tab === "models" ? "tab is-active" : "tab"}
            onClick={() => setTab("models")}
          >
            Models{missing.length > 0 ? ` (${missing.length})` : ""}
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === "diagnostics"}
            className={tab === "diagnostics" ? "tab is-active" : "tab"}
            onClick={() => setTab("diagnostics")}
          >
            Diagnostics
          </button>
        </nav>

        {tab === "overlay" && (
          <div className="tab-panel" role="tabpanel">
            <div className="prop-row">
              <label htmlFor="ov-vis">Floating subtitles <span className="kbd-hint">Ctrl+Alt+O</span></label>
              <label className="switch">
                <input
                  id="ov-vis"
                  type="checkbox"
                  checked={settings.overlay.visible}
                  onChange={(e) => void patch({ overlay: { ...settings.overlay, visible: e.target.checked } })}
                />
                <span className="switch-track" />
              </label>
            </div>

            <div className="prop-row">
              <label htmlFor="ov-lock">Click-through <span className="kbd-hint">Ctrl+Alt+L</span></label>
              <label className="switch">
                <input
                  id="ov-lock"
                  type="checkbox"
                  checked={settings.overlay.click_through}
                  onChange={(e) => void patch({ overlay: { ...settings.overlay, click_through: e.target.checked } })}
                />
                <span className="switch-track" />
              </label>
            </div>

            <div className="prop-row">
              <label htmlFor="ov-op">Opacity</label>
              <div className="range-wrap">
                <input
                  id="ov-op"
                  type="range"
                  min={0}
                  max={1}
                  step={0.05}
                  value={settings.overlay.opacity}
                  style={{ "--pct": `${opacityPct}%` } as React.CSSProperties}
                  onChange={(e) => void patch({ overlay: { ...settings.overlay, opacity: Number(e.target.value) } })}
                />
                <span className="mono">{opacityPct}%</span>
              </div>
            </div>

            <div className="prop-row">
              <label htmlFor="ov-sz">Text size</label>
              <div className="range-wrap">
                <input
                  id="ov-sz"
                  type="range"
                  min={16}
                  max={60}
                  step={1}
                  value={settings.overlay.font_size}
                  style={{ "--pct": `${sizePct}%` } as React.CSSProperties}
                  onChange={(e) => void patch({ overlay: { ...settings.overlay, font_size: Number(e.target.value) } })}
                />
                <span className="mono">{settings.overlay.font_size} px</span>
              </div>
            </div>

            <div className="prop-row">
              <span>Window placement</span>
              <button
                type="button"
                className="flat-btn"
                onClick={() => void api.resetOverlay().catch((e) => setNotice(String(e)))}
              >
                Reset position
              </button>
            </div>
          </div>
        )}

        {tab === "glossary" && (
          <div className="tab-panel" role="tabpanel">
            <form className="gloss-form" onSubmit={(e) => void addGlossary(e)}>
              <input
                type="text"
                className="gloss-input"
                placeholder="Japanese term"
                aria-label="Japanese term"
                maxLength={64}
                value={glossSrc}
                onChange={(e) => setGlossSrc(e.target.value)}
              />
              <input
                type="text"
                className="gloss-input"
                placeholder="Translation"
                aria-label="Translation"
                maxLength={64}
                value={glossDst}
                onChange={(e) => setGlossDst(e.target.value)}
              />
              <select
                className="gloss-scope"
                aria-label="Target language"
                value={glossScope}
                onChange={(e) => setGlossScope(e.target.value as GlossaryScope)}
              >
                <option value="both">Both</option>
                <option value="en">EN</option>
                <option value="es">ES</option>
              </select>
              <button
                type="submit"
                className="flat-btn"
                disabled={!glossSrc.trim() || !glossDst.trim() || settings.glossary.length >= 40}
              >
                Add
              </button>
            </form>
            <div className="gloss-io">
              <span className="dim-text">{settings.glossary.length} / 40 terms</span>
              <div className="gloss-io-btns">
                <button type="button" className="text-btn" onClick={() => void importGlossaryFile()}>
                  Import…
                </button>
                <button
                  type="button"
                  className="text-btn"
                  disabled={settings.glossary.length === 0}
                  onClick={() => void exportGlossaryFile()}
                >
                  Export…
                </button>
              </div>
            </div>
            {settings.glossary.length === 0 ? (
              <p className="dim-text gloss-empty">
                Add creator names (Both) or language-specific terms (EN / ES) — applies live.
              </p>
            ) : (
              <ul className="gloss-list">
                {settings.glossary.map((g) => {
                  const scope = entryScope(g);
                  return (
                    <li key={`${g.source}-${scope}`} className="gloss-row">
                      <span className="gloss-pair">
                        <span className="gloss-src" lang="ja">{g.source}</span>
                        <span className="dim-text">→</span>
                        <span className="gloss-dst">{g.target}</span>
                        {scope !== "both" && <span className="kbd-hint">{scope.toUpperCase()}</span>}
                      </span>
                      <button
                        type="button"
                        className="text-btn"
                        aria-label={`Remove ${g.source}`}
                        onClick={() => void removeGlossary(g.source, scope)}
                      >
                        Remove
                      </button>
                    </li>
                  );
                })}
              </ul>
            )}
          </div>
        )}

        {tab === "models" && (
          <div className="tab-panel" role="tabpanel">
            <div className="lang-packs-line">
              {(["en", "es"] as Lang[]).map((l) => {
                const t = translatorFor(l);
                const ready = t?.status === "installed";
                return (
                  <span key={l} className="pack-entry">
                    <span>{LANG_LABEL[l]}</span>
                    <span className={ready ? "ready-text" : "warn-text"}>
                      {t ? (ready ? "Ready" : "Missing") : "Unavailable"}
                    </span>
                  </span>
                );
              })}
            </div>

            <ul className="model-list">
              {visibleModels.map((m) => {
                const dl = dls[m.id];
                const active = dl && (dl.state === "running" || dl.state === "verifying");
                return (
                  <li key={m.id} className="model-row">
                    <div className="model-main">
                      <div className="model-meta">
                        <span className="model-name">{m.display_name}</span>
                        <span className="model-sub">
                          {KIND_LABEL[m.kind]} · {formatBytes(m.size_bytes)} · {m.license}
                        </span>
                      </div>
                      <div className="model-ctrl">
                        {m.status === "installed" && !active && (
                          m.kind === "asr" ? (
                            settings.asr_model === m.id ? (
                              <span className="ready-text">Active</span>
                            ) : (
                              <button
                                type="button"
                                className="flat-btn"
                                disabled={running || busy}
                                onClick={() => void patch({ asr_model: m.id })}
                              >
                                Use
                              </button>
                            )
                          ) : (
                            <span className="ready-text">Ready{m.external ? " (disk)" : ""}</span>
                          )
                        )}
                        {m.status === "needs_verification" && !active && <span className="dim-text">Verifying</span>}
                        {(m.status === "missing" || m.status === "invalid") && !active && (
                          <div className="model-btns">
                            <button
                              type="button"
                              className="flat-btn"
                              onClick={() => void api.download(m.id).catch((e) => setNotice(String(e)))}
                            >
                              Download
                            </button>
                            <button type="button" className="text-btn" onClick={() => void useExisting(m)}>
                              File…
                            </button>
                          </div>
                        )}
                        {active && (
                          <button type="button" className="text-btn" onClick={() => void api.cancelDownload(m.id)}>
                            Cancel
                          </button>
                        )}
                      </div>
                    </div>

                    {active && (
                      <div className="dl-progress">
                        <div className="dl-track">
                          <div className="dl-bar" style={{ width: `${(100 * dl.downloaded) / Math.max(1, dl.total)}%` }} />
                        </div>
                        <span className="mono dim-text">
                          {dl.state === "verifying"
                            ? "SHA-256…"
                            : `${formatBytes(dl.downloaded)} / ${formatBytes(dl.total)} · ${formatBytes(dl.bps)}/s`}
                        </span>
                      </div>
                    )}
                    {dl?.state === "failed" && <p className="err-line">{dl.error}</p>}
                    {m.status === "invalid" && <p className="err-line">{m.detail}</p>}
                  </li>
                );
              })}
            </ul>
            <p className="dir-line" title={snap.models_dir}>{snap.models_dir}</p>
          </div>
        )}

        {tab === "diagnostics" && (
          <div className="tab-panel" role="tabpanel">
            <div className="diag-top">
              <span className="mono">
                {activeAsrName} · {effectiveGpu ? snap.gpu_backend.toUpperCase() : "CPU"} · v{snap.version}
              </span>
              <label className={`diag-gpu ${running || snap.gpu_backend === "cpu" ? "is-disabled" : ""}`}>
                <span>GPU</span>
                <span className={`switch ${running || snap.gpu_backend === "cpu" ? "is-disabled" : ""}`}>
                  <input
                    id="gpu-chk"
                    type="checkbox"
                    disabled={running || snap.gpu_backend === "cpu"}
                    checked={effectiveGpu}
                    onChange={(e) => void patch({ use_gpu: e.target.checked })}
                  />
                  <span className="switch-track" />
                </span>
              </label>
            </div>

            {stats ? (
              <dl className="ledger">
                {(["en", "es"] as Lang[]).map((l) => (
                  <div className="ledger-cell" key={l}>
                    <dt>{LANG_LABEL[l]}</dt>
                    <dd className="mono">
                      {fmt(stats.latency[l].speech_end_to_subtitle_ms.median)}
                      <span className="dim-text"> p95 {fmt(stats.latency[l].speech_end_to_subtitle_ms.p95)}</span>
                    </dd>
                  </div>
                ))}
                <div className="ledger-cell">
                  <dt>ASR</dt>
                  <dd className="mono">
                    {fmt(stats.latency.asr_ms.median)}
                    <span className="dim-text"> · q {stats.asr_queue_len}</span>
                  </dd>
                </div>
                <div className="ledger-cell">
                  <dt>Dropped / filtered</dt>
                  <dd className="mono">
                    {stats.dropped_asr_queue + stats.dropped_asr_stale} / {stats.filtered}
                    <span className="dim-text"> · sk {stats.dropped_mt_queue + stats.skipped_mt_stale}</span>
                  </dd>
                </div>
                <div className="ledger-cell">
                  <dt>Translator</dt>
                  <dd className="mono">
                    {stats.translation_failures} err · {stats.translator_restarts} rst
                  </dd>
                </div>
                <div className="ledger-cell">
                  <dt>Capture</dt>
                  <dd className="mono">
                    {stats.capture.packets} pkts · {stats.capture.dropped_packets} drop
                  </dd>
                </div>
              </dl>
            ) : (
              <p className="dim-text diag-idle">No measurements yet.</p>
            )}
          </div>
        )}
      </section>
    </div>
  );
}

function fmt(ms: number) {
  return ms ? `${(ms / 1000).toFixed(2)}s` : "—";
}

createRoot(document.getElementById("root")!).render(<StrictMode><App /></StrictMode>);
