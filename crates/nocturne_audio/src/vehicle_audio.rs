//! Sample-based multi-band vehicle audio engine: WAV/neural loop stems, RPM pitch tracking and
//! equal-power crossfade, load-dependent engine tone, wet spray, tire screech, suspension thumps,
//! foley one-shots (doors and air brake), first-person cabin filtering plus Doppler pitch helper.
//!
//! Every hot-path operation is allocation-free and NaN/Inf safe. A deterministic procedural
//! `synthetic_fallback` bank makes the player fully usable offline without any asset files.

use crate::wav::parse_wav;
use glam::Vec3;
use nocturne_core::Rng;
use std::f32::consts::{PI, TAU};
use std::path::Path;

const TWO_PI: f32 = TAU;
const FALLBACK_SR: u32 = 48_000;
const CABIN_CUTOFF_HZ: f32 = 1_300.0;

/// Interleaved PCM audio clip (mono or stereo `f32`) with safe fractional-phase sampling.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioClip {
    /// Interleaved samples in `-1..=1` (or normalized stems).
    pub samples: Vec<f32>,
    /// Channel count (`1` = mono, `2` = stereo).
    pub channels: u16,
    /// Native sample rate in Hz.
    pub sample_rate: u32,
}

impl AudioClip {
    /// Build a mono clip from samples at `sample_rate`.
    pub fn from_samples(samples: Vec<f32>, sample_rate: u32) -> Self {
        Self::from_interleaved(samples, 1, sample_rate)
    }

    /// Build a mono or stereo clip from interleaved samples.
    pub fn from_interleaved(samples: Vec<f32>, channels: u16, sample_rate: u32) -> Self {
        let channels = if channels == 2 { 2 } else { 1 };
        let sample_rate = if (8_000..=192_000).contains(&sample_rate) { sample_rate } else { FALLBACK_SR };
        let mut samples = samples;
        let frames = samples.len() / channels as usize;
        samples.truncate(frames * channels as usize);
        for s in &mut samples {
            if !s.is_finite() {
                *s = 0.0;
            } else {
                *s = s.clamp(-8.0, 8.0);
            }
        }
        Self { samples, channels, sample_rate }
    }

    /// Decode WAV bytes (PCM 8/16/24/32 or float32, mono/stereo) into an [`AudioClip`].
    pub fn from_wav_bytes(bytes: &[u8]) -> Result<Self, String> {
        let data = parse_wav(bytes).map_err(|e| format!("wav decode failed: {e}"))?;
        if data.samples.is_empty() {
            return Err("wav contains no samples".to_string());
        }
        Ok(Self::from_interleaved(data.samples, data.channels, data.sample_rate))
    }

    /// Load a WAV file from disk into an [`AudioClip`].
    pub fn from_wav_file<P: AsRef<Path>>(path: P) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("wav read failed: {e}"))?;
        Self::from_wav_bytes(&bytes)
    }

    /// Number of sample frames (independent of channel count).
    pub fn frame_count(&self) -> usize {
        if self.channels == 0 {
            0
        } else {
            self.samples.len() / self.channels as usize
        }
    }

    /// Playback duration in seconds.
    pub fn duration_s(&self) -> f32 {
        if self.sample_rate == 0 {
            0.0
        } else {
            self.frame_count() as f32 / self.sample_rate as f32
        }
    }

    /// True when the clip has no frames.
    pub fn is_empty(&self) -> bool {
        self.frame_count() == 0
    }

    /// Return a copy band-limit resampled to `sample_rate` (uses the crate's Kaiser-sinc resampler).
    pub fn resampled_to(&self, sample_rate: u32) -> Self {
        if sample_rate == 0 || self.sample_rate == sample_rate || self.is_empty() {
            return self.clone();
        }
        let ch = self.channels.max(1) as usize;
        let out = crate::resample::resample(&self.samples, ch, self.sample_rate, sample_rate);
        Self::from_interleaved(out, self.channels, sample_rate)
    }

    #[inline]
    fn raw_at(&self, frame: isize, ch: usize, wrap: bool) -> f32 {
        let n = self.frame_count();
        if n == 0 {
            return 0.0;
        }
        let idx = if wrap {
            frame.rem_euclid(n as isize) as usize
        } else if frame < 0 || frame >= n as isize {
            return 0.0;
        } else {
            frame as usize
        };
        let c = ch.min(self.channels.max(1) as usize - 1);
        self.samples[idx * self.channels.max(1) as usize + c]
    }

    #[inline]
    fn interpolate(&self, phase: f32, ch: usize, wrap: bool) -> f32 {
        let n = self.frame_count();
        if n == 0 || !phase.is_finite() {
            return 0.0;
        }
        let base = phase.floor();
        let frac = phase - base;
        let i = base as isize;
        let p0 = self.raw_at(i - 1, ch, wrap);
        let p1 = self.raw_at(i, ch, wrap);
        let p2 = self.raw_at(i + 1, ch, wrap);
        let p3 = self.raw_at(i + 2, ch, wrap);
        // Catmull-Rom cubic Hermite interpolation.
        let a = -0.5 * p0 + 1.5 * p1 - 1.5 * p2 + 0.5 * p3;
        let b = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
        let c = -0.5 * p0 + 0.5 * p2;
        let out = ((a * frac + b) * frac + c) * frac + p1;
        if out.is_finite() {
            out
        } else {
            0.0
        }
    }

    /// Sample a looping clip at fractional frame position `phase` (wraps seamlessly). Returns a
    /// stereo pair with mono clips duplicated to both channels. Non-finite phase returns silence.
    pub fn sample_loop(&self, phase: f32) -> (f32, f32) {
        let n = self.frame_count();
        if n == 0 || !phase.is_finite() {
            return (0.0, 0.0);
        }
        let wrapped = phase.rem_euclid(n as f32);
        if self.channels >= 2 {
            (self.interpolate(wrapped, 0, true), self.interpolate(wrapped, 1, true))
        } else {
            let s = self.interpolate(wrapped, 0, true);
            (s, s)
        }
    }

    /// Sample a one-shot clip at fractional frame position `phase`. Silence outside the clip.
    pub fn sample_oneshot(&self, phase: f32) -> (f32, f32) {
        let n = self.frame_count();
        if n == 0 || !phase.is_finite() || phase < 0.0 || phase >= n as f32 {
            return (0.0, 0.0);
        }
        if self.channels >= 2 {
            (self.interpolate(phase, 0, false), self.interpolate(phase, 1, false))
        } else {
            let s = self.interpolate(phase, 0, false);
            (s, s)
        }
    }
}

