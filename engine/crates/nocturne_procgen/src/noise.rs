//! Coherent noise written from scratch. OWNER: terrain + materials.
//!
//! Guides: Auburn/FastNoiseLite OpenSimplex2 guide (skew/unskew constants, fourth-power compact weights,
//! unit-circle gradient table, hash-then-mask gradient selection) and its progressive/independent warp guide
//! (the two octave-loop variants in `warp2`).
//!
//! Families:
//! * simplex gradient noise 2D/3D (`noise2`, `noise3`), non-periodic, for terrain and general use
//! * value noise (`value2`, `value3`)
//! * fractals: `fbm2/3`, `ridged2`, `billow2`, `turbulence2`
//! * cellular: `worley2/3` -> (F1, F2, cell id)
//! * warping: `warp2` (progressive / independent)
//! * TILEABLE variants (`p*` prefix) on a periodic square lattice: `pnoise2/3`, `pvalue2`, `pfbm2`,
//!   `pridged2`, `pbillow2`, `pworley2`, `pworley3`. Coordinates are in lattice units and the field repeats every
//!   `period` units on each axis (integer period), so sampling u in [0,1) at `x = u * period` tiles seamlessly.

/// Worker thread budget for every parallel routine in this crate: min(available_parallelism, env NOCTURNE_MAX_THREADS).
pub fn worker_threads() -> usize {
    let hw = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    match std::env::var("NOCTURNE_MAX_THREADS").ok().and_then(|v| v.parse::<usize>().ok()) {
        Some(m) if m >= 1 => hw.min(m),
        _ => hw,
    }
}

const F2: f32 = 0.366_025_4; // (sqrt 3 - 1) / 2
const G2: f32 = 0.211_324_87; // (3 - sqrt 3) / 6

#[rustfmt::skip]
const G2D: [(f32, f32); 32] = [(0.9914449,0.1305262), (0.9469301,0.3214395), (0.8660254,0.5000000), (0.7518398,0.6593458), (0.6087614,0.7933533), (0.4422887,0.8968727), (0.2588190,0.9659258), (0.0654031,0.9978589), (-0.1305262,0.9914449), (-0.3214395,0.9469301), (-0.5000000,0.8660254), (-0.6593458,0.7518398), (-0.7933533,0.6087614), (-0.8968727,0.4422887), (-0.9659258,0.2588190), (-0.9978589,0.0654031), (-0.9914449,-0.1305262), (-0.9469301,-0.3214395), (-0.8660254,-0.5000000), (-0.7518398,-0.6593458), (-0.6087614,-0.7933533), (-0.4422887,-0.8968727), (-0.2588190,-0.9659258), (-0.0654031,-0.9978589), (0.1305262,-0.9914449), (0.3214395,-0.9469301), (0.5000000,-0.8660254), (0.6593458,-0.7518398), (0.7933533,-0.6087614), (0.8968727,-0.4422887), (0.9659258,-0.2588190), (0.9978589,-0.0654031)];

/// 12 cube-edge directions, repeated to 16 entries (4 repeats) so a 4-bit mask selects one.
#[rustfmt::skip]
const G3D: [(f32, f32, f32); 16] = [
    (1.0, 1.0, 0.0), (-1.0, 1.0, 0.0), (1.0, -1.0, 0.0), (-1.0, -1.0, 0.0),
    (1.0, 0.0, 1.0), (-1.0, 0.0, 1.0), (1.0, 0.0, -1.0), (-1.0, 0.0, -1.0),
    (0.0, 1.0, 1.0), (0.0, -1.0, 1.0), (0.0, 1.0, -1.0), (0.0, -1.0, -1.0),
    (1.0, 1.0, 0.0), (-1.0, 1.0, 0.0), (0.0, -1.0, 1.0), (0.0, -1.0, -1.0),
];

// ---------------------------------------------------------------------------------------------
// hashing
// ---------------------------------------------------------------------------------------------

