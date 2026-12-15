//! Helpers shared by every sound design: layer generators that return unit-peak buffers, which the
//! designs then mix with explicit gains. Everything is seeded through `Ctx` so a (kind, variant, seed)
//! always yields the same samples.
//!
//! Informed by the "procedural audio synthesis" guide: bake clips at startup, derive variants from
//! seeds (per-variant parameter jitter), keep a stable key per clip, normalise, and make loops seamless
//! with a tail-to-head crossfade where the signal is non-periodic.

use super::env::ad;
use super::filter::{Biquad, Svf};
use super::noise::White;
use super::physical::{ModalBank, ModeSpec};
use nocturne_core::Rng;
use std::f32::consts::TAU;

pub mod ambience;
pub mod enemies;
pub mod impacts;
pub mod ui;
pub mod weapons;

pub struct Ctx {
    pub sr: f32,
    rng: std::cell::RefCell<Rng>,
    pub variant: u32,
}

impl Ctx {
    pub fn new(sr: f32, seed: u64, variant: u32) -> Self {
        Self { sr, rng: std::cell::RefCell::new(Rng::new(seed)), variant }
    }
    pub fn n(&self, secs: f32) -> usize {
        (secs * self.sr).round().max(1.0) as usize
    }
    /// `v` jittered by +/- `pct` (fraction).
    pub fn j(&self, v: f32, pct: f32) -> f32 {
        v * (1.0 + self.rg(-pct, pct))
    }
    pub fn rg(&self, lo: f32, hi: f32) -> f32 {
        self.rng.borrow_mut().range(lo, hi)
    }
    pub fn next_u64(&self) -> u64 {
        self.rng.borrow_mut().next_u64()
    }
    pub fn white(&self) -> White {
        White::new(self.next_u64())
    }
    pub fn u(&self) -> f32 {
        self.rng.borrow_mut().f32()
    }
}

pub fn silence(n: usize) -> Vec<f32> {
    vec![0.0; n]
}

/// Add `src * g` into `dst` starting at sample `at` (growing `dst` if needed).
pub fn mix(dst: &mut Vec<f32>, src: &[f32], at: usize, g: f32) {
    if dst.len() < at + src.len() {
        dst.resize(at + src.len(), 0.0);
    }
    for (d, s) in dst[at..].iter_mut().zip(src) {
        *d += s * g;
    }
}

pub fn peak_normalize(buf: &mut [f32]) {
    let p = buf.iter().fold(0.0f32, |m, &x| m.max(x.abs()));
    if p > 1e-9 {
        buf.iter_mut().for_each(|x| *x /= p);
    }
}

/// Multiply by an attack + exponential decay envelope.
pub fn shape(buf: &mut [f32], sr: f32, attack: f32, tau: f32) {
    for (i, s) in buf.iter_mut().enumerate() {
        *s *= ad(i as f32 / sr, attack, tau);
    }
}

pub fn noise_burst(c: &Ctx, n: usize, attack: f32, tau: f32) -> Vec<f32> {
    let mut w = c.white();
    let mut v: Vec<f32> = (0..n).map(|_| w.tick()).collect();
    shape(&mut v, c.sr, attack, tau);
    v
}

pub fn pink_noise(c: &Ctx, n: usize) -> Vec<f32> {
    let mut p = super::noise::Pink::new(c.next_u64());
    (0..n).map(|_| p.tick()).collect()
}

pub fn brown_noise(c: &Ctx, n: usize) -> Vec<f32> {
    let mut p = super::noise::Brown::new(c.next_u64());
    (0..n).map(|_| p.tick()).collect()
}

pub fn lp(buf: &mut [f32], sr: f32, f: f32, q: f32) {
    Biquad::lowpass(sr, f, q).process(buf);
}
pub fn hp(buf: &mut [f32], sr: f32, f: f32, q: f32) {
    Biquad::highpass(sr, f, q).process(buf);
}
pub fn bp(buf: &mut [f32], sr: f32, f: f32, q: f32) {
    Biquad::bandpass(sr, f, q).process(buf);
}

#[derive(Clone, Copy)]
pub enum Mode {
    Low,
    Band,
    High,
}

