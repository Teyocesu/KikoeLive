# EVIDENCE.md — what has actually been measured

Evidence labels: **[test]** automated test · **[run]** real execution with real
engines · **[visual]** manual visual check (screenshot) · **[static]** code
inspection · **[sim]** simulation with stand-in engines · **[n/t]** not tested.

## 0. Environment of this round (2026-11-17)
* Machine: the **Windows target** — AMD Ryzen 7 7735HS, 31.2 GiB RAM, NVIDIA
  GeForce RTX 4050 Laptop (6 GiB, driver 617.42), Windows 11 Home 10.0.26300.
  The M1 MacBook Air was **not available**; no macOS result in this file.
* Phase 0/1 repository: **not available** (GitHub `Teyocesu/KikoeLive` was empty;
  no local copy). Phase 0/1 figures quoted in the brief (0.95 s / 1.29 s median
  post-speech latency, 322 MiB RSS, 73 ms Stop, OPUS-MT quality FAIL) could not be
  re-verified and are treated as historical claims only.
* Toolchain installed with the owner's approval: rustup + Rust 1.100.0 (per-user),
  VS 2022 Build Tools 17.14 (MSVC 14.44, CMake 3.31, Clang/libclang component),
  CUDA Toolkit 12.9.86 (compiler, cudart, cuBLAS, CCCL, VS integration only — the
  display driver was not touched and is still 617.42). Node 24.15 was present.
  Disk: C: free 150 → 129.9 GB after installs; D: (project) 428 GB free.
* Model files (all SHA-256 verified against the Hugging Face LFS records):
  * reused without copying from another local app (ClassScribe):
    `ggml-large-v3-turbo-q5_0.bin` (394221709c…), `ggml-small-q5_1.bin`
    (ae85e4a935…), `ggml-silero-v6.2.0.bin` (2aa269b785…);
  * downloaded (owner-approved, ~5.5 GB) into `%LOCALAPPDATA%\KikoeLive\models`:
    `Qwen3-4B-Q4_K_M.gguf` (7485fe6f11…, official Qwen repo),
    `Qwen3.5-4B-Q4_K_M.gguf` (217002fa80…, ggml-org conversion of Qwen/Qwen3.5-4B).
  * Both GGUF chat templates disable reasoning with an empty
    `<think>\n\n</think>\n\n` block, which is what the prompt renderer emits
    [static: GGUF metadata read].

## 1. Japanese ASR (Whisper via whisper.cpp, CUDA) — [run]
`kikoe-eval asr`, each WAV transcribed as one segment, CER after removing
punctuation/spaces (full tables: `eval/results/asr-*.md`).

| set | model / decoding | CER | median ASR time | p95 |
|---|---|---|---|---|
| FLEURS ja dev, 40 real read-speech recordings (8–17 s) | large-v3-turbo q5_0, greedy | **0.041** | 429 ms | 572 ms |
| same | large-v3-turbo q5_0, beam 5 | 0.038 | 867 ms | 1319 ms |
| same | small q5_1, greedy | 0.134 | 499 ms | 773 ms |
| 48 synthetic conversational lines (Windows TTS, 3 voices, 1.1–1.35× rate) | large-v3-turbo q5_0, greedy | 0.032 | 211 ms | 244 ms |
| FLEURS, first 2 recordings, **CPU only**, 8 threads | large-v3-turbo q5_0 | 0.061 | **≈230 s** per utterance | — |

* Decision: large-v3-turbo greedy (beam 5 halves throughput for −0.3 CER points;
  small is 3× worse).
* **CPU-only ASR is unusable in this build** (≈230 s per 10–15 s utterance; a
  correctly vectorised whisper.cpp should be one to two orders of magnitude
  faster). AVX2 is enabled in the ggml-cpu project; the root cause was not found
  this round. CPU fallback for ASR: **FAIL**.
* Bug found by the real-engine run and fixed: whisper-rs 0.16
  `set_abort_callback_safe` reinterprets a boxed `dyn FnMut` as the concrete
  closure (undefined behaviour) and aborted every encode (whisper error -6). The
  adapter now uses the raw hook with a typed trampoline (`crates/kikoe-asr`).
  The pipeline simulation tests could not catch this (stand-in engines).

## 2. Translation on correct Japanese text — [run] + manual review
`kikoe-eval mt` with the app's exact prompts (`crates/kikoe-core/src/translate.rs`),
greedy decoding, worker on CUDA. chrF is automatic; **error counts are a manual
review by the implementer, not by a human translator.** A "major"
error changes meaning: inverted/missing negation (NEG), wrong subject/person
(SUBJ), wrong action/order (ACT), wrong entity/name (ENT), invented content
(INV), context leaked into the line (CTX), echo/omission (OMIT).

### 2.1 Candidates (prompt v1) — chrF
| set | Qwen3-4B Q4_K_M | Qwen3.5-4B Q4_K_M |
|---|---|---|
| conversational 48 → EN | 59.6 | **70.3** |
| conversational 48 → ES | 48.8 | **56.9** |
| FLEURS 40 → EN | 50.6 | **53.3** |
| FLEURS 40 → ES | 40.4 | **42.8** |

Major errors, conversational, v1: Qwen3-4B EN ≈6 (incl. lost negation c35,
お疲れ misread c28, context leak p1b), ES ≈10; Qwen3.5-4B EN 3, ES 7.
**Qwen3.5-4B selected.** (Qwen3-4B is the measured baseline; the Phase 1 OPUS-MT
baseline could not be re-run: its code/models were not available here.)

### 2.2 Final configuration (Qwen3.5-4B, prompt v2, direct, plausibility guard)
| | conversational (48) | FLEURS (40, independent refs) | total major | median / p95 MT time (conv) | (FLEURS) |
|---|---|---|---|---|---|
| **ja→en** | chrF 70.9 · 2 major | chrF 53.0 · 2 major | **4 / 88 (4.5 %)** | 258 / 372 ms | 638 / 1181 ms |
| **ja→es** | chrF 57.2 · 6 major | chrF 43.1 · 5 major | **11 / 88 (12.5 %)** | 297 / 455 ms | 756 / 2108 ms |

English major errors: c05 怖くないわけじゃない → "It's not scary" (NEG, double
negation lost); c34 嘘でしょ、また落ちた → "That's a lie, you fell again" (SUBJ +
idiom); f1510 国連では…考えています → "We would like…" (SUBJ); f1563 ひな (chick)
→ "Hinano" (ENT).

