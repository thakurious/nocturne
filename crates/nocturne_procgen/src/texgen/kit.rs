//! Texture-synthesis toolkit: float fields over the unit torus, so every operation tiles.
//!
//! Structure follows the Material Maker guide's mental model (generators -> filters -> combiners, with a final
//! "material output" node that packs albedo / normal / ORM), but as plain Rust values evaluated eagerly instead of a
//! compiled shader graph. All coordinates are u,v in [0,1) and wrap.

use crate::noise::*;
use nocturne_core::{Rng, TextureData, TextureKind};

pub type Rgb = [f32; 3];

/// Colour from sRGB bytes.
pub fn c(r: i32, g: i32, b: i32) -> Rgb {
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0]
}
#[inline]
pub fn mixc(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}
#[inline]
pub fn scalec(a: Rgb, k: f32) -> Rgb {
    [a[0] * k, a[1] * k, a[2] * k]
}
/// Piecewise-linear colour ramp over t (stops sorted by position).
pub fn ramp(t: f32, stops: &[(f32, Rgb)]) -> Rgb {
    if t <= stops[0].0 {
        return stops[0].1;
    }
    for w in stops.windows(2) {
        if t <= w[1].0 {
            return mixc(w[0].1, w[1].1, (t - w[0].0) / (w[1].0 - w[0].0).max(1e-6));
        }
    }
    stops[stops.len() - 1].1
}
#[inline]
pub fn sstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[derive(Clone)]
pub struct Field {
    pub n: usize,
    pub d: Vec<f32>,
}