/// Multi-band vehicle stem bank (all clips optional so the player degrades gracefully).
#[derive(Clone, Debug)]
pub struct VehicleAudioBank {
    pub engine_low_loop: Option<AudioClip>,
    pub engine_high_loop: Option<AudioClip>,
    pub wet_spray_loop: Option<AudioClip>,
    pub tire_screech_loop: Option<AudioClip>,
    pub cabin_rain_loop: Option<AudioClip>,
    pub door_open_oneshot: Option<AudioClip>,
    pub door_close_oneshot: Option<AudioClip>,
    pub air_brake_oneshot: Option<AudioClip>,
    /// Engine idle RPM represented by `rpm_norm = 0`.
    pub idle_rpm: f32,
    /// Engine redline RPM represented by `rpm_norm = 1`.
    pub redline_rpm: f32,
    /// Low-band loop playback rate range across `rpm_norm` (min, max).
    pub low_pitch_range: [f32; 2],
    /// High-band loop playback rate range across `rpm_norm` (min, max).
    pub high_pitch_range: [f32; 2],
    /// RPM-normalized crossfade center between low and high engine bands.
    pub crossfade_center_rpm_norm: f32,
}

impl VehicleAudioBank {
    /// Empty bank with neutral pitch/RPM defaults (player outputs silence if clips are absent).
    pub fn empty() -> Self {
        Self {
            engine_low_loop: None,
            engine_high_loop: None,
            wet_spray_loop: None,
            tire_screech_loop: None,
            cabin_rain_loop: None,
            door_open_oneshot: None,
            door_close_oneshot: None,
            air_brake_oneshot: None,
            idle_rpm: 800.0,
            redline_rpm: 7_500.0,
            low_pitch_range: [0.55, 1.75],
            high_pitch_range: [0.9, 2.35],
            crossfade_center_rpm_norm: 0.55,
        }
    }

    /// Deterministic procedural fallback stems so offline tests and devices without assets still
    /// get a complete multi-band vehicle soundscape.
    pub fn synthetic_fallback(seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let sr = FALLBACK_SR;
        let low = make_engine_loop(sr, sr as usize / 2, 55.0, &[
            (1.0, 0.55),
            (2.0, 0.34),
            (3.0, 0.21),
            (4.0, 0.14),
            (5.0, 0.10),
            (7.0, 0.06),
        ], &mut rng);
        let high = make_engine_loop(sr, (sr as f32 * 0.4) as usize, 140.0, &[
            (1.0, 0.38),
            (2.0, 0.30),
            (3.0, 0.22),
            (4.0, 0.16),
            (5.0, 0.12),
            (6.0, 0.09),
            (8.0, 0.06),
        ], &mut rng);
        let spray = make_periodic_noise_stereo(sr, sr as usize / 2, 16, 7_000.0, 0.55, &mut rng);
        let screech = make_screech_loop(sr, (sr as f32 * 0.4) as usize, &mut rng);
        let rain = make_rain_loop(sr, sr as usize / 2, &mut rng);
        let door_open = make_door_open(sr, (sr as f32 * 0.34) as usize, &mut rng);
        let door_close = make_door_close(sr, (sr as f32 * 0.28) as usize, &mut rng);
        let air_brake = make_air_brake(sr, (sr as f32 * 0.60) as usize, &mut rng);
        Self {
            engine_low_loop: Some(AudioClip::from_interleaved(low, 1, sr)),
            engine_high_loop: Some(AudioClip::from_interleaved(high, 1, sr)),
            wet_spray_loop: Some(AudioClip::from_interleaved(spray, 2, sr)),
            tire_screech_loop: Some(AudioClip::from_interleaved(screech, 2, sr)),
            cabin_rain_loop: Some(AudioClip::from_interleaved(rain, 2, sr)),
            door_open_oneshot: Some(AudioClip::from_interleaved(door_open, 1, sr)),
            door_close_oneshot: Some(AudioClip::from_interleaved(door_close, 1, sr)),
            air_brake_oneshot: Some(AudioClip::from_interleaved(air_brake, 1, sr)),
            idle_rpm: 800.0,
            redline_rpm: 7_500.0,
            low_pitch_range: [0.55, 1.75],
            high_pitch_range: [0.90, 2.35],
            crossfade_center_rpm_norm: 0.55,
        }
    }
}