Spanish major errors: c04 全然怖くないし → "¡No tiene miedo en absoluto!" (SUBJ:
3rd person); c13 鍵を取ってから戻ろう → "Primero me quito la llave…" (ACT);
c26 先輩に怒られちゃった → "El senpai me enojó" (ACT: "made me angry" vs "scolded
me"); c28 お疲れぺこ → "¡Gracias, Pekora!" (SUBJ: addresses the speaker);
c34 → "¡Miente!" (idiom → "he/she lies"); c35 声が聞こえないって → "¿No se oye tu
voz?" (SUBJ: your vs my); f1510 → "Quiero…" (SUBJ); f1513 ポロ → "fútbol" (ENT);
f1552 プロット分析 → "análisis del prototipo" (ENT); f1563 → "hinano" (ENT);
f1566 中米 → "América Latina y el Caribe" (ENT/INV).

Correct where it matters (examples): negation c01/c06/c11/c12/c20/c21/c22/c30/
c39/p2b/p3b/p4b in both languages; c05 double negation is **correct in Spanish**
("No es que no tenga miedo, pero estoy bien") although wrong in English;
self-reference "Pekora isn't playing a horror game today" (c01); names
Captain Marine / hololive / superchat; context pairs p1b/p4b translated without
repeating the context.

Comparison table with all references and outputs: `eval/results/mt2-conversational-direct.md`,
`eval/results/mt2-fleurs-direct.md`, `eval/results/mt3-*-es-direct-guard.md`.

### 2.3 Measured and rejected: English-assisted Spanish (pivot hint)
Japanese line (source of truth) + the model's own English draft → Spanish.
| | direct ES | assisted ES |
|---|---|---|
| major errors conv / FLEURS | 6 / 5 (guarded) | 6 / 4 |
| median MT time conv / FLEURS | 289 / 777 ms | 557 / 1519 ms |
It fixed some Spanish-only errors (polo, c13, c28) but inherited English ones
(c05 → "No es tan aterrador") and added an inversion (c27 → "No les gusto mucho").
Gain within noise at 2× latency → **not adopted**; kept only as a retry when a
direct Spanish output fails the plausibility guard.

### 2.4 Guard added because of a measured failure
Direct Spanish rendered the 84-character f1583 as "¡Uy!" (echo of a few-shot
answer). `check_plausible` now rejects example echoes on lines ≥ 8 characters and
outputs with < 0.5 letters per source character on lines ≥ 16 characters; Spanish
retries once via the assisted route (f1583 then correct, 2.5 s), otherwise the
line is shown in Japanese only. Unit-tested [test]; re-run [run] changed no other
conversational output.

## 3. Full pipeline from a file, real time — [run]
`kikoe-eval pipeline`: the 48 conversational lines synthesised with three
Windows Japanese voices (1.1× and 1.35× rate) and concatenated with 0.35–1.5 s
gaps into a 125.7 s, 48 kHz stereo stream (`clean`), and the same under
synthetic game-style BGM + SFX at 10 dB SNR (`bgm`). The file source releases
10 ms packets on the wall clock, exactly like a device; everything after it is
the app's pipeline (resampler, Silero, segmenter, filters, Whisper, worker,
coordinator). Latencies use the **true** speech boundaries from the truth file.
**Synthetic speech is far cleaner than a real VTuber stream; these numbers are
an upper bound on quality.**

| run | stream CER | segs / merged / missed / outside speech | speech start → subtitle median / p95 / max | speech end → subtitle median / p95 / max | MT median | Stop |
|---|---|---|---|---|---|---|
| clean, EN | 0.032 | 49 / 3 / 0 / 0 | 3.02 / 5.80 / 9.64 s | 1.46 / 4.09 / 7.47 s | 639 ms ¹ | 48 ms |
| clean, ES | 0.032 | 49 / 3 / 0 / 0 | 2.71 / 3.76 / 4.24 s | 1.22 / 1.47 / 2.43 s | 305 ms | 76 ms |
| BGM, EN | 0.032 | 45 / 6 / 0 / 0 | 2.98 / 3.99 / 6.10 s | 1.28 / 1.63 / 3.68 s | — | 9 ms |
| BGM, ES | 0.032 | 45 / 6 / 0 / 0 | 2.92 / 3.90 / 6.08 s | 1.31 / 1.66 / 3.66 s | 287 ms | 56 ms |
| clean, EN→ES at 40 s→EN at 85 s | 0.032 | 49 / 3 / 0 / 0 | EN 2.90 / 3.80 · ES 2.45 / 3.73 s | EN 1.13 / 1.63 · ES 1.13 / 1.38 s | 269 / 250 ms | 44 ms |
| BGM, EN, **energy VAD** (Phase 1-style baseline) | **0.153** | 54 / 1 / **3** / 0 (12 blips, 9 splits) | 2.12 / 3.06 / 4.99 s | — | — | 36 ms |

¹ first run after the build; later runs ≈ 270–305 ms. The GPU is shared with the
owner's other applications (see §4), which varies run to run.

* Stream CER = edit distance of all transcripts vs all reference lines in order
  (robust to merged/split segments). Per-utterance CER in the `.md` files is
  inflated when two lines share one segment (the merged text is correct).
* Speech end → Japanese line shown: median 0.69–0.81 s, p95 0.83–1.18 s.
* ASR queue wait p95 < 0.05 ms; no drops, no translation failures, coordinator
  rejections 0 in all file runs. Silero produced **no segment outside speech**,
  including under BGM.
* **Language switching** [run]: 0 publications in the old language after each
  switch; the same model serves both languages, so a switch costs no model load
  (`ModelStatus ready, load_ms: null`) — only a cached prompt-prefix change.
* chrF of live subtitles against references (clean): EN 62.5–64.9, ES 48.9–53.3
  (lower than text-only because ASR/merging changes the input).

## 4. Real system-audio capture (WASAPI loopback) — [run]
`kikoe-eval live --play`: the clean stream was played through the default output
(Windows default render device on this PC: "Voicemeeter AUX Input (VB-Audio
Voicemeeter VAIO)") while KikoeLive captured it via WASAPI loopback, 140 s, with
a switch EN→ES at 60 s. Playback start was aligned automatically (offset 2.26 s).

* Capture: 14,094 packets, 6.77 M frames, **0 dropped**, 1 OS discontinuity,
  0 device re-opens; float32 48 kHz stereo negotiated via AUTOCONVERTPCM.
