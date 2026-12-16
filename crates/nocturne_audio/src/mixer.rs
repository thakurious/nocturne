//! The real-time mixer core. Everything that runs on the audio thread lives here, and the offline
//! renderer calls exactly the same `Core::fill`.
//!
//! Architecture (SoLoud guide): a fixed pool of voices (real + virtual), ranked every block by
//! audibility; the top `max_real` are summed, the rest keep advancing their read position silently so
//! they can be swapped in later in sync (with a one-block gain ramp, so no clicks). Voices sum into
//! buses (Sfx/Weapons/Ambience/Music/Ui) which sum into Master; a reverb send feeds the reverb whose
//! return is added at Master; a look-ahead limiter + soft clipper ends the chain.
//!
//! Real-time rules: no allocation, no locks, no I/O. Commands arrive through an SPSC ring and are
//! applied at block boundaries. Sound data is `Arc<SoundBuffer>` held in a fixed table; when a sound is
//! removed its Arc is sent back over a second ring so the control thread frees it.

use crate::limiter::Limiter;
use crate::music::{MusicCmd, MusicEngine};
use crate::reverb::Reverb;
use crate::ring::{Consumer, Producer};
use crate::types::*;
use crate::voice::{Listener, Voice, BLOCK};
use nocturne_core::Vec3;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

pub const MAX_VOICES: usize = 512;
pub const MAX_SOUNDS: usize = 4096;

pub enum Cmd {
    AddSound { id: u32, data: Arc<SoundBuffer> },
    RemoveSound { id: u32 },
    Play { vid: u32, sound: u32, p: PlayParams },
    Stop { vid: u32, fade_s: f32 },
    StopAll { bus: Option<Bus>, fade_s: f32 },
    Update { vid: u32, u: VoiceUpdate },
    Listener(Listener),
    BusGain { bus: Bus, gain: f32, fade_s: f32 },
    Env(AcousticEnv),
    TimeScale(f32),
    /// Smoothed geometric-propagation result for one voice.
    VoicePropagation { vid: u32, occlusion: f32, lowpass_hz: Option<f32>, apparent_pos: Option<Vec3>, reverb_send: Option<f32> },
    /// Dynamic room reverb parameters from `RoomAcoustics`.
    ReverbRoom { decay_s: f32, damping: f32, wet_scale: f32 },
}

#[derive(Clone, Copy, Debug)]
pub struct AudioConfig {
    /// Cap on voices summed per block.
    pub max_real_voices: usize,
    pub command_capacity: usize,
    /// Seed for the procedural score.
    pub music_seed: u64,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self { max_real_voices: 48, command_capacity: 4096, music_seed: 0x4B45_5354 }
    }
}

/// Statistics shared between audio and control threads (all relaxed atomics).
#[derive(Default)]
pub struct Shared {
    pub active: AtomicU32,
    pub virtual_: AtomicU32,
    pub mixed: AtomicU32,
    pub peak_bits: AtomicU32,
    pub clipped: AtomicU64,
    pub limited: AtomicU64,
    pub cb_ns_last: AtomicU64,
    pub cb_ns_max: AtomicU64,
    pub callbacks: AtomicU64,
    pub frames: AtomicU64,
    pub dropped_commands: AtomicU64,
    // music
    pub m_bar: AtomicU64,
    pub m_beat: AtomicU32,
    pub m_phrase: AtomicU32,
    pub m_tempo_bits: AtomicU32,
    pub m_mask: AtomicU32,
    pub m_switch_frame: AtomicU64,
    pub m_bar_frame: AtomicU64,
    pub m_intensity_bits: AtomicU32,
    pub m_sting_frame: AtomicU64,
}

struct BusState {
    gain: f32,
    target: f32,
    ramp_left: f32,
}

