//! Band-limited oscillators (PolyBLEP saw/square, PolyBLEP+PolyBLAMP triangle, sine) and FM operator.

use std::f32::consts::TAU;

/// PolyBLEP residual for a unit step discontinuity at phase 0 (phase `t` in [0,1), increment `dt`).
#[inline]
pub fn poly_blep(t: f32, dt: f32) -> f32 {
    if t < dt {
        let x = t / dt;
        x + x - x * x - 1.0
    } else if t > 1.0 - dt {
        let x = (t - 1.0) / dt;
        x * x + x + x + 1.0
    } else {
        0.0
    }
}

/// PolyBLAMP residual for a unit slope discontinuity at phase 0 (cubic), see Esqueda et al.
#[inline]
pub fn poly_blamp(t: f32, dt: f32) -> f32 {
    if t < dt {
        let x = 1.0 - t / dt;
        x * x * x * (1.0 / 3.0)
    } else if t > 1.0 - dt {
        let x = 1.0 + (t - 1.0) / dt;
        x * x * x * (1.0 / 3.0)
    } else {
        0.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wave {
    Sine,
    Saw,
    Square,
    Tri,
}

/// Single band-limited oscillator. `tick(freq)` returns one sample in about [-1, 1].
#[derive(Clone, Debug)]
pub struct Osc {
    pub wave: Wave,
    pub phase: f32,
    inv_sr: f32,
}

impl Osc {
    pub fn new(wave: Wave, sample_rate: f32) -> Self {
        Self { wave, phase: 0.0, inv_sr: 1.0 / sample_rate }
    }
    pub fn with_phase(mut self, p: f32) -> Self {
        self.phase = p.rem_euclid(1.0);
        self
    }
    #[inline]
    pub fn tick(&mut self, freq: f32) -> f32 {
        self.tick_pw(freq, 0.5)
    }
    /// Like `tick` but with a pulse width (only used by Square).
    #[inline]
    pub fn tick_pw(&mut self, freq: f32, pw: f32) -> f32 {
        let dt = (freq.abs() * self.inv_sr).min(0.49);
        let t = self.phase;
        let y = match self.wave {
            Wave::Sine => (t * TAU).sin(),
            Wave::Saw => 2.0 * t - 1.0 - poly_blep(t, dt),
            Wave::Square => {
                let pw = pw.clamp(0.02, 0.98);
                let mut y = if t < pw { 1.0 } else { -1.0 };
                y += poly_blep(t, dt);
                y -= poly_blep((t + 1.0 - pw).fract(), dt);
                y
            }
            Wave::Tri => {
                let mut y = 1.0 - 4.0 * (t - 0.5).abs();
                let t2 = (t + 0.5).fract();
                y += 8.0 * dt * (poly_blamp(t, dt) - poly_blamp(t2, dt));
                y
            }
        };
        self.phase += dt * freq.signum();
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        } else if self.phase < 0.0 {
            self.phase += 1.0;
        }
        y
    }
}

/// Phase-modulation (FM) operator: `sin(2π(phase) + modulation)`.
#[derive(Clone, Debug)]
pub struct FmOp {
    pub phase: f32,
    inv_sr: f32,
}

impl FmOp {
    pub fn new(sample_rate: f32) -> Self {
        Self { phase: 0.0, inv_sr: 1.0 / sample_rate }
    }
    /// `pm` is the phase modulation in radians (e.g. `index * modulator_output`).
    #[inline]
    pub fn tick(&mut self, freq: f32, pm: f32) -> f32 {
        let y = (self.phase * TAU + pm).sin();
        self.phase += freq * self.inv_sr;
        self.phase -= self.phase.floor();
        y
    }
}

/// Cheap sine of a phase in turns (any real; period 1): parabolic approximation with one refinement
/// step, max error about 1e-3 (-60 dB). For sub-bass, LFOs and drum bodies where `sin()` is wasteful.
#[inline]
pub fn fast_sin(phase: f32) -> f32 {
    let x = phase - phase.round(); // [-0.5, 0.5]
    let y = 16.0 * x * (0.5 - x.abs());
    0.225 * (y * y.abs() - y) + y
}