* All 49 segments transcribed (stream behaviour identical to the file run; CER
  per utterance 0.123 before merge correction); ASR median 272 ms.
* Translation ran **4–5× slower than in the file runs** (MT median 1.27 s EN /
  1.44 s ES, max 10.2 s) because the RTX 4050 was concurrently used by three Unity
  editors, Substance 3D Painter, Wallpaper Engine and the Oculus runtime (GPU
  49 % busy and P5 power state before KikoeLive started; laptop on AC). The
  translator stayed on the GPU (`[GPU]`, no fallback).
* Under that load the bounded design worked as intended: MT queue wait p95
  5–6 s, **1 line shown in Japanese only** (`mt-queue` eviction) instead of
  accumulating delay; speech end → subtitle median 2.7 s EN / 3.1 s ES, p95 10.0 /
  6.5 s, max 11.7 s. 0 stale-language publications after the switch.
* Stop with the worker loaded: 771 ms (includes worker shutdown).

## 5. The desktop application, real use on Windows — [run] + [visual]
Portable build `dist\windows\KikoeLive\` (unsigned): `KikoeLive.exe` 60.9 MB,
`kikoe-mt.exe` 56.4 MB, CUDA runtime DLLs 0.77 GB. Driven through its real UI
(DOM events via a test-only WebView2 DevTools port, no synthetic mouse input on
the desktop); screenshots of KikoeLive's own windows only (`PrintWindow`).
The computer-use tool could not be used: it does not list unregistered portable
apps.

| check | result |
|---|---|
| first launch: model files present elsewhere registered, SHA-256 verified in background | 4/4 verified and recorded, no copy made |
| audio sources listed | 18 render endpoints, default marked (after fixing COM RPC_E_CHANGED_MODE on Tauri's STA thread) |
| language packs show the backend's translator | "ready · Qwen3.5 4B" for both (after fixing the UI picking the first installed model) |
| Start → Listening | 1.5 s; translator ready ≈ 4 s later (shown as "Loading translator…") |
| subtitles in preview + floating overlay | yes — Japanese line above, translation below (screenshots) |
| switch to Español while running | first Spanish line on the overlay 1.0 s after the click; same worker process (no restart, no reload); older English lines marked "switched to Español", never relabelled |
| failure: worker process killed mid-stream | UI "Recovering" within 1 s, new worker spawned, Spanish subtitles resumed 6.7 s later, no line lost |
| in-app diagnostics (detected speech end → subtitle) | EN 0.99 s (p95 1.11) · ES 1.04 s (p95 3.25, includes the crash) · ASR 0.25 s · 0 dropped · 1 restart · 38,464 packets, 0 dropped |
| Stop | "Stopped in 746 ms", worker process gone |
| overlay hide/show (main window), overlay × button, Reset position | all work; Reset restores a lost/hidden overlay (fixed: it now also re-enables the setting) |
| close main window | whole app exits in 440 ms, no leftover processes |
| relaunch | remembers Español and overlay settings |
| stored files | only `settings.json` + model files; no audio, no transcripts |

Not verified: drag-to-move and corner-resize by real mouse (implemented with
Tauri `startDragging` / `startResizeDragging`; not exercised without desktop
input) [static]; overlay translucency (PrintWindow renders opaque) [n/t].

## 6. Resources (Windows, RTX 4050 shared with other apps) — [run]
App session (~6 min incl. 2 min of speech, switch, crash/recovery), 654 samples:

| process | CPU median / max | working set median / max | private max |
|---|---|---|---|
| KikoeLive.exe (UI, capture, VAD, Whisper) | 0.58 / 1.42 cores | 682 / 1183 MB | 1.97 GB |
| kikoe-mt.exe (Qwen3.5-4B on CUDA) | 0.01 / 1.02 cores | 3.4 / 3.8 GB | 4.8 GB |

GPU: whole-card memory peaked at 5.8 of 6.1 GB **together with the owner's other
GPU apps**; utilisation median 19 %. The worker's private bytes (4.8 GB) include
CUDA driver host allocations and the prompt-state cache; not investigated
further. After Stop the app keeps ≈0.6 GB private (CUDA context). These figures
say nothing about the 8 GiB M1 (not measured).

## 7. Automated tests — [test]
* `cargo test -p kikoe-core`: 41 unit tests (resampler incl. anti-aliasing,
  segmenter, filters incl. negation preservation, language control, prompts,
  sanitiser + plausibility guard, coordinator ordering/staleness/wrong-language,
  queues, metrics bounds, protocol, model verification incl. truncated / wrong
  format / tampered files) + 5 pipeline **simulations** with stand-in engines
  (switch mid-translation, ordering/duplicates, overload bounded + returns to
  live, Stop < 500 ms during inference, worker crash recovery). All pass.
* `cargo test -p kikoe-eval`: chrF/CER metric tests pass.
* `npm run build`: TypeScript strict type-check + Vite build pass.
* CI workflow `.github/workflows/ci.yml` (core tests on Windows/macOS/Linux,
  Windows CPU build, macOS Metal build): **written, never run** (nothing pushed).

## 8. Security & privacy — [static] + [run]
* No network listener in the product (worker uses stdin/stdout only). The
  WebView2 DevTools port above was enabled only by an environment variable in
  the test session.
* Network: only user-initiated model downloads from pinned Hugging Face
  revisions, `.part` + SHA-256 before use [test for verification; download path
  not exercised this round — all models were already present].
* No microphone code path; capture opens render endpoints in loopback only.
* Each window is granted only its commands (Tauri app manifest + capabilities;
  the overlay cannot start/stop, download or choose files).
* Commands validate input (language parse, catalog ids, absolute existing file
  paths verified by hash); no shell execution; the worker is started from the
  app's own directory.
* Persisted data: `settings.json` only (checked on disk).

## 9. Verification matrix
| requirement | status | evidence |
|---|---|---|
| App builds and launches (Windows) | **PASS** | §5 |
| App builds and launches (macOS) | **NOT TESTED** | no Mac available; SCK adapter not compiled |
| Usable main window | **PASS** | §5 screenshots |
| System-audio capture (WASAPI loopback) | **PASS** | §4, §5 |
| System-audio capture (ScreenCaptureKit) | **NOT TESTED** | written only |
| Japanese reaches real ASR | **PASS** | §1, §3–5 |
| Real local translation, EN subtitles | **PASS** (functional) | §3–5 |
| Real local translation, ES subtitles | **PASS** (functional) | §3–5 |
| Switch language without restarting capture | **PASS** | §3 (0 stale), §5 (1.0 s, same worker) |
| No stale / mislabelled output after switch | **PASS** | §3, §4, §5 + [sim]/[test] |
| Optional Japanese line | **PASS** | §5 |
| Real floating overlay | **PASS** (hide/show/reset/always-on-top) · **PARTIAL** (drag/resize not exercised) | §5 |
| Stop terminates capture and pending work | **PASS** | 9–771 ms; worker gone (§3–5) |
| Errors visible and recoverable | **PASS** | worker crash §5; capture errors shown |
| No unbounded delay | **PASS** | [sim] §7; live overload §4 (drop instead of lag) |
| No manual orchestration | **PASS** | single executable starts the worker itself |
| Linguistic quality ja→en | **PARTIAL** | 4/88 major meaning errors on correct text; implementer-reviewed, not human-verified; synthetic + read speech only |
| Linguistic quality ja→es | **PARTIAL** (weaker) | 11/88 major meaning errors; implementer-reviewed |
| Comparison with baselines | **PARTIAL** | Qwen3-4B measured; Phase 1 OPUS-MT not re-runnable here |
| Independent references | **PARTIAL** | FLEURS/FLoRes (40) independent; conversational refs author-written |
| Real VTuber / stream audio | **NOT TESTED** | no authorised recording available |
| Latency speech start/end measured separately | **PASS** | §3, §4 |
| CPU / memory / GPU measured | **PASS** (Windows) | §6 |
| CPU-only fallback | **FAIL** (ASR ≈230 s/utterance); translator CPU fallback implemented, not measured | §1 |
| Windows compiled | **PASS** | |
| Windows physically validated | **PASS** for the items above (this PC is the RTX 4050 target) | §4–6 |
| Signed installer | **NOT TESTED** (out of scope; NSIS bundling not run) | |

## 10. Follow-up round (2026-12-05, Windows target) — [run] + [test]
* **Windows Whisper CPU `/O2` root cause & fix (`scripts/dev-env.ps1`, `.github/workflows/ci.yml`):**
  * Confirmed via MSBuild `.tlog` / `CMakeCache.txt` that `whisper-rs-sys 0.15` + `cmake-rs` wiped `/O2 /Ob2 /DNDEBUG` from `CMAKE_{C,CXX}_FLAGS_RELEASE` in `cargo build --release`, compiling `ggml-cpu` at `-O0` with `GGML_LLAMAFILE=OFF`.
  * Restoring `/MD /O2 /Ob2 /DNDEBUG` + `GGML_LLAMAFILE=ON` reduced `large-v3-turbo-q5_0` CPU-only transcription on real Japanese TTS (`f1513`, 6.5 s, 8 threads) from **230.5 s → 13.3 s** (CER **0.029**, 1/35; **17.3×** speedup) [run]. Thread sweep on 4 s clip: 4t = 16.6 s, 8t = 12.4 s, 12t = 11.0 s. Verified `/O2 /Ob2 /D NDEBUG /D GGML_USE_LLAMAFILE /D GGML_AVX2` in both CPU-only and CUDA release `.tlog`s [static].
  * Note: `large-v3-turbo`'s 32-layer encoder remains ~2× slower than real time on laptop CPU alone; GPU is still recommended for live use.
* **Spanish translation quality (`crates/kikoe-core/src/translate.rs`) — [run] + [test]:**
  * Reordering the Spanish-only few-shot turns so the final turn is declarative (`Ayer me dormí un poco.`) instead of `"¡Uy!"` eliminated recency-bias bleed of `"¡"` / `"¡Uy!"` into neutral lines, plus a unit-tested sanitizer guard strips stray unpaired leading `¡`/`¿`.
  * **ja→en** (prompt unchanged): conversational chrF **70.9** (4/88 major errors unchanged), FLEURS chrF **53.0** — 0 regressions [run].
  * **ja→es**: conversational chrF **57.2 → 57.7**, major errors **6/48 → 3/48** (fixed `c04`, `c13`, `c28`; remaining: `c26`, `c34`, `c35`), FLEURS chrF **42.7** (5/40 major errors unchanged; `f1583` now translates directly in 827 ms without `"¡Uy!"` echo or assisted retry). Total Spanish major errors **11/88 → 8/88 (9.1 %)**; unpaired leading `¡` **5/88 → 0/88** [run] + implementer review.
  * Rejected experiment (not kept): rewriting the system prompt into Spanish regressed chrF (`55.7` / `42.6`) and introduced `c13` (EN) and `f1556` (ES) regressions.
* **Tests:** `cargo test -p kikoe-core -p kikoe-eval` — 48/48 pass [test]; `app` `npm run build` (`tsc --noEmit && vite build`) — pass [test].

## 11. Memory, startup & desktop reliability round (2026-12-06, Windows target) — [run] + [test]
* **`kikoe-mt` memory & startup investigation (`crates/kikoe-mt/src/main.rs`, `app/src-tauri/src/lib.rs`) — [run]:**
  * Root causes of the 3.4–3.8 GB working set / 4.8 GB private commit (`HANDOFF.md` #4): (1) `serve_model` allocated and dropped a full GPU `LlamaContext` to probe VRAM before allocating it a second time, (2) `use_mmap = true` on discrete CUDA faulted the 3.0 GB GGUF into host RAM Working Set while uploading to VRAM, (3) `n_ctx = 2048` doubled the KV cache beyond the measured max budget (`663` prompt + `91` generated = `754` tokens worst-case on FLEURS), and (4) `PREFIX_CACHE = 4` retained up to four ~53 MB hybrid recurrent snapshots (`212 MB`).
  * Fix: single context allocation per attempt, reusable `LlamaBatch`, `PREFIX_CACHE = 2` (EN + ES), `n_ctx = 1024`, and `use_mmap(false)` on discrete CUDA (keeping `mmap` on Metal unified memory and CPU fallback).
  * Measured (`Qwen3.5-4B-Q4_K_M.gguf`, RTX 4050 CUDA, after 2 cached prefixes):
    * Host Working Set RAM: **3,444.6 MB → 892.9 MB (−2.55 GB / −74.1 %)** [run].
    * CUDA0 KV buffer: **64.00 MiB → 32.00 MiB (−50 %)** [run].
    * Worker cold/warm load time: **2,127–3,641 ms → 1,276–1,303 ms (~2× faster)** [run].
    * Translation parity (`kikoe-eval mt`, conversational EN + ES): **ja→en** chrF **70.9** (median **244 ms** / p95 **353 ms**), **ja→es** chrF **57.7** (median **272 ms** / p95 **389 ms**; `c04`, `c13`, `c28` all preserved) — **0 regressions** [run].
    * Note on WDDM private commit (`~4.8–5.0 GB`): Windows WDDM mirrors CUDA VRAM allocations (`2,881 MiB` model + `506 MiB` compute + `82 MiB` KV/RS) into the process commit charge; `WorkingSet64` (actual resident host RAM) dropped by 2.55 GB.
    * Rejected experiment (not kept): lowering `n_ubatch` to 128 or 256 cut CUDA compute VRAM by 254–380 MiB, *but* splitting the ~550-token prefix changed cuBLAS FP accumulation and regressed Spanish `c04`/`c28` back to subject errors (`AGENTS.md` #3: meaning wins).
* **Desktop & overlay reliability (`app/src-tauri/src/settings.rs`, `app/src-tauri/src/lib.rs`, `app/src/overlay.tsx`, `app/src/main.tsx`) — [test] + [static]:**
  * Persisted overlay logical position/size across restarts with debounced saves (`400 ms`) and monitor-intersection validation (3 new unit tests in `settings::tests`: restores visible bounds, rejects disconnected-monitor offscreen bounds, rejects degenerate/NaN bounds) [test].
  * Added native click-through lock (`set_ignore_cursor_events`) to Overlay tab & reset recovery path [static].
  * Fixed overlay hide-button click bug (`closest("[data-nodrag]")` so clicking `<svg>`/`<path>` does not trigger window drag), fixed `translation_skipped` stale translation pairing on overlay, cleaned up fade timer on unmount, intercepted overlay `CloseRequested` (hide instead of destroying the window), wired `cancel_download` to cancel in-flight SHA-256 verification too, and added a loading-phase cancellation token so Stop/Exit during `Phase::Loading` cannot leave an orphaned pipeline [static].
* **Automated tests:** `cargo test -p kikoe-core -p kikoe-eval` (**48/48 pass**), `cargo test -p kikoe-live --lib --features cuda` (**3/3 pass**), `app` `npm run build` (`tsc --noEmit && vite build`, zero `devPreview` chunk in production `dist/`) — all pass [test].

## 12. Creator-agnostic prompt, live user glossary, system tray & global hotkeys (2026-12-06) — [run] + [test]
* **Creator-agnostic prompt + live user glossary (`crates/kikoe-core/src/translate.rs`, `pipeline.rs`, `app/src-tauri/src/settings.rs`, `lib.rs`, `app/src/main.tsx`):**
  * Removed hardcoded Hololive/Pekora/Marine names and catchphrases from the default prompt; replaced with universal Japanese creator/streaming terms (`スパチャ`, `配信`, `コラボ`, `先輩`, `切り抜き`, `メンバーシップ`) plus a local user-editable glossary (`settings.json`, bounded to 40 entries × 64 chars, sanitized against ChatML/think/control-char injection) that updates live in the running pipeline without restarting capture or ASR.
  * Measured (`kikoe-eval mt`, CUDA, `Qwen3.5-4B-Q4_K_M`, empty user glossary — worst case for creator-specific terms in `conversational.jsonl`):
    * **FLEURS ja→en (40 general lines):** chrF **53.0 → 53.9** (+0.9 improvement on general Japanese; median **613 ms**) [run].
    * **FLEURS ja→es (40 general lines):** chrF **42.3** (median **852 ms**) [run].
    * **Conversational ja→en (48 lines):** chrF **70.1** (median **260 ms**) [run].
    * **Conversational ja→es (48 lines):** chrF **57.3** (median **291 ms**; `c28` now `"¡Gracias por el esfuerzo! ¡Mañana otra vez!"`, `c01` keeps self-reference by name without prompt hardcoding) [run].
* **System tray & global hotkeys (`app/src-tauri/src/lib.rs`, `Cargo.toml`):**
  * Added native Tauri system tray icon (`Show KikoeLive`, `Start / Stop`, `English` / `Español`, `Show / Hide overlay`, `Toggle click-through`, `Reset overlay position`, `Quit`) and fail-soft global hotkeys (`Ctrl+Alt+O` overlay visibility, `Ctrl+Alt+L` click-through) via `tauri-plugin-global-shortcut` 2.4 (`Apache-2.0 OR MIT`, recorded in `THIRD-PARTY-NOTICES.md`) [static].
* **CI cross-platform verification (PR #1, GitHub Actions run `47686546956`):**
  * All 5 CI checks passed (`core-tests` on Ubuntu/macOS 15/Windows, `windows-build` CPU with `-MD -O2`, and **`macos-build` on `macos-26`** compiling `kikoe-capture` ScreenCaptureKit + `kikoe-mt --features metal` + `kikoe-live --features metal` for the first time) [test].
* **Automated tests & build:** `cargo test -p kikoe-core -p kikoe-eval` (**49/49 pass** incl. new glossary sanitization/prompt test), `cargo test -p kikoe-live --lib --features cuda` (**3/3 pass**), `app` `npm run build` (**pass**, zero `devPreview` in `dist/`), portable CUDA build `scripts/package-windows.ps1` (**pass**, `KikoeLive.exe` 60.2 MB, 0 warnings) [test] + [run].

## 13. First real Japanese stream capture & filter hardening (2026-12-06, Windows RTX 4050) — [run] + [test]
Captured live Japanese stream audio playing in Google Chrome via WASAPI loopback (`Headset (EarPods)`) with mid-stream EN→ES switching (`kikoe-eval live`, CUDA `large-v3-turbo-q5_0` + `Qwen3.5-4B-Q4_K_M`).
* **Defects discovered on real stream audio (Run #1, 75 s, 21 segments, 0 dropped WASAPI packets, Stop 347 ms):**
  1. Whisper hallucinated `"ご視聴ありがとうございました"` 5 times on short noise/BGM bursts; 2 of them (`seg 3` at `512 ms`, `seg 9` at `480 ms`) slipped past `TranscriptFilter` because `whisper.cpp` reported `no_speech_prob = 0.0` and high token probability (`0.82–0.91`) on clips physically too short for a 13-character phrase.
  2. `LowConfidence` previously required `no_speech_prob > 0.6 && avg_token_prob < 0.4`, which rarely fired when `no_speech_prob == 0.0`, allowing garbled phonetic ASR (`"てぺこりやさいまし"`) to reach MT.
  3. `kikoe-eval live` printed `n/a` for `speech start/end -> subtitle` latency whenever no `--truth` JSONL file was supplied (always the case on real live streams).
* **Fixes (`crates/kikoe-core/src/filters.rs`, `pipeline.rs`, `crates/kikoe-eval/src/metrics.rs`):**
  * Added an acoustically grounded minimum-duration check (`voiced_ms < (bare_chars * 80).clamp(500, 1100)`) and expanded Japanese + English closing hallucination phrases while keeping genuine, normally-paced sign-offs intact.
  * Fixed `LowConfidence` to gate very low `avg_token_prob` (`< 0.35`, or `< 0.50` on short noisy clips) directly without depending solely on `no_speech_prob`, and logged filter evidence (`p`, `ns`, `vad`, `ms`) on dropped events.
  * Fixed `pipeline_markdown` to fall back to `PipelineStats.latency` when `--truth` is absent.
* **Verification on live stream (Run #2, 60 s, `30 s EN → 30 s ES`, 15 segments, 0 dropped WASAPI packets, Stop 240 ms) — [run]:**
  * **6 / 6 (100%)** hallucinated `"ご視聴ありがとうございました"` clips (`256–352 ms`, `p = 0.82–0.91`, `ns = 0.00`, `vad = 0.47–0.72`) caught and dropped — **0 reached subtitles** (`seg 2` and `seg 8` would both have slipped through before the fix).
  * **Real-stream latency (`speech end -> subtitle`):** EN median **1,232 ms** (incl. cold worker load on `seg 1`), ES median **914 ms** / p95 **1,238 ms**; MT median **332 ms** (EN) / **293 ms** (ES); **0** stale-language publications after the live switch.
* **Automated tests & build:** `cargo test -p kikoe-core -p kikoe-eval` (**50/50 pass** incl. new impossible-duration & low-token-confidence regression tests), `cargo test -p kikoe-live --lib --features cuda` (**3/3 pass**), portable CUDA build (`scripts/package-windows.ps1`) — **pass** [test] + [run].

## 14. Post-merge PR #1–#3 review fixes & hardening (2026-12-06, Windows RTX 4050) — [run] + [test]
Addressed all 5 remaining findings from the independent static review of PRs #1–#3 (PR #3 #1 `"ありがとうございました"` / `"お疲れ様でした"` false-positive risk was already fixed in `a0821c0`) plus 3 additional edge cases caught in a second pass:
* **Per-line matched, language-scoped, token-budgeted glossary (`crates/kikoe-core/src/translate.rs`, `app/src/api.ts`, `main.tsx`, `styles.css`):**
  * Added `GlossaryScope` (`both` / `en` / `es`, `#[serde(default)] = both` for backwards-compatible `settings.json`) and deduplication by `(source, lang)`, plus a compact `Both / EN / ES` selector and language badge in the Glossary tab so language-specific terms (e.g. `切り抜き → recorte` in ES, `切り抜き → clip` in EN) never contaminate the other language.
  * Replaced full-glossary system-prompt injection with per-utterance matched terms in `suffix` (`Glossary (use these exact terms): ...`) capped by `MAX_PROMPT_GLOSSARY_CHARS = 160` and dynamically bounded by remaining token budget within `n_ctx = 1024` (accounting for direct/assisted prefix, `context`, `line`, `draft`, and `max_tokens`). Leaves `system_prompt` untouched so prefix caching stays 100 % hot (`460` / `474` cached tokens) and empty-glossary translations stay byte-for-byte identical.
  * **Real CUDA `kikoe-mt` verification (`Qwen3.5-4B-Q4_K_M`, `n_ctx = 1024`) — [run]:**
    * Scoped glossary honored without altering `system_prompt`: EN `"昨日、時オカの切り抜きを見たよ！"` → `"I saw a highlight clip of Ocarina of Time yesterday!"`; ES → `"Ayer vi un recorte de Ocarina of Time!"` (`cached_tokens` 460/474, `prompt_ms` 17–20 ms on subsequent lines).
    * Worst-case long 2-line context + long Japanese line + bounded glossary: Direct EN **682 tokens**, Direct ES **696 tokens**, Assisted ES **769–819 tokens** (all `< 856` ceiling with `max_tokens = 160` + 8 margin; **0** context-overflow errors).
    * Empty-glossary regression check (`kikoe-eval mt`, `conversational.jsonl`, 48 lines, CUDA): **ja→en** chrF **70.1** (median **219 ms** / p95 **338 ms**), **ja→es** chrF **57.3** (median **262 ms** / p95 **370 ms**) — **0.0** delta vs `main` [run].