#[inline(always)]
fn mix(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^ (h >> 16)
}
/// Integer lattice hash (public: texgen/scatter use it for per-cell randomness).
#[inline(always)]
pub fn hash2(x: i32, y: i32, seed: u32) -> u32 {
    mix(seed.wrapping_mul(0x9E37_79B9) ^ (x as u32).wrapping_mul(0x85EB_CA6B) ^ (y as u32).wrapping_mul(0xC2B2_AE35).rotate_left(11))
}
#[inline(always)]
pub fn hash3(x: i32, y: i32, z: i32, seed: u32) -> u32 {
    mix(seed.wrapping_mul(0x9E37_79B9) ^ (x as u32).wrapping_mul(0x85EB_CA6B) ^ (y as u32).wrapping_mul(0xC2B2_AE35).rotate_left(11) ^ (z as u32).wrapping_mul(0x27D4_EB2F).rotate_left(21))
}
/// Hash to [0,1).
#[inline(always)]
pub fn hash2f(x: i32, y: i32, seed: u32) -> f32 {
    (hash2(x, y, seed) >> 8) as f32 * (1.0 / 16_777_216.0)
}
#[inline(always)]
fn u01(h: u32) -> f32 {
    (h >> 8) as f32 * (1.0 / 16_777_216.0)
}
#[inline(always)]
fn fast_floor(x: f32) -> i32 {
    let i = x as i32;
    i - ((x < i as f32) as i32)
}
#[inline(always)]
fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}
#[inline(always)]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

// ---------------------------------------------------------------------------------------------
// simplex gradient noise
// ---------------------------------------------------------------------------------------------

/// 2D simplex-family gradient noise in roughly [-1, 1] (OpenSimplex2-style kernel: skewed lattice, three corners,
/// (R^2 - d^2)^4 compact weight, R^2 = 0.5).
pub fn noise2(x: f32, y: f32, seed: u32) -> f32 {
    let s = (x + y) * F2;
    let (xs, ys) = (x + s, y + s);
    let (i, j) = (fast_floor(xs), fast_floor(ys));
    let t = (i + j) as f32 * G2;
    let x0 = x - (i as f32 - t);
    let y0 = y - (j as f32 - t);
    let (i1, j1) = if x0 > y0 { (1, 0) } else { (0, 1) };
    let x1 = x0 - i1 as f32 + G2;
    let y1 = y0 - j1 as f32 + G2;
    let x2 = x0 - 1.0 + 2.0 * G2;
    let y2 = y0 - 1.0 + 2.0 * G2;
    let mut n = 0.0;
    let a = 0.5 - x0 * x0 - y0 * y0;
    if a > 0.0 {
        let g = G2D[(hash2(i, j, seed) & 31) as usize];
        let a2 = a * a;
        n += a2 * a2 * (g.0 * x0 + g.1 * y0);
    }
    let a = 0.5 - x1 * x1 - y1 * y1;
    if a > 0.0 {
        let g = G2D[(hash2(i + i1, j + j1, seed) & 31) as usize];
        let a2 = a * a;
        n += a2 * a2 * (g.0 * x1 + g.1 * y1);
    }
    let a = 0.5 - x2 * x2 - y2 * y2;
    if a > 0.0 {
        let g = G2D[(hash2(i + 1, j + 1, seed) & 31) as usize];
        let a2 = a * a;
        n += a2 * a2 * (g.0 * x2 + g.1 * y2);
    }
    n * 99.836_85
}

/// 3D simplex gradient noise in roughly [-1, 1] (four-corner simplex scan, R^2 = 0.6, fourth-power weight).
pub fn noise3(x: f32, y: f32, z: f32, seed: u32) -> f32 {
    const F3: f32 = 1.0 / 3.0;
    const G3: f32 = 1.0 / 6.0;
    let s = (x + y + z) * F3;
    let (i, j, k) = (fast_floor(x + s), fast_floor(y + s), fast_floor(z + s));
    let t = (i + j + k) as f32 * G3;
    let x0 = x - (i as f32 - t);
    let y0 = y - (j as f32 - t);
    let z0 = z - (k as f32 - t);
    let (i1, j1, k1, i2, j2, k2) = if x0 >= y0 {
        if y0 >= z0 {
            (1, 0, 0, 1, 1, 0)
        } else if x0 >= z0 {
            (1, 0, 0, 1, 0, 1)
        } else {
            (0, 0, 1, 1, 0, 1)
        }
    } else if y0 < z0 {
        (0, 0, 1, 0, 1, 1)
    } else if x0 < z0 {
        (0, 1, 0, 0, 1, 1)
    } else {
        (0, 1, 0, 1, 1, 0)
    };
    let d = [
        (x0, y0, z0, i, j, k),
        (x0 - i1 as f32 + G3, y0 - j1 as f32 + G3, z0 - k1 as f32 + G3, i + i1, j + j1, k + k1),
        (x0 - i2 as f32 + 2.0 * G3, y0 - j2 as f32 + 2.0 * G3, z0 - k2 as f32 + 2.0 * G3, i + i2, j + j2, k + k2),
        (x0 - 1.0 + 3.0 * G3, y0 - 1.0 + 3.0 * G3, z0 - 1.0 + 3.0 * G3, i + 1, j + 1, k + 1),
    ];
    let mut n = 0.0;
    for (dx, dy, dz, a, b, c) in d {
        let w = 0.6 - dx * dx - dy * dy - dz * dz;
        if w > 0.0 {
            let g = G3D[(hash3(a, b, c, seed) & 15) as usize];
            let w2 = w * w;
            n += w2 * w2 * (g.0 * dx + g.1 * dy + g.2 * dz);
        }
    }
    n * 32.0
}

