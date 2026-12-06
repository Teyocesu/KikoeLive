// Dev-only browser preview shim (NEVER bundled in production Tauri builds).
// Lets Vite dev server render and exercise both the main window and floating
// overlay in a standard browser without the Rust/Tauri runtime.
import type {
  AppEvent, GlossaryEntry, Lang, ModelState, OverlaySettings, PipelineEvent, Settings, Snapshot, SourceInfo,
} from "./api";

type Listener<T> = (e: T) => void;
const appListeners = new Set<Listener<AppEvent>>();
const pipeListeners = new Set<Listener<PipelineEvent>>();

const SAMPLE_LINES: Array<{ ja: string; en: string; es: string }> = [
  {
    ja: "みんなこんばんは！今日も配信に来てくれてありがとう！",
    en: "Good evening everyone! Thanks for coming to today's stream!",
    es: "¡Buenas noches a todos! ¡Gracias por venir al directo de hoy!",
  },
  {
    ja: "ちょっと待って、音量大丈夫かな？大きすぎない？",
    en: "Wait a second, is the volume okay? Not too loud?",
    es: "Esperen un segundo, ¿el volumen está bien? ¿No está muy fuerte?",
  },
  {
    ja: "今日は最後まで絶対あきらめないから見ててね！",
    en: "I'm definitely not giving up until the end today, so watch closely!",
    es: "¡Hoy no me voy a rendir hasta el final, así que miren bien!",
  },
  {
    ja: "えっ、今のタイミングで落ちるの！？信じられない！",
    en: "Wait, I fell right at that moment?! Unbelievable!",
    es: "¿Eh, me caí justo en ese momento?! ¡No puedo creerlo!",
  },
];

let settings: Settings = {
  target_language: "en",
  show_japanese: true,
  source_id: null,
  asr_model: "whisper-large-v3-turbo",
  use_gpu: true,
  overlay: { visible: true, opacity: 0.8, font_size: 26, click_through: false },
  glossary: [],
};

const models: ModelState[] = [
  {
    id: "silero-vad",
    display_name: "Silero VAD v5",
    kind: "vad",
    size_bytes: 2_300_000,
    license: "MIT",
    source_repo: "snakers4/silero-vad",
    revision: "v5.1",
    serves: ["en", "es"],
    status: "installed",
    path: "C:\\Users\\demo\\AppData\\Local\\KikoeLive\\models\\silero_vad.onnx",
    external: false,
    detail: null,
  },
  {
    id: "whisper-large-v3-turbo",
    display_name: "Whisper large-v3-turbo (Q5_0)",
    kind: "asr",
    size_bytes: 574_000_000,
    license: "MIT",
    source_repo: "ggerganov/whisper.cpp",
    revision: "main",
    serves: ["en", "es"],
    status: "installed",
    path: "C:\\Users\\demo\\AppData\\Local\\KikoeLive\\models\\ggml-large-v3-turbo-q5_0.bin",
    external: false,
    detail: null,
  },
  {
    id: "qwen35-4b-mt",
    display_name: "Qwen3.5-4B (Q4_K_M)",
    kind: "translator",
    size_bytes: 2_740_000_000,
    license: "Apache-2.0",
    source_repo: "Qwen/Qwen3.5-4B-GGUF",
    revision: "main",
    serves: ["en", "es"],
    status: "installed",
    path: "C:\\Users\\demo\\AppData\\Local\\KikoeLive\\models\\qwen3.5-4b-q4_k_m.gguf",
    external: false,
    detail: null,
  },
];

let phase: Snapshot["phase"] = "running";
let lang: Lang = "en";
let epoch = 1;
let segCounter = 1;
let timerId: number | undefined;
let levelId: number | undefined;

const emitApp = (e: AppEvent) => appListeners.forEach((f) => f(e));
const emitPipe = (e: PipelineEvent) => pipeListeners.forEach((f) => f(e));