impl Field {
    pub fn new(n: usize, v: f32) -> Self {
        Self { n, d: vec![v; n * n] }
    }
    /// Evaluate `f(u, v)` at pixel centres.
    pub fn from_fn(n: usize, f: impl Fn(f32, f32) -> f32) -> Self {
        let inv = 1.0 / n as f32;
        let mut d = Vec::with_capacity(n * n);
        for y in 0..n {
            let v = (y as f32 + 0.5) * inv;
            for x in 0..n {
                d.push(f((x as f32 + 0.5) * inv, v));
            }
        }
        Self { n, d }
    }
    #[inline]
    pub fn at(&self, x: i32, y: i32) -> f32 {
        let m = self.n as i32 - 1; // n is a power of two in practice, but wrap generically below
        if self.n.is_power_of_two() {
            self.d[((y & m) as usize) * self.n + (x & m) as usize]
        } else {
            self.d[(y.rem_euclid(self.n as i32) as usize) * self.n + x.rem_euclid(self.n as i32) as usize]
        }
    }
    /// Bilinear sample at u,v with wrap.
    pub fn sample(&self, u: f32, v: f32) -> f32 {
        let (fx, fy) = (u * self.n as f32 - 0.5, v * self.n as f32 - 0.5);
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let (x0, y0) = (x0 as i32, y0 as i32);
        let a = self.at(x0, y0) * (1.0 - tx) + self.at(x0 + 1, y0) * tx;
        let b = self.at(x0, y0 + 1) * (1.0 - tx) + self.at(x0 + 1, y0 + 1) * tx;
        a + (b - a) * ty
    }
    pub fn map(&self, f: impl Fn(f32) -> f32) -> Field {
        Field { n: self.n, d: self.d.iter().map(|&x| f(x)).collect() }
    }
    pub fn zip(&self, o: &Field, f: impl Fn(f32, f32) -> f32) -> Field {
        Field { n: self.n, d: self.d.iter().zip(&o.d).map(|(&a, &b)| f(a, b)).collect() }
    }
    pub fn add(&self, o: &Field) -> Field {
        self.zip(o, |a, b| a + b)
    }
    pub fn sub(&self, o: &Field) -> Field {
        self.zip(o, |a, b| a - b)
    }
    pub fn mul(&self, o: &Field) -> Field {
        self.zip(o, |a, b| a * b)
    }
    pub fn max(&self, o: &Field) -> Field {
        self.zip(o, f32::max)
    }
    pub fn mulk(&self, k: f32) -> Field {
        self.map(|x| x * k)
    }
    pub fn addk(&self, k: f32) -> Field {
        self.map(|x| x + k)
    }
    pub fn invert(&self) -> Field {
        self.map(|x| 1.0 - x)
    }
    /// Linear remap lo..hi -> 0..1, clamped.
    pub fn levels(&self, lo: f32, hi: f32) -> Field {
        let k = 1.0 / (hi - lo).max(1e-6);
        self.map(|x| ((x - lo) * k).clamp(0.0, 1.0))
    }
    pub fn smooth(&self, lo: f32, hi: f32) -> Field {
        self.map(|x| sstep(lo, hi, x))
    }
    pub fn contrast(&self, k: f32) -> Field {
        self.map(|x| ((x - 0.5) * k + 0.5).clamp(0.0, 1.0))
    }
    pub fn powf(&self, p: f32) -> Field {
        self.map(|x| x.max(0.0).powf(p))
    }
    pub fn clamp01(&self) -> Field {
        self.map(|x| x.clamp(0.0, 1.0))
    }
    /// `self * (1 - m) + other * m`
    pub fn mix(&self, other: &Field, m: &Field) -> Field {
        Field { n: self.n, d: (0..self.d.len()).map(|i| self.d[i] + (other.d[i] - self.d[i]) * m.d[i]).collect() }
    }
    pub fn mean(&self) -> f32 {
        self.d.iter().sum::<f32>() / self.d.len() as f32
    }
    /// Wrap-aware box blur (two passes ~ triangle kernel), radius in pixels.
    pub fn blur(&self, r: usize) -> Field {
        if r == 0 {
            return self.clone();
        }
        let mut cur = self.clone();
        for _ in 0..2 {
            cur = cur.blur_pass(r, true);
            cur = cur.blur_pass(r, false);
        }
        cur
    }
    fn blur_pass(&self, r: usize, horiz: bool) -> Field {
        let n = self.n;
        let ri = r as i32;
        let norm = 1.0 / (2 * r + 1) as f32;
        let mut out = vec![0.0f32; n * n];
        for line in 0..n {
            let get = |k: i32| -> f32 {
                let k = k.rem_euclid(n as i32) as usize;
                if horiz { self.d[line * n + k] } else { self.d[k * n + line] }
            };
            let mut sum = 0.0;
            for k in -ri..=ri {
                sum += get(k);
            }
            for k in 0..n as i32 {
                let v = sum * norm;
                if horiz { out[line * n + k as usize] = v } else { out[k as usize * n + line] = v }
                sum += get(k + ri + 1) - get(k - ri);
            }
        }
        Field { n, d: out }
    }
    /// Convex-edge mask from curvature: positive where the surface sticks out relative to its blurred self.
    pub fn convexity(&self, r: usize) -> Field {
        self.sub(&self.blur(r))
    }
    /// Cavity mask: positive in crevices.
    pub fn cavity(&self, r: usize) -> Field {
        self.blur(r).sub(self)
    }
    /// One-sided horizontal blur pass (public wrapper on the private box-blur kernel); used by O-STREAK to soften
    /// gravity runs across their width without smearing them vertically.
    pub fn blur_h(&self, r: usize) -> Field {
        if r == 0 {
            self.clone()
        } else {
            self.blur_pass(r, true)
        }
    }
    /// O-CURV: signed curvature (Laplacian of a blurred height minus height), gain-normalised to 0.5-centred 0..1.
    /// Positive (>0.5) on convex ridges/edges, negative (<0.5) in concave valleys. `r` is the blur radius in px
    /// (make it a physical size: small r for chip-scale wear, large r for broad wear).
    pub fn curvature(&self, r: usize, gain: f32) -> Field {
        self.blur(r).sub(self).map(|c| (0.5 - c * gain).clamp(0.0, 1.0))
    }
    /// Convex part of curvature as a 0..1 mask (`smoothstep` band above the midpoint).
    pub fn convex_mask(&self, r: usize, gain: f32, a: f32, b: f32) -> Field {
        self.curvature(r, gain).smooth(0.5 + a, 0.5 + b)
    }
    /// Concave part of curvature as a 0..1 mask.
    pub fn concave_mask(&self, r: usize, gain: f32, a: f32, b: f32) -> Field {
        self.curvature(r, gain).map(|c| 1.0 - c).smooth(0.5 + a, 0.5 + b)
    }
    /// O-AO: heightfield horizon ambient occlusion. Marches `dirs` directions out to `radius_px` in `steps`,
    /// tracks the steepest horizon angle, `AO = 1 - mean_dirs(sin(angle))`. `height_scale` converts the field's
    /// 0..1 range into the same units as `radius_px` (texels), i.e. it is the physical height amplitude in texels.
    pub fn ao_horizon(&self, radius_px: f32, dirs: usize, steps: usize, height_scale: f32) -> Field {
        let n = self.n;
        let inv = 1.0 / n as f32;
        let mut out = vec![0.0f32; n * n];
        for y in 0..n {
            for x in 0..n {
                let h0 = self.at(x as i32, y as i32);
                let mut acc = 0.0f32;
                for d in 0..dirs {
                    let a = d as f32 / dirs as f32 * std::f32::consts::TAU;
                    let (ca, sa) = (a.cos(), a.sin());
                    let mut max_tan: f32 = 0.0;
                    for s in 1..=steps {
                        let t = s as f32 / steps as f32 * radius_px;
                        let h = self.sample((x as f32 + ca * t) * inv, (y as f32 + sa * t) * inv);
                        let rise = (h - h0) * height_scale;
                        max_tan = max_tan.max(rise / t.max(0.5));
                    }
                    acc += max_tan.atan().clamp(0.0, std::f32::consts::FRAC_PI_2).sin();
                }
                out[y * n + x] = (1.0 - acc / dirs as f32).clamp(0.0, 1.0);
            }
        }
        Field { n, d: out }
    }
    /// O-SLOPEBLUR: smear/erode `self` along the gradient of `slope`, `samples` taps over a run of
    /// `intensity * n` texels. `mode`: Min eats bright areas (erosion of masks), Max dilates/streaks, Blur averages.
    pub fn slope_blur(&self, slope: &Field, mode: SlopeMode, samples: usize, intensity: f32) -> Field {
        let n = self.n;
        let inv = 1.0 / n as f32;
        let step_len = intensity * n as f32;
        let mut out = vec![0.0f32; n * n];
        for y in 0..n {
            for x in 0..n {
                let gx = slope.at(x as i32 + 1, y as i32) - slope.at(x as i32 - 1, y as i32);
                let gy = slope.at(x as i32, y as i32 + 1) - slope.at(x as i32, y as i32 - 1);
                let gl = (gx * gx + gy * gy).sqrt().max(1e-5);
                let (dx, dy) = (gx / gl, gy / gl);
                let mut acc = match mode {
                    SlopeMode::Min => f32::MAX,
                    SlopeMode::Max => f32::MIN,
                    SlopeMode::Blur => 0.0,
                };
                for i in 0..=samples {
                    let t = i as f32 / samples as f32 * step_len;
                    let v = self.sample((x as f32 - dx * t) * inv, (y as f32 - dy * t) * inv);
                    acc = match mode {
                        SlopeMode::Min => acc.min(v),
                        SlopeMode::Max => acc.max(v),
                        SlopeMode::Blur => acc + v,
                    };
                }
                out[y * n + x] = if mode == SlopeMode::Blur { acc / (samples + 1) as f32 } else { acc };
            }
        }
        Field { n, d: out }
    }
    /// O-WARP: directional warp. Displaces the lookup position by `mask * amount_px` along `angle`.
    /// `two_sided`: use `mask - 0.5` (bends an edge both ways) instead of `mask` (one-sided push).
    pub fn warp_dir(&self, mask: &Field, angle: f32, amount_px: f32, two_sided: bool) -> Field {
        let n = self.n;
        let (ca, sa) = (angle.cos(), angle.sin());
        Field::from_fn(n, |u, v| {
            let m = mask.sample(u, v);
            let m = if two_sided { m - 0.5 } else { m };
            let off = m * amount_px / n as f32;
            self.sample(u + ca * off, v + sa * off)
        })
    }
    /// O-BIASGAIN: Perlin-Hoffert gain curve, `r` = 0.5 identity, `r` > 0.5 sharpens (more contrast at the
    /// midpoint), `r` < 0.5 softens.
    pub fn gain(&self, r: f32) -> Field {
        self.map(|x| gain(x.clamp(0.0, 1.0), r))
    }
    /// Anisotropic/directional blur: averages `self` along `angle` over a run of `len_px` texels (sparse taps,
    /// capped at 48, so cost does not scale with `len_px`). Use for brushed-metal highlight smoothing.
    pub fn aniso_blur(&self, len_px: f32, angle: f32) -> Field {
        if len_px <= 0.5 {
            return self.clone();
        }
        let n = self.n;
        let inv = 1.0 / n as f32;
        let (ca, sa) = (angle.cos(), angle.sin());
        let steps = (len_px.min(48.0).max(4.0)) as usize;
        let mut out = vec![0.0f32; n * n];
        for y in 0..n {
            for x in 0..n {
                let mut sum = 0.0;
                for s in 0..steps {
                    let t = (s as f32 / (steps - 1) as f32 - 0.5) * len_px;
                    sum += self.sample((x as f32 + ca * t) * inv, (y as f32 + sa * t) * inv);
                }
                out[y * n + x] = sum / steps as f32;
            }
        }
        Field { n, d: out }
    }
    /// O-HISTSCAN helper: the threshold `t` such that `self >= t` covers approximately `fraction` of the area
    /// (keeps a material's look stable when upstream noise statistics change).
    pub fn coverage_threshold(&self, fraction: f32) -> f32 {
        let mut v = self.d.clone();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let idx = ((1.0 - fraction).clamp(0.0, 1.0) * (v.len() - 1) as f32).round() as usize;
        v[idx]
    }
    /// Histogram-scan mask: soft window of `width` centred on `pos`, softness `contrast` (both in the field's
    /// own units, nominally 0..1). Equivalent to a Levels pair.
    pub fn hist_scan(&self, pos: f32, width: f32, contrast: f32) -> Field {
        let lo = pos - width * 0.5;
        let hi = pos + width * 0.5;
        self.map(|x| sstep(lo - contrast, lo + contrast, x) * (1.0 - sstep(hi - contrast, hi + contrast, x)))
    }
    /// Wrap-aware tangent-space normal from this height field (Sobel). `strength` is slope gain at 256 px; the
    /// look is resolution independent.
    pub fn normals(&self, strength: f32) -> Vec<[f32; 3]> {
        let n = self.n as i32;
        let k = strength * self.n as f32 / 256.0 / 8.0;
        let mut out = Vec::with_capacity(self.d.len());
        for y in 0..n {
            for x in 0..n {
                let h = |dx: i32, dy: i32| self.at(x + dx, y + dy);
                let gx = (h(1, -1) + 2.0 * h(1, 0) + h(1, 1)) - (h(-1, -1) + 2.0 * h(-1, 0) + h(-1, 1));
                let gy = (h(-1, 1) + 2.0 * h(0, 1) + h(1, 1)) - (h(-1, -1) + 2.0 * h(0, -1) + h(1, -1));
                let v = [-gx * k, gy * k, 1.0];
                let l = (v[0] * v[0] + v[1] * v[1] + 1.0).sqrt();
                out.push([v[0] / l, v[1] / l, 1.0 / l]);
            }
        }
        out
    }
}

