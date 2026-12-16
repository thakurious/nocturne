//! One mixer voice: resampling playback (Hermite), click-free parameter ramps, per-voice low-pass
//! (occlusion + air absorption) and the spatialiser (distance gain, constant-power pan, interaural
//! time difference, head shadow, front/back cue, Doppler, distance-driven reverb send).
//!
//! Informed by: SoLoud guide (voice slots, per-block gain ramps, virtual voices that keep advancing
//! their read position without being summed) and the Steam Audio guide (parametric direct-path
//! spatialisation; we skip HRTF convolution).

use crate::types::{Bus, SoundBuffer};
use nocturne_core::Vec3;

pub const BLOCK: usize = 128;
pub const EAR_LINE: usize = 128;
pub const SPEED_OF_SOUND: f32 = 343.0;

#[derive(Clone, Copy, Debug)]
pub struct Listener {
    pub pos: Vec3,
    pub fwd: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub vel: Vec3,
}

impl Listener {
    pub fn new(pos: Vec3, fwd: Vec3, up: Vec3, vel: Vec3) -> Self {
        let fwd = if fwd.length_squared() > 1e-8 { fwd.normalize() } else { -Vec3::Z };
        let mut right = fwd.cross(up);
        if right.length_squared() < 1e-8 {
            right = fwd.cross(Vec3::Y);
            if right.length_squared() < 1e-8 {
                right = Vec3::X;
            }
        }
        let right = right.normalize();
        let up = right.cross(fwd).normalize();
        Self { pos, fwd, right, up, vel }
    }
}