pub struct Core {
    sr: f32,
    cfg: AudioConfig,
    cons: Consumer<Cmd>,
    music_cons: Consumer<MusicCmd>,
    garbage: Producer<Arc<SoundBuffer>>,
    sounds: Vec<Option<Arc<SoundBuffer>>>,
    voices: Vec<Voice>,
    order: Vec<u16>,
    listener: Listener,
    buses: [BusState; Bus::COUNT],
    reverb: Reverb,
    limiter: Limiter,
    music: MusicEngine,
    time_scale: f32,
    time_scale_target: f32,
    weapons_env: f32,
    duck: f32,
    frame: u64,
    // scratch (fixed size)
    bus_l: [[f32; BLOCK]; Bus::COUNT],
    bus_r: [[f32; BLOCK]; Bus::COUNT],
    wet: [f32; BLOCK],
    out_block: [f32; BLOCK * 2],
    out_pos: usize,
    pub shared: Arc<Shared>,
}

impl Core {
    pub fn new(
        sr: u32,
        cfg: AudioConfig,
        cons: Consumer<Cmd>,
        music_cons: Consumer<MusicCmd>,
        garbage: Producer<Arc<SoundBuffer>>,
        shared: Arc<Shared>,
    ) -> Box<Core> {
        let srf = sr as f32;
        let mk_bus = || BusState { gain: 1.0, target: 1.0, ramp_left: 0.0 };
        let mut voices = Vec::with_capacity(MAX_VOICES);
        for _ in 0..MAX_VOICES {
            voices.push(Voice::new());
        }
        let mut sounds = Vec::with_capacity(MAX_SOUNDS);
        sounds.resize_with(MAX_SOUNDS, || None);
        shared.m_tempo_bits.store(0, Ordering::Relaxed);
        Box::new(Core {
            sr: srf,
            cfg,
            cons,
            music_cons,
            garbage,
            sounds,
            voices,
            order: Vec::with_capacity(MAX_VOICES),
            listener: Listener::default(),
            buses: [mk_bus(), mk_bus(), mk_bus(), mk_bus(), mk_bus(), mk_bus()],
            reverb: Reverb::new(srf),
            limiter: Limiter::new(srf),
            music: MusicEngine::new(srf, cfg.music_seed),
            time_scale: 1.0,
            time_scale_target: 1.0,
            weapons_env: 0.0,
            duck: 1.0,
            frame: 0,
            bus_l: [[0.0; BLOCK]; Bus::COUNT],
            bus_r: [[0.0; BLOCK]; Bus::COUNT],
            wet: [0.0; BLOCK],
            out_block: [0.0; BLOCK * 2],
            out_pos: BLOCK * 2,
            shared,
        })
    }

    pub fn sample_rate(&self) -> u32 {
        self.sr as u32
    }

    /// Apply queued commands without rendering (offline control path when the ring is full).
    pub fn pump_commands(&mut self) {
        self.apply_commands();
    }

    fn find_voice(&self, vid: u32) -> Option<usize> {
        self.voices.iter().position(|v| v.active && v.id == vid)
    }

