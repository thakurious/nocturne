//! Waveshapers, delay line with fractional read, comb and all-pass filters.

/// Smooth saturation, output bounded to (-1, 1).
#[inline]
pub fn tanh_sat(x: f32, drive: f32) -> f32 {
    let d = drive.max(1e-3);
    (x * d).tanh() / d.tanh().max(0.2)
}

/// Gentle soft clipper: identity below `knee`, smoothly saturating to +/-1 above.
#[inline]
pub fn soft_clip(x: f32, knee: f32) -> f32 {
    let a = x.abs();
    if a <= knee {
        x
    } else {
        let span = 1.0 - knee;
        let over = (a - knee) / span;
        x.signum() * (knee + span * over / (1.0 + over))
    }
}

/// Wave folder (triangle fold), for metallic/harsh timbres.
#[inline]
pub fn fold(x: f32) -> f32 {
    let y = (x * 0.25 + 0.25).rem_euclid(1.0);
    (y - 0.5).abs() * 4.0 - 1.0
}

/// Bit/sample-rate reduction.
#[inline]
pub fn crush(x: f32, levels: f32) -> f32 {
    (x * levels).round() / levels
}

/// Delay line (power-of-two ring) with linear and cubic fractional reads.
#[derive(Clone, Debug)]
pub struct DelayLine {
    buf: Vec<f32>,
    mask: usize,
    w: usize,
}

impl DelayLine {
    pub fn new(max_samples: usize) -> Self {
        let n = (max_samples + 4).next_power_of_two();
        Self { buf: vec![0.0; n], mask: n - 1, w: 0 }
    }
    #[inline]
    pub fn write(&mut self, x: f32) {
        self.w = (self.w + 1) & self.mask;
        self.buf[self.w] = x;
    }
    /// Read `d` samples back (0 = the most recently written sample).
    #[inline]
    pub fn read(&self, d: usize) -> f32 {
        self.buf[self.w.wrapping_sub(d) & self.mask]
    }
    #[inline]
    pub fn read_lin(&self, d: f32) -> f32 {
        let i = d.floor();
        let f = d - i;
        let i = i as usize;
        self.read(i) * (1.0 - f) + self.read(i + 1) * f
    }
    /// 4-point Hermite fractional read (d >= 1).
    #[inline]
    pub fn read_cubic(&self, d: f32) -> f32 {
        let i = d.floor();
        let f = d - i;
        let i = i as usize;
        let (xm1, x0, x1, x2) = (self.read(i.saturating_sub(1)), self.read(i), self.read(i + 1), self.read(i + 2));
        let c0 = x0;
        let c1 = 0.5 * (x1 - xm1);
        let c2 = xm1 - 2.5 * x0 + 2.0 * x1 - 0.5 * x2;
        let c3 = 0.5 * (x2 - xm1) + 1.5 * (x0 - x1);
        ((c3 * f + c2) * f + c1) * f + c0
    }
    pub fn clear(&mut self) {
        self.buf.iter_mut().for_each(|s| *s = 0.0);
    }
}

/// Feedback comb filter with a one-pole damper in the loop.
#[derive(Clone, Debug)]
pub struct Comb {
    dl: DelayLine,
    len: usize,
    pub feedback: f32,
    pub damp: f32,
    lp: f32,
}

impl Comb {
    pub fn new(len: usize, feedback: f32, damp: f32) -> Self {
        Self { dl: DelayLine::new(len + 2), len: len.max(1), feedback, damp, lp: 0.0 }
    }
    #[inline]
    pub fn tick(&mut self, x: f32) -> f32 {
        let y = self.dl.read(self.len - 1);
        self.lp += (1.0 - self.damp) * (y - self.lp);
        self.dl.write(x + self.lp * self.feedback);
        y
    }
}

/// Schroeder all-pass.
#[derive(Clone, Debug)]
pub struct Allpass {
    dl: DelayLine,
    len: usize,
    pub g: f32,
}

impl Allpass {
    pub fn new(len: usize, g: f32) -> Self {
        Self { dl: DelayLine::new(len + 2), len: len.max(1), g }
    }
    #[inline]
    pub fn tick(&mut self, x: f32) -> f32 {
        let d = self.dl.read(self.len - 1);
        let v = x - self.g * d;
        self.dl.write(v);
        d + self.g * v
    }
    pub fn clear(&mut self) {
        self.dl.clear();
    }
}