// ---------------------------------------------------------------------------------------------
// value noise
// ---------------------------------------------------------------------------------------------

/// Smooth value noise in [-1, 1] (quintic interpolation of hashed lattice values).
pub fn value2(x: f32, y: f32, seed: u32) -> f32 {
    let (xf, yf) = (x.floor(), y.floor());
    let (i, j) = (xf as i32, yf as i32);
    let (u, v) = (fade(x - xf), fade(y - yf));
    let c = |a, b| u01(hash2(a, b, seed)) * 2.0 - 1.0;
    lerp(lerp(c(i, j), c(i + 1, j), u), lerp(c(i, j + 1), c(i + 1, j + 1), u), v)
}
pub fn value3(x: f32, y: f32, z: f32, seed: u32) -> f32 {
    let (xf, yf, zf) = (x.floor(), y.floor(), z.floor());
    let (i, j, k) = (xf as i32, yf as i32, zf as i32);
    let (u, v, w) = (fade(x - xf), fade(y - yf), fade(z - zf));
    let c = |a, b, d| u01(hash3(a, b, d, seed)) * 2.0 - 1.0;
    let l0 = lerp(lerp(c(i, j, k), c(i + 1, j, k), u), lerp(c(i, j + 1, k), c(i + 1, j + 1, k), u), v);
    let l1 = lerp(lerp(c(i, j, k + 1), c(i + 1, j, k + 1), u), lerp(c(i, j + 1, k + 1), c(i + 1, j + 1, k + 1), u), v);
    lerp(l0, l1, w)
}

// ---------------------------------------------------------------------------------------------
// fractals
// ---------------------------------------------------------------------------------------------

/// Fractal Brownian motion over `noise2`, normalised by the amplitude sum so it stays within roughly [-1, 1].
pub fn fbm2(x: f32, y: f32, seed: u32, octaves: u32, lacunarity: f32, gain: f32) -> f32 {
    let (mut a, mut f, mut sum, mut norm) = (1.0, 1.0, 0.0, 0.0);
    for o in 0..octaves {
        // Rotate/offset each octave a little so lattice axes do not line up between octaves.
        let (rx, ry) = (x * f + 17.3 * o as f32, y * f - 9.1 * o as f32);
        sum += a * noise2(rx, ry, seed.wrapping_add(o * 0x3C6E_F372));
        norm += a;
        a *= gain;
        f *= lacunarity;
    }
    sum / norm.max(1e-6)
}
pub fn fbm3(x: f32, y: f32, z: f32, seed: u32, octaves: u32, lacunarity: f32, gain: f32) -> f32 {
    let (mut a, mut f, mut sum, mut norm) = (1.0, 1.0, 0.0, 0.0);
    for o in 0..octaves {
        sum += a * noise3(x * f + 17.3 * o as f32, y * f - 9.1 * o as f32, z * f + 3.7 * o as f32, seed.wrapping_add(o * 0x3C6E_F372));
        norm += a;
        a *= gain;
        f *= lacunarity;
    }
    sum / norm.max(1e-6)
}
/// Ridged multifractal in [0, 1]: sharp creases where the base noise crosses zero; each octave is weighted by the
/// previous one so detail concentrates on ridges.
pub fn ridged2(x: f32, y: f32, seed: u32, octaves: u32, lacunarity: f32, gain: f32) -> f32 {
    let (mut a, mut f, mut sum, mut norm, mut w) = (1.0, 1.0, 0.0, 0.0, 1.0);
    for o in 0..octaves {
        let n = noise2(x * f + 13.7 * o as f32, y * f - 7.9 * o as f32, seed.wrapping_add(o * 0x3C6E_F372));
        let mut s = 1.0 - (n * 1.2).abs().min(1.0);
        s *= s;
        sum += a * s * w;
        norm += a;
        w = (s * 2.0).clamp(0.0, 1.0);
        a *= gain;
        f *= lacunarity;
    }
    (sum / norm.max(1e-6)).clamp(0.0, 1.0)
}
/// Billowed fractal in [0, 1]: |noise| rounded lumps.
pub fn billow2(x: f32, y: f32, seed: u32, octaves: u32, lacunarity: f32, gain: f32) -> f32 {
    let (mut a, mut f, mut sum, mut norm) = (1.0, 1.0, 0.0, 0.0);
    for o in 0..octaves {
        sum += a * noise2(x * f + 5.1 * o as f32, y * f + 2.3 * o as f32, seed.wrapping_add(o * 0x3C6E_F372)).abs();
        norm += a;
        a *= gain;
        f *= lacunarity;
    }
    (sum / norm.max(1e-6) * 1.6).clamp(0.0, 1.0)
}

