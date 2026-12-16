//! Reverb: two 8-line feedback delay networks (Hadamard feedback matrix, per-line RT60 gains and
//! in-loop damping) cross-faded by `AcousticEnv::enclosed`.
//!   open  : long lines (31-100 ms), dark, long tail + a soft stereo slapback off the mesa walls
//!   room  : short lines (4-15 ms), bright, dense, for bunkers / containers
//! The Steam Audio guide's "parametric tail" idea (16-line FDN with Hadamard mixing, band RT60) is
//! what this follows in spirit; the numbers are our own.

use crate::types::AcousticEnv;
use crate::synth::fx::Allpass;

const N: usize = 8;

struct Fdn {
    lines: Vec<Vec<f32>>,
    mask: Vec<usize>,
    len: [usize; N],
    w: [usize; N],
    lp: [f32; N],
    gain: [f32; N],
    damp_a: [f32; N],
    sign_l: [f32; N],
    sign_r: [f32; N],
    sr: f32,
}

impl Fdn {
    fn new(sr: f32, base_samples_48k: [usize; N]) -> Self {
        let scale = sr / 48000.0;
        let mut len = [0usize; N];
        let mut lines = Vec::new();
        let mut mask = Vec::new();
        for i in 0..N {
            len[i] = ((base_samples_48k[i] as f32 * scale) as usize).max(8);
            let cap = (len[i] + 2).next_power_of_two();
            lines.push(vec![0.0; cap]);
            mask.push(cap - 1);
        }
        let sign_l = [1.0, -1.0, 1.0, 1.0, -1.0, 1.0, -1.0, -1.0];
        let sign_r = [1.0, 1.0, -1.0, 1.0, -1.0, -1.0, 1.0, -1.0];
        Self { lines, mask, len, w: [0; N], lp: [0.0; N], gain: [0.0; N], damp_a: [0.5; N], sign_l, sign_r, sr }
    }

    fn clear(&mut self) {
        for l in self.lines.iter_mut() {
            l.iter_mut().for_each(|x| *x = 0.0);
        }
        self.lp = [0.0; N];
    }

    fn set(&mut self, rt60: f32, damp_hz: f32) {
        for i in 0..N {
            self.gain[i] = 10f32.powf(-3.0 * self.len[i] as f32 / (self.sr * rt60.max(0.05)));
        }
        // Damping per pass must scale with line length, or short-line networks over-darken: cumulative
        // HF loss per second ~ (f/fc)^2 * passes_per_second, so fc_i ~ sqrt(1 / len_i).
        for i in 0..N {
            let fc = (damp_hz * (2400.0 * self.sr / 48000.0 / self.len[i] as f32).sqrt()).min(self.sr * 0.45);
            self.damp_a[i] = 1.0 - (-std::f32::consts::TAU * fc / self.sr).exp();
        }
    }

    #[inline]
    fn tick(&mut self, x: f32) -> (f32, f32) {
        let mut y = [0.0f32; N];
        for i in 0..N {
            let r = self.w[i].wrapping_sub(self.len[i] - 1) & self.mask[i];
            let v = self.lines[i][r];
            self.lp[i] += self.damp_a[i] * (v - self.lp[i]);
            y[i] = v;
        }
        let (mut ol, mut or) = (0.0, 0.0);
        for i in 0..N {
            ol += y[i] * self.sign_l[i];
            or += y[i] * self.sign_r[i];
        }
        let mut z = [0.0f32; N];
        for i in 0..N {
            z[i] = self.lp[i] * self.gain[i];
        }
        // in-place fast Walsh-Hadamard, normalised (orthogonal => lossless mixing)
        let mut h = 1;
        while h < N {
            let mut i = 0;
            while i < N {
                for j in i..i + h {
                    let (a, b) = (z[j], z[j + h]);
                    z[j] = a + b;
                    z[j + h] = a - b;
                }
                i += h * 2;
            }
            h *= 2;
        }
        let norm = 1.0 / (N as f32).sqrt();
        for i in 0..N {
            self.w[i] = (self.w[i] + 1) & self.mask[i];
            let inj = if i % 2 == 0 { x } else { -x };
            self.lines[i][self.w[i]] = z[i] * norm + inj * 0.35;
        }
        (ol * 0.5, or * 0.5)
    }
}