function startLoop() {
  stopLoop();
  let idx = 0;
  const pushSample = () => {
    const sample = SAMPLE_LINES[idx % SAMPLE_LINES.length];
    idx++;
    const seg = segCounter++;
    const activeLang = lang;
    const activeEpoch = epoch;
    emitPipe({ kind: "state", state: "processing", detail: null });
    emitPipe({ kind: "transcript", seg_id: seg, ja: sample.ja, start_ms: 0, end_ms: 1400 });
    window.setTimeout(() => {
      if (phase !== "running") return;
      emitPipe({
        kind: "translation",
        seg_id: seg,
        lang: activeLang,
        epoch: activeEpoch,
        ja: sample.ja,
        text: activeLang === "en" ? sample.en : sample.es,
      });
      emitPipe({ kind: "state", state: "listening", detail: null });
      emitPipe({
        kind: "stats",
        stats: {
          asr_queue_len: 0,
          mt_queue_len: 0,
          dropped_asr_queue: 0,
          dropped_asr_stale: 0,
          dropped_mt_queue: 0,
          skipped_mt_stale: 0,
          filtered: 1,
          translation_failures: 0,
          translator_restarts: 0,
          capture: { packets: 1420 + seg * 180, dropped_packets: 0, reopen_count: 0 },
          latency: {
            asr_ms: { n: 18, median: 310, p95: 440, max: 520, mean: 325 },
            asr_queue_ms: { n: 18, median: 12, p95: 34, max: 48, mean: 15 },
            speech_end_to_transcript_ms: { n: 18, median: 540, p95: 720, max: 810, mean: 560 },
            en: {
              speech_start_to_subtitle_ms: { n: 12, median: 2450, p95: 3120, max: 3400, mean: 2510 },
              speech_end_to_subtitle_ms: { n: 12, median: 1080, p95: 1420, max: 1610, mean: 1120 },
              mt_ms: { n: 12, median: 510, p95: 710, max: 820, mean: 530 },
              mt_queue_ms: { n: 12, median: 6, p95: 18, max: 24, mean: 8 },
              ui_ms: { n: 12, median: 14, p95: 22, max: 28, mean: 15 },
            },
            es: {
              speech_start_to_subtitle_ms: { n: 6, median: 2580, p95: 3240, max: 3510, mean: 2630 },
              speech_end_to_subtitle_ms: { n: 6, median: 1190, p95: 1510, max: 1680, mean: 1210 },
              mt_ms: { n: 6, median: 580, p95: 760, max: 860, mean: 600 },
              mt_queue_ms: { n: 6, median: 8, p95: 20, max: 26, mean: 9 },
              ui_ms: { n: 6, median: 14, p95: 21, max: 26, mean: 15 },
            },
          },
        },
      });
    }, 520);
  };

  window.setTimeout(pushSample, 220);
  timerId = window.setInterval(pushSample, 4400);
  levelId = window.setInterval(() => {
    if (phase !== "running") return;
    const talking = Math.random() > 0.35;
    emitPipe({
      kind: "level",
      speech_prob: talking ? 0.38 + Math.random() * 0.56 : Math.random() * 0.14,
      rms: 0.12,
      in_speech: talking,
    });
  }, 150);
}

function stopLoop() {
  if (timerId !== undefined) window.clearInterval(timerId);
  if (levelId !== undefined) window.clearInterval(levelId);
  timerId = undefined;
  levelId = undefined;
}

// Kick off simulated live state when viewing in standalone browser dev mode
startLoop();

export const devPreviewApi = {
  async snapshot(): Promise<Snapshot> {
    return {
      version: "0.2.0",
      phase,
      detail: null,
      settings: { ...settings, overlay: { ...settings.overlay }, glossary: settings.glossary.map((g) => ({ ...g })) },
      models: models.map((m) => ({ ...m })),
      lang,
      epoch,
      gpu_backend: "cuda",
      worker_found: true,
      models_dir: "C:\\Users\\demo\\AppData\\Local\\KikoeLive\\models",
      translator_for: { en: "qwen35-4b-mt", es: "qwen35-4b-mt" },
    };
  },
  async sources(): Promise<SourceInfo[]> {
    return [
      { id: "wasapi-default", label: "Speakers (Realtek High Definition Audio)", kind: "output", is_default: true },
      { id: "wasapi-headset", label: "Headphones (Sony WH-1000XM5 Stereo)", kind: "output", is_default: false },
      { id: "wasapi-hdmi", label: "LG UltraGear (NVIDIA High Definition Audio)", kind: "output", is_default: false },
    ];
  },
  async setLanguage(next: Lang): Promise<number> {
    lang = next;
    epoch += 1;
    settings = { ...settings, target_language: next };
    emitApp({ kind: "language", lang, epoch });
    emitApp({ kind: "settings", settings: { ...settings, overlay: { ...settings.overlay } } });
    return epoch;
  },
  async updateSettings(patch: Partial<{ show_japanese: boolean; source_id: string | null; use_gpu: boolean; asr_model: string; overlay: OverlaySettings; glossary: GlossaryEntry[] }>): Promise<Settings> {
    settings = {
      ...settings,
      ...patch,
      overlay: patch.overlay ? { ...patch.overlay } : { ...settings.overlay },
      glossary: patch.glossary ? patch.glossary.map((g) => ({ ...g })) : settings.glossary.map((g) => ({ ...g })),
    };
    emitApp({ kind: "settings", settings: { ...settings, overlay: { ...settings.overlay }, glossary: settings.glossary.map((g) => ({ ...g })) } });
    return settings;
  },
  async resetOverlay(): Promise<void> {
    settings = { ...settings, overlay: { ...settings.overlay, visible: true, click_through: false } };
    emitApp({ kind: "settings", settings: { ...settings, overlay: { ...settings.overlay } } });
  },
  async rendered(): Promise<void> {},
  async download(): Promise<void> {},
  async cancelDownload(): Promise<void> {},
  async useExisting(): Promise<void> {},
  async start(): Promise<void> {
    phase = "running";
    emitApp({ kind: "phase", phase, detail: null });
    emitPipe({ kind: "state", state: "listening", detail: null });
    startLoop();
  },
  async stop(): Promise<void> {
    phase = "idle";
    stopLoop();
    emitApp({ kind: "phase", phase, detail: null });
    emitPipe({ kind: "state", state: "stopped", detail: null });
  },
};

export const devOnPipeline = async (f: Listener<PipelineEvent>) => {
  pipeListeners.add(f);
  return () => { pipeListeners.delete(f); };
};

export const devOnApp = async (f: Listener<AppEvent>) => {
  appListeners.add(f);
  return () => { appListeners.delete(f); };
};
