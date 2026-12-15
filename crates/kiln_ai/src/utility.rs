//! Small utility scorer: response curves map raw inputs to 0..1 considerations, considerations multiply
//! (with the usual compensation so more considerations do not unfairly shrink a score), and a chooser
//! picks the best candidate with hysteresis so agents do not flip-flop between near-equal options.
//! (From the GOAP guide we only took the idea of costed candidate selection; full planning is out of scope.)

#[derive(Clone, Copy, Debug)]
pub enum Curve {
    Constant(f32),
    /// y = x
    Linear,
    /// y = 1 - x
    Inverse,
    /// y = x^p
    Power(f32),
    /// y = 1 - (1-x)^p (fast rise, then flattens)
    InvPower(f32),
    /// Logistic around `mid` with steepness `k`.
    Logistic { k: f32, mid: f32 },
    /// 0 below `at`, 1 above.
    Step(f32),
}

impl Curve {
    pub fn eval(self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Curve::Constant(c) => c,
            Curve::Linear => x,
            Curve::Inverse => 1.0 - x,
            Curve::Power(p) => x.powf(p),
            Curve::InvPower(p) => 1.0 - (1.0 - x).powf(p),
            Curve::Logistic { k, mid } => {
                let f = |v: f32| 1.0 / (1.0 + (-k * (v - mid)).exp());
                // renormalise so that f(0)=0 and f(1)=1
                (f(x) - f(0.0)) / (f(1.0) - f(0.0))
            }
            Curve::Step(a) => (x >= a) as u8 as f32,
        }
    }
}

/// One input: normalise a raw value from `[lo, hi]` to 0..1 then apply the curve.
#[derive(Clone, Copy, Debug)]
pub struct Consideration {
    pub lo: f32,
    pub hi: f32,
    pub curve: Curve,
}

impl Consideration {
    pub fn new(lo: f32, hi: f32, curve: Curve) -> Self {
        Self { lo, hi, curve }
    }
    pub fn score(&self, raw: f32) -> f32 {
        let t = if self.hi > self.lo { (raw - self.lo) / (self.hi - self.lo) } else { 0.0 };
        self.curve.eval(t)
    }
}

/// Combine consideration scores (each 0..1) with compensation for the number of factors.
pub fn combine(scores: &[f32]) -> f32 {
    if scores.is_empty() {
        return 0.0;
    }
    let mut p = 1.0f32;
    for s in scores {
        p *= s.clamp(0.0, 1.0);
        if p == 0.0 {
            return 0.0;
        }
    }
    let n = scores.len() as f32;
    let modf = 1.0 - 1.0 / n;
    p + (1.0 - p) * modf * p
}

/// Pick among candidates with hysteresis: the incumbent keeps its job unless a rival beats it by the
/// `switch_margin` fraction AND the incumbent has run at least `min_commit` seconds.
#[derive(Clone, Debug)]
pub struct Chooser {
    pub switch_margin: f32,
    pub min_commit: f32,
    current: Option<usize>,
    since_switch: f32,
}

impl Chooser {
    pub fn new(switch_margin: f32, min_commit: f32) -> Self {
        Self { switch_margin, min_commit, current: None, since_switch: 0.0 }
    }
    pub fn current(&self) -> Option<usize> {
        self.current
    }
    pub fn reset(&mut self) {
        self.current = None;
    }
    /// `scores[i]` is candidate i's utility (<= 0 means unavailable). Returns the chosen index.
    pub fn choose(&mut self, scores: &[f32], dt: f32) -> Option<usize> {
        self.since_switch += dt;
        let mut best: Option<(usize, f32)> = None;
        for (i, &s) in scores.iter().enumerate() {
            if s > 0.0 && best.map_or(true, |(_, b)| s > b) {
                best = Some((i, s));
            }
        }
        let Some((bi, bs)) = best else {
            self.current = None;
            return None;
        };
        match self.current {
            Some(c) if c < scores.len() && scores[c] > 0.0 => {
                if bi != c && bs > scores[c] * (1.0 + self.switch_margin) && self.since_switch >= self.min_commit {
                    self.current = Some(bi);
                    self.since_switch = 0.0;
                }
            }
            _ => {
                self.current = Some(bi);
                self.since_switch = 0.0;
            }
        }
        self.current
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curves_are_normalised() {
        for c in [Curve::Linear, Curve::Inverse, Curve::Power(2.0), Curve::InvPower(2.0), Curve::Logistic { k: 10.0, mid: 0.5 }] {
            let (a, b) = (c.eval(0.0), c.eval(1.0));
            assert!((0.0..=1.0).contains(&a) && (0.0..=1.0).contains(&b));
        }
        assert!((Curve::Logistic { k: 12.0, mid: 0.5 }.eval(0.0)).abs() < 1e-5);
        assert!((Curve::Logistic { k: 12.0, mid: 0.5 }.eval(1.0) - 1.0).abs() < 1e-5);
        assert_eq!(Curve::Step(0.5).eval(0.49), 0.0);
    }

    #[test]
    fn compensation_and_hysteresis() {
        assert!((combine(&[0.8]) - 0.8).abs() < 1e-6);
        assert!(combine(&[0.8, 0.8, 0.8]) > 0.8f32.powi(3));
        assert_eq!(combine(&[0.9, 0.0]), 0.0);
        let mut ch = Chooser::new(0.2, 0.5);
        assert_eq!(ch.choose(&[0.5, 0.45], 0.1), Some(0));
        // rival slightly better but under margin: stays
        assert_eq!(ch.choose(&[0.5, 0.55], 0.1), Some(0));
        // rival clearly better but commit time not over
        assert_eq!(ch.choose(&[0.5, 0.9], 0.1), Some(0));
        assert_eq!(ch.choose(&[0.5, 0.9], 0.5), Some(1));
        // incumbent becomes unavailable
        assert_eq!(ch.choose(&[0.5, 0.0], 0.0), Some(0));
        assert_eq!(ch.choose(&[0.0, 0.0], 0.0), None);
    }
}
