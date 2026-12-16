//! Envelopes: ADSR (exponential-ish segments), one-shot exponential decay, multi-stage breakpoints.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Idle,
    Attack,
    Decay,
    Sustain,
    Release,
}

/// ADSR with one-pole (exponential) segments. Times are 63% time constants in seconds.
#[derive(Clone, Debug)]
pub struct Adsr {
    stage: Stage,
    pub level: f32,
    a: f32,
    d: f32,
    s: f32,
    r: f32,
}

impl Adsr {
    pub fn new(sr: f32, attack: f32, decay: f32, sustain: f32, release: f32) -> Self {
        let c = |t: f32| 1.0 - (-1.0 / (t.max(1e-4) * sr)).exp();
        Self { stage: Stage::Idle, level: 0.0, a: c(attack), d: c(decay), s: sustain, r: c(release) }
    }
    pub fn gate_on(&mut self) {
        self.stage = Stage::Attack;
    }
    pub fn gate_off(&mut self) {
        if self.stage != Stage::Idle {
            self.stage = Stage::Release;
        }
    }
    pub fn is_idle(&self) -> bool {
        self.stage == Stage::Idle
    }
    #[inline]
    pub fn tick(&mut self) -> f32 {
        match self.stage {
            Stage::Idle => {}
            Stage::Attack => {
                // aim past 1.0 so the exponential reaches it in finite time
                self.level += self.a * (1.25 - self.level);
                if self.level >= 1.0 {
                    self.level = 1.0;
                    self.stage = Stage::Decay;
                }
            }
            Stage::Decay => {
                self.level += self.d * (self.s - self.level);
                if (self.level - self.s).abs() < 1e-4 {
                    self.stage = Stage::Sustain;
                }
            }
            Stage::Sustain => self.level = self.s,
            Stage::Release => {
                self.level += self.r * (0.0 - self.level);
                if self.level < 1e-5 {
                    self.level = 0.0;
                    self.stage = Stage::Idle;
                }
            }
        }
        self.level
    }
}

/// `exp(-t/tau)`, 1.0 at t=0.
#[inline]
pub fn exp_decay(t: f32, tau: f32) -> f32 {
    (-t / tau.max(1e-6)).exp()
}

#[inline]
pub fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Attack/decay envelope with an exponential decay and a short linear-ish attack: the workhorse
/// of percussive synthesis. Evaluates at time `t` (seconds).
#[inline]
pub fn ad(t: f32, attack: f32, tau: f32) -> f32 {
    if t < 0.0 {
        0.0
    } else if t < attack {
        let x = t / attack.max(1e-6);
        x * x * (3.0 - 2.0 * x)
    } else {
        (-(t - attack) / tau.max(1e-6)).exp()
    }
}

/// Multi-stage breakpoint envelope: `(time, level)` pairs in ascending time, with a curve exponent per
/// segment (1 = linear, >1 = slow start / fast end, <1 = fast start / slow end).
#[derive(Clone, Debug)]
pub struct MultiStage {
    pts: Vec<(f32, f32)>,
    pub curve: f32,
}

impl MultiStage {
    pub fn new(pts: &[(f32, f32)], curve: f32) -> Self {
        Self { pts: pts.to_vec(), curve }
    }
    pub fn at(&self, t: f32) -> f32 {
        let p = &self.pts;
        if p.is_empty() {
            return 0.0;
        }
        if t <= p[0].0 {
            return p[0].1;
        }
        for w in p.windows(2) {
            if t < w[1].0 {
                let u = ((t - w[0].0) / (w[1].0 - w[0].0).max(1e-9)).clamp(0.0, 1.0).powf(self.curve);
                return w[0].1 + (w[1].1 - w[0].1) * u;
            }
        }
        p[p.len() - 1].1
    }
}