impl Default for VehicleAudioBank {
    fn default() -> Self {
        Self::empty()
    }
}

fn normalize_loop(samples: &mut [f32], peak: f32) {
    let mut m = 0.0f32;
    for &s in samples.iter() {
        if s.is_finite() {
            m = m.max(s.abs());
        }
    }
    if m < 1e-5 {
        return;
    }
    let g = peak / m;
    for s in samples.iter_mut() {
        *s = if s.is_finite() { (*s * g).clamp(-peak, peak) } else { 0.0 };
    }
}

fn make_engine_loop(sr: u32, frames: usize, fundamental_hz: f32, partials: &[(f32, f32)], rng: &mut Rng) -> Vec<f32> {
    let frames = frames.max(64);
    let duration = frames as f32 / sr.max(1) as f32;
    let base = 1.0 / duration;
    let k0 = (fundamental_hz / base).round().max(1.0);
    let mut phases = Vec::with_capacity(partials.len());
    for _ in 0..partials.len() {
        phases.push(rng.range(0.0, TWO_PI));
    }
    let am_phase = rng.range(0.0, TWO_PI);
    let mut out = vec![0.0f32; frames];
    for i in 0..frames {
        let u = i as f32 / frames as f32;
        let mut s = 0.0f32;
        for ((mult, amp), ph) in partials.iter().zip(phases.iter()) {
            let cycles = k0 * *mult;
            s += amp * (TWO_PI * cycles * u + *ph).sin();
        }
        let am = 0.86 + 0.14 * (TWO_PI * (k0 * 0.5).max(1.0) * u + am_phase).sin();
        out[i] = s * am;
    }
    normalize_loop(&mut out, 0.72);
    out
}

fn make_periodic_noise_mono(sr: u32, frames: usize, harmonics: usize, max_hz: f32, rng: &mut Rng) -> Vec<f32> {
    let duration = frames as f32 / sr.max(1) as f32;
    let base = 1.0 / duration;
    let max_bin = ((max_hz / base).round() as usize).max(2).min(frames / 2 - 1);
    let mut terms = Vec::with_capacity(harmonics);
    for h in 0..harmonics.max(1) {
        let t = (h as f32 + 0.5) / harmonics.max(1) as f32;
        let k = ((t * t) * max_bin as f32).round().max(1.0);
        let amp = rng.range(0.4, 1.0) / (1.0 + k / (max_bin as f32 * 0.55));
        let ph = rng.range(0.0, TWO_PI);
        terms.push((k, amp, ph));
    }
    let mut out = vec![0.0f32; frames];
    for i in 0..frames {
        let u = i as f32 / frames as f32;
        let mut s = 0.0f32;
        for &(k, amp, ph) in &terms {
            s += amp * (TWO_PI * k * u + ph).sin();
        }
        out[i] = s;
    }
    normalize_loop(&mut out, 0.6);
    out
}

fn make_periodic_noise_stereo(sr: u32, frames: usize, harmonics: usize, max_hz: f32, peak: f32, rng: &mut Rng) -> Vec<f32> {
    let mut l = make_periodic_noise_mono(sr, frames, harmonics, max_hz, rng);
    let mut r = make_periodic_noise_mono(sr, frames, harmonics, max_hz, rng);
    let mut m = 0.0f32;
    for i in 0..frames.min(l.len()).min(r.len()) {
        m = m.max(l[i].abs()).max(r[i].abs());
    }
    if m > 1e-5 {
        let g = peak / m;
        for v in l.iter_mut().chain(r.iter_mut()) {
            *v = (*v * g).clamp(-peak, peak);
        }
    }
    let mut out = vec![0.0f32; frames * 2];
    for i in 0..frames {
        out[i * 2] = l[i];
        out[i * 2 + 1] = r[i];
    }
    out
}

fn make_screech_loop(sr: u32, frames: usize, rng: &mut Rng) -> Vec<f32> {
    let duration = frames as f32 / sr.max(1) as f32;
    let base = 1.0 / duration;
    let bins = [520.0f32, 760.0, 1_020.0, 1_380.0, 1_850.0, 2_450.0, 3_150.0];
    let mut terms = Vec::new();
    for (i, f) in bins.iter().enumerate() {
        let k = (f / base).round().max(1.0);
        let amp = 0.55 / (1.0 + i as f32 * 0.35);
        let ph = rng.range(0.0, TWO_PI);
        terms.push((k, amp, ph));
    }
    let mut l = vec![0.0f32; frames];
    let mut r = vec![0.0f32; frames];
    let wob_l = rng.range(0.0, TWO_PI);
    let wob_r = rng.range(0.0, TWO_PI);
    for i in 0..frames {
        let u = i as f32 / frames as f32;
        let mut sl = 0.0f32;
        let mut sr_v = 0.0f32;
        for &(k, amp, ph) in &terms {
            sl += amp * (TWO_PI * k * u + ph + 0.35 * (TWO_PI * 3.0 * u + wob_l).sin()).sin();
            sr_v += amp * (TWO_PI * k * u + ph * 1.07 + 0.35 * (TWO_PI * 3.0 * u + wob_r).sin()).sin();
        }
        l[i] = sl;
        r[i] = sr_v;
    }
    let mut m = 0.0f32;
    for i in 0..frames {
        m = m.max(l[i].abs()).max(r[i].abs());
    }
    if m > 1e-5 {
        let g = 0.62 / m;
        for i in 0..frames {
            l[i] = (l[i] * g).clamp(-0.62, 0.62);
            r[i] = (r[i] * g).clamp(-0.62, 0.62);
        }
    }
    let mut out = vec![0.0f32; frames * 2];
    for i in 0..frames {
        out[i * 2] = l[i];
        out[i * 2 + 1] = r[i];
    }
    out
}