    fn apply_commands(&mut self) {
        while let Some(c) = self.music_cons.pop() {
            self.music.apply(c);
        }
        while let Some(c) = self.cons.pop() {
            match c {
                Cmd::AddSound { id, data } => {
                    if let Some(slot) = self.sounds.get_mut(id as usize) {
                        if let Some(old) = slot.replace(data) {
                            let _ = self.garbage_push(old);
                        }
                    } else {
                        let _ = self.garbage_push(data);
                    }
                }
                Cmd::RemoveSound { id } => {
                    for v in self.voices.iter_mut() {
                        if v.active && v.sound == id {
                            v.active = false;
                        }
                    }
                    if let Some(old) = self.sounds.get_mut(id as usize).and_then(|s| s.take()) {
                        let _ = self.garbage_push(old);
                    }
                }
                Cmd::Play { vid, sound, p } => self.start_voice(vid, sound, p),
                Cmd::Stop { vid, fade_s } => {
                    if let Some(i) = self.find_voice(vid) {
                        self.stop_voice(i, fade_s);
                    }
                }
                Cmd::StopAll { bus, fade_s } => {
                    for i in 0..self.voices.len() {
                        if self.voices[i].active && bus.map_or(true, |b| b == self.voices[i].bus) {
                            self.stop_voice(i, fade_s);
                        }
                    }
                }
                Cmd::Update { vid, u } => {
                    if let Some(i) = self.find_voice(vid) {
                        let v = &mut self.voices[i];
                        if let Some(g) = u.gain {
                            v.gain = g.max(0.0);
                        }
                        if let Some(p) = u.pitch {
                            v.pitch = p.clamp(0.01, 16.0);
                        }
                        if let Some(p) = u.pos {
                            v.pos = p;
                        }
                        if let Some(p) = u.vel {
                            v.vel = p;
                        }
                        if let Some(o) = u.occlusion {
                            v.occlusion = o.clamp(0.0, 1.0);
                        }
                        if let Some(r) = u.reverb_send {
                            v.reverb_send = r.clamp(0.0, 1.0);
                        }
                    }
                }
                Cmd::Listener(l) => self.listener = l,
                Cmd::BusGain { bus, gain, fade_s } => {
                    let b = &mut self.buses[bus.index()];
                    b.target = gain.max(0.0);
                    b.ramp_left = (fade_s * self.sr).max(0.0);
                    if b.ramp_left <= 0.0 {
                        // still ramp over one block so even "instant" changes are click-free
                        b.ramp_left = BLOCK as f32;
                    }
                }
                Cmd::Env(e) => self.reverb.set_env(e),
                Cmd::TimeScale(s) => self.time_scale_target = s.clamp(0.1, 4.0),
                Cmd::VoicePropagation { vid, occlusion, lowpass_hz, apparent_pos, reverb_send } => {
                    if let Some(i) = self.find_voice(vid) {
                        let v = &mut self.voices[i];
                        v.occlusion = occlusion.clamp(0.0, 1.0);
                        v.lowpass_hz = lowpass_hz.map(|hz| hz.clamp(200.0, 20000.0));
                        v.apparent_pos = apparent_pos;
                        if let Some(r) = reverb_send {
                            v.reverb_send = r.clamp(0.0, 1.0);
                        }
                    }
                }
                Cmd::ReverbRoom { decay_s, damping, wet_scale } => self.reverb.set_room(decay_s, damping, wet_scale),
            }
        }
    }

    fn garbage_push(&mut self, a: Arc<SoundBuffer>) -> bool {
        match self.garbage.push(a) {
            Ok(()) => true,
            Err(a) => {
                // Ring full: leak rather than free on the audio thread.
                std::mem::forget(a);
                false
            }
        }
    }

    fn stop_voice(&mut self, i: usize, fade_s: f32) {
        let v = &mut self.voices[i];
        if !v.was_mixed && !v.real {
            v.active = false; // silent anyway
            return;
        }
        v.stopping = true;
        v.stop_total = (fade_s * self.sr).max(BLOCK as f32);
        v.stop_left = v.stop_total;
    }