// ------------------------------------------------------------------------------------------------
// derived-mask operators (section 3 of the materials-terrain-modelling brief)
// ------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SlopeMode {
    Min,
    Max,
    Blur,
}

/// Perlin-Hoffert bias-gain S-curve: `r=0.5` is identity, `r>0.5` sharpens the midpoint, `r<0.5` softens it.
#[inline]
pub fn gain(x: f32, r: f32) -> f32 {
    let r = r.clamp(0.001, 0.999);
    let k = (1.0 - r).ln() / 0.5f32.ln();
    if x < 0.5 { 0.5 * (2.0 * x).powf(k) } else { 1.0 - 0.5 * (2.0 - 2.0 * x).powf(k) }
}

/// O-GATE: clustering "where" gate. Low-frequency fbm raised to a power inside a narrow smoothstep band, so a
/// mask multiplied by this is rare-but-clustered instead of spread evenly (the fix for the D1 "polka dot" look).
/// `floor` (0.05..0.2) keeps damage never exactly zero outside the gated regions.
pub fn gate(n: usize, period: i32, seed: u32, lo: f32, hi: f32, power: f32, floor: f32) -> Field {
    fbm(n, period, seed, 4).smooth(lo, hi).powf(power).map(|g| floor + (1.0 - floor) * g)
}