struct Slap {
    l: Vec<f32>,
    r: Vec<f32>,
    ml: usize,
    mr: usize,
    w: usize,
    dl: usize,
    dr: usize,
    lpl: f32,
    lpr: f32,
    a: f32,
}

pub struct Reverb {
    open: Fdn,
    room: Fdn,
    slap: Slap,
    pre: Vec<f32>,
    pre_w: usize,
    pre_len: usize,
    in_lp: f32,
    diff_open: [Allpass; 4],
    diff_room: [Allpass; 4],
    // smoothed parameters
    enclosed: f32,
    rt: f32,
    level: f32,
    target: AcousticEnv,
    sr: f32,
    block_counter: u32,
    open_on: bool,
    room_on: bool,
    room_override: bool,
    damp_cur: f32,
    damp_target: f32,
    wet_cur: f32,
    wet_target: f32,
}

impl Reverb {
    pub fn new(sr: f32) -> Self {
        let open = Fdn::new(sr, [1489, 1783, 2137, 2551, 2999, 3541, 4177, 4801]);
        let room = Fdn::new(sr, [191, 241, 307, 389, 463, 547, 641, 727]);
        let dl = (0.263 * sr) as usize;
        let dr = (0.331 * sr) as usize;
        let cap = (dr + 8).next_power_of_two();
        let slap = Slap {
            l: vec![0.0; cap],
            r: vec![0.0; cap],
            ml: cap - 1,
            mr: cap - 1,
            w: 0,
            dl,
            dr,
            lpl: 0.0,
            lpr: 0.0,
            a: 1.0 - (-std::f32::consts::TAU * 2600.0 / sr).exp(),
        };
        let sc = |n: usize| ((n as f32 * sr / 48000.0) as usize).max(2);
        let pre_len = (0.018 * sr) as usize;
        let mut r = Self {
            open,
            room,
            slap,
            pre: vec![0.0; (pre_len + 2).next_power_of_two()],
            pre_w: 0,
            pre_len,
            in_lp: 0.0,
            diff_open: [Allpass::new(sc(142), 0.62), Allpass::new(sc(107), 0.62), Allpass::new(sc(379), 0.6), Allpass::new(sc(277), 0.6)],
            diff_room: [Allpass::new(sc(37), 0.6), Allpass::new(sc(29), 0.6), Allpass::new(sc(71), 0.55), Allpass::new(sc(53), 0.55)],
            enclosed: 0.0,
            rt: 2.6,
            level: 1.0,
            target: AcousticEnv::outdoor(),
            sr,
            block_counter: 0,
            open_on: true,
            room_on: true,
            room_override: false,
            damp_cur: 0.0,
            damp_target: 0.0,
            wet_cur: 1.0,
            wet_target: 1.0,
        };
        r.apply_params();
        r
    }

    pub fn set_env(&mut self, e: AcousticEnv) {
        self.target = AcousticEnv {
            enclosed: e.enclosed.clamp(0.0, 1.0),
            reverb_time_s: e.reverb_time_s.clamp(0.2, 8.0),
            reverb_level: e.reverb_level.clamp(0.0, 4.0),
        };
    }

    /// Dynamic room parameters from geometric propagation. `damping` is 0 (bright) .. 1 (dark);
    /// `wet_scale` multiplies the reverb return level smoothly.
    pub fn set_room(&mut self, decay_s: f32, damping: f32, wet_scale: f32) {
        self.room_override = true;
        self.target.reverb_time_s = decay_s.clamp(0.15, 3.5);
        self.damp_target = damping.clamp(0.0, 1.0);
        self.wet_target = wet_scale.clamp(0.0, 2.5);
    }

