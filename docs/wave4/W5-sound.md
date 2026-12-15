# W5: sound checking with earshot, and sounds loaded from files

Read `docs/WAVE4.md` and `AGENTS.md` first. `R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d`.

## Background

Every sound in the game is synthesised by code in `crates/kiln_audio/src/synth/` (225 buffers). Nobody has ever
listened to them: all checks so far are numbers (level, spectrum). Two things are missing:

1. A way to find out what the sounds actually sound like. The open-source tool `earshot`
   (https://github.com/Leonxlnx/earshot, MIT licence, Python, runs on the CPU) can generate sound effects and can
   also listen to a sound file and describe it in words. It has never been run on this machine.
2. A way to replace a synthesised sound with a recorded or generated file.

## Part A: evaluate earshot (a spike: the result is a report, not engine code)

Network exception for this task only: you may `git clone https://github.com/Leonxlnx/earshot` into
`/data/kestrel-scratch/w4-W5/earshot`, and `pip install` what its own documentation requires into a virtual
environment at `/data/kestrel-scratch/w4-W5/venv` (`python3 -m venv`). Nothing is installed system-wide, no
`sudo`, no `pip install --user`. Read the repository's README and its install file BEFORE installing, and list in
your report every package it pulls in.

Stop conditions. If any of these is true, do not work around it: stop Part A, write down exactly what you found,
and go on to Part B.
- It needs an account, a login, an API key or any paid or hosted service to generate or to describe sound.
- It needs to download more than 3 GB of model files.
- It does not run on the CPU with at most 3 threads (`OMP_NUM_THREADS=3`) and 8 GB of memory.
- Installing fails after two honest attempts.

If it runs:

1. Dump every synthesised sound to WAV files:
   `nice -n 10 cargo run --release -p kiln_audio --example audio_dump -- /data/kestrel-scratch/w4-W5/dump --quick`
   (read `crates/kiln_audio/examples/audio_dump.rs` to see what it writes). The 8 mixed scenes already in
   `/data/kestrel-scratch/sound/` are also inputs.
2. Run earshot's listen / describe function on one variant of every sound kind and on the 8 scenes. Run it with
   `nice -n 10`, one process at a time. Save its raw output per file.
3. Write `R/docs/wave4/reports/earshot.md` with: how to install and run it (exact commands that worked); time and
   memory per file; a table with one row per sound: file, what the sound is meant to be (the `SoundKind` name and
   the comment at its definition), what earshot said, and your judgement `match` / `partly` / `mismatch`. Quote
   earshot's words; do not paraphrase them into something more favourable. Then a list of the mismatches, worst first.
4. For the 8 worst mismatches, use earshot's generator to make 2 candidate replacements each, written to
   `/data/kestrel-scratch/w4-W5/candidates/<kind>_<n>.wav`. Run the description on each candidate too. Add a table
   to the report: candidate, the prompt or parameters used, what earshot says it hears, and the numbers from
   `wav_report` (Part B item 4).
5. Do NOT copy any candidate into `R/assets/`. A person decides that after listening.

You cannot hear. Never state that a sound "sounds good" or "is realistic". State what the tool reported.

## Part B: sounds from files (engine code, `crates/kiln_audio`)

Read first: `crates/kiln_audio/README.md`, `src/wav.rs` (`read_wav`, `parse_wav`, `WavData`), `src/synth/bank.rs`
(`SoundKind`, `SoundBank`, `generate_all`, `target_db`, `is_loop`), `src/synth/loudness.rs`, `src/analysis.rs`,
`tests/bank.rs` (how loop seams are tested).

You own: `crates/kiln_audio/src/resample.rs` (new), `crates/kiln_audio/examples/wav_report.rs` (new),
`crates/kiln_audio/tests/files.rs` (new), `R/docs/wave4/reports/earshot.md`. Shared files you may add lines to
(marked `// W4-W5`): `crates/kiln_audio/src/lib.rs`, `src/wav.rs`, `src/synth/bank.rs`. No new dependencies.

Build:

1. `wav.rs`: make sure `parse_wav` reads PCM 8, 16, 24 and 32 bit integer and 32 bit float, 1 or 2 channels, any
   sample rate from 8,000 to 192,000 Hz, and skips unknown chunks. Truncated or malformed files return `Err`,
   never panic. Add what is missing; do not change what works.
2. `resample.rs`: `pub fn resample(input: &[f32], channels: usize, from_hz: u32, to_hz: u32) -> Vec<f32>`:
   band-limited (windowed-sinc, at least 16 taps per side, Kaiser or Blackman window, cutoff at 0.45 of the lower
   rate). Same rate in and out returns the input unchanged.
3. `bank.rs`: `pub fn override_from_dir(&mut self, engine: &mut AudioEngine, dir: &Path) -> OverrideReport`.
   For every file `dir/<kind name>_<variant>.wav`, where `<kind name>` is `SoundKind::name()` in lower snake case
   (write the exact mapping function and test it for every kind) and `<variant>` is a number below
   `kind.variants()`: read it, mix to the bank's channel layout, resample to the engine rate, scale it so its
   loudness equals `kind.target_db()` measured the same way the synthesised buffers are, and replace that
   variant's buffer. For loop kinds, reject a file whose first and last 5 ms do not join smoothly (use the same
   criterion as `tests/bank.rs`), and say so in the report. `OverrideReport` lists replaced, rejected (with
   reason) and ignored files. A missing directory is not an error: nothing is replaced.
   Do not call this function from the game yet.
4. `examples/wav_report.rs`: `cargo run --release -p kiln_audio --example wav_report -- <file.wav>...` prints one
   JSON line per file: sample rate, channels, seconds, peak, RMS in dB, spectral centroid, energy fraction below
   200 Hz, 200 to 2,000 Hz and above 2,000 Hz, number of clipped samples, and whether the ends join as a loop.

Acceptance criteria (`nice -n 10 cargo test --release -p kiln_audio`):

1. Round trip: write a WAV in each of the 5 formats (hand-build the bytes in the test for formats `write_wav`
   cannot produce), read it back: samples equal within one quantisation step.
2. Malformed input: 6 different broken files (empty, wrong magic, truncated header, truncated data, zero
   channels, data chunk longer than the file) all return `Err`.
3. Resampler: a 1,000 Hz sine at 44,100 Hz resampled to 48,000 Hz has its spectral peak within 2 Hz of 1,000 Hz
   and an RMS within 0.1 dB of the input; a 20,000 Hz sine at 48,000 Hz resampled to 22,050 Hz is attenuated by
   at least 50 dB (no aliasing); output length is `round(len * to / from)` within 1 frame.
4. Override: a directory with one valid file, one loop file with a bad seam, one file with an unknown name and one
   with a variant number that is too large produces a report of 1 replaced, 1 rejected, 2 ignored; the replaced
   buffer's loudness is within 0.2 dB of `target_db()`; every other buffer in the bank is bit-identical to a bank
   without overrides.
5. All existing `kiln_audio` tests (32) still pass.

## Out of scope

Calling `override_from_dir` from the game, OGG or MP3 decoding, changing any synthesised sound, music, playing
audio on the device. Do not start them.