// ---------------------------------------------------------------------------------------------
// cellular
// ---------------------------------------------------------------------------------------------

/// Cellular noise (jittered grid, 3x3 scan): (F1, F2, id in [0,1)). Distances are Euclidean in lattice units.
pub fn worley2(x: f32, y: f32, seed: u32) -> (f32, f32, f32) {
    worley2_impl(x, y, seed, 0, 0)
}
/// Tileable cellular noise; `period` cells per tile on both axes.
pub fn pworley2(x: f32, y: f32, period: i32, seed: u32) -> (f32, f32, f32) {
    worley2_impl(x, y, seed, period, period)
}
fn worley2_impl(x: f32, y: f32, seed: u32, px: i32, py: i32) -> (f32, f32, f32) {
    let (xf, yf) = (x.floor(), y.floor());
    let (ci, cj) = (xf as i32, yf as i32);
    let (fx, fy) = (x - xf, y - yf);
    let (mut d1, mut d2, mut id) = (1e9f32, 1e9f32, 0.0);
    for dj in -1..=1 {
        for di in -1..=1 {
            let (mut a, mut b) = (ci + di, cj + dj);
            if px > 0 {
                a = a.rem_euclid(px);
                b = b.rem_euclid(py);
            }
            let h = hash2(a, b, seed);
            let ox = di as f32 + ((h & 0xFFFF) as f32) * (1.0 / 65536.0) - fx;
            let oy = dj as f32 + (((h >> 16) & 0xFFFF) as f32) * (1.0 / 65536.0) - fy;
            let d = ox * ox + oy * oy;
            if d < d1 {
                d2 = d1;
                d1 = d;
                id = u01(mix(h ^ 0xA511_E9B3));
            } else if d < d2 {
                d2 = d;
            }
        }
    }
    (d1.sqrt(), d2.sqrt(), id)
}
/// Tileable cellular noise that also returns the vector from the sample to its nearest feature point:
/// (F1, F2, id, dx, dy). Useful for per-cell facets (spangle, pebbles with a tilt).
pub fn pworley2xy_off(x: f32, y: f32, px: i32, py: i32, seed: u32) -> (f32, f32, f32, f32, f32) {
    let (xf, yf) = (x.floor(), y.floor());
    let (ci, cj) = (xf as i32, yf as i32);
    let (fx, fy) = (x - xf, y - yf);
    let (mut d1, mut d2, mut id, mut bx, mut by) = (1e9f32, 1e9f32, 0.0, 0.0, 0.0);
    for dj in -1..=1 {
        for di in -1..=1 {
            let (a, b) = ((ci + di).rem_euclid(px), (cj + dj).rem_euclid(py));
            let h = hash2(a, b, seed);
            let ox = di as f32 + ((h & 0xFFFF) as f32) * (1.0 / 65536.0) - fx;
            let oy = dj as f32 + (((h >> 16) & 0xFFFF) as f32) * (1.0 / 65536.0) - fy;
            let d = ox * ox + oy * oy;
            if d < d1 {
                d2 = d1;
                d1 = d;
                id = u01(mix(h ^ 0xA511_E9B3));
                bx = ox;
                by = oy;
            } else if d < d2 {
                d2 = d;
            }
        }
    }
    (d1.sqrt(), d2.sqrt(), id, bx, by)
}
pub fn worley3(x: f32, y: f32, z: f32, seed: u32) -> (f32, f32, f32) {
    worley3_impl(x, y, z, seed, 0)
}
pub fn pworley3(x: f32, y: f32, z: f32, period: i32, seed: u32) -> (f32, f32, f32) {
    worley3_impl(x, y, z, seed, period)
}
fn worley3_impl(x: f32, y: f32, z: f32, seed: u32, p: i32) -> (f32, f32, f32) {
    let (xf, yf, zf) = (x.floor(), y.floor(), z.floor());
    let (ci, cj, ck) = (xf as i32, yf as i32, zf as i32);
    let (fx, fy, fz) = (x - xf, y - yf, z - zf);
    let (mut d1, mut d2, mut id) = (1e9f32, 1e9f32, 0.0);
    for dk in -1..=1 {
        for dj in -1..=1 {
            for di in -1..=1 {
                let (mut a, mut b, mut c) = (ci + di, cj + dj, ck + dk);
                if p > 0 {
                    a = a.rem_euclid(p);
                    b = b.rem_euclid(p);
                    c = c.rem_euclid(p);
                }
                let h = hash3(a, b, c, seed);
                let ox = di as f32 + (h & 0x3FF) as f32 * (1.0 / 1024.0) - fx;
                let oy = dj as f32 + ((h >> 10) & 0x3FF) as f32 * (1.0 / 1024.0) - fy;
                let oz = dk as f32 + ((h >> 20) & 0x3FF) as f32 * (1.0 / 1024.0) - fz;
                let d = ox * ox + oy * oy + oz * oz;
                if d < d1 {
                    d2 = d1;
                    d1 = d;
                    id = u01(mix(h ^ 0xA511_E9B3));
                } else if d < d2 {
                    d2 = d;
                }
            }
        }
    }
    (d1.sqrt(), d2.sqrt(), id)
}