fn make_rain_loop(sr: u32, frames: usize, rng: &mut Rng) -> Vec<f32> {
    make_periodic_noise_stereo(sr, frames, 20, 4_200.0, 0.5, rng)
}

fn make_door_open(sr: u32, frames: usize, rng: &mut Rng) -> Vec<f32> {
    let frames = frames.max(64);
    let inv_sr = 1.0 / sr.max(1) as f32;
    let mut out = vec![0.0f32; frames];
    let click_env = 0.018f32.max(1.0 / sr as f32 * 4.0);
    let mut lp = 0.0f32;
    for i in 0..frames {
        let t = i as f32 * inv_sr;
        let noise = rng.range(-1.0, 1.0);
        lp += (noise - lp) * 0.35;
        let click = lp * (-t / click_env).exp() * 0.9;
        let creak_f = 340.0 - 70.0 * (t / 0.3).clamp(0.0, 1.0);
        let creak_env = (t / 0.02).clamp(0.0, 1.0) * (-t * 5.5).exp();
        let creak = (TWO_PI * creak_f * t + 0.4 * (TWO_PI * 23.0 * t).sin()).sin() * creak_env * 0.35;
        let rattle = (TWO_PI * 145.0 * t).sin() * creak_env * 0.18;
        out[i] = click + creak + rattle;
    }
    normalize_loop(&mut out, 0.68);
    out
}

fn make_door_close(sr: u32, frames: usize, rng: &mut Rng) -> Vec<f32> {
    let frames = frames.max(64);
    let inv_sr = 1.0 / sr.max(1) as f32;
    let mut out = vec![0.0f32; frames];
    let mut lp = 0.0f32;
    for i in 0..frames {
        let t = i as f32 * inv_sr;
        let noise = rng.range(-1.0, 1.0);
        lp += (noise - lp) * 0.18;
        let thunk = (TWO_PI * (82.0 - 20.0 * (t * 4.0).clamp(0.0, 1.0)) * t).sin()
            * (-t * 12.0).exp()
            * 0.85;
        let latch = (noise * 0.8 + lp) * (-t * 55.0).exp() * 0.75;
        let body = lp * (-t * 8.0).exp() * 0.35;
        out[i] = thunk + latch + body;
    }
    normalize_loop(&mut out, 0.72);
    out
}

fn make_air_brake(sr: u32, frames: usize, rng: &mut Rng) -> Vec<f32> {
    let frames = frames.max(64);
    let inv_sr = 1.0 / sr.max(1) as f32;
    let mut out = vec![0.0f32; frames];
    let mut lp = 0.0f32;
    for i in 0..frames {
        let t = i as f32 * inv_sr;
        let noise = rng.range(-1.0, 1.0);
        lp += (noise - lp) * 0.12;
        let hiss = (noise - lp * 0.6) * 0.55;
        let env = (t / 0.008).clamp(0.0, 1.0) * (-t * 4.6).exp();
        let tail = (TWO_PI * 96.0 * t).sin() * (-t * 9.0).exp() * 0.18;
        out[i] = hiss * env + tail * env;
    }
    normalize_loop(&mut out, 0.62);
    out
}

/// Per-block vehicle audio state handed to [`VehicleAudioPlayer::render_block`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleAudioFrame {
    /// Engine speed normalized between idle (`0`) and redline (`1`), clamped in the player.
    pub rpm_norm: f32,
    /// Smoothed throttle load in `0..=1`.
    pub throttle_load: f32,
    /// Current gear code (`-1` reverse, `0` neutral, `1..=6`).
    pub gear: i32,
    /// Speed over ground in m/s (drives wet spray pitch/level).
    pub speed_mps: f32,
    /// Tire slip/skid intensity in `0..=1`.
    pub skid_intensity: f32,
    /// Surface wetness in `0..=1`.
    pub wetness: f32,
    /// Suspension compression/landing impact speed (m/s, `0` = none).
    pub suspension_impact: f32,
    /// True when the listener is inside the cabin (warm low-pass, bass warmth, rain loop).
    pub in_cabin: bool,
    /// Doppler pitch multiplier (default `1.0`), usually from [`compute_doppler_pitch`].
    pub doppler_pitch: f32,
    /// Trigger the door-open foley one-shot.
    pub trigger_door_open: bool,
    /// Trigger the door-close foley one-shot.
    pub trigger_door_close: bool,
    /// Trigger the air-brake hiss one-shot.
    pub trigger_air_brake: bool,
}

