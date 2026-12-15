//! Physical-model style blocks: Karplus-Strong string, modal resonator bank (metal / wood / glass
//! impacts), and windowed noise grains (sand, gravel, debris).

use super::filter::Biquad;
use super::noise::White;
use std::f32::consts::TAU;

/// Karplus-Strong plucked string / resonant pipe.
#[derive(Clone, Debug)]
pub struct KarplusStrong {
    buf: Vec<f32>,
    pos: usize,
    len: usize,
    pub damping: f32,
    lp: f32,
}

impl KarplusStrong {
    /// Excite with a burst of noise; `freq` sets the loop length (integer, so slightly detuned at high pitch).
    pub fn new(sr: f32, freq: f32, damping: f32, seed: u64) -> Self {
        let len = ((sr / freq).round() as usize).max(2);
        let mut w = White::new(seed);
        let buf = (0..len).map(|_| w.tick()).collect();
        Self { buf, pos: 0, len, damping, lp: 0.0 }
    }
    #[inline]
    pub fn tick(&mut self) -> f32 {
        let y = self.buf[self.pos];
        let next = self.buf[(self.pos + 1) % self.len];
        self.lp += (1.0 - self.damping) * (0.5 * (y + next) - self.lp);
        self.buf[self.pos] = self.lp;
        self.pos = (self.pos + 1) % self.len;
        y
    }
}

/// One mode of a resonator bank: (frequency Hz, T60 seconds, amplitude).
#[derive(Clone, Copy, Debug)]
pub struct ModeSpec {
    pub freq: f32,
    pub t60: f32,
    pub amp: f32,
}

#[derive(Clone, Debug)]
struct Mode {
    a1: f32,
    a2: f32,
    g: f32,
    y1: f32,
    y2: f32,
}

/// Bank of two-pole resonators. Feed it an excitation (click, noise burst) and it rings with the
/// inharmonic spectrum of struck metal/wood/glass.
#[derive(Clone, Debug)]
pub struct ModalBank {
    modes: Vec<Mode>,
}

impl ModalBank {
    pub fn new(sr: f32, specs: &[ModeSpec]) -> Self {
        let modes = specs
            .iter()
            .filter(|m| m.freq < sr * 0.45)
            .map(|m| {
                let r = (-6.9078 / (m.t60.max(1e-3) * sr)).exp();
                let w = TAU * m.freq / sr;
                Mode { a1: 2.0 * r * w.cos(), a2: -r * r, g: m.amp * (1.0 - r) * 2.0, y1: 0.0, y2: 0.0 }
            })
            .collect();
        Self { modes }
    }
    #[inline]
    pub fn tick(&mut self, x: f32) -> f32 {
        let mut out = 0.0;
        for m in &mut self.modes {
            let y = m.a1 * m.y1 + m.a2 * m.y2 + m.g * x;
            m.y2 = m.y1;
            m.y1 = y;
            out += y;
        }
        out
    }
    pub fn process(&mut self, buf: &mut [f32]) {
        for s in buf {
            *s = self.tick(*s);
        }
    }
}

/// Build mode specs from a base frequency, a list of frequency ratios (inharmonic), and decay behaviour.
/// `t60` applies to the first mode; higher modes decay faster by `1 / (1 + tilt * index)`.
pub fn modes_from_ratios(base: f32, ratios: &[f32], t60: f32, tilt: f32, amp_falloff: f32) -> Vec<ModeSpec> {
    ratios
        .iter()
        .enumerate()
        .map(|(i, &r)| ModeSpec {
            freq: base * r,
            t60: t60 / (1.0 + tilt * i as f32),
            amp: amp_falloff.powi(i as i32),
        })
        .collect()
}

/// Typical free-bar / plate / bell-like inharmonic ratios.
pub const METAL_RATIOS: [f32; 8] = [1.0, 2.76, 5.40, 8.93, 13.34, 18.64, 24.81, 31.9];
pub const PLATE_RATIOS: [f32; 8] = [1.0, 1.59, 2.14, 2.30, 2.65, 2.92, 3.56, 4.17];
pub const WOOD_RATIOS: [f32; 6] = [1.0, 1.58, 2.31, 3.4, 4.9, 6.7];

/// Add a short windowed (Hann) noise grain to `out` at `start`, band-limited between `hp` and `lp` Hz.
pub fn add_noise_grain(out: &mut [f32], sr: f32, start: usize, len: usize, gain: f32, hp: f32, lp: f32, seed: u64) {
    let mut w = White::new(seed);
    let mut f_lo = Biquad::highpass(sr, hp.max(20.0), 0.7);
    let mut f_hi = Biquad::lowpass(sr, lp.min(sr * 0.45), 0.7);
    for i in 0..len {
        let idx = start + i;
        if idx >= out.len() {
            break;
        }
        let win = 0.5 - 0.5 * (TAU * (i as f32 + 0.5) / len as f32).cos();
        out[idx] += f_hi.tick(f_lo.tick(w.tick())) * win * gain;
    }
}