impl Default for Listener {
    fn default() -> Self {
        Self::new(Vec3::ZERO, -Vec3::Z, Vec3::Y, Vec3::ZERO)
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct BlockParams {
    pub gl: f32,
    pub gr: f32,
    pub wet: f32,
    pub rate: f32,
    pub lp_a: f32,
    pub sh_l: f32,
    pub sh_r: f32,
    pub back_k: f32,
    pub dly_l: f32,
    pub dly_r: f32,
}

pub struct Voice {
    pub active: bool,
    pub id: u32,
    pub sound: u32,
    pub bus: Bus,
    pub gain: f32,
    pub pitch: f32,
    pub looped: bool,
    pub spatial: bool,
    pub pos: Vec3,
    pub vel: Vec3,
    pub min_d: f32,
    pub max_d: f32,
    pub rolloff: f32,
    pub priority: u8,
    pub occlusion: f32,
    pub reverb_send: f32,
    /// Explicit low-pass cutoff override from geometric propagation (None = legacy occlusion curve).
    pub lowpass_hz: Option<f32>,
    /// Directional apparent position (e.g. an open doorway) when diffraction dominates.
    pub apparent_pos: Option<Vec3>,
    /// Output frames still to wait before playback begins.
    pub delay_frames: f32,
    /// Read position in source frames.
    pub phase: f64,
    /// Frames of stop-fade remaining (None = not stopping) and its total length.
    pub stop_left: f32,
    pub stop_total: f32,
    pub stopping: bool,
    /// Currently selected for mixing.
    pub real: bool,
    /// Was summed in the previous block (needed to ramp promotions/demotions).
    pub was_mixed: bool,
    pub score: f32,
    pub prev: BlockParams,
    pub tgt: BlockParams,
    pub has_prev: bool,
    pub dop_s: f32,
    pub age_blocks: u32,
    lp1: f32,
    lp2: f32,
    lp1r: f32,
    lp2r: f32,
    back_lp: f32,
    sh_l_z: f32,
    sh_r_z: f32,
    dl: [f32; EAR_LINE],
    dl_w: usize,
}

#[inline]
fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// One-pole coefficient for cutoff `fc`, blending to a bypass (1.0) as fc rises above 10 kHz so that
/// "open" voices are transparent.
#[inline]
pub fn lp_coef(fc: f32, sr: f32) -> f32 {
    // one-pole coefficient via the bilinear form w/(1+w): no transcendental call, accurate below ~sr/6
    let w = std::f32::consts::TAU * fc.clamp(20.0, sr * 0.45) / sr;
    let a = w / (1.0 + w);
    let b = smoothstep(9000.0, 19000.0, fc);
    a + (1.0 - a) * b
}

/// Inverse-distance attenuation with min/max clamp and a fade to silence between max and 1.5 max.
#[inline]
pub fn distance_gain(d: f32, min: f32, max: f32, rolloff: f32) -> f32 {
    let min = min.max(0.01);
    let max = max.max(min);
    let dc = d.clamp(min, max);
    let mut g = min / (min + rolloff.max(0.0) * (dc - min));
    if d > max {
        g *= 1.0 - smoothstep(max, max * 1.5, d);
    }
    g
}

#[inline(always)]
fn hermite(y0: f32, y1: f32, y2: f32, y3: f32, f: f32) -> f32 {
    let c1 = 0.5 * (y2 - y0);
    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    ((c3 * f + c2) * f + c1) * f + y1
}

#[inline]
fn fetch(buf: &[f32], nch: usize, ch: usize, frames: isize, looped: bool, i: isize) -> f32 {
    let i = if looped {
        i.rem_euclid(frames)
    } else if i < 0 || i >= frames {
        return 0.0;
    } else {
        i
    };
    buf[i as usize * nch + ch]
}

#[inline]
fn read_cubic(snd: &SoundBuffer, ch: usize, looped: bool, pos: f64) -> f32 {
    let nch = snd.channels as usize;
    let frames = snd.frames() as isize;
    let i = pos.floor() as isize;
    let f = (pos - i as f64) as f32;
    if i >= 1 && i + 2 < frames {
        let b = &snd.samples;
        let o = i as usize;
        return hermite(b[(o - 1) * nch + ch], b[o * nch + ch], b[(o + 1) * nch + ch], b[(o + 2) * nch + ch], f);
    }
    let g = |k: isize| fetch(&snd.samples, nch, ch, frames, looped, i + k);
    hermite(g(-1), g(0), g(1), g(2), f)
}

impl Voice {
    pub fn new() -> Self {
        Self {
            active: false,
            id: 0,
            sound: 0,
            bus: Bus::Sfx,
            gain: 1.0,
            pitch: 1.0,
            looped: false,
            spatial: false,
            pos: Vec3::ZERO,
            vel: Vec3::ZERO,
            min_d: 1.0,
            max_d: 100.0,
            rolloff: 1.0,
            priority: 128,
            occlusion: 0.0,
            reverb_send: 0.0,
            lowpass_hz: None,
            apparent_pos: None,
            delay_frames: 0.0,
            phase: 0.0,
            stop_left: 0.0,
            stop_total: 0.0,
            stopping: false,
            real: false,
            was_mixed: false,
            score: 0.0,
            prev: BlockParams::default(),
            tgt: BlockParams::default(),
            has_prev: false,
            dop_s: 1.0,
            age_blocks: 0,
            lp1: 0.0,
            lp2: 0.0,
            lp1r: 0.0,
            lp2r: 0.0,
            back_lp: 0.0,
            sh_l_z: 0.0,
            sh_r_z: 0.0,
            dl: [0.0; EAR_LINE],
            dl_w: 0,
        }
    }

    pub fn reset_dsp(&mut self) {
        self.lp1 = 0.0;
        self.lp2 = 0.0;
        self.lp1r = 0.0;
        self.lp2r = 0.0;
        self.back_lp = 0.0;
        self.sh_l_z = 0.0;
        self.sh_r_z = 0.0;
        self.dl = [0.0; EAR_LINE];
        self.dl_w = 0;
        self.has_prev = false;
        self.was_mixed = false;
        self.real = false;
        self.age_blocks = 0;
        self.dop_s = 1.0;
        self.stopping = false;
        self.lowpass_hz = None;
        self.apparent_pos = None;
    }

    /// Geometry relative to the listener: (distance, lateral x in [-1,1] (+right), front z (+ahead), doppler factor).
    fn geometry(&self, l: &Listener) -> (f32, f32, f32, f32) {
        let rel = self.pos - l.pos;
        let d = rel.length();
        if d < 0.05 {
            return (d, 0.0, 1.0, 1.0);
        }
        let dir_rel = match self.apparent_pos {
            Some(p) if (p - l.pos).length_squared() > 1e-6 => p - l.pos,
            _ => rel,
        };
        let u = dir_rel.normalize();
        let dop = (SPEED_OF_SOUND + l.vel.dot(u)) / (SPEED_OF_SOUND + self.vel.dot(u)).max(50.0);
        (d, u.dot(l.right).clamp(-1.0, 1.0), u.dot(l.fwd).clamp(-1.0, 1.0), dop.clamp(0.5, 2.0))
    }

    /// Dry audibility used for ranking: gain x distance attenuation x occlusion x priority weight.
    pub fn audibility(&self, l: &Listener) -> f32 {
        let dg = if self.spatial {
            let d = (self.pos - l.pos).length();
            distance_gain(d, self.min_d, self.max_d, self.rolloff)
        } else {
            1.0
        };
        self.gain * dg * (1.0 - 0.65 * self.occlusion.clamp(0.0, 1.0)) * (0.5 + self.priority as f32 / 128.0)
    }

    /// Compute this block's target parameters. `fade` is the extra multiplier from stop/promotion fades.
    pub fn compute_targets(&mut self, l: &Listener, sr: f32, src_rate: f32, time_scale: f32, fade: f32) -> BlockParams {
        let occ = self.occlusion.clamp(0.0, 1.0);
        let (dist, x, z, dop) = if self.spatial { self.geometry(l) } else { (0.0, 0.0, 1.0, 1.0) };
        self.dop_s += 0.35 * (dop - self.dop_s);
        let dist_g = if self.spatial { distance_gain(dist, self.min_d, self.max_d, self.rolloff) } else { 1.0 };
        let vg = self.gain * dist_g * (1.0 - 0.65 * occ) * fade;
        let ts = if matches!(self.bus, Bus::Ui | Bus::Music) { 1.0 } else { time_scale };
        let rate = src_rate / sr * self.pitch.max(0.01) * self.dop_s * ts;

        let fc_air = (20000.0 / (1.0 + dist / 45.0)).max(700.0);
        let fc = if let Some(override_hz) = self.lowpass_hz {
            fc_air.min(override_hz.clamp(200.0, 20000.0))
        } else if occ > 0.0 {
            fc_air * 0.03f32.powf(occ)
        } else {
            fc_air
        };

        let mut p = BlockParams { rate, lp_a: lp_coef(fc, sr), sh_l: 1.0, sh_r: 1.0, ..Default::default() };
        let wet_amt = {
            let near = dist_g.sqrt();
            let send = self.reverb_send + if self.spatial { 0.5 * (1.0 - near) } else { 0.0 };
            self.gain * fade * (1.0 - 0.5 * occ) * near * send
        };
        p.wet = wet_amt;
        if self.spatial {
            let spread = dist / (dist + 0.4);
            let pan = (x * 0.85 * spread).clamp(-1.0, 1.0);
            // constant-power pan law without trig: gl^2 + gr^2 = 1
            p.gl = vg * (0.5 * (1.0 - pan)).sqrt();
            p.gr = vg * (0.5 * (1.0 + pan)).sqrt();
            // interaural time difference (Woodworth) and head shadow apply to the far ear only
            let itd = |s: f32| 0.0875 / SPEED_OF_SOUND * (s.asin() + s) * sr;
            if x > 0.0 {
                p.dly_l = itd(x).min((EAR_LINE - 4) as f32);
                p.sh_l = lp_coef(20000.0 * 0.17f32.powf(x), sr);
                p.sh_r = 1.0;
            } else {
                p.dly_r = itd(-x).min((EAR_LINE - 4) as f32);
                p.sh_r = lp_coef(20000.0 * 0.17f32.powf(-x), sr);
                p.sh_l = 1.0;
            }
            p.back_k = 0.5 * smoothstep(0.0, 1.0, (-z).max(0.0));
        } else {
            p.gl = vg * std::f32::consts::FRAC_1_SQRT_2;
            p.gr = p.gl;
        }
        p
    }

    /// Advance without producing audio (virtual voice). Returns false if the voice ended.
    pub fn advance_virtual(&mut self, snd: &SoundBuffer, n: usize, rate: f32) -> bool {
        // Whole frames only. A remainder shorter than this block is kept, so the block where the
        // voice is finally mixed still has it and `render` can place the onset on the right sample.
        let whole = self.delay_frames.floor().min(n as f32);
        if whole > 0.0 {
            self.delay_frames -= whole;
        }
        let n = n as f32 - whole;
        let frames = snd.frames() as f64;
        self.phase += rate as f64 * n as f64;
        if self.looped {
            if frames > 0.0 {
                self.phase = self.phase.rem_euclid(frames);
            }
            true
        } else {
            self.phase < frames
        }
    }

    /// Render `n` frames, accumulating into `out_l/out_r` (dry) and `wet` (mono reverb send).
    /// Returns false when the sound reached its end.
    ///
    /// Processing is staged (resample -> low-pass -> spatialise -> accumulate) over small stack
    /// arrays: each stage is a tight loop the compiler can pipeline/vectorise. Gains, delays and pitch
    /// ramp linearly across the block (click-free); filter coefficients are held per block.
    pub fn render(&mut self, snd: &SoundBuffer, n: usize, out_l: &mut [f32], out_r: &mut [f32], wet: &mut [f32], bus_gain: f32) -> bool {
        let skip = (self.delay_frames as usize).min(n);
        self.delay_frames -= skip as f32;
        let p0 = if self.has_prev { self.prev } else { self.tgt };
        let p1 = self.tgt;
        let inv_n = 1.0 / n as f32;
        let nch = snd.channels.max(1) as usize;
        let frames = snd.frames();
        let frames_f = frames as f64;
        let looped = self.looped;
        let buf = &snd.samples[..];
        let mut a_l_arr = [0.0f32; BLOCK];
        let mut a_r_arr = [0.0f32; BLOCK];
        let (a_l, a_r) = (&mut a_l_arr[..n], &mut a_r_arr[..n]);
        let (out_l, out_r, wet) = (&mut out_l[..n], &mut out_r[..n], &mut wet[..n]);

        // ---- stage A: resample (Hermite) ----
        let r0 = p0.rate;
        let dr = (p1.rate - p0.rate) * inv_n;
        let mut end = n;
        let mut alive = true;
        let mut ph = self.phase;
        for k in skip..n {
            if !looped && ph >= frames_f {
                alive = false;
                end = k;
                break;
            }
            if nch >= 2 {
                a_l[k] = read_cubic(snd, 0, looped, ph);
                a_r[k] = read_cubic(snd, 1, looped, ph);
            } else {
                let ip = ph as usize;
                let f = (ph - ip as f64) as f32;
                a_l[k] = if ip >= 1 && ip + 2 < frames { hermite(buf[ip - 1], buf[ip], buf[ip + 1], buf[ip + 2], f) } else { read_cubic(snd, 0, looped, ph) };
            }
            ph += (r0 + dr * (k + 1 - skip.min(k + 1)) as f32 + dr * skip as f32) as f64;
            if looped && ph >= frames_f {
                ph -= frames_f;
                if ph >= frames_f {
                    ph = ph.rem_euclid(frames_f);
                }
            }
        }
        self.phase = ph;

        // ---- stage B: occlusion / air-absorption low-pass (two one-poles) ----
        let a = p1.lp_a;
        let (mut z1, mut z2) = (self.lp1, self.lp2);
        if a < 0.9995 {
            for x in a_l[skip..end].iter_mut() {
                z1 += a * (*x - z1);
                z2 += a * (z1 - z2);
                *x = z2;
            }
        } else {
            z1 = a_l[end.saturating_sub(1).max(skip).min(n - 1)];
            z2 = z1;
        }
        self.lp1 = z1;
        self.lp2 = z2;
        if nch >= 2 {
            let (mut y1, mut y2) = (self.lp1r, self.lp2r);
            for x in a_r[skip..end].iter_mut() {
                y1 += a * (*x - y1);
                y2 += a * (y1 - y2);
                *x = y2;
            }
            self.lp1r = y1;
            self.lp2r = y2;
        }

        // ---- stage C: spatialise + accumulate ----
        let gl0 = p0.gl;
        let dgl = (p1.gl - p0.gl) * inv_n;
        let gr0 = p0.gr;
        let dgr = (p1.gr - p0.gr) * inv_n;
        let w0 = p0.wet * bus_gain;
        let dw = (p1.wet - p0.wet) * bus_gain * inv_n;
        if nch >= 2 {
            for k in skip..end {
                let t = (k + 1) as f32;
                out_l[k] += a_l[k] * (gl0 + dgl * t) * std::f32::consts::SQRT_2;
                out_r[k] += a_r[k] * (gr0 + dgr * t) * std::f32::consts::SQRT_2;
                wet[k] += 0.5 * (a_l[k] + a_r[k]) * (w0 + dw * t);
            }
        } else {
            if p0.back_k > 0.0 || p1.back_k > 0.0 {
                let b0 = p0.back_k;
                let db = (p1.back_k - p0.back_k) * inv_n;
                let mut z = self.back_lp;
                for k in skip..end {
                    z += 0.45 * (a_l[k] - z);
                    a_l[k] -= (b0 + db * (k + 1) as f32) * (a_l[k] - z);
                }
                self.back_lp = z;
            }
            for (k, (w, x)) in wet[..end].iter_mut().zip(a_l[..end].iter()).enumerate().skip(skip) {
                *w += *x * (w0 + dw * (k + 1) as f32);
            }
            if self.spatial {
                let (dl0, dl_l, dr0, dd_r) = (p0.dly_l, (p1.dly_l - p0.dly_l) * inv_n, p0.dly_r, (p1.dly_r - p0.dly_r) * inv_n);
                let (sl, sr_) = (p1.sh_l, p1.sh_r);
                let (mut zl, mut zr) = (self.sh_l_z, self.sh_r_z);
                let mut w = self.dl_w;
                for k in skip..end {
                    let t = (k + 1) as f32;
                    w = (w + 1) & (EAR_LINE - 1);
                    self.dl[w] = a_l[k];
                    let (dl, dr_) = (dl0 + dl_l * t, dr0 + dd_r * t);
                    let (il, ir) = (dl as usize, dr_ as usize);
                    let (fl, fr) = (dl - il as f32, dr_ - ir as f32);
                    let (l0, l1) = (self.dl[w.wrapping_sub(il) & (EAR_LINE - 1)], self.dl[w.wrapping_sub(il + 1) & (EAR_LINE - 1)]);
                    let (r0_, r1) = (self.dl[w.wrapping_sub(ir) & (EAR_LINE - 1)], self.dl[w.wrapping_sub(ir + 1) & (EAR_LINE - 1)]);
                    zl += sl * ((l0 + (l1 - l0) * fl) - zl);
                    zr += sr_ * ((r0_ + (r1 - r0_) * fr) - zr);
                    out_l[k] += zl * (gl0 + dgl * t);
                    out_r[k] += zr * (gr0 + dgr * t);
                }
                self.dl_w = w;
                self.sh_l_z = zl;
                self.sh_r_z = zr;
            } else {
                for (k, ((ol, or), x)) in out_l[..end].iter_mut().zip(out_r[..end].iter_mut()).zip(a_l[..end].iter()).enumerate().skip(skip) {
                    let t = (k + 1) as f32;
                    *ol += *x * (gl0 + dgl * t);
                    *or += *x * (gr0 + dgr * t);
                }
            }
        }
        self.prev = p1;
        self.has_prev = true;
        alive
    }
}
