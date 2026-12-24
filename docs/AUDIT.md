# NexoraVoice — Phase 0 technical audit

Baseline: `main` @ `61d2b47`, working branch `arena/d7b93107-nexoravoice`.
Scope: static reading of the source tree. No code was changed in this phase,
and nothing here was compiled or run (see "Verification status").

## Architecture as found

| Area | Location | Notes |
|---|---|---|
| Workspace | `Cargo.toml` | Two members: `nexoravoice-core` (library) and `nexoravoice` (egui GUI + CLI). eframe 0.38.1, rfd 0.18. |
| Lock file | — | No `Cargo.lock` is committed, so dependency versions are not pinned. |
| Engine dispatch | `crates/nexoravoice-core/src/engines/mod.rs` | `synthesize()` dispatches on `EngineKind` (EspeakNg / Piper / RHVoice) to `synthesize_raw_wav`, then `parse_wav` → `encode_pcm16_processed`. |
| espeak-ng | `engines/espeak.rs` | Real subprocess synthesis; `list_voices` parser. |
| Piper | `engines/piper.rs` | Detects `piper` binary or `python -m piper`; scans `.onnx` + `.onnx.json` pairs; speed via `length_scale`; pitch via DSP (WSOLA) for Piper only. |
| RHVoice | `engines/rhvoice.rs` | Subprocess via `RHVoice-test` with `-p/-r/-t/-v`. No Kazakh voices; the status note says so honestly. |
| WAV / DSP | `wav.rs` | PCM16/24 and float32 parsing; volume, peak normalise, linear resample, WSOLA pitch shift, waveform buckets; atomic save. |
| Export | `export.rs` | WAV native; FLAC/OGG/MP3 via external `ffmpeg`. Atomic write with overwrite guard. |
| Playback | `player.rs` | `pw-play` / `paplay` / `aplay` / `ffplay`; writes a temp WAV, `PlaybackHandle` kills the child and removes the temp file on drop. |
| Downloader | `downloader.rs` | HTTPS-only `curl` against Hugging Face `rhasspy/piper-voices`; path-traversal guard. |
| Config | `config.rs` | JSON at `~/.config/nexoravoice/config.json`. |
| Worker | `crates/nexoravoice/src/worker.rs` | Thread pool for discover / synthesize / save / catalog / download; `WorkerEvent` enum; cancellation via `AtomicBool`. |
| GUI | `crates/nexoravoice/src/app.rs` (~1900 lines) | Single-file egui app. `SynthKey` drives staleness; `reprocess_last_audio` re-applies volume/normalise/SR/Piper pitch without re-synthesis. |
| CLI | `crates/nexoravoice/src/main.rs` | `--help`, `--version`, `--check-engines`, `--synthesize`, file open. |
| Tests | `crates/nexoravoice-core/tests/core_tests.rs` | 15 tests (WAV, atomic save, parsers, mocks, gated real espeak-ng ru/kk, concurrent saves, WSOLA, downloader loopback). |
| CI | `.github/workflows/ci.yml` | Installs espeak-ng/ffmpeg/curl; test, clippy `-D warnings`, release build, CLI end-to-end for ru/kk × WAV/FLAC/OGG/MP3, install/uninstall. |

## What is real

- espeak-ng, Piper and RHVoice all produce real audio through subprocesses.
  None of them is a placeholder that returns a test tone.
- The GUI buttons present (listen, stop, save, refresh, RU/KZ test text, clear,
  load .txt, download models, info) each have a handler.
- Cancellation reaches the subprocess path (`VoiceError::Cancelled`).

## Problems found (ordered by impact)

1. **No neural TTS engine.** The only engines are espeak-ng (formant),
   Piper (VITS-based ONNX, but only as a CLI wrapper) and RHVoice. Nothing
   corresponds to the "natural neural speech" goal in the master prompt.
2. **Kazakh coverage is espeak-ng only.** RHVoice has no Kazakh voice. The
   espeak-ng Kazakh path is tested only when espeak-ng is installed.
   Kazakh quality has not been listened to, so no quality claim can be made.
3. **Dependencies are not pinned.** No `Cargo.lock` is committed. Builds
   from `main` may resolve different versions over time.
4. **Single-file GUI.** `app.rs` is ~1900 lines, which makes the planned
   multi-panel studio hard to extend safely.
5. **Playback and device handling are shallow.** Playback shells out to
   whichever player is found first. There is no device selection, no error
   classification and no seek or position reporting.
6. **No text normalisation or language detection.** Numbers, dates,
   abbreviations and mixed-script text are passed to the engines as-is.
7. **No voice profiles, pronunciation dictionary, batch queue, timeline,
   model checksums or consent workflow.** These are all required by the
   master prompt and are not present.
8. **Model downloads have no SHA256 verification.** HTTPS and path-traversal
   guards exist, but integrity is not checked.
9. **CLI is minimal.** It has no `--list-languages`, `--list-voices` or
   `--input/--output` options, and no documented exit-code table.

## Plan (ordered, each step a verified commit)

1. Phase 1 — core stability: worker lifecycle and cancellation tests,
   structured error messages, playback device errors.
2. Phase 1 — pin dependencies by committing `Cargo.lock`.
3. Phase 2 — evaluate neural candidates (Piper, Kokoro, XTTS, F5-TTS, VITS,
   StyleTTS2) on licence, RU/KK support, CPU speed and offline use. Integrate
   the selected model through an optional local Python/ONNX backend that
   Rust manages over a defined interface. Keep espeak-ng, Piper and RHVoice.
4. Phases 3–10 as listed in the master prompt, one feature per commit.

## Verification status

- The sandbox has no Rust toolchain (`rustc` / `cargo` absent).
- `crates.io`, `index.crates.io` and `static.rust-lang.org` are unreachable
  (TLS failure). Only GitHub, npm and PyPI respond.
- `apt-get` cannot be used (no root, no package lists).
- Therefore `cargo fmt --check`, `cargo check`, `cargo test`,
  `cargo build --release` and clippy have **not** been run for this branch.
  Code changes are blocked until a toolchain and crate registry are available.
- This document is the only change in this phase. `git diff --check` is the
  only check that applies to it.
