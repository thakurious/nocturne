//! Filters: RBJ biquad, TPT state-variable filter, one-pole, DC blocker.

use std::f64::consts::PI;

#[derive(Clone, Copy, Debug)]
pub struct BiquadCoef {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
}

impl BiquadCoef {
    fn norm(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Self {
        Self { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 }
    }
    fn parts(sr: f32, f: f32, q: f32) -> (f64, f64, f64) {
        let f = (f as f64).clamp(10.0, sr as f64 * 0.49);
        let w0 = 2.0 * PI * f / sr as f64;
        let alpha = w0.sin() / (2.0 * (q as f64).max(0.05));
        (w0.cos(), w0.sin(), alpha)
    }
    pub fn lowpass(sr: f32, f: f32, q: f32) -> Self {
        let (c, _, a) = Self::parts(sr, f, q);
        Self::norm((1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0, 1.0 + a, -2.0 * c, 1.0 - a)
    }
    pub fn highpass(sr: f32, f: f32, q: f32) -> Self {
        let (c, _, a) = Self::parts(sr, f, q);
        Self::norm((1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0, 1.0 + a, -2.0 * c, 1.0 - a)
    }
    /// Constant 0 dB peak-gain band-pass.
    pub fn bandpass(sr: f32, f: f32, q: f32) -> Self {
        let (c, _, a) = Self::parts(sr, f, q);
        Self::norm(a, 0.0, -a, 1.0 + a, -2.0 * c, 1.0 - a)
    }
    pub fn notch(sr: f32, f: f32, q: f32) -> Self {
        let (c, _, a) = Self::parts(sr, f, q);
        Self::norm(1.0, -2.0 * c, 1.0, 1.0 + a, -2.0 * c, 1.0 - a)
    }
    pub fn allpass(sr: f32, f: f32, q: f32) -> Self {
        let (c, _, a) = Self::parts(sr, f, q);
        Self::norm(1.0 - a, -2.0 * c, 1.0 + a, 1.0 + a, -2.0 * c, 1.0 - a)
    }
    pub fn peak(sr: f32, f: f32, q: f32, gain_db: f32) -> Self {
        let (c, _, al) = Self::parts(sr, f, q);
        let a = 10f64.powf(gain_db as f64 / 40.0);
        Self::norm(1.0 + al * a, -2.0 * c, 1.0 - al * a, 1.0 + al / a, -2.0 * c, 1.0 - al / a)
    }
    pub fn lowshelf(sr: f32, f: f32, gain_db: f32) -> Self {
        let (c, s, _) = Self::parts(sr, f, 0.707);
        let a = 10f64.powf(gain_db as f64 / 40.0);
        let beta = 2.0 * a.sqrt() * s / 2.0f64.sqrt();
        Self::norm(
            a * ((a + 1.0) - (a - 1.0) * c + beta),
            2.0 * a * ((a - 1.0) - (a + 1.0) * c),
            a * ((a + 1.0) - (a - 1.0) * c - beta),
            (a + 1.0) + (a - 1.0) * c + beta,
            -2.0 * ((a - 1.0) + (a + 1.0) * c),
            (a + 1.0) + (a - 1.0) * c - beta,
        )
    }
    pub fn highshelf(sr: f32, f: f32, gain_db: f32) -> Self {
        let (c, s, _) = Self::parts(sr, f, 0.707);
        let a = 10f64.powf(gain_db as f64 / 40.0);
        let beta = 2.0 * a.sqrt() * s / 2.0f64.sqrt();
        Self::norm(
            a * ((a + 1.0) + (a - 1.0) * c + beta),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * c),
            a * ((a + 1.0) + (a - 1.0) * c - beta),
            (a + 1.0) - (a - 1.0) * c + beta,
            2.0 * ((a - 1.0) - (a + 1.0) * c),
            (a + 1.0) - (a - 1.0) * c - beta,
        )
    }
}

/// Transposed direct form II biquad with f64 state (robust at low cutoffs).
#[derive(Clone, Debug)]
pub struct Biquad {
    pub c: BiquadCoef,
    z1: f64,
    z2: f64,
}

impl Biquad {
    pub fn new(c: BiquadCoef) -> Self {
        Self { c, z1: 0.0, z2: 0.0 }
    }
    pub fn lowpass(sr: f32, f: f32, q: f32) -> Self {
        Self::new(BiquadCoef::lowpass(sr, f, q))
    }
    pub fn highpass(sr: f32, f: f32, q: f32) -> Self {
        Self::new(BiquadCoef::highpass(sr, f, q))
    }
    pub fn bandpass(sr: f32, f: f32, q: f32) -> Self {
        Self::new(BiquadCoef::bandpass(sr, f, q))
    }
    pub fn set(&mut self, c: BiquadCoef) {
        self.c = c;
    }
    pub fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
    #[inline]
    pub fn tick(&mut self, x: f32) -> f32 {
        let x = x as f64;
        let y = self.c.b0 * x + self.z1;
        self.z1 = self.c.b1 * x - self.c.a1 * y + self.z2;
        self.z2 = self.c.b2 * x - self.c.a2 * y;
        y as f32
    }
    pub fn process(&mut self, buf: &mut [f32]) {
        for s in buf {
            *s = self.tick(*s);
        }
    }
}

/// Topology-preserving-transform state variable filter (stable under fast cutoff modulation).
#[derive(Clone, Debug)]
pub struct Svf {
    ic1: f32,
    ic2: f32,
    inv_sr: f32,
    g: f32,
    k: f32,
    a1: f32,
    a2: f32,
    a3: f32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SvfOut {
    pub low: f32,
    pub band: f32,
    pub high: f32,
}

impl Svf {
    pub fn new(sample_rate: f32) -> Self {
        let mut s = Self { ic1: 0.0, ic2: 0.0, inv_sr: 1.0 / sample_rate, g: 0.0, k: 1.0, a1: 0.0, a2: 0.0, a3: 0.0 };
        s.set(1000.0, 0.707);
        s
    }
    /// Cutoff in Hz, resonance as Q (0.5 = no resonance).
    #[inline]
    pub fn set(&mut self, cutoff: f32, q: f32) {
        let f = cutoff.clamp(5.0, 0.49 / self.inv_sr);
        self.g = (std::f32::consts::PI * f * self.inv_sr).tan();
        self.k = 1.0 / q.max(0.2);
        self.a1 = 1.0 / (1.0 + self.g * (self.g + self.k));
        self.a2 = self.g * self.a1;
        self.a3 = self.g * self.a2;
    }
    #[inline]
    pub fn tick(&mut self, x: f32) -> SvfOut {
        let v3 = x - self.ic2;
        let v1 = self.a1 * self.ic1 + self.a2 * v3;
        let v2 = self.ic2 + self.a2 * self.ic1 + self.a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        SvfOut { low: v2, band: v1, high: x - self.k * v1 - v2 }
    }
    pub fn reset(&mut self) {
        self.ic1 = 0.0;
        self.ic2 = 0.0;
    }
}

/// One-pole low-pass. `a` is the per-sample smoothing coefficient in (0, 1].
#[derive(Clone, Copy, Debug, Default)]
pub struct OnePole {
    pub z: f32,
}

impl OnePole {
    #[inline]
    pub fn coef(sr: f32, cutoff: f32) -> f32 {
        1.0 - (-std::f32::consts::TAU * cutoff.min(sr * 0.49) / sr).exp()
    }
    #[inline]
    pub fn tick(&mut self, x: f32, a: f32) -> f32 {
        self.z += a * (x - self.z);
        self.z
    }
}

/// DC blocking high-pass (about 20 Hz at 48 kHz with r = 0.9975).
#[derive(Clone, Copy, Debug, Default)]
pub struct DcBlock {
    x1: f32,
    y1: f32,
}

impl DcBlock {
    #[inline]
    pub fn tick(&mut self, x: f32) -> f32 {
        let y = x - self.x1 + 0.9975 * self.y1;
        self.x1 = x;
        self.y1 = y;
        y
    }
}