    fn start_voice(&mut self, vid: u32, sound: u32, p: PlayParams) {
        let Some(snd) = self.sounds.get(sound as usize).and_then(|s| s.as_ref()) else { return };
        let frames = snd.frames();
        if frames == 0 {
            return;
        }
        let aud_new = p.gain * (0.5 + p.priority as f32 / 128.0);
        let mut slot = self.voices.iter().position(|v| !v.active);
        if slot.is_none() {
            // pool exhausted: steal the weakest voice if the new one is stronger
            let (mut wi, mut ws) = (0usize, f32::MAX);
            for (i, v) in self.voices.iter().enumerate() {
                if v.score < ws {
                    ws = v.score;
                    wi = i;
                }
            }
            if aud_new > ws {
                slot = Some(wi);
            }
        }
        let Some(i) = slot else { return };
        let sr = self.sr;
        let v = &mut self.voices[i];
        v.reset_dsp();
        v.active = true;
        v.id = vid;
        v.sound = sound;
        v.bus = p.bus;
        v.gain = p.gain.max(0.0);
        v.pitch = p.pitch.clamp(0.01, 16.0);
        v.looped = p.looped;
        v.priority = p.priority;
        v.occlusion = p.occlusion.clamp(0.0, 1.0);
        v.reverb_send = p.reverb_send.clamp(0.0, 1.0);
        v.lowpass_hz = None;
        v.apparent_pos = None;
        v.delay_frames = (p.start_delay_s.max(0.0) * sr).round();
        v.phase = 0.0;
        if p.looped && p.seed != 0 {
            let h = (crate::synth::noise::White::new(p.seed as u64).next_u32() as f64) / 4294967296.0;
            v.phase = h * frames as f64;
        }
        match p.spatial {
            Some(s) => {
                v.spatial = snd.channels == 1;
                v.pos = s.pos;
                v.vel = s.vel;
                v.min_d = s.min_dist;
                v.max_d = s.max_dist;
                v.rolloff = s.rolloff;
            }
            None => v.spatial = false,
        }
        v.score = v.audibility(&self.listener);
    }

