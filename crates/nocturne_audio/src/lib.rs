//! nocturne_audio: real-time mixer, procedural synthesis, 3D spatialisation and adaptive music for Kestrel Range.
//! See docs/ARCHITECTURE.md 5.2 and docs/guide-notes/audio.md.
//!
//! Layout: `ring` (lock-free SPSC) -> `mixer::Core` (voices, buses, reverb, limiter; runs identically
//! in the cpal callback and offline) -> `engine::AudioEngine` (control side). `synth` holds every DSP
//! block and every sound design; `music` is the adaptive score; `analysis`/`wav` are verification tools.

pub mod acoustics;
pub mod analysis;
pub mod engine;
pub mod limiter;
pub mod mixer;
pub mod music;
pub mod occluder;
pub mod propagation;
pub mod reverb;
pub mod ring;
pub mod resample; // W4-W5
pub mod synth;
pub mod types;
pub mod vehicle_audio;
pub mod voice;
pub mod wav;

pub use acoustics::AcousticMixerBridge;
pub use engine::{AudioEngine, MusicDirector, StartOptions};
pub use mixer::AudioConfig;
pub use occluder::{AcousticGeometry, AcousticHit, AcousticMaterial, AcousticPortal, AcousticScene};
pub use propagation::{AcousticSolver, DirectPropagation, PropagationConfig, RoomAcoustics, SmoothedAcousticState};
pub use synth::bank::{SoundBank, SoundKind};
pub use types::*;
pub use vehicle_audio::{
    compute_doppler_pitch, AudioClip, VehicleAudioBank, VehicleAudioFrame, VehicleAudioPlayer,
};
pub use wav::{read_wav, write_wav, write_wav_f32};