* **Loading-phase Stop & serialized session transitions (`app/src-tauri/src/lib.rs`, `app/src/main.tsx`):**
  * Enabled `Stop` button during `Phase::Loading` (`canStop = running || loading`); added monotonic `session_id`, `starting`, and `stop_pending` under `AppState.inner` mutex so `Loading`/`Running` transitions and `AppEvent::Phase` emissions are serialized, a cancelled `kikoe-start` thread can never emit `"Listening"` after `stop()`, overlapping `kikoe-start` loads cannot race for GPU VRAM while a cancelled load unwinds (`Phase::Stopping` until teardown finishes), and `spawn` failures roll back cleanly to `Idle`.
* **Strict overlay segment pairing (`app/src/overlay.tsx`):**
  * `translation_skipped` advances `shownSeg.current` (scoped to `e.lang === langRef.current`), `transcript` advances `jaSegRef` monotonically, `translation` never rolls `ja` backwards, `ackAfterPaint` only fires when the translation is actually displayed, and render enforces `tr.seg === ja.seg` whenever `show_japanese` is enabled.
* **Accurate pipeline latency label (`crates/kikoe-eval/src/metrics.rs`):**
  * Distinguishes `speech start/end -> subtitle (truth)` from `speech start/end -> published (pipeline, no UI)` when falling back to `PipelineStats.latency`, and prints `UI render ack ms` separately whenever `ui_ms.n > 0`.
