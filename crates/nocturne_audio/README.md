# nocturne_audio

Real-time audio mixer, procedural synthesis, 3D spatialisation, reverb, limiter and adaptive music. The same mixer
core runs in the cpal device callback (real-time thread, no allocation) and in the offline engine (deterministic
rendering to samples and WAV for tests and verification). Every sound is generated from code at startup.

## Modules

- `src/engine.rs`: control-side `AudioEngine` (`start`, `offline`, `register`, `play`, `render`) and `MusicDirector`.
- `src/types.rs`: `Bus`, `SoundId`, `VoiceHandle`, `SoundBuffer`, `PlayParams`, `Spatial`, `VoiceUpdate`, `AcousticEnv`, `AudioStats`.
- `src/mixer.rs`: mixer core, per-block voice ranking, virtual voices, buses, `AudioConfig`.
- `src/voice.rs`: voice playback, resampling, spatial panning/attenuation, propagation delay.
- `src/reverb.rs`: 8-line FDN reverb with Hadamard feedback, open/room environments.
- `src/limiter.rs`: look-ahead limiter and soft clipper.
- `src/music.rs`: adaptive score (pad, bass, percussion, arpeggio), quantised bars/beats, stingers.
- `src/ring.rs`: lock-free SPSC ring used between game thread and audio thread.
- `src/synth/mod.rs`: DSP toolkit and sound designs (`bank`, `design`, `osc`, `noise`, `filter`, `fx`, `env`, `physical`, `loudness`, `sounds`).
- `src/analysis.rs`: FFT, spectrum, RMS/peak/loudness report, spectrogram PNG data.
- `src/wav.rs`: `write_wav`, `write_wav_f32`, `read_wav`, `parse_wav`.

## Entry points

| Name | Signature | When to use |
|---|---|---|
| `AudioEngine::offline` | `pub fn offline(sample_rate: u32) -> Self` | Headless rendering, tests and WAV dumps; no audio device. |
| `AudioEngine::start` | `pub fn start() -> Self` | Open the default device for play; falls back to a null device if unavailable. |
| `AudioEngine::register` | `pub fn register(&mut self, buf: SoundBuffer) -> SoundId` | Upload a synthesised or loaded `SoundBuffer` and get its handle. |
| `AudioEngine::play` | `pub fn play(&mut self, sound: SoundId, p: PlayParams) -> VoiceHandle` | Start a one-shot or loop with bus, gain, pitch, spatial and priority settings. |
| `AudioEngine::render` | `pub fn render(&mut self, frames: usize) -> Vec<f32>` | Pull interleaved stereo samples from an offline engine. |
| `AudioEngine::set_listener` | `pub fn set_listener(&mut self, pos: Vec3, forward: Vec3, up: Vec3, vel: Vec3)` | Update listener pose and velocity for spatial voices. |
| `SoundBank::generate` | `pub fn generate(engine: &mut AudioEngine, seed: u64) -> Self` | Synthesise and register every game sound variant in parallel; call once at startup. |
| `SoundBank::id` | `pub fn id(&self, kind: SoundKind, variant: u32) -> SoundId` | Look up one seeded variant of a `SoundKind`. |
| `PlayParams` | `pub struct PlayParams` | Per-voice options; start from `PlayParams::on(bus)` and chain `at`, `with_gain`, `with_pitch`, `looping`. |
| `SoundKind` | `pub enum SoundKind` | The full game sound catalogue (weapons, impacts, footsteps, machines, ambience, UI). |
| `write_wav` | `pub fn write_wav<P: AsRef<Path>>(path: P, sample_rate: u32, channels: u16, samples: &[f32]) -> io::Result<()>` | Dump interleaved samples as 16-bit PCM WAV. |
| `analysis::report` | `pub fn report(samples: &[f32], channels: usize, sr: f32) -> Report` | Numeric sound check: peak, RMS, crest, loudness, centroid, clipping count. |

## Tests and offline tools

- `nice -n 10 cargo test --release -p nocturne_audio` — measured 32 passed, 0 failed, 1 ignored (hardware device test),
  about 6.7 s wall time.
- `nice -n 10 cargo run --release -p nocturne_samples --example audio_offline` — renders 2 s offline, writes
  `/data/kestrel-scratch/w4-W4/audio_offline.wav` and prints one JSON line (measured peak 0.2828, RMS 0.1999, clipped 0).
- `nice -n 10 cargo run --release -p nocturne_audio --example audio_dump -- /data/kestrel-scratch/w4-W4/audio --quick`
  exists for per-sound WAV + spectrogram dumps; the sample above is the quickest verified check.

## Feature limits

- No audio playback in agents' tasks: use `AudioEngine::offline` and WAV analysis; the device test is ignored by default.
- Maximum 48 real voices by default (`AudioConfig::max_real_voices`); quieter voices advance as virtual voices.
- All sounds are synthesised in code; there is no sample-file streaming or decoding except WAV read/write for verification.
- Music is procedural and starts disabled (`MusicDirector::set_enabled(true)` required); no externally authored tracks.
- Reverb is one 8-line FDN with open/bunker presets; no convolution, HRTF or room geometry.
- Propagation delay is speed-of-sound based (343 m/s) with per-voice delay; there is no occlusion raycast inside the mixer.