    /// One fixed-size block of mixing into `out_block`.
    fn process_block(&mut self) {
        self.apply_commands();
        let n = BLOCK;
        let sr = self.sr;
        // time scale smoothing (~120 ms)
        self.time_scale += (1.0 - (-(n as f32) / (0.12 * sr)).exp()) * (self.time_scale_target - self.time_scale);
        // bus ramps
        let mut bus_prev = [0.0f32; Bus::COUNT];
        for (i, b) in self.buses.iter_mut().enumerate() {
            bus_prev[i] = b.gain;
            if b.ramp_left <= n as f32 {
                b.gain = b.target;
                b.ramp_left = 0.0;
            } else {
                b.gain += (b.target - b.gain) * (n as f32 / b.ramp_left);
                b.ramp_left -= n as f32;
            }
        }
        let duck_bus = |bus: Bus, duck: f32| if matches!(bus, Bus::Music | Bus::Ambience) { duck } else { 1.0 };
        let duck_now = self.duck;

        // rank
        self.order.clear();
        let listener = self.listener;
        let mut virt = 0u32;
        for (i, v) in self.voices.iter_mut().enumerate() {
            if !v.active {
                continue;
            }
            if v.delay_frames >= n as f32 {
                v.real = false;
                v.delay_frames -= n as f32;
                v.score = 0.0;
                virt += 1;
                continue;
            }
            let mut s = v.audibility(&listener);
            if v.was_mixed && !v.stopping {
                s *= 1.25;
            }
            v.score = s;
            self.order.push(i as u16);
        }
        let cap = self.cfg.max_real_voices.max(1);
        if self.order.len() > cap {
            let voices = &self.voices;
            self.order.select_nth_unstable_by(cap - 1, |&a, &b| {
                let (va, vb) = (&voices[a as usize], &voices[b as usize]);
                vb.score.partial_cmp(&va.score).unwrap_or(std::cmp::Ordering::Equal).then(va.id.cmp(&vb.id))
            });
        }
        let n_sel = self.order.len().min(cap);
        for (k, &i) in self.order.iter().enumerate() {
            self.voices[i as usize].real = k < n_sel;
        }

        // clear scratch
        for b in 0..Bus::COUNT {
            self.bus_l[b] = [0.0; BLOCK];
            self.bus_r[b] = [0.0; BLOCK];
        }
        self.wet = [0.0; BLOCK];

        let mut mixed = 0u32;
        let mut active = 0u32;
        for oi in 0..self.order.len() {
            let i = self.order[oi] as usize;
            let (sound_idx, _) = (self.voices[i].sound as usize, 0);
            let Some(snd) = self.sounds[sound_idx].clone_ref() else {
                self.voices[i].active = false;
                continue;
            };
            let v = &mut self.voices[i];
            let src_rate = snd.sample_rate as f32;
            let real = v.real;
            let ts = self.time_scale;
            // fade multiplier for the block target
            let mut fade = 1.0f32;
            let mut finish = false;
            if v.stopping {
                v.stop_left -= n as f32;
                fade = (v.stop_left / v.stop_total).max(0.0);
                if v.stop_left <= 0.0 {
                    finish = true;
                }
            }
            if !real {
                fade = 0.0;
            }
            let tgt = v.compute_targets(&listener, sr, src_rate, ts, fade);
            v.tgt = tgt;
            if real {
                if !v.was_mixed && v.age_blocks > 0 {
                    // promoted from virtual: ramp up from silence
                    let mut z = tgt;
                    z.gl = 0.0;
                    z.gr = 0.0;
                    z.wet = 0.0;
                    v.prev = z;
                    v.has_prev = true;
                }
                active += 1;
            } else if !v.was_mixed {
                // virtual and not mixed
                let rate = tgt.rate;
                if !v.advance_virtual(snd, n, rate) {
                    v.active = false;
                }
                v.age_blocks += 1;
                virt += 1;
                continue;
            } else {
                // demoted: render one last block fading to zero, then go virtual
                if v.has_prev {
                    // prev stays as is; tgt has zero gains
                }
            }
            mixed += 1;
            let b = v.bus.index();
            let bg = self.buses[b].gain;
            let alive = v.render(snd, n, &mut self.bus_l[b], &mut self.bus_r[b], &mut self.wet, bg);
            v.age_blocks += 1;
            v.was_mixed = real;
            if !real {
                virt += 1;
            }
            if !alive || finish {
                v.active = false;
            }
        }
        self.shared.active.store(active, Ordering::Relaxed);
        self.shared.mixed.store(mixed, Ordering::Relaxed);
        self.shared.virtual_.store(virt, Ordering::Relaxed);

        // music renders straight into its bus
        {
            let (ml, mr) = (&mut self.bus_l[Bus::Music.index()], &mut self.bus_r[Bus::Music.index()]);
            self.music.render(self.frame, n, ml, mr, &mut self.wet);
            let st = self.music.stats();
            let sh = &self.shared;
            sh.m_bar.store(st.bar, Ordering::Relaxed);
            sh.m_beat.store(st.beat, Ordering::Relaxed);
            sh.m_phrase.store(st.phrase, Ordering::Relaxed);
            sh.m_tempo_bits.store(st.tempo_bpm.to_bits(), Ordering::Relaxed);
            sh.m_mask.store(st.layer_mask, Ordering::Relaxed);
            sh.m_switch_frame.store(st.layer_switch_frame, Ordering::Relaxed);
            sh.m_bar_frame.store(st.last_bar_frame, Ordering::Relaxed);
            sh.m_intensity_bits.store(st.smoothed_intensity.to_bits(), Ordering::Relaxed);
            sh.m_sting_frame.store(st.last_stinger_frame, Ordering::Relaxed);
        }

        // ducking follower from the weapons bus (pre-fader)
        let mut wpk = 0.0f32;
        for k in 0..n {
            wpk = wpk.max(self.bus_l[Bus::Weapons.index()][k].abs()).max(self.bus_r[Bus::Weapons.index()][k].abs());
        }
        let rel = (-(n as f32) / (0.4 * sr)).exp();
        self.weapons_env = wpk.max(self.weapons_env * rel);
        let e = self.weapons_env;
        let t = ((e - 0.12) / 0.5).clamp(0.0, 1.0);
        let duck_t = 1.0 - 0.38 * t * t * (3.0 - 2.0 * t);
        let ca = if duck_t < self.duck { 1.0 - (-(n as f32) / (0.02 * sr)).exp() } else { 1.0 - (-(n as f32) / (0.25 * sr)).exp() };
        self.duck += ca * (duck_t - self.duck);

        // sum buses -> master buffers
        let mut ml = [0.0f32; BLOCK];
        let mut mr = [0.0f32; BLOCK];
        let master_prev = bus_prev[0];
        let master_now = self.buses[0].gain;
        for b in 0..Bus::COUNT {
            let bus = Bus::ALL[b];
            if b == 0 {
                for k in 0..n {
                    ml[k] += self.bus_l[0][k];
                    mr[k] += self.bus_r[0][k];
                }
                continue;
            }
            let g0 = bus_prev[b] * duck_bus(bus, duck_now);
            let g1 = self.buses[b].gain * duck_bus(bus, self.duck);
            for k in 0..n {
                let g = g0 + (g1 - g0) * ((k + 1) as f32 / n as f32);
                ml[k] += self.bus_l[b][k] * g;
                mr[k] += self.bus_r[b][k] * g;
            }
        }
        // reverb return (inputs were bus-gain scaled at the voice)
        let wet = self.wet;
        self.reverb.process(&wet, &mut ml, &mut mr);
        for k in 0..n {
            let g = master_prev + (master_now - master_prev) * ((k + 1) as f32 / n as f32);
            let (l, r) = self.limiter.tick(ml[k] * g, mr[k] * g);
            self.out_block[k * 2] = l;
            self.out_block[k * 2 + 1] = r;
        }
        self.shared.peak_bits.fetch_max(self.limiter.peak.to_bits(), Ordering::Relaxed);
        self.limiter.peak = 0.0;
        self.shared.clipped.store(self.limiter.clipped, Ordering::Relaxed);
        self.shared.limited.store(self.limiter.limited, Ordering::Relaxed);
        self.frame += n as u64;
        self.shared.frames.store(self.frame, Ordering::Relaxed);
    }