* **Automated tests & build:** `cargo test -p kikoe-core -p kikoe-eval` (**50/50 pass**, incl. scoped/bounded/dynamic-budget glossary tests), `cargo test -p kikoe-live --lib --features cuda` (**3/3 pass**), `app` `npm run build` (`tsc --noEmit && vite build`, **183 ms**) — all pass [test].

## 15. Autonomous hardening: deterministic tests, scoped-glossary CUDA eval, 9-min soak + crash recovery & clippy/security audit (2026-12-06) — [run] + [test] + [static]
* **PR #4 CI verification (`fix/pr-review-findings`, GitHub Actions run `47714417812`):**
  * **5/5 checks passed** (`core-tests` Ubuntu 42 s / macOS 15 36 s / Windows 1 m 03 s, `macos-build` on `macos-26` 6 m 29 s, `windows-build` 11 m 08 s); left open and ready to merge without modifying `main` [test].
* **Deterministic tests without heavy dependencies (`app/src-tauri/src/session.rs`, `app/src/overlayState.ts`, `app/src/glossary.ts`, `app/tests/overlayState.test.ts`, `.github/workflows/ci.yml`):**
  * Extracted `SessionMachine` from `app/src-tauri/src/lib.rs` with 6 deterministic lifecycle tests covering happy path, `Stop` during `Loading` holding `Stopping` until the cancelled loader exits (blocking overlapping GPU loads), both thread-exit orderings after `commit_running`, `spawn` failure rollback, error superseding, and idempotent `Stop` while idle (**9/9** `kikoe-live` tests pass) [test].
  * Extracted pure `overlayState.ts` and `glossary.ts` helpers with 7 native Node 24 TypeScript tests (`npm test` → `node --test tests/*.test.ts`, **0 new npm packages**) covering PR #1 #2 regression (`translation_skipped(B)` blocking late `translation(A)`), monotonic `ja` guard, `ackAfterPaint` suppression on hidden mismatched lines, inactive-language skip/translation filtering, pipeline stop reset, and `(source, scope)` glossary deduplication/cap (**7/7** pass in 120 ms) [test].
  * Wired `npm test` (Node 24) and `cargo test -p kikoe-live --lib` into `.github/workflows/ci.yml` so both suites run on Windows and macOS CI.