    fn apply_params(&mut self) {
        if self.room_override {
            let d = self.damp_cur.clamp(0.0, 1.0);
            self.open.set(self.rt, 2000.0 * (1.0 - 0.45 * d));
            self.room.set(self.rt * 0.95, (9500.0 * (1.0 - 0.78 * d)).max(1800.0));
        } else {
            // The open network uses the full RT60 but stays dark; the room network decays faster
            // and stays bright (reverb_time_s scales both).
            self.open.set(self.rt, 2000.0);
            self.room.set((self.rt * 0.8).min(1.6), 9500.0);
        }
    }

    /// Process one block: mono wet input -> adds stereo return into out_l/out_r.
    pub fn process(&mut self, input: &[f32], out_l: &mut [f32], out_r: &mut [f32]) {
        // block-rate smoothing of environment parameters (~150 ms)
        let k = 0.04;
        self.enclosed += k * (self.target.enclosed - self.enclosed);
        self.rt += k * (self.target.reverb_time_s - self.rt);
        self.level += k * (self.target.reverb_level - self.level);
        self.damp_cur += k * (self.damp_target - self.damp_cur);
        self.wet_cur += k * (self.wet_target - self.wet_cur);
        self.block_counter = self.block_counter.wrapping_add(1);
        self.apply_params();
        let e = self.enclosed;
        let w_open = (1.0 - e).sqrt() * 0.9;
        let w_room = e.sqrt() * 1.1;
        let w_slap = (1.0 - e) * 0.28;
        let lvl = self.level * self.wet_cur;
        let pm = self.pre.len() - 1;
        // Run each network only while it is audible: the unused one is cleared and skipped (saves ~half the cost).
        let open_now = w_open > 2e-3 || w_slap > 2e-3;
        let room_now = w_room > 2e-3;
        if self.open_on && !open_now {
            self.open.clear();
            self.diff_open.iter_mut().for_each(|a| a.clear());
            self.slap.l.iter_mut().for_each(|x| *x = 0.0);
            self.slap.r.iter_mut().for_each(|x| *x = 0.0);
            self.pre.iter_mut().for_each(|x| *x = 0.0);
        }
        if self.room_on && !room_now {
            self.room.clear();
            self.diff_room.iter_mut().for_each(|a| a.clear());
        }
        self.open_on = open_now;
        self.room_on = room_now;
        let in_a = 1.0 - (-std::f32::consts::TAU * 9000.0 / self.sr).exp();
        for n in 0..input.len() {
            let x = input[n];
            self.in_lp += in_a * (x - self.in_lp);
            let (mut ol, mut or, mut sl_, mut sr2) = (0.0, 0.0, 0.0, 0.0);
            if open_now {
                self.pre_w = (self.pre_w + 1) & pm;
                self.pre[self.pre_w] = self.in_lp;
                let xd = self.pre[self.pre_w.wrapping_sub(self.pre_len) & pm];
                let mut xo = xd;
                for a in self.diff_open.iter_mut() {
                    xo = a.tick(xo);
                }
                let (a, b) = self.open.tick(xo);
                ol = a;
                or = b;
                // slapback: stereo ping with soft lowpass and light cross feedback
                let s = &mut self.slap;
                s.w = (s.w + 1) & s.ml;
                let tl = s.l[s.w.wrapping_sub(s.dl) & s.ml];
                let tr = s.r[s.w.wrapping_sub(s.dr) & s.mr];
                s.lpl += s.a * (tl - s.lpl);
                s.lpr += s.a * (tr - s.lpr);
                s.l[s.w] = xd * 0.8 + s.lpr * 0.28;
                s.r[s.w] = xd * 0.8 + s.lpl * 0.28;
                sl_ = s.lpl;
                sr2 = s.lpr;
            }
            let (mut rl, mut rr) = (0.0, 0.0);
            if room_now {
                let mut xr = self.in_lp;
                for a in self.diff_room.iter_mut() {
                    xr = a.tick(xr);
                }
                let (a, b) = self.room.tick(xr);
                rl = a;
                rr = b;
            }
            out_l[n] += (ol * w_open + rl * w_room + sl_ * w_slap) * lvl;
            out_r[n] += (or * w_open + rr * w_room + sr2 * w_slap) * lvl;
        }
    }
}