/// O-EDT: Euclidean distance transform (toroidal, via jump flooding) of a binary mask (`mask >= thresh` =
/// "inside"). Returns, for every texel, the distance in texels to the nearest inside/outside boundary. Exact on
/// the JFA's sample grid for the common cases (discs, bands, stripes); approximate in rare multi-seed ties, which
/// is the standard trade-off for an O(n^2 log n) wrap-aware transform.
pub fn distance_transform(mask: &Field, thresh: f32) -> Field {
    let n = mask.n;
    let ni = n as i32;
    const NONE: i32 = i32::MIN;
    let inside = |x: i32, y: i32| -> bool { mask.at(x, y) >= thresh };
    let mut sx = vec![NONE; n * n];
    let mut sy = vec![NONE; n * n];
    for y in 0..ni {
        for x in 0..ni {
            let me = inside(x, y);
            if me != inside(x + 1, y) || me != inside(x - 1, y) || me != inside(x, y + 1) || me != inside(x, y - 1) {
                let idx = (y as usize) * n + x as usize;
                sx[idx] = x;
                sy[idx] = y;
            }
        }
    }
    let wrap_delta = |a: i32, b: i32| -> f32 {
        let mut d = (a - b) as f32;
        if d > ni as f32 * 0.5 {
            d -= ni as f32;
        }
        if d < -(ni as f32) * 0.5 {
            d += ni as f32;
        }
        d
    };
    let d2 = |x: i32, y: i32, px: i32, py: i32| -> f32 {
        let dx = wrap_delta(x, px);
        let dy = wrap_delta(y, py);
        dx * dx + dy * dy
    };
    let any_seed = sx.iter().any(|&v| v != NONE);
    if any_seed {
        let mut step = (ni.max(1) as u32).next_power_of_two() as i32 / 2;
        while step >= 1 {
            let (mut nx, mut ny) = (sx.clone(), sy.clone());
            for y in 0..ni {
                for x in 0..ni {
                    let idx = (y as usize) * n + x as usize;
                    let (mut bx, mut by) = (sx[idx], sy[idx]);
                    let mut best = if bx != NONE { d2(x, y, bx, by) } else { f32::MAX };
                    for &(ox, oy) in &[(-step, 0), (step, 0), (0, -step), (0, step), (-step, -step), (-step, step), (step, -step), (step, step)] {
                        let (qx, qy) = ((x + ox).rem_euclid(ni), (y + oy).rem_euclid(ni));
                        let qidx = (qy as usize) * n + qx as usize;
                        let (px, py) = (sx[qidx], sy[qidx]);
                        if px == NONE {
                            continue;
                        }
                        let d = d2(x, y, px, py);
                        if d < best {
                            best = d;
                            bx = px;
                            by = py;
                        }
                    }
                    nx[idx] = bx;
                    ny[idx] = by;
                }
            }
            sx = nx;
            sy = ny;
            step /= 2;
        }
    }
    let mut out = vec![n as f32; n * n];
    if any_seed {
        for y in 0..ni {
            for x in 0..ni {
                let idx = (y as usize) * n + x as usize;
                if sx[idx] != NONE {
                    out[idx] = d2(x, y, sx[idx], sy[idx]).sqrt();
                }
            }
        }
    }
    Field { n, d: out }
}
/// Bevel/dilation convenience built on O-EDT: `smoothstep(0, maxdist_px, distance_to_edge)`.
pub fn bevel_from_mask(mask: &Field, thresh: f32, maxdist_px: f32) -> Field {
    distance_transform(mask, thresh).smooth(0.0, maxdist_px.max(0.5))
}

/// O-FLOODFILL: wrap-aware 4-connected union-find labelling of `mask >= thresh`. Returns, per texel inside a
/// component, `(random_grey, relative_size)` so paint flakes / boards / panels can each get one random height
/// offset / tint lifted or lowered by how big the flake is (small AND large flakes both read correctly).
pub fn flood_fill(mask: &Field, thresh: f32, seed: u32) -> (Field, Field) {
    let n = mask.n;
    let inside = |i: usize| mask.d[i] >= thresh;
    let mut parent: Vec<u32> = (0..(n * n) as u32).collect();
    fn find(parent: &mut [u32], mut x: u32) -> u32 {
        while parent[x as usize] != x {
            parent[x as usize] = parent[parent[x as usize] as usize];
            x = parent[x as usize];
        }
        x
    }
    let mut union = |a: u32, b: u32| {
        let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
        if ra != rb {
            parent[rb as usize] = ra;
        }
    };
    for y in 0..n {
        for x in 0..n {
            let i = (y * n + x) as u32;
            if !inside(i as usize) {
                continue;
            }
            let ir = y * n + (x + 1) % n;
            let ib = ((y + 1) % n) * n + x;
            if inside(ir) {
                union(i, ir as u32);
            }
            if inside(ib) {
                union(i, ib as u32);
            }
        }
    }
    let mut roots = vec![u32::MAX; n * n];
    for i in 0..(n * n) as u32 {
        if inside(i as usize) {
            roots[i as usize] = find(&mut parent, i);
        }
    }
    let mut sizes = std::collections::HashMap::<u32, u32>::new();
    for &r in &roots {
        if r != u32::MAX {
            *sizes.entry(r).or_insert(0) += 1;
        }
    }
    let max_size = sizes.values().copied().max().unwrap_or(1) as f32;
    let (mut id, mut rel) = (vec![0.0f32; n * n], vec![0.0f32; n * n]);
    for i in 0..n * n {
        if roots[i] != u32::MAX {
            id[i] = hash2f(roots[i] as i32, (roots[i] >> 16) as i32, seed);
            rel[i] = (sizes[&roots[i]] as f32 / max_size).sqrt();
        }
    }
    (Field { n, d: id }, Field { n, d: rel })
}

/// O-STREAK: gravity accumulation down +V (texture-space "down"). `source` feeds the flow (seams, fastener heads,
/// holes, rust blooms), `sink` drains it (rib crests, drip edges, porosity). `decay` in 0.97..0.995 sets the run
/// length (~`1/(1-decay)` texels). Two full top-to-bottom passes make the result converge to a value that is
/// (for any reasonable decay) indistinguishable from seamless at the wrap edge, because the first pass's carry-in
/// has decayed to near zero by the time the second pass reaches the same row.
pub fn streak(source: &Field, sink: &Field, decay: f32) -> Field {
    let n = source.n;
    let mut w = vec![0.0f32; n * n];
    for x in 0..n {
        let mut acc = 0.0f32;
        for _pass in 0..2 {
            for y in 0..n {
                let idx = y * n + x;
                acc = acc * decay + source.d[idx];
                acc = (acc - sink.d[idx]).max(0.0);
                w[idx] = acc;
            }
        }
    }
    Field { n, d: w }
}