* **Real CUDA MT benchmarks (`kikoe-eval mt` with new `--glossary` support, `Qwen3.5-4B-Q4_K_M`, `n_ctx = 1024`) — [run]:**
  * **FLEURS (40 general lines, empty glossary):** `ja→en` chrF **53.9** (median **556 ms** / p95 **1,053 ms**), `ja→es` chrF **42.3** (median **771 ms** / p95 **1,294 ms**) — exact parity vs `main`.
  * **Conversational (48 lines, empty glossary):** `ja→en` chrF **70.1** (median **222 ms** / p95 **349 ms**), `ja→es` chrF **57.3** (median **258 ms** / p95 **364 ms**) — exact parity vs `main`.
  * **Conversational (48 lines, realistic `Both/EN/ES` creator glossary):** `ja→en` chrF **70.1 → 71.2 (+1.1)** (median **220 ms**), `ja→es` chrF **57.3 → 59.8 (+2.5)** (median **268 ms**) — zero latency penalty.
  * **40-entry scoped glossary isolation & stress (14 active `Both/EN/ES` + 26 unmatched 64-char entries, 8 creator/gaming lines):** `ja→en` chrF **66.9** (median **274 ms**), `ja→es` chrF **65.1** (median **359 ms**); **0/16** cross-language leaks (`切り抜き`: EN `"clip"` / ES `"recorte"`), **0** context overflows.
