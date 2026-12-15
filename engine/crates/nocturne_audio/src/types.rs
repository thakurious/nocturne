//! Public data types of the audio API (see docs/ARCHITECTURE.md 5.2).

use nocturne_core::Vec3;

/// Mixer buses. Everything routes to `Master`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Bus {
    Master = 0,
    Sfx = 1,
    Weapons = 2,
    Ambience = 3,
    Music = 4,
    Ui = 5,
}

impl Bus {
    pub const COUNT: usize = 6;
    pub const ALL: [Bus; 6] = [Bus::Master, Bus::Sfx, Bus::Weapons, Bus::Ambience, Bus::Music, Bus::Ui];
    #[inline]
    pub fn index(self) -> usize {
        self as usize
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SoundId(pub u32);

/// Handle to a playing voice. Handles are never reused; commands on a finished voice are ignored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VoiceHandle(pub u32);

/// Mono or stereo sample data at `sample_rate`, interleaved. Shared immutably with the audio thread.
#[derive(Clone, Debug, Default)]
pub struct SoundBuffer {
    pub sample_rate: u32,
    pub channels: u8,
    pub samples: Vec<f32>,
}

impl SoundBuffer {
    pub fn mono(sample_rate: u32, samples: Vec<f32>) -> Self {
        Self { sample_rate, channels: 1, samples }
    }
    pub fn stereo(sample_rate: u32, samples: Vec<f32>) -> Self {
        Self { sample_rate, channels: 2, samples }
    }
    pub fn frames(&self) -> usize {
        self.samples.len() / self.channels.max(1) as usize
    }
    pub fn duration_s(&self) -> f32 {
        self.frames() as f32 / self.sample_rate.max(1) as f32
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Spatial {
    pub pos: Vec3,
    pub vel: Vec3,
    /// Inside this distance the sound is at full level (inverse-distance model reference).
    pub min_dist: f32,
    /// Beyond this distance attenuation stops growing and the sound fades to silence by 1.5x.
    pub max_dist: f32,
    /// Inverse-distance rolloff factor (1 = physical).
    pub rolloff: f32,
}

impl Spatial {
    pub fn at(pos: Vec3) -> Self {
        Self { pos, ..Default::default() }
    }
}

impl Default for Spatial {
    fn default() -> Self {
        Self { pos: Vec3::ZERO, vel: Vec3::ZERO, min_dist: 1.5, max_dist: 220.0, rolloff: 1.0 }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PlayParams {
    pub bus: Bus,
    pub gain: f32,
    pub pitch: f32,
    pub looped: bool,
    pub spatial: Option<Spatial>,
    /// 0..255, higher = keep audible under voice pressure. 128 is neutral.
    pub priority: u8,
    /// 0 = clear path, 1 = fully occluded.
    pub occlusion: f32,
    /// Extra reverb send (0..1); distance adds more automatically for spatial voices.
    pub reverb_send: f32,
    pub start_delay_s: f32,
    /// Looped voices start at a seeded random offset when non-zero.
    pub seed: u32,
}

impl Default for PlayParams {
    fn default() -> Self {
        Self {
            bus: Bus::Sfx,
            gain: 1.0,
            pitch: 1.0,
            looped: false,
            spatial: None,
            priority: 128,
            occlusion: 0.0,
            reverb_send: 0.0,
            start_delay_s: 0.0,
            seed: 0,
        }
    }
}

impl PlayParams {
    pub fn on(bus: Bus) -> Self {
        Self { bus, ..Default::default() }
    }
    pub fn at(mut self, pos: Vec3) -> Self {
        self.spatial = Some(Spatial::at(pos));
        self
    }
    pub fn with_gain(mut self, g: f32) -> Self {
        self.gain = g;
        self
    }
    pub fn with_pitch(mut self, p: f32) -> Self {
        self.pitch = p;
        self
    }
    pub fn looping(mut self) -> Self {
        self.looped = true;
        self
    }
}

/// Live changes to a playing voice. `None` leaves a field untouched.
#[derive(Clone, Copy, Debug, Default)]
pub struct VoiceUpdate {
    pub gain: Option<f32>,
    pub pitch: Option<f32>,
    pub pos: Option<Vec3>,
    pub vel: Option<Vec3>,
    pub occlusion: Option<f32>,
    pub reverb_send: Option<f32>,
}

impl VoiceUpdate {
    pub fn pos(pos: Vec3) -> Self {
        Self { pos: Some(pos), ..Default::default() }
    }
    pub fn pos_vel(pos: Vec3, vel: Vec3) -> Self {
        Self { pos: Some(pos), vel: Some(vel), ..Default::default() }
    }
    pub fn gain(g: f32) -> Self {
        Self { gain: Some(g), ..Default::default() }
    }
    pub fn pitch(p: f32) -> Self {
        Self { pitch: Some(p), ..Default::default() }
    }
    pub fn occlusion(o: f32) -> Self {
        Self { occlusion: Some(o), ..Default::default() }
    }
}

/// Acoustic environment around the listener. Drives the reverb send/return.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AcousticEnv {
    /// 0 = open desert (long dark tail, soft slapback off the mesa walls), 1 = inside a bunker or
    /// shipping container (short, bright, dense).
    pub enclosed: f32,
    /// Decay time (RT60) in seconds.
    pub reverb_time_s: f32,
    /// Overall return level multiplier.
    pub reverb_level: f32,
}

impl AcousticEnv {
    pub fn outdoor() -> Self {
        Self { enclosed: 0.0, reverb_time_s: 2.6, reverb_level: 1.0 }
    }
    pub fn bunker() -> Self {
        Self { enclosed: 1.0, reverb_time_s: 0.9, reverb_level: 1.0 }
    }
}

impl Default for AcousticEnv {
    fn default() -> Self {
        Self::outdoor()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StingerKind {
    EnemySpotted,
    KillStreak,
    PlayerDeath,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Offline,
    /// Silent fallback that still pulls the mixer at real-time pace.
    Null,
    Device,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MusicStats {
    pub bar: u64,
    pub beat: u32,
    pub phrase: u32,
    pub tempo_bpm: f32,
    /// Bit i set = layer i currently targeted on (0 pad, 1 bass, 2 percussion, 3 arpeggio/lead).
    pub layer_mask: u32,
    /// Frame index (audio-thread sample counter) at which the layer mask last changed.
    pub layer_switch_frame: u64,
    /// Frame index of the start of the most recent bar.
    pub last_bar_frame: u64,
    pub smoothed_intensity: f32,
    /// Frame at which the most recent stinger started (quantised to a beat).
    pub last_stinger_frame: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct AudioStats {
    /// Voices selected for mixing this block (never above the cap).
    pub active_voices: u32,
    /// Voices advancing silently (not selected, or still in start delay).
    pub virtual_voices: u32,
    /// Voices actually summed last block, including those fading out after demotion.
    pub mixed_voices: u32,
    pub max_real_voices: u32,
    /// Peak of the master output since the last `stats()` call.
    pub peak: f32,
    /// Output samples at or beyond full scale after the limiter (should always be 0).
    pub clipped: u64,
    /// Output samples where the limiter was reducing gain.
    pub limited_samples: u64,
    pub callback_ms: f32,
    pub callback_ms_max: f32,
    pub callbacks: u64,
    pub frames_rendered: u64,
    pub dropped_commands: u64,
    pub sample_rate: u32,
    pub backend: Backend,
    pub music: MusicStats,
}