// ---------------------------------------------------------------------------------------------
// domain warping
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarpMode {
    /// Each octave looks up the field at the already-displaced position (strong swirling).
    Progressive,
    /// Every octave looks up at the original position; displacements just add (milder, no feedback).
    Independent,
}

/// Fractal domain warp: returns the displaced position. `amp` is in input units, `freq` is lattice units per input
/// unit. Amplitude is normalised by the geometric sum so total displacement is bounded by about `amp`.
pub fn warp2(x: f32, y: f32, seed: u32, amp: f32, freq: f32, octaves: u32, gain: f32, lacunarity: f32, mode: WarpMode) -> (f32, f32) {
    let mut norm = 0.0;
    let mut a = 1.0;
    for _ in 0..octaves {
        norm += a;
        a *= gain;
    }
    let (mut a, mut f) = (amp / norm.max(1e-6), freq);
    let (mut px, mut py) = (x, y);
    for o in 0..octaves {
        let (lx, ly) = if mode == WarpMode::Progressive { (px, py) } else { (x, y) };
        let s = seed.wrapping_add(o * 0x1B87_3593);
        let dx = noise2(lx * f, ly * f, s);
        let dy = noise2(lx * f + 31.7, ly * f - 11.3, s ^ 0x5555_AAAA);
        px += dx * a;
        py += dy * a;
        a *= gain;
        f *= lacunarity;
    }
    (px, py)
}

// ---------------------------------------------------------------------------------------------
// tileable (periodic) gradient / value noise
// ---------------------------------------------------------------------------------------------