/// O-STAMP: one noisy, slightly warped elliptical blob (hemisphere-ish profile), max-combined into `f`. Used by
/// `scatter_clusters` and directly for impact chips / rivets-with-character.
pub fn stamp_blob(f: &mut Field, cu: f32, cv: f32, r_px: f32, aspect: f32, angle: f32, seed: u32) {
    let n = f.n;
    let (cx, cy) = (cu * n as f32, cv * n as f32);
    let rr = r_px.ceil() as i32 + 2;
    let (ca, sa) = (angle.cos(), angle.sin());
    for dy in -rr..=rr {
        for dx in -rr..=rr {
            let px = cx.floor() + dx as f32 + 0.5;
            let py = cy.floor() + dy as f32 + 0.5;
            let (ox, oy) = (px - cx, py - cy);
            let (rx, ry) = (ox * ca + oy * sa, (-ox * sa + oy * ca) / aspect.max(0.2));
            let d = (rx * rx + ry * ry).sqrt() / r_px.max(0.5);
            let warp = pnoise2(px * 0.2 + seed as f32 * 0.013, py * 0.2, 999, seed ^ 0x6a2) * 0.22;
            let dd = d - warp;
            if dd < 1.0 {
                let h = (1.0 - dd * dd).max(0.0).sqrt();
                let ix = (cx.floor() as i32 + dx).rem_euclid(n as i32) as usize;
                let iy = (cy.floor() as i32 + dy).rem_euclid(n as i32) as usize;
                let idx = iy * n + ix;
                f.d[idx] = f.d[idx].max(h);
            }
        }
    }
}

/// O-SCATTER-CLUSTER: clustered damage/chip centres with heavy-tailed (power-law) child sizes, replacing a
/// uniform `dots()` field (the D1 "polka dot" fix). Parents are placed where `gate` is high and, if `edge_dist`
/// is given, biased toward low edge distance (chips hug edges/seams). Each parent drops a handful of children at
/// radius `child_radius_mul * size_px.1` with sizes drawn from `size_min*(1-u)^(-1/alpha)` truncated to `size_px.1`.
#[allow(clippy::too_many_arguments)]
pub fn scatter_clusters(n: usize, seed: u32, parents: usize, child_count: (u32, u32), child_radius_mul: (f32, f32), size_px: (f32, f32), alpha: f32, gate: &Field, edge_dist: Option<&Field>, edge_falloff_px: f32) -> Field {
    let mut f = Field::new(n, 0.0);
    let mut rng = Rng::new(seed as u64 ^ 0xC1A5_7E12);
    let mut placed = 0usize;
    let mut attempts = 0usize;
    let max_attempts = parents.max(8) * 60;
    while placed < parents && attempts < max_attempts {
        attempts += 1;
        let (u, v) = (rng.f32(), rng.f32());
        let mut accept = gate.sample(u, v);
        if let Some(ed) = edge_dist {
            let e = ed.sample(u, v);
            accept *= 0.15 + 0.85 * (1.0 - sstep(0.0, edge_falloff_px.max(1.0), e));
        }
        if rng.f32() > accept {
            continue;
        }
        placed += 1;
        let span = child_count.1.saturating_sub(child_count.0);
        let nchild = child_count.0 + if span > 0 { rng.range_u32(0, span + 1) } else { 0 };
        for _ in 0..nchild.max(1) {
            let rho = (child_radius_mul.0 + (child_radius_mul.1 - child_radius_mul.0) * rng.f32()) * size_px.1;
            let ang = rng.f32() * std::f32::consts::TAU;
            let cu = u + ang.cos() * rho / n as f32;
            let cv = v + ang.sin() * rho / n as f32;
            let uu = rng.f32().clamp(0.02, 0.98);
            let s = (size_px.0 * (1.0 - uu).powf(-1.0 / alpha)).min(size_px.1).max(size_px.0 * 0.5);
            let aspect = 0.6 + 0.8 * rng.f32();
            let ang2 = rng.f32() * std::f32::consts::TAU;
            stamp_blob(&mut f, cu.rem_euclid(1.0), cv.rem_euclid(1.0), s, aspect, ang2, rng.next_u32());
        }
    }
    f
}

/// O-HEIGHTBLEND: height-based blend of two layers [S12]. `a_i = w_i` (opacity weight after noise distortion),
/// `hp_i = h_i + a_i`; the layer whose `hp` is higher shows through by `d` (transition band in height units).
/// Returns `(blended_height, weight_a, weight_b)`; reuse `weight_a`/`weight_b` to mix colour, roughness, AO the
/// same way so everything agrees (sand fills cracks between stones, dirt fills concrete pores, paint over rust).
pub fn height_blend(ha: &Field, hb: &Field, wa: &Field, wb: &Field, d: f32) -> (Field, Field, Field) {
    let n = ha.n;
    let (mut oh, mut ba, mut bb) = (vec![0.0f32; n * n], vec![0.0f32; n * n], vec![0.0f32; n * n]);
    for i in 0..n * n {
        let hpa = ha.d[i] + wa.d[i];
        let hpb = hb.d[i] + wb.d[i];
        let mx = hpa.max(hpb) - d;
        let a = (hpa - mx).max(0.0);
        let b = (hpb - mx).max(0.0);
        let sum = (a + b).max(1e-6);
        ba[i] = a / sum;
        bb[i] = b / sum;
        oh[i] = (ha.d[i] * a + hb.d[i] * b) / sum;
    }
    (Field { n, d: oh }, Field { n, d: ba }, Field { n, d: bb })
}

// ------------------------------------------------------------------------------------------------
// generators
// ------------------------------------------------------------------------------------------------

