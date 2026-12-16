//! Master limiter: stereo-linked look-ahead peak limiter (sliding-minimum gain, boxcar-smoothed
//! attack, programme-dependent release) followed by a smooth soft clipper so the output is
//! mathematically bounded below 1.0 and never produces flat-topped hard clipping.

/// Look-ahead (= output latency of the mixer) in frames.
pub const LA: usize = 96;

pub struct Limiter {
    dl_l: [f32; LA],
    dl_r: [f32; LA],
    q_val: [f32; LA],
    q_idx: [u64; LA],
    q_head: usize,
    q_len: usize,
    n: u64,
    box_buf: [f32; LA],
    box_sum: f32,
    w: usize,
    g_rel: f32,
    rel: f32,
    ceiling: f32,
    pub limited: u64,
    pub clipped: u64,
    pub peak: f32,
}

impl Limiter {
    pub fn new(sr: f32) -> Self {
        Self {
            dl_l: [0.0; LA],
            dl_r: [0.0; LA],
            q_val: [1.0; LA],
            q_idx: [0; LA],
            q_head: 0,
            q_len: 0,
            n: 0,
            box_buf: [1.0; LA],
            box_sum: LA as f32,
            w: 0,
            g_rel: 1.0,
            rel: 1.0 - (-1.0 / (0.09 * sr)).exp(),
            ceiling: 0.92,
            limited: 0,
            clipped: 0,
            peak: 0.0,
        }
    }

    #[inline]
    pub fn tick(&mut self, l: f32, r: f32) -> (f32, f32) {
        let pk = l.abs().max(r.abs());
        let need = if pk > self.ceiling { self.ceiling / pk } else { 1.0 };
        let w = self.w;
        // monotonic deque: sliding minimum of the last LA requirements in O(1)
        let n = self.n;
        self.n += 1;
        while self.q_len > 0 {
            let back = (self.q_head + self.q_len - 1) % LA;
            if self.q_val[back] >= need {
                self.q_len -= 1;
            } else {
                break;
            }
        }
        if self.q_len > 0 && n - self.q_idx[self.q_head] >= LA as u64 {
            self.q_head = (self.q_head + 1) % LA;
            self.q_len -= 1;
        }
        let tail = (self.q_head + self.q_len) % LA;
        self.q_val[tail] = need;
        self.q_idx[tail] = n;
        self.q_len += 1;
        let out_l = self.dl_l[w];
        let out_r = self.dl_r[w];
        self.dl_l[w] = l;
        self.dl_r[w] = r;
        // sliding minimum over the look-ahead window
        let m = self.q_val[self.q_head];
        // boxcar smoothing of the minimum => linear-ish attack that completes within LA samples
        self.box_sum += m - self.box_buf[w];
        self.box_buf[w] = m;
        let boxed = self.box_sum / LA as f32;
        let cand = self.g_rel + self.rel * (1.0 - self.g_rel);
        let g = boxed.min(cand).min(1.0);
        self.g_rel = g;
        self.w = (w + 1) % LA;
        if g < 0.98 {
            self.limited += 1;
        }
        let sc = |x: f32| -> f32 {
            let knee = 0.9;
            let a = x.abs();
            let y = if a <= knee {
                x
            } else {
                let span = 0.999 - knee;
                let o = (a - knee) / span;
                x.signum() * (knee + span * o / (1.0 + o))
            };
            y.clamp(-0.9999, 0.9999)
        };
        let (yl, yr) = (sc(out_l * g), sc(out_r * g));
        let p = yl.abs().max(yr.abs());
        if p > self.peak {
            self.peak = p;
        }
        if p >= 0.9999 {
            self.clipped += 1;
        }
        (yl, yr)
    }
}
