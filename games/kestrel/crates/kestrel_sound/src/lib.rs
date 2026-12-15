//! kestrel_sound: turns sim events and snapshots into sound: one-shots, loops, the listener, acoustic
//! environment and the music's intensity. OWNER (wave 3): sound agent.
//! See docs/WAVE3.md section 3.
//!
//! The director never synthesises samples itself. Every voice is a seeded variant from
//! `nocturne_audio::SoundBank`, played through `AudioEngine` with spatial parameters, a priority and
//! (for distant events) a propagation delay. Randomness comes only from `nocturne_core::Rng` seeded at
//! construction, so the same seed and the same timeline render bit-identical audio.
//!
//! Informed by the Blueprint Bin sound-music guides (voice budget and variant selection from the
//! SoLoud and jungle-trail notes, environment crossfade from the Steam Audio "short early part +
//! parametric tail" split, intensity held between beats from the kira clock note) and by
//! docs/references/audio.md sections 3 and 5 (layer loudness, distance character, mix ducking).

mod director;
mod loops;
mod map;
mod mix;

pub use director::{SoundDirector, machine_part};
pub use map::{Category, Prio, SPEED_OF_SOUND};
pub use mix::{CombatState, Enclosure};