/// Tileable fBm remapped to 0..1. `px`,`py` base periods (lattice cells per tile).
pub fn noise(n: usize, px: i32, py: i32, seed: u32, oct: u32, gain: f32) -> Field {
    Field::from_fn(n, |u, v| (0.5 + 0.5 * pfbm2xy(u * px as f32, v * py as f32, px, py, seed, oct, gain) * 1.25).clamp(0.0, 1.0))
}
/// Isotropic tileable fBm 0..1.
pub fn fbm(n: usize, p: i32, seed: u32, oct: u32) -> Field {
    noise(n, p, p, seed, oct, 0.5)
}
pub fn ridged(n: usize, p: i32, seed: u32, oct: u32) -> Field {
    Field::from_fn(n, |u, v| pridged2(u * p as f32, v * p as f32, p, seed, oct, 0.5))
}
/// Per-pixel white noise 0..1.
pub fn white(n: usize, seed: u32) -> Field {
    let mut d = Vec::with_capacity(n * n);
    for y in 0..n {
        for x in 0..n {
            d.push(hash2f(x as i32, y as i32, seed));
        }
    }
    Field { n, d }
}
/// Cellular pattern (periods `px`,`py` cells per tile): (F1 distance, edge = F2-F1, cell id in 0..1).
pub fn cells(n: usize, px: i32, py: i32, seed: u32) -> (Field, Field, Field) {
    let mut f1 = Vec::with_capacity(n * n);
    let mut ed = Vec::with_capacity(n * n);
    let mut id = Vec::with_capacity(n * n);
    let inv = 1.0 / n as f32;
    for y in 0..n {
        for x in 0..n {
            let (a, b, i) = pworley2xy((x as f32 + 0.5) * inv * px as f32, (y as f32 + 0.5) * inv * py as f32, px, py, seed);
            f1.push(a);
            ed.push(b - a);
            id.push(i);
        }
    }
    (Field { n, d: f1 }, Field { n, d: ed }, Field { n, d: id })
}
/// Rectangular panel grid: (seam mask 1 on the seam with soft edges, panel id 0..1, local u within panel, local v).
/// `seam` is the half-width in uv units.
pub fn panels(n: usize, cols: i32, rows: i32, seam: f32, seed: u32) -> (Field, Field) {
    let seam_f = Field::from_fn(n, |u, v| {
        let (fu, fv) = ((u * cols as f32).fract(), (v * rows as f32).fract());
        let du = fu.min(1.0 - fu) / cols as f32;
        let dv = fv.min(1.0 - fv) / rows as f32;
        1.0 - sstep(seam * 0.4, seam, du.min(dv))
    });
    let id = Field::from_fn(n, |u, v| hash2f((u * cols as f32) as i32, (v * rows as f32) as i32, seed));
    (seam_f, id)
}
/// Stamp domed dots (hemisphere height profile 0..1) at uv points, radius in pixels. Wraps.
pub fn dots(n: usize, pts: &[(f32, f32)], radius_px: f32) -> Field {
    let mut f = Field::new(n, 0.0);
    let r = radius_px.ceil() as i32 + 1;
    for &(u, v) in pts {
        let (cx, cy) = (u * n as f32, v * n as f32);
        for dy in -r..=r {
            for dx in -r..=r {
                let (px, py) = ((cx.floor() as i32 + dx), (cy.floor() as i32 + dy));
                let d = (((px as f32 + 0.5) - cx).powi(2) + ((py as f32 + 0.5) - cy).powi(2)).sqrt() / radius_px;
                if d < 1.0 {
                    let h = (1.0 - d * d).sqrt();
                    let idx = (py.rem_euclid(n as i32) as usize) * n + px.rem_euclid(n as i32) as usize;
                    f.d[idx] = f.d[idx].max(h);
                }
            }
        }
    }
    f
}
/// Regular grid of dots, `cols` x `rows`, offset by (ox, oy) cells.
pub fn dot_grid(cols: i32, rows: i32, ox: f32, oy: f32) -> Vec<(f32, f32)> {
    let mut v = Vec::new();
    for j in 0..rows {
        for i in 0..cols {
            v.push(((i as f32 + ox) / cols as f32, (j as f32 + oy) / rows as f32));
        }
    }
    v
}
/// Random anisotropic strokes (scratches). Direction `angle` +- `spread/2` radians, length in pixels at `n`=1024
/// scale (scaled with n), intensity 0..1, 1-2 px wide. Wraps.
pub fn scratches(n: usize, seed: u32, count: usize, len: f32, angle: f32, spread: f32) -> Field {
    let mut f = Field::new(n, 0.0);
    let mut rng = Rng::new(seed as u64 ^ 0x5C4A_7C11);
    let sc = n as f32 / 1024.0;
    for _ in 0..count {
        let (x0, y0) = (rng.f32() * n as f32, rng.f32() * n as f32);
        let a = angle + (rng.f32() - 0.5) * spread;
        let l = len * sc * (0.25 + rng.f32());
        let inten = 0.3 + 0.7 * rng.f32();
        let (ca, sa) = (a.cos(), a.sin());
        let steps = l.max(2.0) as i32;
        for s in 0..steps {
            let t = s as f32 / steps as f32;
            let taper = (t * (1.0 - t) * 4.0).clamp(0.0, 1.0).sqrt();
            let (px, py) = (x0 + ca * s as f32, y0 + sa * s as f32);
            for dy in 0..2 {
                for dx in 0..2 {
                    let (ix, iy) = (px.floor() as i32 + dx, py.floor() as i32 + dy);
                    let w = (1.0 - ((ix as f32 + 0.5 - px).powi(2) + (iy as f32 + 0.5 - py).powi(2)).sqrt()).max(0.0);
                    let idx = (iy.rem_euclid(n as i32) as usize) * n + ix.rem_euclid(n as i32) as usize;
                    f.d[idx] = f.d[idx].max(inten * w * taper);
                }
            }
        }
    }
    f
}
/// Vertical drips / water streaks: `count` sources, each leaves a fading streak running down (+v), wrapping.
pub fn drips(n: usize, seed: u32, count: usize, max_len: f32, width_px: f32) -> Field {
    let mut f = Field::new(n, 0.0);
    let mut rng = Rng::new(seed as u64 ^ 0xD81B_5EED);
    for _ in 0..count {
        let x0 = rng.f32() * n as f32;
        let y0 = rng.f32() * n as f32;
        let len = max_len * n as f32 * (0.2 + 0.8 * rng.f32());
        let inten = 0.25 + 0.75 * rng.f32();
        let w = width_px * (0.5 + rng.f32()) * (n as f32 / 512.0).max(0.5);
        let wob = rng.f32() * 6.0;
        let wl = 0..(len as i32);
        for s in wl {
            let t = s as f32 / len;
            let fade = (1.0 - t).powf(1.5);
            let cx = x0 + (s as f32 * 0.02 + wob).sin() * 2.0 * (n as f32 / 512.0);
            let iy = ((y0 as i32 + s).rem_euclid(n as i32)) as usize;
            let wi = w.ceil() as i32 + 1;
            for dx in -wi..=wi {
                let d = (cx.floor() as i32 + dx) as f32 + 0.5 - cx;
                let k = (1.0 - (d.abs() / w)).max(0.0);
                if k > 0.0 {
                    let ix = ((cx.floor() as i32 + dx).rem_euclid(n as i32)) as usize;
                    let idx = iy * n + ix;
                    f.d[idx] = f.d[idx].max(inten * fade * k);
                }
            }
        }
    }
    f
}

