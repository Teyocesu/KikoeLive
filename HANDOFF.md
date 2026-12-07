# HANDOFF.md — current state (2026-12-06)

Primary supported target: **Windows 11 x64** (unsigned portable & NSIS test builds; macOS compiles & passes unit tests in CI `macos-26`, runtime on physical Mac hardware remains out of scope without a Mac).
Active feature stack (4 clean branches/PRs on top of `main` `3f3ff47`):
1. `feat/1-bounded-history`: 10-minute / 120-line in-memory-only subtitle history + one-click Copy & Clear (`app/src/history.ts`, 4 new Node 24 tests).
2. `feat/2-glossary-json`: secure JSON glossary Import/Export via native dialogs (`export_glossary` / `import_glossary`, 64 KB cap, `sanitize_glossary`, 2 new Rust tests).
3. `feat/3-cpu-mode`: ASR model selector (`whisper-small-q5_1` vs `large-v3-turbo`), `PipelineConfig::for_cpu()`, balanced CPU thread caps, and CPU-mode UI guidance (verified `Qwen3.5-4B` CPU at **1.9–2.1 s/line**).
4. `feat/4-win11-app-capture`: Windows 11 per-app WASAPI Process Loopback (`IAudioSessionManager2` + `ActivateAudioInterfaceAsync` / `PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE`, verified live on Windows 11 with 8 detected audio apps).

## What exists and works (Windows 11, Ryzen 7 7735HS, RTX 4050 — the target PC)
* **KikoeLive desktop app** (Tauri 2 + React + Rust): main window + floating
  overlay with persisted monitor-validated bounds & click-through lock; system
  tray + fail-soft global hotkeys (`Ctrl+Alt+O`, `Ctrl+Alt+L`); Start/Stop
  (including Stop during `Loading` and idempotent repeated `Stop`); live
  English ↔ Español switching; optional Japanese line; 10-min bounded in-memory
  history with one-click Copy; Windows 11 per-app audio capture + system-wide
  WASAPI loopback; live creator-agnostic user glossary (`Both / EN / ES`, up to
  40 sanitized entries, JSON Import/Export, matched per utterance and
  token-budgeted within `n_ctx = 1024`); selectable ASR model (`large-v3-turbo`
  for GPU, `small` for CPU-only PCs); model manager (pinned downloads, SHA-256,
  reuse existing files); diagnostics.
  Portable test build: `dist\windows\KikoeLive\KikoeLive.exe` (unsigned, CUDA 12.9).
* **Pipeline** (`crates/kikoe-core`): WASAPI loopback → resample 16 kHz →
  Silero VAD → segmenter → Whisper large-v3-turbo (CUDA) → acoustic/duration
  hallucination filters → Qwen3.5-4B translator in a separate worker process
  (CUDA, `730 MB` fresh host working set / `1.2 s` load) → coordinator → UI.
* **Measured on this PC (EVIDENCE.md §11–§15):**
  * **Real Japanese live stream (`kikoe-eval live`, 60 s, EN→ES):** 6/6 Whisper closing hallucinations blocked (100 %), ES median `914 ms` publish latency, 0 stale-language publications, Stop `240 ms`.
  * **9-min real-time CUDA soak (`fleurs-stream.wav`, 530.5 s, 5 EN↔ES switches + forced `kikoe-mt.exe` kill):** 71/71 transcripts translated, `worker restarts = 1`, `translation failures = 0`, 0 dropped packets/segments, 0 stale publications, Stop `85 ms`, RAM `479 → 482 MB`, GPU VRAM `5,367 → 5,369 MiB` (0 leaks).
  * **Automated gate:** `cargo clippy --workspace --all-targets -- -D warnings` (0 warnings), **66/66 tests pass** (`50` core+eval, `9` desktop `kikoe-live`, `7` frontend Node 24), `npm run build` pass.

## Quality status (honest)
* **Empty glossary (creator-agnostic default prompt):**
  * `ja→en`: FLEURS chrF **53.9** (median 556 ms), conversational chrF **70.1** (median 222 ms).
  * `ja→es`: FLEURS chrF **42.3** (median 771 ms), conversational chrF **57.3** (median 258 ms).
* **With scoped `Both / EN / ES` creator glossary:**
  * Conversational improves to `ja→en` **71.2 (+1.1)** / `ja→es` **59.8 (+2.5)** with 0 latency overhead; 40-entry stress test showed 0 cross-language leaks and 0 context overflows.
* Still implementer-reviewed (no native human translator evaluation on a multi-minute real stream transcript yet).

## Known problems / remaining limits
1. **macOS runtime untested:** `kikoe-capture` (ScreenCaptureKit) + Metal app compiles green in CI (`macos-26`), but has not been executed on physical Apple Silicon hardware yet (8 GiB unified-memory headroom with Qwen3.5-4B remains unmeasured).
2. **CPU-only Whisper:** fixed 17.3× (`230.5 s → 13.3 s` via `-MD -O2` + `GGML_LLAMAFILE=ON`), still ~2× slower than real time on laptop CPU alone; GPU remains recommended for live use.
3. **Heavy GPU contention:** when games/editors heavily contend for the 6 GB RTX 4050, MT can slow down and trigger intentional stale-line drops rather than unbounded lag.
4. **Unsigned binaries:** portable Windows build and NSIS installer are unsigned test artifacts.

## How to run
```powershell
. .\scripts\dev-env.ps1
powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1
dist\windows\KikoeLive\KikoeLive.exe
```
Automated tests:
```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p kikoe-core -p kikoe-eval
cargo test -p kikoe-live --lib
cd app; npm test; npm run build
```

## Most important next steps
1. Review and merge **PR #4** (`fix/pr-review-findings`, 5/5 CI green), then **PR #5** (`feat/tests-soak-audit`, once CI passes 5/5).
2. Run physical QA on a real Japanese stream with the freshly built `dist\windows\KikoeLive\KikoeLive.exe` (testing the new `Both/EN/ES` glossary UI and Stop-during-Loading interactively).
3. Run build + runtime memory/audio evaluation on physical **Apple Silicon (M1/M2/M3)** macOS hardware.