/// Tileable 2D gradient (Perlin-style, quintic) noise in roughly [-1, 1]; repeats every `period` lattice units.
#[inline]
pub fn pnoise2(x: f32, y: f32, period: i32, seed: u32) -> f32 {
    pnoise2xy(x, y, period, period, seed)
}
/// As `pnoise2` with independent periods per axis (anisotropic patterns: brushed metal, wood grain, strata).
pub fn pnoise2xy(x: f32, y: f32, px: i32, py: i32, seed: u32) -> f32 {
    let (xf, yf) = (x.floor(), y.floor());
    let (fx, fy) = (x - xf, y - yf);
    let (i, j) = (xf as i32, yf as i32);
    let x0 = i.rem_euclid(px);
    let y0 = j.rem_euclid(py);
    let x1 = if x0 + 1 == px { 0 } else { x0 + 1 };
    let y1 = if y0 + 1 == py { 0 } else { y0 + 1 };
    let g = |a: i32, b: i32, dx: f32, dy: f32| {
        let g = G2D[(hash2(a, b, seed) & 31) as usize];
        g.0 * dx + g.1 * dy
    };
    let (u, v) = (fade(fx), fade(fy));
    let n00 = g(x0, y0, fx, fy);
    let n10 = g(x1, y0, fx - 1.0, fy);
    let n01 = g(x0, y1, fx, fy - 1.0);
    let n11 = g(x1, y1, fx - 1.0, fy - 1.0);
    lerp(lerp(n00, n10, u), lerp(n01, n11, u), v) * 1.4
}
/// Anisotropic tileable fBm (`x` in [0,px), `y` in [0,py) lattice units at the base octave).
pub fn pfbm2xy(x: f32, y: f32, px: i32, py: i32, seed: u32, octaves: u32, gain: f32) -> f32 {
    let (mut a, mut f, mut sum, mut norm) = (1.0, 1, 0.0, 0.0);
    for o in 0..octaves {
        let ff = f as f32;
        sum += a * pnoise2xy(x * ff + 0.37 * o as f32, y * ff + 0.71 * o as f32, px * f, py * f, seed.wrapping_add(o * 0x3C6E_F372));
        norm += a;
        a *= gain;
        f *= 2;
    }
    sum / norm.max(1e-6)
}
/// Tileable cellular noise with independent periods per axis.
pub fn pworley2xy(x: f32, y: f32, px: i32, py: i32, seed: u32) -> (f32, f32, f32) {
    worley2_impl(x, y, seed, px, py)
}
/// Tileable 3D gradient noise (period on all three axes).
pub fn pnoise3(x: f32, y: f32, z: f32, period: i32, seed: u32) -> f32 {
    let (xf, yf, zf) = (x.floor(), y.floor(), z.floor());
    let (fx, fy, fz) = (x - xf, y - yf, z - zf);
    let x0 = (xf as i32).rem_euclid(period);
    let y0 = (yf as i32).rem_euclid(period);
    let z0 = (zf as i32).rem_euclid(period);
    let (x1, y1, z1) = (if x0 + 1 == period { 0 } else { x0 + 1 }, if y0 + 1 == period { 0 } else { y0 + 1 }, if z0 + 1 == period { 0 } else { z0 + 1 });
    let g = |a: i32, b: i32, c: i32, dx: f32, dy: f32, dz: f32| {
        let g = G3D[(hash3(a, b, c, seed) & 15) as usize];
        g.0 * dx + g.1 * dy + g.2 * dz
    };
    let (u, v, w) = (fade(fx), fade(fy), fade(fz));
    let l0 = lerp(lerp(g(x0, y0, z0, fx, fy, fz), g(x1, y0, z0, fx - 1.0, fy, fz), u), lerp(g(x0, y1, z0, fx, fy - 1.0, fz), g(x1, y1, z0, fx - 1.0, fy - 1.0, fz), u), v);
    let l1 = lerp(
        lerp(g(x0, y0, z1, fx, fy, fz - 1.0), g(x1, y0, z1, fx - 1.0, fy, fz - 1.0), u),
        lerp(g(x0, y1, z1, fx, fy - 1.0, fz - 1.0), g(x1, y1, z1, fx - 1.0, fy - 1.0, fz - 1.0), u),
        v,
    );
    lerp(l0, l1, w) * 1.15
}
/// Tileable value noise in [-1, 1].
pub fn pvalue2(x: f32, y: f32, period: i32, seed: u32) -> f32 {
    let (xf, yf) = (x.floor(), y.floor());
    let (u, v) = (fade(x - xf), fade(y - yf));
    let x0 = (xf as i32).rem_euclid(period);
    let y0 = (yf as i32).rem_euclid(period);
    let x1 = if x0 + 1 == period { 0 } else { x0 + 1 };
    let y1 = if y0 + 1 == period { 0 } else { y0 + 1 };
    let c = |a, b| u01(hash2(a, b, seed)) * 2.0 - 1.0;
    lerp(lerp(c(x0, y0), c(x1, y0), u), lerp(c(x0, y1), c(x1, y1), u), v)
}
/// Tileable fBm: the period doubles with each octave (lacunarity fixed at 2) so every octave wraps.
pub fn pfbm2(x: f32, y: f32, period: i32, seed: u32, octaves: u32, gain: f32) -> f32 {
    let (mut a, mut f, mut sum, mut norm) = (1.0, 1, 0.0, 0.0);
    for o in 0..octaves {
        let ff = f as f32;
        sum += a * pnoise2(x * ff + 0.37 * o as f32, y * ff + 0.71 * o as f32, period * f, seed.wrapping_add(o * 0x3C6E_F372));
        norm += a;
        a *= gain;
        f *= 2;
    }
    sum / norm.max(1e-6)
}
/// Tileable ridged multifractal in [0, 1].
pub fn pridged2(x: f32, y: f32, period: i32, seed: u32, octaves: u32, gain: f32) -> f32 {
    let (mut a, mut f, mut sum, mut norm, mut w) = (1.0, 1, 0.0, 0.0, 1.0);
    for o in 0..octaves {
        let ff = f as f32;
        let n = pnoise2(x * ff, y * ff, period * f, seed.wrapping_add(o * 0x3C6E_F372));
        let mut s = 1.0 - (n * 1.2).abs().min(1.0);
        s *= s;
        sum += a * s * w;
        norm += a;
        w = (s * 2.0).clamp(0.0, 1.0);
        a *= gain;
        f *= 2;
    }
    (sum / norm.max(1e-6)).clamp(0.0, 1.0)
}
/// Tileable ridged multifractal with independent periods per axis, in [0, 1].
pub fn pridged2xy(x: f32, y: f32, px: i32, py: i32, seed: u32, octaves: u32, gain: f32) -> f32 {
    let (mut a, mut f, mut sum, mut norm, mut w) = (1.0, 1, 0.0, 0.0, 1.0);
    for o in 0..octaves {
        let ff = f as f32;
        let n = pnoise2xy(x * ff, y * ff, px * f, py * f, seed.wrapping_add(o * 0x3C6E_F372));
        let mut s = 1.0 - (n * 1.2).abs().min(1.0);
        s *= s;
        sum += a * s * w;
        norm += a;
        w = (s * 2.0).clamp(0.0, 1.0);
        a *= gain;
        f *= 2;
    }
    (sum / norm.max(1e-6)).clamp(0.0, 1.0)
}
/// Tileable billow in [0, 1].
pub fn pbillow2(x: f32, y: f32, period: i32, seed: u32, octaves: u32, gain: f32) -> f32 {
    let (mut a, mut f, mut sum, mut norm) = (1.0, 1, 0.0, 0.0);
    for o in 0..octaves {
        let ff = f as f32;
        sum += a * pnoise2(x * ff, y * ff, period * f, seed.wrapping_add(o * 0x3C6E_F372)).abs();
        norm += a;
        a *= gain;
        f *= 2;
    }
    (sum / norm.max(1e-6) * 1.6).clamp(0.0, 1.0)
}
/// Tileable domain warp of a position in lattice units (period `period`): displacement is itself periodic.
pub fn pwarp2(x: f32, y: f32, period: i32, seed: u32, amp: f32) -> (f32, f32) {
    (x + pnoise2(x, y, period, seed) * amp, y + pnoise2(x + 5.2, y + 1.3, period, seed ^ 0x9E37_79B9) * amp)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(f: impl Fn(f32, f32) -> f32) -> (f32, f32, f32, f32) {
        let (mut mn, mut mx, mut s, mut s2, mut n) = (f32::MAX, f32::MIN, 0.0f64, 0.0f64, 0.0f64);
        for j in 0..200 {
            for i in 0..200 {
                let v = f(i as f32 * 0.37 + 0.11, j as f32 * 0.41 + 0.07);
                mn = mn.min(v);
                mx = mx.max(v);
                s += v as f64;
                s2 += (v * v) as f64;
                n += 1.0;
            }
        }
        let mean = s / n;
        (mn, mx, mean as f32, (s2 / n - mean * mean).sqrt() as f32)
    }

    #[test]
    fn simplex_range_and_mean() {
        let (mn, mx, mean, sd) = stats(|x, y| noise2(x, y, 7));
        assert!(mn >= -1.15 && mx <= 1.15 && mn < -0.5 && mx > 0.5, "range {mn} {mx}");
        assert!(mean.abs() < 0.05, "mean {mean}");
        assert!(sd > 0.15, "sd {sd}");
        let (mn, mx, mean, _) = stats(|x, y| noise3(x, y, 1.3, 7));
        assert!(mn >= -1.2 && mx <= 1.2 && mn < -0.4 && mx > 0.4, "range3 {mn} {mx}");
        assert!(mean.abs() < 0.05);
    }
    #[test]
    fn fractals_in_range() {
        let (mn, mx, mean, _) = stats(|x, y| fbm2(x, y, 3, 5, 2.0, 0.5));
        assert!(mn >= -1.1 && mx <= 1.1 && mean.abs() < 0.06);
        let (mn, mx, _, _) = stats(|x, y| ridged2(x, y, 3, 5, 2.0, 0.5));
        assert!(mn >= 0.0 && mx <= 1.0 && mx > 0.5);
        let (mn, mx, mean, _) = stats(|x, y| value2(x, y, 3));
        assert!(mn >= -1.0 && mx <= 1.0 && mean.abs() < 0.08);
        let (mn, mx, _, _) = stats(|x, y| worley2(x, y, 3).0);
        assert!(mn >= 0.0 && mx < 1.5);
    }
    #[test]
    fn deterministic() {
        assert_eq!(noise2(1.3, 2.7, 5), noise2(1.3, 2.7, 5));
        assert_ne!(noise2(1.3, 2.7, 5), noise2(1.3, 2.7, 6));
    }
    #[test]
    fn no_axis_alignment() {
        // Average |difference| along x vs along y vs diagonal at small step must match (isotropy).
        let (mut dx, mut dy, mut dd) = (0.0f64, 0.0f64, 0.0f64);
        for j in 0..150 {
            for i in 0..150 {
                let (x, y) = (i as f32 * 0.53, j as f32 * 0.59);
                let v = noise2(x, y, 1);
                dx += (noise2(x + 0.1, y, 1) - v).abs() as f64;
                dy += (noise2(x, y + 0.1, 1) - v).abs() as f64;
                dd += (noise2(x + 0.0707, y + 0.0707, 1) - v).abs() as f64;
            }
        }
        assert!((dx / dy - 1.0).abs() < 0.08 && (dx / dd - 1.0).abs() < 0.1, "{dx} {dy} {dd}");
    }
    #[test]
    fn periodic_variants_tile() {
        let p = 6;
        for k in 0..50 {
            let (u, v) = (k as f32 * 0.137, k as f32 * 0.071);
            let pf = p as f32;
            assert!((pnoise2(u, v, p, 1) - pnoise2(u + pf, v, p, 1)).abs() < 1e-4);
            assert!((pnoise2(u, v, p, 1) - pnoise2(u, v + pf, p, 1)).abs() < 1e-4);
            assert!((pfbm2(u, v, p, 1, 4, 0.5) - pfbm2(u + pf, v + pf, p, 1, 4, 0.5)).abs() < 1e-4);
            assert!((pridged2(u, v, p, 1, 4, 0.5) - pridged2(u + pf, v, p, 1, 4, 0.5)).abs() < 1e-4);
            assert!((pvalue2(u, v, p, 1) - pvalue2(u, v + pf, p, 1)).abs() < 1e-4);
            assert!((pnoise3(u, v, 1.5, p, 1) - pnoise3(u + pf, v, 1.5 + pf, p, 1)).abs() < 1e-4);
            let a = pworley2(u, v, p, 1);
            let b = pworley2(u + pf, v + pf, p, 1);
            assert!((a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4 && a.2 == b.2);
            let a = pworley3(u, v, 0.3, p, 1);
            let b = pworley3(u, v + pf, 0.3 + pf, p, 1);
            assert!((a.0 - b.0).abs() < 1e-4 && a.2 == b.2);
        }
    }
    #[test]
    fn warp_modes_differ_and_bounded() {
        let a = warp2(3.0, 4.0, 1, 5.0, 0.1, 3, 0.5, 2.0, WarpMode::Progressive);
        let b = warp2(3.0, 4.0, 1, 5.0, 0.1, 3, 0.5, 2.0, WarpMode::Independent);
        assert!(a != b);
        assert!((a.0 - 3.0).abs() < 8.0 && (b.1 - 4.0).abs() < 8.0);
        let z = warp2(3.0, 4.0, 1, 0.0, 0.1, 3, 0.5, 2.0, WarpMode::Progressive);
        assert_eq!(z, (3.0, 4.0));
    }
}