/// SVF whose cutoff decays exponentially from `f0` to `f1` (time constant `tau`), for sweeping
/// whooshes, cracks and zaps.
pub fn svf_sweep(buf: &mut [f32], sr: f32, f0: f32, f1: f32, tau: f32, q: f32, mode: Mode) {
    let mut s = Svf::new(sr);
    for (i, x) in buf.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let f = f1 + (f0 - f1) * (-t / tau.max(1e-5)).exp();
        if i % 8 == 0 {
            s.set(f, q);
        }
        let o = s.tick(*x);
        *x = match mode {
            Mode::Low => o.low,
            Mode::Band => o.band * 0.7,
            Mode::High => o.high,
        };
    }
}

/// Oscillator sweep: instantaneous frequency `f1 + (f0-f1) e^(-t/tf)`; unit amplitude, no envelope.
pub fn sweep(c: &Ctx, n: usize, f0: f32, f1: f32, tf: f32, wave: super::osc::Wave) -> Vec<f32> {
    let mut o = super::osc::Osc::new(wave, c.sr);
    (0..n)
        .map(|i| {
            let t = i as f32 / c.sr;
            o.tick(f1 + (f0 - f1) * (-t / tf.max(1e-5)).exp())
        })
        .collect()
}

/// Pitched thump: sine with pitch falling `f0`->`f1`, amplitude decaying with `ta`, 1 ms attack.
pub fn thump(c: &Ctx, n: usize, f0: f32, f1: f32, tf: f32, ta: f32) -> Vec<f32> {
    // every call is micro-varied so seeded variants of a sound differ in their low end too
    let (f0, f1) = (f0 * c.rg(0.9, 1.1), f1 * c.rg(0.93, 1.07));
    let (tf, ta) = (tf * c.rg(0.8, 1.25), ta * c.rg(0.8, 1.25));
    let mut ph = c.rg(0.0, 0.12);
    (0..n)
        .map(|i| {
            let t = i as f32 / c.sr;
            let f = f1 + (f0 - f1) * (-t / tf.max(1e-5)).exp();
            ph += f / c.sr;
            ph -= ph.floor();
            let tail = ((n - i) as f32 / (n as f32 * 0.15)).min(1.0); // fade so the buffer end is never a cliff
            (ph * TAU).sin() * ad(t, 0.0008, ta) * tail
        })
        .collect()
}

/// FM tone with exponential pitch sweep and decaying modulation index.
pub fn fm_sweep(c: &Ctx, n: usize, f0: f32, f1: f32, tf: f32, ratio: f32, idx0: f32, idx_tau: f32) -> Vec<f32> {
    let (mut pc, mut pm) = (0.0f32, 0.0f32);
    (0..n)
        .map(|i| {
            let t = i as f32 / c.sr;
            let f = f1 + (f0 - f1) * (-t / tf.max(1e-5)).exp();
            let idx = idx0 * (-t / idx_tau.max(1e-5)).exp();
            pc += f / c.sr;
            pm += f * ratio / c.sr;
            pc -= pc.floor();
            pm -= pm.floor();
            (pc * TAU + idx * (pm * TAU).sin()).sin()
        })
        .collect()
}

/// Struck resonant body: excite a modal bank with a 0.4 ms noise burst; returns unit-peak audio.
pub fn modal_hit(c: &Ctx, n: usize, base: f32, ratios: &[f32], t60: f32, tilt: f32, falloff: f32) -> Vec<f32> {
    let specs: Vec<ModeSpec> = ratios
        .iter()
        .enumerate()
        .map(|(i, &r)| ModeSpec {
            // each mode gets a little random detune so variants differ
            freq: base * r * (1.0 + c.rg(-0.012, 0.012)),
            t60: t60 / (1.0 + tilt * i as f32),
            amp: falloff.powi(i as i32),
        })
        .collect();
    let mut bank = ModalBank::new(c.sr, &specs);
    let mut w = c.white();
    let ex = (c.sr * 0.0004) as usize + 2;
    let mut out: Vec<f32> = (0..n).map(|i| if i < ex { w.tick() * (1.0 - i as f32 / ex as f32) } else { 0.0 }).collect();
    bank.process(&mut out);
    peak_normalize(&mut out);
    out
}