impl Default for VehicleAudioFrame {
    fn default() -> Self {
        Self {
            rpm_norm: 0.0,
            throttle_load: 0.0,
            gear: 1,
            speed_mps: 0.0,
            skid_intensity: 0.0,
            wetness: 0.0,
            suspension_impact: 0.0,
            in_cabin: false,
            doppler_pitch: 1.0,
            trigger_door_open: false,
            trigger_door_close: false,
            trigger_air_brake: false,
        }
    }
}

/// Doppler frequency multiplier for a moving source and listener (clamped `0.55..=1.65`).
pub fn compute_doppler_pitch(l: Vec3, listener_vel: Vec3, s: Vec3, source_vel: Vec3, speed_of_sound: f32) -> f32 {
    let c = if speed_of_sound.is_finite() && speed_of_sound > 1.0 {
        speed_of_sound
    } else {
        343.0
    };
    if !l.is_finite() || !s.is_finite() {
        return 1.0;
    }
    let to_listener = l - s;
    let dist_sq = to_listener.length_squared();
    if !dist_sq.is_finite() || dist_sq < 1e-8 {
        return 1.0;
    }
    let n = to_listener / dist_sq.sqrt();
    let lv = if listener_vel.is_finite() { listener_vel } else { Vec3::ZERO };
    let sv = if source_vel.is_finite() { source_vel } else { Vec3::ZERO };
    let vl = lv.clamp_length_max(c * 0.9).dot(n);
    let vs = sv.clamp_length_max(c * 0.9).dot(n);
    let num = c - vl;
    let den = c - vs;
    if !num.is_finite() || !den.is_finite() || den.abs() < 1e-4 {
        return 1.0;
    }
    let ratio = num / den;
    if ratio.is_finite() {
        ratio.clamp(0.55, 1.65)
    } else {
        1.0
    }
}

#[inline]
fn soft_clip(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    (x * 1.15).tanh() * 0.94
}

#[inline]
fn one_pole_coeff(cutoff_hz: f32, sr: f32) -> f32 {
    let c = cutoff_hz.clamp(10.0, sr * 0.45);
    1.0 - (-TWO_PI * c / sr).exp()
}

/// Real-time multi-band vehicle audio renderer (allocation-free in [`Self::render_block`]).
pub struct VehicleAudioPlayer {
    sample_rate: u32,
    bank: VehicleAudioBank,
    rng: Rng,
    low_phase: f32,
    high_phase: f32,
    spray_phase: f32,
    screech_phase: f32,
    rain_phase: f32,
    door_open_phase: f32,
    door_close_phase: f32,
    air_brake_phase: f32,
    door_open_active: bool,
    door_close_active: bool,
    air_brake_active: bool,
    prev_door_open: bool,
    prev_door_close: bool,
    prev_air_brake: bool,
    engine_lp_l: f32,
    engine_lp_r: f32,
    engine_presence_l: f32,
    engine_presence_r: f32,
    cabin_lp1_l: f32,
    cabin_lp1_r: f32,
    cabin_lp2_l: f32,
    cabin_lp2_r: f32,
    cabin_bass_l: f32,
    cabin_bass_r: f32,
    spray_lp_l: f32,
    spray_lp_r: f32,
    screech_lp_l: f32,
    screech_lp_r: f32,
    rain_lp_l: f32,
    rain_lp_r: f32,
    thump_env: f32,
    thump_phase: f32,
    thump_noise_lp: f32,
    prev_impact: f32,
    load_smooth: f32,
    cabin_mix: f32,
}

impl VehicleAudioPlayer {
    /// Create a player for `bank` rendering at `sample_rate` Hz with deterministic seed.
    pub fn new(mut bank: VehicleAudioBank, sample_rate: u32, seed: u64) -> Self {
        let sample_rate = if (8_000..=192_000).contains(&sample_rate) { sample_rate } else { FALLBACK_SR };
        for clip in [
            &mut bank.engine_low_loop,
            &mut bank.engine_high_loop,
            &mut bank.wet_spray_loop,
            &mut bank.tire_screech_loop,
            &mut bank.cabin_rain_loop,
            &mut bank.door_open_oneshot,
            &mut bank.door_close_oneshot,
            &mut bank.air_brake_oneshot,
        ] {
            if let Some(c) = clip.as_mut() {
                if c.sample_rate != sample_rate && !c.is_empty() && c.sample_rate > 0 {
                    let ch = c.channels.max(1) as usize;
                    let out = crate::resample::resample(&c.samples, ch, c.sample_rate, sample_rate);
                    c.samples = out;
                    c.sample_rate = sample_rate;
                } else {
                    c.sample_rate = sample_rate;
                }
                for s in &mut c.samples {
                    if !s.is_finite() {
                        *s = 0.0;
                    } else {
                        *s = s.clamp(-8.0, 8.0);
                    }
                }
            }
        }
        Self {
            sample_rate,
            bank,
            rng: Rng::new(seed),
            low_phase: 0.0,
            high_phase: 0.0,
            spray_phase: 0.0,
            screech_phase: 0.0,
            rain_phase: 0.0,
            door_open_phase: 0.0,
            door_close_phase: 0.0,
            air_brake_phase: 0.0,
            door_open_active: false,
            door_close_active: false,
            air_brake_active: false,
            prev_door_open: false,
            prev_door_close: false,
            prev_air_brake: false,
            engine_lp_l: 0.0,
            engine_lp_r: 0.0,
            engine_presence_l: 0.0,
            engine_presence_r: 0.0,
            cabin_lp1_l: 0.0,
            cabin_lp1_r: 0.0,
            cabin_lp2_l: 0.0,
            cabin_lp2_r: 0.0,
            cabin_bass_l: 0.0,
            cabin_bass_r: 0.0,
            spray_lp_l: 0.0,
            spray_lp_r: 0.0,
            screech_lp_l: 0.0,
            screech_lp_r: 0.0,
            rain_lp_l: 0.0,
            rain_lp_r: 0.0,
            thump_env: 0.0,
            thump_phase: 0.0,
            thump_noise_lp: 0.0,
            prev_impact: 0.0,
            load_smooth: 0.0,
            cabin_mix: 0.0,
        }
    }