/// Sawtooth-ish periodic profile helper: fraction part.
#[inline]
pub fn fract(x: f32) -> f32 {
    x - x.floor()
}

// ------------------------------------------------------------------------------------------------
// material output
// ------------------------------------------------------------------------------------------------

/// A material under construction: sRGB albedo, roughness, metallic, height (0..1) and extra AO.
pub struct Pbr {
    pub n: usize,
    pub albedo: Vec<Rgb>,
    pub rough: Field,
    pub metal: Field,
    pub height: Field,
    /// Multiplied into the cavity AO.
    pub ao: Field,
    /// Normal-map slope gain (see `Field::normals`).
    pub normal_strength: f32,
    /// Cavity AO gain and blur radius at 256 px (scaled with n).
    pub cavity_gain: f32,
    pub cavity_radius: usize,
}

impl Pbr {
    pub fn new(n: usize) -> Self {
        Self {
            n,
            albedo: vec![[0.5; 3]; n * n],
            rough: Field::new(n, 0.8),
            metal: Field::new(n, 0.0),
            height: Field::new(n, 0.5),
            ao: Field::new(n, 1.0),
            normal_strength: 2.0,
            cavity_gain: 4.0,
            cavity_radius: 3,
        }
    }
    /// Shared look passes: macro variation (blotches / fading across the tile so 2x2 tiling shows no obvious repeat),
    /// and dust that settles in cavities (lighter, rougher, non-metallic). `macro_amp` ~ 0.05..0.2.
    pub fn weather(&mut self, s: u32, macro_amp: f32, dust: f32, dust_col: Rgb) {
        let n = self.n;
        // Lowest octave at period 1 (one soft blob spanning the whole tile, not a 2x2/4x4 lattice of them, S19a
        // 3.7): this is what stops the macro layer from reading as a distinct repeating landmark at 4x4 tiling
        // (D5/D6). Higher terms add detail at co-prime-ish periods so they do not resonate with the first.
        let m1 = fbm(n, 1, s ^ 0x0A11, 4);
        let m2 = fbm(n, 3, s ^ 0x0A12, 3);
        let m3 = fbm(n, 7, s ^ 0x0A13, 3);
        let cav = if dust > 0.0 { Some(self.height.cavity((self.cavity_radius * n / 256).max(1) * 2)) } else { None };
        for i in 0..n * n {
            let k = 1.0 + macro_amp * ((m1.d[i] - 0.5) * 1.6 + (m2.d[i] - 0.5) * 1.0 + (m3.d[i] - 0.5) * 0.5);
            let tint = (m2.d[i] - 0.5) * macro_amp * 0.35;
            let a = &mut self.albedo[i];
            *a = [(a[0] * k * (1.0 + tint)).clamp(0.0, 1.0), (a[1] * k).clamp(0.0, 1.0), (a[2] * k * (1.0 - tint)).clamp(0.0, 1.0)];
            if let Some(cv) = &cav {
                let m = (cv.d[i] * 14.0).clamp(0.0, 1.0) * dust * (0.5 + 0.5 * m3.d[i]);
                *a = mixc(*a, dust_col, m);
                self.rough.d[i] = (self.rough.d[i] + m * 0.25).min(1.0);
                self.metal.d[i] *= 1.0 - m;
            }
        }
    }
    /// Pack into the engine's texture conventions. The height field is re-centred on 0.5 (mean surface) and scaled
    /// to a usable parallax range; normals are derived from that same field, with the slope gain compensated so
    /// the shading look does not change.
    pub fn finish(mut self) -> super::TextureSet {
        let n = self.n;
        let mean = self.height.mean();
        let var = self.height.d.iter().map(|h| (h - mean) * (h - mean)).sum::<f32>() / self.height.d.len() as f32;
        let k = (0.13 / var.sqrt().max(1e-4)).clamp(0.4, 8.0);
        for h in self.height.d.iter_mut() {
            *h = (0.5 + (*h - mean) * k).clamp(0.0, 1.0);
        }
        let nrm = self.height.normals(self.normal_strength / k);
        let cav = self.height.cavity((self.cavity_radius * n / 256).max(1));
        let cav_scale = 1.0 / k; // cavity gain was tuned on the unscaled field
        let mut albedo = TextureData::new(n as u32, n as u32, TextureKind::Srgb);
        let mut normal = TextureData::new(n as u32, n as u32, TextureKind::Linear);
        let mut orm = TextureData::new(n as u32, n as u32, TextureKind::Linear);
        let b = |x: f32| (x.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        for i in 0..n * n {
            let a = self.albedo[i];
            albedo.pixels[i * 4..i * 4 + 4].copy_from_slice(&[b(a[0]), b(a[1]), b(a[2]), 255]);
            let v = nrm[i];
            normal.pixels[i * 4..i * 4 + 4].copy_from_slice(&[b(v[0] * 0.5 + 0.5), b(v[1] * 0.5 + 0.5), b(v[2] * 0.5 + 0.5), 255]);
            let ao = (1.0 - cav.d[i] * self.cavity_gain * cav_scale).clamp(0.0, 1.0) * self.ao.d[i];
            orm.pixels[i * 4..i * 4 + 4].copy_from_slice(&[b(ao), b(self.rough.d[i]), b(self.metal.d[i]), b(self.height.d[i])]);
        }
        super::TextureSet { albedo, normal, orm }
    }
}

// ------------------------------------------------------------------------------------------------
// more generators: warped cells, planks, bricks, corrugation, tread plate
// ------------------------------------------------------------------------------------------------

/// Cells whose lookup position is bent by tileable noise (wavy cracks / organic cells).
pub fn cells_warped(n: usize, p: i32, seed: u32, warp_p: i32, amp: f32) -> (Field, Field, Field) {
    let (mut f1, mut ed, mut id) = (Vec::with_capacity(n * n), Vec::with_capacity(n * n), Vec::with_capacity(n * n));
    let inv = 1.0 / n as f32;
    for y in 0..n {
        for x in 0..n {
            let (u, v) = ((x as f32 + 0.5) * inv, (y as f32 + 0.5) * inv);
            let wx = pnoise2(u * warp_p as f32, v * warp_p as f32, warp_p, seed ^ 0x77) * amp;
            let wy = pnoise2(u * warp_p as f32 + 9.1, v * warp_p as f32 + 3.3, warp_p, seed ^ 0x99) * amp;
            let (a, b, i) = pworley2xy(u * p as f32 + wx, v * p as f32 + wy, p, p, seed);
            f1.push(a);
            ed.push(b - a);
            id.push(i);
        }
    }
    (Field { n, d: f1 }, Field { n, d: ed }, Field { n, d: id })
}
/// Horizontal planks: (gap mask 1 in the gap, plank id 0..1, position along plank 0..1 per plank run, plank row).
/// `count` planks stacked in v; each plank is split into `runs` end-to-end boards with staggered joints.
pub fn planks(n: usize, count: i32, runs: i32, gap: f32, seed: u32) -> (Field, Field, Field) {
    let mut g = Vec::with_capacity(n * n);
    let mut id = Vec::with_capacity(n * n);
    let mut along = Vec::with_capacity(n * n);
    let inv = 1.0 / n as f32;
    for y in 0..n {
        let v = (y as f32 + 0.5) * inv;
        let row = (v * count as f32).floor() as i32;
        let fv = v * count as f32 - row as f32;
        let dv = fv.min(1.0 - fv) / count as f32;
        let off = if runs > 1 { hash2f(row, 0, seed) } else { 0.0 };
        for x in 0..n {
            let u = (x as f32 + 0.5) * inv;
            let uu = u * runs as f32 + off;
            let col = uu.floor();
            let fu = uu - col;
            let du = fu.min(1.0 - fu) / runs as f32;
            let ids = hash2f(row, (col as i32).rem_euclid(runs), seed ^ 0x1234);
            g.push(1.0 - sstep(gap * 0.3, gap, dv.min(du * 0.5)));
            id.push(ids);
            along.push(fu);
        }
    }
    (Field { n, d: g }, Field { n, d: id }, Field { n, d: along })
}
/// Running-bond bricks: (mortar mask, brick id).
pub fn bricks(n: usize, cols: i32, rows: i32, mortar: f32, seed: u32) -> (Field, Field) {
    let mut m = Vec::with_capacity(n * n);
    let mut id = Vec::with_capacity(n * n);
    let inv = 1.0 / n as f32;
    for y in 0..n {
        let v = (y as f32 + 0.5) * inv * rows as f32;
        let row = v.floor() as i32;
        let fv = v - row as f32;
        for x in 0..n {
            let u = (x as f32 + 0.5) * inv * cols as f32 + if row % 2 == 0 { 0.0 } else { 0.5 };
            let col = u.floor();
            let fu = u - col;
            let d = (fu.min(1.0 - fu) / cols as f32).min(fv.min(1.0 - fv) / rows as f32);
            m.push(1.0 - sstep(mortar * 0.5, mortar, d));
            id.push(hash2f((col as i32).rem_euclid(cols), row, seed));
        }
    }
    (Field { n, d: m }, Field { n, d: id })
}
/// Trapezoid-ish corrugation profile along u with `periods` ridges per tile (0..1).
pub fn corrugation(n: usize, periods: i32, sharp: f32) -> Field {
    Field::from_fn(n, |u, _| {
        let s = (u * periods as f32 * std::f32::consts::TAU).sin();
        (0.5 + 0.5 * (s * sharp).tanh() / sharp.tanh()).clamp(0.0, 1.0)
    })
}
/// Diamond tread plate: alternating 90-degree rotated lozenges on a `cols` x `cols` lattice (0..1 height).
pub fn tread_plate(n: usize, cols: i32) -> Field {
    Field::from_fn(n, |u, v| {
        let (gu, gv) = (u * cols as f32, v * cols as f32);
        let (ci, cj) = (gu.floor() as i32, gv.floor() as i32);
        let (fu, fv) = (gu - ci as f32 - 0.5, gv - cj as f32 - 0.5);
        let (a, b) = if (ci + cj) % 2 == 0 { (fu + fv, fu - fv) } else { (fu - fv, fu + fv) };
        // elongated along the first diagonal
        let d = (a.abs() / 0.62).powi(2) + (b.abs() / 0.17).powi(2);
        let t = (1.0 - d).max(0.0);
        (t * 1.8).min(1.0).sqrt()
    })
}