/// Sparse random grains (debris, sparks, gravel): `count` band-passed noise grains scattered with an
/// exponential-ish time distribution (`t_scale` seconds mean), amplitude decaying over `decay` seconds.
pub fn crackle(c: &Ctx, n: usize, count: usize, t_scale: f32, f_lo: f32, f_hi: f32, decay: f32, grain_ms: (f32, f32)) -> Vec<f32> {
    let mut out = silence(n);
    for _ in 0..count {
        let t = -(1.0 - c.u()).ln() * t_scale;
        let start = (t * c.sr) as usize;
        if start >= n {
            continue;
        }
        let len = c.n(c.rg(grain_ms.0, grain_ms.1) * 0.001).max(8);
        let f = f_lo * (f_hi / f_lo).powf(c.u());
        let g = c.rg(0.25, 1.0) * (-t / decay.max(1e-3)).exp();
        let seed = c.next_u64();
        let mut grain = silence(len);
        super::physical::add_noise_grain(&mut grain, c.sr, 0, len, g, f * 0.6, f * 1.6, seed);
        mix(&mut out, &grain, start, 1.0);
    }
    out.truncate(n);
    out
}

/// Soft saturation on a buffer.
pub fn saturate(buf: &mut [f32], drive: f32) {
    for s in buf {
        *s = super::fx::tanh_sat(*s, drive);
    }
}

/// Make a (possibly non-periodic) buffer loop seamlessly: the first `xf` samples are an equal-power
/// crossfade between the head and `xf` extra samples generated past the loop end. `buf` must hold
/// `loop_len + xf` samples. The result has `loop_len` samples and a continuous wrap.
pub fn xfade_loop(buf: &[f32], xf: usize) -> Vec<f32> {
    let l = buf.len() - xf;
    let mut out = buf[..l].to_vec();
    for i in 0..xf {
        let t = (i as f32 + 0.5) / xf as f32;
        let (a, b) = ((t * std::f32::consts::FRAC_PI_2).sin(), (t * std::f32::consts::FRAC_PI_2).cos());
        out[i] = buf[i] * a + buf[l + i] * b;
    }
    out
}

/// Render a periodic signal through stateful filters and return one steady-state period: `f` renders
/// `3*period` samples of a signal whose period divides `period`; we keep the last period.
pub fn steady_period(period: usize, f: impl FnOnce(usize) -> Vec<f32>) -> Vec<f32> {
    let all = f(period * 3);
    all[period * 2..period * 3].to_vec()
}

/// Smooth value noise in [0,1), periodic with period `period_s`, built from random-phase sinusoids
/// with integer cycle counts (so it tiles exactly in a loop).
pub struct PeriodicLfo {
    comps: Vec<(f32, f32, f32)>, // (cycles per period, phase, weight)
    norm: f32,
    period: f32,
}

impl PeriodicLfo {
    pub fn new(c: &Ctx, period_s: f32, cycles: &[u32]) -> Self {
        let comps: Vec<(f32, f32, f32)> = cycles.iter().map(|&k| (k as f32, c.u() * TAU, 1.0 / (k as f32).sqrt())).collect();
        let norm = comps.iter().map(|x| x.2).sum::<f32>();
        Self { comps, norm, period: period_s }
    }
    /// Value in [-1, 1].
    pub fn at(&self, t: f32) -> f32 {
        self.comps.iter().map(|&(k, ph, w)| w * (TAU * k * t / self.period + ph).sin()).sum::<f32>() / self.norm
    }
}

/// Linear fade-in/out on the edges (declick).
pub fn fade_edges(buf: &mut [f32], sr: f32, fin: f32, fout: f32) {
    let n = buf.len();
    let a = ((fin * sr) as usize).min(n);
    let b = ((fout * sr) as usize).min(n);
    for i in 0..a {
        buf[i] *= i as f32 / a as f32;
    }
    for i in 0..b {
        buf[n - 1 - i] *= i as f32 / b as f32;
    }
}