    /// Sample rate this player renders at (Hz).
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Normalized frame returned by the player so callers can throttle `render_block` block size.
    pub fn phase_frame_count(&self) -> usize {
        self.sample_rate as usize / 60
    }

    #[inline]
    fn advance_phase(phase: &mut f32, inc: f32, len: usize) {
        if len == 0 || !inc.is_finite() || !phase.is_finite() {
            *phase = 0.0;
            return;
        }
        *phase += inc.max(0.0);
        let l = len as f32;
        if *phase >= l {
            *phase %= l;
        }
    }

    /// Render `out_stereo` (interleaved L/R samples) from one vehicle audio frame. No heap
    /// allocations occur in this hot path.
    pub fn render_block(&mut self, frame: &VehicleAudioFrame, out_stereo: &mut [f32]) {
        let frames = out_stereo.len() / 2;
        if frames == 0 {
            if out_stereo.len() == 1 {
                out_stereo[0] = 0.0;
            }
            return;
        }
        let sr = self.sample_rate as f32;
        let u = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        let rpm_norm = u(frame.rpm_norm);
        let load_target = u(frame.throttle_load);
        let speed_mps = if frame.speed_mps.is_finite() { frame.speed_mps.abs().clamp(0.0, 150.0) } else { 0.0 };
        let skid = u(frame.skid_intensity);
        let wetness = u(frame.wetness);
        let impact = if frame.suspension_impact.is_finite() {
            frame.suspension_impact.clamp(0.0, 100.0)
        } else {
            0.0
        };
        let doppler = if frame.doppler_pitch.is_finite() {
            frame.doppler_pitch.clamp(0.55, 1.65)
        } else {
            1.0
        };

        // Smooth slow control parameters over the block.
        let block_dt = frames as f32 / sr;
        let ctrl_k = 1.0 - (-block_dt * 12.0).exp();
        self.load_smooth += (load_target - self.load_smooth) * ctrl_k;
        if !self.load_smooth.is_finite() {
            self.load_smooth = load_target;
        }
        let load = self.load_smooth;
        let cabin_target = if frame.in_cabin { 1.0 } else { 0.0 };
        self.cabin_mix += (cabin_target - self.cabin_mix) * (1.0 - (-block_dt * 35.0).exp());
        if !self.cabin_mix.is_finite() {
            self.cabin_mix = cabin_target;
        }
        let cabin = self.cabin_mix.clamp(0.0, 1.0);

        let center = if self.bank.crossfade_center_rpm_norm.is_finite() {
            self.bank.crossfade_center_rpm_norm.clamp(0.05, 0.95)
        } else {
            0.55
        };
        let rpm_eff = (rpm_norm * doppler).clamp(0.0, 1.2);
        let xf_width = 0.26;
        let xf = ((rpm_eff - (center - xf_width * 0.5)) / xf_width).clamp(0.0, 1.0);
        let low_gain = (xf * PI * 0.5).cos() * 0.52;
        let high_gain = (xf * PI * 0.5).sin() * 0.46;
        if !(low_gain.is_finite() && high_gain.is_finite()) {
            return;
        }

        let low_range = sanitize_range(self.bank.low_pitch_range, [0.55, 1.75]);
        let high_range = sanitize_range(self.bank.high_pitch_range, [0.9, 2.35]);
        let low_rate = ((low_range[0] + (low_range[1] - low_range[0]) * rpm_norm) * doppler).clamp(0.2, 4.0);
        let high_rate = ((high_range[0] + (high_range[1] - high_range[0]) * rpm_norm) * doppler).clamp(0.2, 4.0);
        let speed_factor = (speed_mps / 30.0).clamp(0.0, 1.0);
        let spray_rate = (0.55 + 0.85 * speed_factor) * doppler;
        let spray_gain = wetness * speed_factor.sqrt() * 0.24 * (1.0 - 0.45 * cabin);
        let screech_rate = (0.72 + 0.55 * speed_factor) * doppler;
        let screech_gain = skid * 0.42 * (1.0 - 0.35 * cabin);
        let rain_gain = cabin * wetness * 0.16;
        let engine_cutoff = 420.0 + 3_900.0 * load;
        let engine_lp_coeff = one_pole_coeff(engine_cutoff, sr);
        let presence_coeff = one_pole_coeff(240.0, sr);
        let presence_gain = 0.12 + 0.48 * load;
        let spray_lp_coeff = one_pole_coeff(3_400.0, sr);
        let screech_lp_coeff = one_pole_coeff(4_200.0, sr);
        let rain_lp_coeff = one_pole_coeff(2_800.0, sr);
        let cabin_lp_coeff = one_pole_coeff(CABIN_CUTOFF_HZ, sr);
        let cabin_bass_coeff = one_pole_coeff(170.0, sr);
        let thump_decay = (-1.0 / (0.14 * sr)).exp();

        // Trigger one-shots on rising edges so a held flag does not retrigger every block.
        if frame.trigger_door_open && !self.prev_door_open {
            self.door_open_active = true;
            self.door_open_phase = 0.0;
        }
        if frame.trigger_door_close && !self.prev_door_close {
            self.door_close_active = true;
            self.door_close_phase = 0.0;
        }
        if frame.trigger_air_brake && !self.prev_air_brake {
            self.air_brake_active = true;
            self.air_brake_phase = 0.0;
        }
        self.prev_door_open = frame.trigger_door_open;
        self.prev_door_close = frame.trigger_door_close;
        self.prev_air_brake = frame.trigger_air_brake;

        let impact_threshold = 0.18;
        if impact > impact_threshold && impact > self.prev_impact * 1.08 + 0.01 {
            let strength = ((impact - self.prev_impact) / 6.0).clamp(0.18, 1.0);
            self.thump_env = self.thump_env.max(strength * 0.72);
            self.thump_phase = 0.0;
        }
        self.prev_impact = impact;

        let low_len = self.bank.engine_low_loop.as_ref().map_or(0, |c| c.frame_count());
        let high_len = self.bank.engine_high_loop.as_ref().map_or(0, |c| c.frame_count());
        let spray_len = self.bank.wet_spray_loop.as_ref().map_or(0, |c| c.frame_count());
        let screech_len = self.bank.tire_screech_loop.as_ref().map_or(0, |c| c.frame_count());
        let rain_len = self.bank.cabin_rain_loop.as_ref().map_or(0, |c| c.frame_count());
        let door_open_len = self.bank.door_open_oneshot.as_ref().map_or(0, |c| c.frame_count());
        let door_close_len = self.bank.door_close_oneshot.as_ref().map_or(0, |c| c.frame_count());
        let air_brake_len = self.bank.air_brake_oneshot.as_ref().map_or(0, |c| c.frame_count());

        for i in 0..frames {
            let mut engine_l = 0.0f32;
            let mut engine_r = 0.0f32;
            if let Some(clip) = self.bank.engine_low_loop.as_ref() {
                let (sl, sr_s) = clip.sample_loop(self.low_phase);
                engine_l += sl * low_gain;
                engine_r += sr_s * low_gain;
            }
            if let Some(clip) = self.bank.engine_high_loop.as_ref() {
                let (sl, sr_s) = clip.sample_loop(self.high_phase);
                engine_l += sl * high_gain;
                engine_r += sr_s * high_gain;
            }
            Self::advance_phase(&mut self.low_phase, low_rate, low_len);
            Self::advance_phase(&mut self.high_phase, high_rate, high_len);

            self.engine_lp_l += (engine_l - self.engine_lp_l) * engine_lp_coeff;
            self.engine_lp_r += (engine_r - self.engine_lp_r) * engine_lp_coeff;
            self.engine_presence_l += (engine_l - self.engine_presence_l) * presence_coeff;
            self.engine_presence_r += (engine_r - self.engine_presence_r) * presence_coeff;
            let mut mix_l = self.engine_lp_l + (engine_l - self.engine_presence_l) * presence_gain;
            let mut mix_r = self.engine_lp_r + (engine_r - self.engine_presence_r) * presence_gain;

            let mut spray_l = 0.0f32;
            let mut spray_r = 0.0f32;
            if spray_gain > 1e-5 {
                if let Some(clip) = self.bank.wet_spray_loop.as_ref() {
                    let (sl, sr_s) = clip.sample_loop(self.spray_phase);
                    spray_l = sl;
                    spray_r = sr_s;
                }
            }
            self.spray_lp_l += (spray_l - self.spray_lp_l) * spray_lp_coeff;
            self.spray_lp_r += (spray_r - self.spray_lp_r) * spray_lp_coeff;
            mix_l += self.spray_lp_l * spray_gain;
            mix_r += self.spray_lp_r * spray_gain;
            Self::advance_phase(&mut self.spray_phase, spray_rate, spray_len);

            let mut screech_l = 0.0f32;
            let mut screech_r = 0.0f32;
            if screech_gain > 1e-5 {
                if let Some(clip) = self.bank.tire_screech_loop.as_ref() {
                    let (sl, sr_s) = clip.sample_loop(self.screech_phase);
                    screech_l = sl;
                    screech_r = sr_s;
                }
            }
            self.screech_lp_l += (screech_l - self.screech_lp_l) * screech_lp_coeff;
            self.screech_lp_r += (screech_r - self.screech_lp_r) * screech_lp_coeff;
            mix_l += self.screech_lp_l * screech_gain;
            mix_r += self.screech_lp_r * screech_gain;
            Self::advance_phase(&mut self.screech_phase, screech_rate, screech_len);

            if rain_gain > 1e-5 || cabin > 1e-4 {
                let (sl, sr_s) = if let Some(clip) = self.bank.cabin_rain_loop.as_ref() {
                    clip.sample_loop(self.rain_phase)
                } else {
                    (0.0, 0.0)
                };
                self.rain_lp_l += (sl - self.rain_lp_l) * rain_lp_coeff;
                self.rain_lp_r += (sr_s - self.rain_lp_r) * rain_lp_coeff;
                mix_l += self.rain_lp_l * rain_gain;
                mix_r += self.rain_lp_r * rain_gain;
                Self::advance_phase(&mut self.rain_phase, doppler, rain_len);
            }

            // Suspension thump: damped low sine plus deterministic noise transient.
            if self.thump_env > 1e-4 {
                let n = self.rng.range(-1.0, 1.0);
                self.thump_noise_lp += (n - self.thump_noise_lp) * 0.22;
                let thump = (self.thump_phase.sin() * 0.82 + self.thump_noise_lp * 0.28) * self.thump_env * 0.55;
                mix_l += thump;
                mix_r += thump;
                self.thump_phase = (self.thump_phase + TWO_PI * 58.0 / sr).rem_euclid(TWO_PI);
                self.thump_env *= thump_decay;
            } else {
                self.thump_env = 0.0;
            }

            // One-shot foley.
            if self.door_open_active && door_open_len > 0 {
                if let Some(clip) = self.bank.door_open_oneshot.as_ref() {
                    let (sl, sr_s) = clip.sample_oneshot(self.door_open_phase);
                    mix_l += sl * 0.72;
                    mix_r += sr_s * 0.72;
                }
                self.door_open_phase += 1.0;
                if self.door_open_phase >= door_open_len as f32 {
                    self.door_open_active = false;
                }
            }
            if self.door_close_active && door_close_len > 0 {
                if let Some(clip) = self.bank.door_close_oneshot.as_ref() {
                    let (sl, sr_s) = clip.sample_oneshot(self.door_close_phase);
                    mix_l += sl * 0.78;
                    mix_r += sr_s * 0.78;
                }
                self.door_close_phase += 1.0;
                if self.door_close_phase >= door_close_len as f32 {
                    self.door_close_active = false;
                }
            }
            if self.air_brake_active && air_brake_len > 0 {
                if let Some(clip) = self.bank.air_brake_oneshot.as_ref() {
                    let (sl, sr_s) = clip.sample_oneshot(self.air_brake_phase);
                    mix_l += sl * 0.74;
                    mix_r += sr_s * 0.74;
                }
                self.air_brake_phase += 1.0;
                if self.air_brake_phase >= air_brake_len as f32 {
                    self.air_brake_active = false;
                }
            }

            // First-person cabin treatment: 2-pole ~1.3 kHz warm low-pass + bass warmth.
            if cabin > 1e-4 {
                self.cabin_lp1_l += (mix_l - self.cabin_lp1_l) * cabin_lp_coeff;
                self.cabin_lp1_r += (mix_r - self.cabin_lp1_r) * cabin_lp_coeff;
                self.cabin_lp2_l += (self.cabin_lp1_l - self.cabin_lp2_l) * cabin_lp_coeff;
                self.cabin_lp2_r += (self.cabin_lp1_r - self.cabin_lp2_r) * cabin_lp_coeff;
                self.cabin_bass_l += (self.cabin_lp2_l - self.cabin_bass_l) * cabin_bass_coeff;
                self.cabin_bass_r += (self.cabin_lp2_r - self.cabin_bass_r) * cabin_bass_coeff;
                let warm_l = self.cabin_lp2_l + self.cabin_bass_l * 0.48;
                let warm_r = self.cabin_lp2_r + self.cabin_bass_r * 0.48;
                mix_l = mix_l * (1.0 - cabin) + warm_l * cabin;
                mix_r = mix_r * (1.0 - cabin) + warm_r * cabin;
            } else {
                // Keep cabin filters settled while exterior so switching in is click-free.
                self.cabin_lp1_l += (mix_l - self.cabin_lp1_l) * cabin_lp_coeff;
                self.cabin_lp1_r += (mix_r - self.cabin_lp1_r) * cabin_lp_coeff;
                self.cabin_lp2_l += (self.cabin_lp1_l - self.cabin_lp2_l) * cabin_lp_coeff;
                self.cabin_lp2_r += (self.cabin_lp1_r - self.cabin_lp2_r) * cabin_lp_coeff;
                self.cabin_bass_l += (self.cabin_lp2_l - self.cabin_bass_l) * cabin_bass_coeff;
                self.cabin_bass_r += (self.cabin_lp2_r - self.cabin_bass_r) * cabin_bass_coeff;
            }

            out_stereo[i * 2] = soft_clip(mix_l);
            out_stereo[i * 2 + 1] = soft_clip(mix_r);
        }

        if out_stereo.len() % 2 == 1 {
            let last = out_stereo.len() - 1;
            out_stereo[last] = 0.0;
        }
    }
}

fn sanitize_range(r: [f32; 2], fallback: [f32; 2]) -> [f32; 2] {
    let a = if r[0].is_finite() && r[0] > 0.0 { r[0].clamp(0.1, 6.0) } else { fallback[0] };
    let b = if r[1].is_finite() && r[1] > 0.0 { r[1].clamp(0.1, 6.0) } else { fallback[1] };
    [a.min(b), a.max(b)]
}