* **9-minute real-time CUDA pipeline soak + worker crash recovery (`fleurs-stream.wav`, 530.5 s, 40 utterances, 5 live EN↔ES switches, forced `kikoe-mt.exe` kill at `t = 138.8 s`) — [run]:**
  * **71 / 71** transcripts translated (**100 %**), **0** dropped packets (`53,230` packets / `8,516,792` frames), **0** ASR/MT queue or stale drops, **0** stale-language publications after all 5 switches, **0** coordinator rejections (`wrong_language = 0`, `out_of_order = 0`, `duplicate = 0`).
  * Forced crash of `kikoe-mt.exe` (`PID 42732 → 44256`): **`worker restarts = 1`**, **`translation failures = 0`**, automatic recovery in ~2.95 s, clean `Stop` in **85 ms** (`threads_joined = true`).
  * Telemetry (`105` samples over `535.8 s`): `kikoe-eval.exe` Working Set **479.2 → 481.5 MB** (+2.3 MB, flat), GPU VRAM (`nvidia-smi`, Whisper + Qwen3.5-4B + desktop) **5,367 → 5,369 MiB** (+2 MiB, **0 VRAM leak** across crash/respawn).
  * Pipeline `speech_end -> published` latency: EN (`n = 34`) median **1,124 ms** / p95 **2,247 ms**; ES (`n = 37`) median **1,196 ms** / p95 **2,354 ms** (max `5,219 ms` on the exact line interrupted by crash kill). Corpus CER **0.088**; ASR median **429 ms**; MT median **415 ms** (EN) / **489 ms** (ES).
* **Clippy, security audit & portable CUDA build — [test] + [static] + [run]:**
  * Cleaned all 16 style/lint warnings across the 6 workspace crates (`cargo clippy --workspace --all-targets -- -D warnings` → **0 warnings**) [test].
  * Audited `tauri.conf.json`, `capabilities/{main,overlay}-window.json`, `lib.rs`, `models.rs`, and `settings.rs`: verified `withGlobalTauri: false`, strict CSP, least-privilege overlay permissions, pinned HF SHA-256 download verification, and no shell execution; added `o.opacity.is_finite()` guard in `update_settings` to prevent `NaN` from bypassing `.clamp(0.0, 1.0)` into `settings.json` [static].
  * Full local test gate: **66/66 pass** (`50` core+eval, `9` `kikoe-live`, `7` frontend Node 24) + `npm run build` (**141 ms**) [test].
  * Rebuilt unsigned portable CUDA package via `scripts/package-windows.ps1` (`dist/windows/KikoeLive/KikoeLive.exe` 60.2 MB, `kikoe-mt.exe` 56.4 MB, CUDA 12.9 runtime DLLs, 0 warnings); verified fresh `kikoe-mt.exe` loads `Qwen3.5-4B-Q4_K_M` on CUDA in **1,196 ms** with **730.4 MB** host Working Set RAM [run].
