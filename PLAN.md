# PLAN.md — mutable implementation plan

Updated 2026-12-06 (PR #1 merged to `impl/integrated-app`; active branch `feat/generic-glossary-hotkeys-tray`).

## Done in this round
- [x] Shared pipeline crate with unit + simulation tests (`crates/kikoe-core`).
- [x] WASAPI loopback adapter (validated); ScreenCaptureKit adapter **compiled green in CI (`macos-26`, Metal)** (runtime on M1 still pending).
- [x] whisper.cpp ASR + Silero VAD adapters; llama.cpp translation worker process.
- [x] Evaluation harness (text MT, ASR, full pipeline from file, live loopback).
- [x] Tauri app: redesigned native desktop UI + cinema floating overlay, persisted overlay placement, click-through lock, Alt+F4 protection, system tray, global hotkeys (`Ctrl+Alt+O` / `Ctrl+Alt+L`), live user-editable glossary, model manager, live switching.
- [x] Creator-agnostic prompt defaults (removed hardcoded Hololive/Pekora names; universal streaming glossary + user glossary).
- [x] Windows toolchain, CUDA build, portable test artifact, CI workflow green 5/5 (Ubuntu, Windows, macOS 15/26).
- [x] EN and ES evaluated separately; translator chosen by measurement (EVIDENCE.md).
- [x] Windows Whisper CPU `/O2` + `GGML_LLAMAFILE=ON` fix (`230.5 s → 13.3 s`, 17.3×).
- [x] Spanish MT quality pass (`11/88 → 8/88` major errors, 0 EN regressions).
- [x] `kikoe-mt` memory & startup optimization (host working set `3.44 GB → 893 MB`, KV `64 → 32 MiB`, load `~2×` faster, 0 MT regressions).

## Next (in priority order)
1. **macOS round on the M1:** compile `kikoe-capture` (ScreenCaptureKit) and the
   app with `--features metal`, run `kikoe-eval` (mt, asr, pipeline, live),
   measure memory with Qwen3.5-4B on 8 GiB. Only if it does not fit, evaluate a
   smaller translator for both languages again before switching.
2. **Real-stream evaluation:** a few minutes of authorised stream audio with a
   human-checked Japanese transcript and independent EN/ES references; human
   review of the error classification in EVIDENCE.md.
3. **Remaining Spanish quality gap (`8/88` vs `4/88`):** remaining conversational errors (`c26`, `c34`, `c35`) and FLEURS (`5/40`); evaluate only on held-out / real-stream data or larger GPU-only model if justified.
4. Reconcile with the Phase 0/1 history from the Mac; port any Phase 1 regression
   cases not already covered.
5. Signed installers (owner decision; needs credentials). NSIS bundling exists in
   `tauri.conf.json` but was not run.

## Open questions for the owner
- Accept Qwen3.5-4B (3.0 GB) as the single translator for both languages?
- Ship the CUDA runtime (≈0.77 GB) in the Windows package, or CPU/GPU variants?
