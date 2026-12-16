# nocturne_audio

Real-time audio mixer, procedural synthesis, 3D spatialisation, geometric acoustic propagation, reverb, limiter
and adaptive music. The same mixer core runs in the cpal device callback (real-time thread, no allocation) and
in the offline engine (deterministic rendering to samples and WAV for tests and verification). Every sound is
generated from code at startup.

## Modules

- `src/engine.rs`: control-side `AudioEngine` (`start`, `offline`, `register`, `play`, `render`) and `MusicDirector`.
- `src/types.rs`: `Bus`, `SoundId`, `VoiceHandle`, `SoundBuffer`, `PlayParams`, `Spatial`, `VoiceUpdate`, `AcousticEnv`, `AudioStats`.
- `src/mixer.rs`: mixer core, per-block voice ranking, virtual voices, buses, `AudioConfig`.
- `src/voice.rs`: voice playback, resampling, spatial panning/attenuation, propagation delay, low-pass override and apparent doorway direction.
- `src/reverb.rs`: 8-line FDN reverb with Hadamard feedback, open/room environments and dynamic room decay/damping.
- `src/occluder.rs`: `AcousticMaterial` presets, `AcousticPortal`, `AcousticHit`, `AcousticGeometry` trait and the BVH-accelerated `AcousticScene`.
- `src/propagation.rs`: multi-ray volumetric occlusion, multi-hop portal diffraction, room reverb probing and `SmoothedAcousticState`.
- `src/acoustics.rs`: `AcousticMixerBridge` syncing tracked voices and room acoustics to the mixer over the lock-free ring.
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
| `AudioEngine::set_voice_propagation` | `pub fn set_voice_propagation(&mut self, v: VoiceHandle, p: &DirectPropagation)` | Push a geometric-propagation result (occlusion, low-pass, apparent doorway position) to one voice. |
| `AudioEngine::set_room_acoustics` | `pub fn set_room_acoustics(&mut self, room: &RoomAcoustics)` | Adapt reverb decay, damping and wet level from a listener room probe. |
| `SoundBank::generate` | `pub fn generate(engine: &mut AudioEngine, seed: u64) -> Self` | Synthesise and register every game sound variant in parallel; call once at startup. |
| `SoundBank::id` | `pub fn id(&self, kind: SoundKind, variant: u32) -> SoundId` | Look up one seeded variant of a `SoundKind`. |
| `PlayParams` | `pub struct PlayParams` | Per-voice options; start from `PlayParams::on(bus)` and chain `at`, `with_gain`, `with_pitch`, `looping`. |
| `SoundKind` | `pub enum SoundKind` | The full game sound catalogue (weapons, impacts, footsteps, machines, ambience, UI). |
| `AcousticMaterial` | `pub struct AcousticMaterial` | Low/mid/high transmission, absorption and scattering with `AIR`, `STONE`, `TIMBER`, `GLASS` and other presets. |
| `AcousticPortal` | `pub struct AcousticPortal` | Dynamic doorway/window plane with `openness` updated every frame. |
| `AcousticGeometry` | `pub trait AcousticGeometry` | Implement `raycast_all` to plug any scene or physics world into the solver. |
| `AcousticScene` | `pub struct AcousticScene` | Built-in box/triangle/portal scene with a flat BVH (`add_box`, `add_triangle_mesh`, `add_portal`, `set_portal_openness`, `rebuild_bvh`). |
| `AcousticSolver` | `pub struct AcousticSolver` | `evaluate_source` and `evaluate_listener_room` for volumetric occlusion, portal diffraction and RT60 probes. |
| `PropagationConfig` | `pub struct PropagationConfig` | Source radius, occlusion ray count, portal hop limit and reverb ray count. |
| `DirectPropagation` | `pub struct DirectPropagation` | Visibility, transmission bands, diffraction gain, low-pass cutoff, occlusion factor and apparent position. |
| `RoomAcoustics` | `pub struct RoomAcoustics` | Enclosure, mean free path, RT60, early reflections, reverb send scale and outdoor exposure. |
| `SmoothedAcousticState` | `pub struct SmoothedAcousticState` | Exponential temporal smoothing helper for doorway transitions. |
| `AcousticMixerBridge` | `pub struct AcousticMixerBridge` | Track voices and update propagation + room acoustics against an `AcousticScene` each frame. |
| `write_wav` | `pub fn write_wav<P: AsRef<Path>>(path: P, sample_rate: u32, channels: u16, samples: &[f32]) -> io::Result<()>` | Dump interleaved samples as 16-bit PCM WAV. |
| `analysis::report` | `pub fn report(samples: &[f32], channels: usize, sr: f32) -> Report` | Numeric sound check: peak, RMS, crest, loudness, centroid, clipping count. |

## Tests and offline tools

- `nice -n 10 cargo test --release -p nocturne_audio` — all unit/integration tests pass with 0 warnings;
  the hardware device test is ignored by default.
- `nice -n 10 cargo run --release -p nocturne_audio --example acoustics_showcase` — renders the W6-6 storm
  walk WAV, acoustic field map PNG and spectrogram walkthrough PNG into `/data/nocturne-scratch/w6-6/`, and
  prints acoustic metrics, 32-source timing and artifact paths as one JSON line.
- `nice -n 10 cargo run --release -p nocturne_samples --example audio_offline` — renders 2 s offline, writes
  `/data/kestrel-scratch/w4-W4/audio_offline.wav` and prints one JSON line.
- `nice -n 10 cargo run --release -p nocturne_audio --example audio_dump -- /data/kestrel-scratch/w4-W4/audio --quick`
  exists for per-sound WAV + spectrogram dumps.

## Feature limits

- No audio playback in agents' tasks: use `AudioEngine::offline` and WAV analysis; the device test is ignored by default.
- Maximum 48 real voices by default (`AudioConfig::max_real_voices`); quieter voices advance as virtual voices.
- All sounds are synthesised in code; there is no sample-file streaming or decoding except WAV read/write for verification.
- Music is procedural and starts disabled (`MusicDirector::set_enabled(true)` required); no externally authored tracks.
- Acoustic geometry is first-order (direct transmission, one/two-hop portal diffraction and listener room rays);
  there is no HRTF, convolution reverb or full wave simulation.
- Propagation runs on the control/simulation thread; the audio thread receives only fixed-size commands through the SPSC ring.