* **Follow-up integral audit fixes (PR #4 + PR #5 review):**
  * Made repeated `Stop` during `Phase::Stopping` a pure no-op (`SessionMachine::begin_stop` & `lib.rs`) so a second `Stop` cannot bump `session_id` and wedge `Start` in `Stopping` (added regression test `repeated_stop_during_stopping_does_not_wedge_app`) [test].
  * Selected `subtitle (truth)` vs `published (pipeline, no UI)` latency labels per metric in `metrics::pipeline_markdown` (added test `latency_labels_are_chosen_per_metric`) [test].
  * Hardened `metrics::align` `stale_language_after_switch` to track active language and epoch chronologically across `LANGUAGE_SWITCH <lang> <epoch>` events (logged atomically with `lang.set(l)` in `kikoe-eval`), catching stale publications even before the first new-language line (added test `stale_language_detected_immediately_after_switch_before_new_line`; re-checked the 9-minute `soak.json` event stream chronologically: **71** translations, **5** switches, **0** stale publications) [test] + [run].
  * Packed `(epoch << 1) | lang_bit` into a single `AtomicU64` in `LanguageControl` (`crates/kikoe-core/src/lang.rs`) to eliminate `(lang, epoch)` seqlock tearing under concurrent switches (added 20,000-switch stress test `concurrent_switch_never_tears_language_and_epoch`) [test].
  * Consumed `(seg_id, lang)` on `PipelineHandle::record_ui_ack` (preventing double-counting `ui_ms`), removed duplicate `ackAfterPaint` from `main.tsx` (measuring overlay paint exclusively), filtered `translation_skipped` in `main.tsx` by active language, and unified tray/UI language-switch cleanup [static] + [test].

## 16. Windows product polish: 10-min bounded history, JSON glossary I/O, CPU-only support & Win11 per-app capture (2026-12-06) — [run] + [test]
* **Block 1 — Bounded in-memory subtitle history + Copy (`app/src/history.ts`, `tests/history.test.ts`, `main.tsx`, `styles.css`):**
  * Strictly in-memory rolling history capped at both **10 minutes (`HISTORY_TTL_MS = 600_000`)** and **120 items (`HISTORY_MAX_ITEMS`)**, pruned automatically every 30 s, wiped on `Stop`/exit, never written to disk; added one-click **Copy** per line and **Clear** button.
  * Automated tests: 4 new Node 24 tests covering 10-min TTL expiry, 120-item hard cap, translation/skip/switch updates, and copy formatting (**11/11** frontend tests pass) [test].
* **Block 2 — Secure JSON glossary Import/Export (`app/src-tauri/src/settings.rs`, `lib.rs`, `build.rs`, `capabilities/main-window.json`, `app/src/api.ts`, `main.tsx`):**
  * Added async `export_glossary` and `import_glossary` Tauri commands restricted to `main-window` that open the native OS Open/Save dialog directly inside Rust (`tauri_plugin_dialog::DialogExt` via `spawn_blocking`) so the webview passes zero file paths and `dialog:allow-save` is not granted; backend enforces 64 KB max file size, UTF-8 BOM tolerance, plain array or `{ "glossary": [...] }` compatibility, full `sanitize_glossary` bounds (40 × 64 chars, `both`/`en`/`es`), and persists `next.save()?` before mutating in-memory state or the live pipeline.
  * Automated tests: 2 new Rust tests (`glossary_json_roundtrip_bom_and_legacy_scope`, `glossary_import_rejects_oversized_and_corrupt_files`; **12/12** `kikoe-live` tests pass) [test].
* **Block 3 — Realistic CPU-only mode (`crates/kikoe-core/src/models.rs`, `pipeline.rs`, `app/src-tauri/src/settings.rs`, `lib.rs`, `app/src/main.tsx`):**
  * Measured real CPU-only translation speed (`kikoe-mt.exe`, `Qwen3.5-4B-Q4_K_M`, `gpu_layers = 0`, 8 threads): **1.91–2.10 s/line** steady-state (~8.3 tok/s, prompt ~730 ms, gen ~1.2 s) [run].
  * Added ASR model selector (`Active` / `Use`) in the **Models** tab so CPU-only users can actually select the already-cataloged `whisper-small-q5_1` (190 MB, ~4× faster than `large-v3-turbo` on CPU); defaulted CPU-only builds to `whisper-small-q5_1` + `use_gpu = false`; added `PipelineConfig::for_cpu()` (`max_asr_age_ms = 12_000`, `max_mt_age_ms = 18_000`), balanced CPU thread caps (≤ 6 threads each for concurrent ASR + MT), 35 s CPU MT timeout, and inline CPU guidance banner [test] + [static].
* **Block 4 — Windows 11 per-application audio capture (`crates/kikoe-core/src/audio.rs`, `crates/kikoe-capture/src/wasapi.rs`, `app/src/main.tsx`):**
  * Added `SourceKind::ApplicationLoopback`, enumerated running audio applications via `IAudioSessionManager2` keyed by exact process identity `app:<pid>:<creation_100ns>` (`GetProcessTimes`, disambiguating multiple processes with the same `.exe` name via `(PID ...)` and failing explicitly with `CaptureError::NoSource` if the process exits or its PID is reused), and implemented Windows 11 Process Loopback via `ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK)` + `PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE` (explicit 48 kHz stereo float init and clean `CaptureError::Unsupported` fallback on Windows 10 < 20348).
  * Verified live on this Windows 11 machine (`cargo test -p kikoe-capture -- --nocapture`): enumerated **16** WASAPI outputs and **8** distinct app processes (including two simultaneous `Discord` processes disambiguated as `PID 34232` and `PID 27400`), rejected mismatched creation timestamps, and activated/stopped a live Process Loopback stream (**4/4** default tests pass) [run] + [test].
  * **Physical 2-process audio isolation proof (`isolates_target_process_from_simultaneous_other_process`, `--ignored --nocapture`):** spawned two simultaneous `powershell.exe` processes (identical executable name) playing pure **440 Hz** (Process A) and **1,000 Hz** (Process B) tones at the same time; Process Loopback targeting Process A captured `48,000` samples @ `48 kHz` with `P(440 Hz) = 7.33e-3` vs `P(1,000 Hz) = 2.31e-9` (**65.0 dB** rejection of the other process) [run].
* **Full gate:** `cargo clippy --workspace --all-targets -- -D warnings` (**0 warnings**), **80/80 default automated tests pass** (`44` core unit, `5` pipeline sim, `4` eval, `4` capture + `1` physical isolation test run live, `12` `kikoe-live`, `11` frontend Node 24), `npm run build` (**191 ms**), portable CUDA build (`scripts/package-windows.ps1`) — all pass [test] + [run].