    /// Fill `out` with interleaved stereo (any length; internal processing is in fixed blocks).
    pub fn fill_stereo(&mut self, out: &mut [f32]) {
        let _ftz = FlushDenormals::enable();
        let mut written = 0;
        while written < out.len() {
            if self.out_pos >= BLOCK * 2 {
                self.process_block();
                self.out_pos = 0;
            }
            let take = (BLOCK * 2 - self.out_pos).min(out.len() - written);
            out[written..written + take].copy_from_slice(&self.out_block[self.out_pos..self.out_pos + take]);
            self.out_pos += take;
            written += take;
        }
    }
}

trait CloneRef {
    fn clone_ref(&self) -> Option<&SoundBuffer>;
}
impl CloneRef for Option<Arc<SoundBuffer>> {
    #[inline]
    fn clone_ref(&self) -> Option<&SoundBuffer> {
        self.as_deref()
    }
}

/// Flush-to-zero / denormals-are-zero for the duration of the guard. Decaying filter and reverb
/// tails otherwise fall into the subnormal range, where x86 arithmetic is 50-100x slower, which
/// would make the callback time explode precisely when the mix goes quiet.
struct FlushDenormals {
    #[cfg(target_arch = "x86_64")]
    old: u32,
}

impl FlushDenormals {
    #[inline]
    fn enable() -> Self {
        // SAFETY: reading/writing MXCSR only changes floating-point rounding/denormal behaviour of the
        // current thread; it is restored on drop.
        #[cfg(target_arch = "x86_64")]
        #[allow(deprecated)]
        unsafe {
            use std::arch::x86_64::{_mm_getcsr, _mm_setcsr};
            let old = _mm_getcsr();
            _mm_setcsr(old | 0x8040);
            FlushDenormals { old }
        }
        #[cfg(not(target_arch = "x86_64"))]
        FlushDenormals {}
    }
}

impl Drop for FlushDenormals {
    #[inline]
    fn drop(&mut self) {
        #[cfg(target_arch = "x86_64")]
        #[allow(deprecated)]
        unsafe {
            std::arch::x86_64::_mm_setcsr(self.old);
        }
    }
}
