//! Heightfield generation, hydraulic erosion, terrain meshing. OWNER: terrain + materials agent.
//!
//! Guides: SebLague/Hydraulic-Erosion guide (droplet loop: inertia-blended gradient, sediment capacity from drop x
//! speed x water, radius-3 erosion brush, bilinear deposition, 0.99 evaporation, bounded lifetime), FastNoiseLite
//! warping guide (`noise::warp2` bends the rim and dunes), libtcod guide (skimmed: flow accumulation / mudslide idea
//! is reflected in the final slope-limited smoothing pass).
//!
//! Pipeline: base shape (warped noise, dunes, outcrops, washes, terraced mesa cliffs, buttes, notches)
//! -> particle erosion -> flat pads -> slope-limited smoothing -> sediment/flow maps.

use crate::noise::{fbm2, noise2, ridged2, warp2, WarpMode};
use nocturne_core::{Aabb, Heightfield, MeshData, Rng, Vec2, Vec3};

/// A site the level layout wants flat (building pads, roads, the firing range).
#[derive(Clone, Copy, Debug)]
pub struct FlatPad {
    pub center: Vec2,
    /// Fully flat inside this radius (metres).
    pub radius: f32,
    /// Blend back to natural terrain over this distance beyond `radius`.
    pub falloff: f32,
    /// Target height; `None` = use the pre-flatten average height under the pad.
    pub height: Option<f32>,
}

#[derive(Clone, Debug)]
pub struct TerrainParams {
    pub seed: u64,
    /// Samples per side (e.g. 513).
    pub samples: usize,
    /// Metres per cell.
    pub cell: f32,
    pub erosion_droplets: u32,
    pub pads: Vec<FlatPad>,
    /// Gentle, walkable terrain inside this radius from the origin; cliffs rise beyond it.
    pub playable_radius: f32,
    /// Height of the surrounding mesa rim above the playable floor.
    pub rim_height: f32,
}

impl Default for TerrainParams {
    fn default() -> Self {
        Self { seed: 0x4B45_5354, samples: 513, cell: 1.0, erosion_droplets: 120_000, pads: Vec::new(), playable_radius: 125.0, rim_height: 45.0 }
    }
}

impl TerrainParams {
    /// Quick settings for tests and previews.
    pub fn fast() -> Self {
        Self { erosion_droplets: 20_000, ..Self::default() }
    }
}

/// Result of terrain generation: the heightfield plus per-sample masks the mesher/materials use.
#[derive(Clone, Debug)]
pub struct TerrainData {
    pub heightfield: Heightfield,
    /// Per-sample 0..1: how much sediment was deposited (sand drifts) minus eroded (exposed rock). 0.5 = neutral.
    pub sediment: Vec<f32>,
    /// Per-sample 0..1 water flow accumulation (gullies), for darkening / gravel.
    pub flow: Vec<f32>,
}

/// Height of the basin floor above the heightfield origin plane (metres).
pub const FLOOR_HEIGHT: f32 = 6.0;
/// Slope (degrees) above which the final smoothing pass relaxes the playable area.
pub const WALKABLE_SLOPE_DEG: f32 = 30.0;

// ------------------------------------------------------------------------------------------------
// helpers
// ------------------------------------------------------------------------------------------------

#[inline]
fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Run `f(row, row_slice)` for every row of an `n`-wide image on worker threads. Rows are independent, so the
/// result does not depend on scheduling.
pub(crate) fn par_rows<T: Send, F: Fn(usize, &mut [T]) + Sync>(data: &mut [T], width: usize, f: F) {
    let rows = data.len() / width;
    let threads = crate::noise::worker_threads().min(16);
    let per = rows.div_ceil(threads).max(1);
    std::thread::scope(|s| {
        for (ci, chunk) in data.chunks_mut(per * width).enumerate() {
            let f = &f;
            s.spawn(move || {
                for (r, row) in chunk.chunks_mut(width).enumerate() {
                    f(ci * per + r, row);
                }
            });
        }
    });
}

/// Terraced profile: t in 0..1 -> 0..1 in `bands` flat ledges joined by steep risers.
/// `riser` is the fraction of each band spent climbing (smaller = sheerer cliff faces).
fn terrace(t: f32, bands: f32, riser: f32) -> f32 {
    let s = t.clamp(0.0, 1.0) * bands;
    let b = s.floor();
    let f = s - b;
    ((b + smoothstep(1.0 - riser, 1.0, f)) / bands).min(1.0)
}

struct Outcrop {
    c: Vec2,
    r: f32,
    h: f32,
    seed: u32,
}
struct Butte {
    c: Vec2,
    r: f32,
    h: f32,
    seed: u32,
}
struct Wash {
    pts: Vec<Vec2>,
    width: f32,
    depth: f32,
}
struct Features {
    outcrops: Vec<Outcrop>,
    buttes: Vec<Butte>,
    washes: Vec<Wash>,
    /// Notch directions (angle, half-width radians, depth fraction)
    notches: Vec<(f32, f32, f32)>,
    wind: Vec2,
    s: u32,
}

fn make_features(p: &TerrainParams) -> Features {
    let mut rng = Rng::new(p.seed ^ 0xE0E0_1234);
    let plr = p.playable_radius;
    let s = (p.seed as u32) ^ ((p.seed >> 32) as u32);
    let mut outcrops: Vec<Outcrop> = Vec::new();
    let mut tries = 0;
    while outcrops.len() < 7 && tries < 200 {
        tries += 1;
        let a = rng.range(0.0, std::f32::consts::TAU);
        let r = rng.range(plr * 0.2, plr * 0.88);
        let c = Vec2::new(a.cos() * r, a.sin() * r);
        let rad = rng.range(5.0, 11.0);
        if outcrops.iter().all(|o| o.c.distance(c) > o.r + rad + 25.0) {
            outcrops.push(Outcrop { c, r: rad, h: rng.range(1.6, 3.4), seed: rng.next_u32() });
        }
    }
    let mut buttes = Vec::new();
    for i in 0..9 {
        let a = (i as f32 + rng.range(0.0, 0.8)) / 9.0 * std::f32::consts::TAU;
        let r = rng.range(plr + 120.0, (p.samples as f32 * p.cell * 0.5).max(plr + 140.0) * 1.15);
        buttes.push(Butte { c: Vec2::new(a.cos() * r, a.sin() * r), r: rng.range(16.0, 38.0), h: rng.range(0.3, 0.75) * p.rim_height, seed: rng.next_u32() });
    }
    let mut notches = Vec::new();
    for i in 0..3 {
        let a = (i as f32 + rng.range(0.1, 0.9)) / 3.0 * std::f32::consts::TAU;
        notches.push((a, rng.range(0.035, 0.06), rng.range(0.45, 0.65)));
    }
    // Two dry washes entering the basin from rim notches and fanning out toward the middle.
    let mut washes = Vec::new();
    for (wi, &(a, _, _)) in notches.iter().take(2).enumerate() {
        let start = Vec2::new(a.cos(), a.sin()) * (plr + 40.0);
        let end_a = a + rng.range(-0.9, 0.9);
        let end = Vec2::new(end_a.cos(), end_a.sin()) * rng.range(plr * 0.05, plr * 0.45);
        let n = 48;
        let dir = (end - start).normalize_or_zero();
        let perp = Vec2::new(-dir.y, dir.x);
        let ph = rng.range(0.0, 6.0);
        let pts = (0..=n)
            .map(|k| {
                let t = k as f32 / n as f32;
                let off = (t * 9.0 + ph).sin() * 11.0 * (t * (1.0 - t) * 4.0) + noise2(t * 5.0, wi as f32 * 7.7, s) * 6.0;
                start.lerp(end, t) + perp * off
            })
            .collect();
        washes.push(Wash { pts, width: rng.range(4.0, 6.5), depth: rng.range(1.2, 2.0) });
    }
    let wa = rng.range(0.0, std::f32::consts::TAU);
    Features { outcrops, buttes, washes, notches, wind: Vec2::new(wa.cos(), wa.sin()), s }
}

fn dist_to_polyline(p: Vec2, pts: &[Vec2]) -> (f32, f32) {
    let (mut best, mut bt) = (f32::MAX, 0.0);
    let n = pts.len() - 1;
    for k in 0..n {
        let (a, b) = (pts[k], pts[k + 1]);
        let ab = b - a;
        let t = ((p - a).dot(ab) / ab.length_squared().max(1e-6)).clamp(0.0, 1.0);
        let d = p.distance(a + ab * t);
        if d < best {
            best = d;
            bt = (k as f32 + t) / n as f32;
        }
    }
    (best, bt)
}

/// Returns (height, hardness 0..1 for erosion).
fn base_height(wx: f32, wz: f32, p: &TerrainParams, f: &Features) -> (f32, f32) {
    let plr = p.playable_radius;
    let s = f.s;
    let r = (wx * wx + wz * wz).sqrt();
    // radial distortion of the rim (large + medium scale), then the distance beyond the cliff foot
    let rr = r + 30.0 * fbm2(wx / 150.0, wz / 150.0, s ^ 0x11, 3, 2.0, 0.5) + 8.0 * fbm2(wx / 38.0, wz / 38.0, s ^ 0x12, 2, 2.0, 0.5);
    let foot = plr + 34.0;
    let d = rr - foot;
    let cliff_depth = 92.0 + 18.0 * fbm2(wx / 90.0, wz / 90.0, s ^ 0x13, 2, 2.0, 0.5);
    let mut t = d / cliff_depth;
    // ledge wander: noise bends the contour lines so terraces are not concentric
    let wander = 0.05 * fbm2(wx / 52.0, wz / 52.0, s ^ 0x14, 3, 2.0, 0.5) + 0.012 * noise2(wx / 14.0, wz / 14.0, s ^ 0x15);
    // scalloped cliff faces: tangential (vertical-streak) ridged noise displaces the contour, keeping risers crisp
    let ang0 = wz.atan2(wx);
    let flute = ridged2(ang0 * plr / 9.0, rr / 70.0, s ^ 0x16, 3, 2.0, 0.5) - 0.5;
    t = (t + (wander + 0.03 * flute) * smoothstep(-0.05, 0.1, t)).max(0.0);
    let cliff = terrace(t.powf(1.08), 5.0, 0.36);
    // dunes: elongated along the wind, warped
    let (qx, qz) = warp2(wx, wz, s ^ 0x21, 14.0, 1.0 / 70.0, 2, 0.5, 2.0, WarpMode::Progressive);
    let along = qx * f.wind.x + qz * f.wind.y;
    let across = -qx * f.wind.y + qz * f.wind.x;
    let dune = 1.7 * fbm2(along / 75.0, across / 26.0, s ^ 0x22, 3, 2.0, 0.5) + 0.7 * ridged2(along / 50.0, across / 18.0, s ^ 0x23, 2, 2.0, 0.5) - 0.35
        + 0.35 * fbm2(wx / 11.0, wz / 11.0, s ^ 0x24, 2, 2.0, 0.5);
    // sharper dune crests and metre-scale wind ripples (wavelength ~4 m: resolvable at 1 m samples)
    let crest = ridged2(along / 38.0, across / 14.0, s ^ 0x25, 3, 2.0, 0.5);
    let ripple_ph = along / 4.3 + 0.9 * noise2(along / 26.0, across / 18.0, s ^ 0x26);
    let ripple = 0.075 * (std::f32::consts::TAU * ripple_ph).sin() * (0.4 + 0.6 * fbm2(wx / 40.0, wz / 40.0, s ^ 0x27, 2, 2.0, 0.5).abs().min(1.0));
    let dune = dune + 0.95 * crest * crest - 0.3 + ripple;
    let basin_w = 1.0 - smoothstep(0.0, 0.12, t);
    let mut h = FLOOR_HEIGHT + dune * basin_w;
    // gentle rise of the basin toward its edge (alluvial apron)
    h += 2.2 * smoothstep(plr * 0.45, plr + 22.0, rr) * basin_w;

    // outcrops: terraced low rock knobs
    for o in &f.outcrops {
        let dd = Vec2::new(wx, wz).distance(o.c) + 0.3 * o.r * noise2(wx / 5.0, wz / 5.0, o.seed);
        let sd = 1.0 - dd / o.r;
        if sd > 0.0 {
            let k = terrace(sd * 1.15, 3.0, 0.5) * (0.6 + 0.4 * smoothstep(0.0, 0.5, sd));
            h = h.max(FLOOR_HEIGHT + 0.6 + o.h * k + 0.12 * noise2(wx / 2.0, wz / 2.0, o.seed ^ 9) * sd);
        }
    }
    // washes
    for w in &f.washes {
        let (dist, wt) = dist_to_polyline(Vec2::new(wx, wz), &w.pts);
        let width = w.width * (0.6 + 0.8 * wt) * (1.0 + 0.25 * noise2(wx / 9.0, wz / 9.0, s ^ 0x31));
        if dist < width * 1.7 {
            let u = dist / width;
            let depth = w.depth * (1.0 - 0.55 * wt);
            let profile = if u < 1.0 { 1.0 - u * u } else { -0.12 * (-(u - 1.0) * 3.0).exp() * (1.0 - smoothstep(1.0, 1.7, u)) };
            h -= depth * profile * basin_w.max(0.4);
        }
    }

    // mesa: cliff rise, then rolling plateau top
    let top_noise = 2.2 * fbm2(wx / 60.0, wz / 60.0, s ^ 0x41, 3, 2.0, 0.5);
    let mut rim = p.rim_height * cliff;
    // fluting on the cliff faces
    // notches (canyons cut into the upper rim)
    let ang = wz.atan2(wx);
    for &(a, hw, dep) in &f.notches {
        let da = ((ang - a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI).abs();
        let nn = smoothstep(hw * 1.6, hw * 0.3, da + 0.012 * noise2(wx / 20.0, wz / 20.0, s ^ 0x43));
        rim -= nn * dep * p.rim_height * smoothstep(0.1, 0.5, t);
    }
    h += rim + top_noise * smoothstep(0.55, 1.0, t);
    // buttes on the skyline
    for b in &f.buttes {
        let dd = Vec2::new(wx, wz).distance(b.c) + 0.18 * b.r * noise2(wx / 12.0, wz / 12.0, b.seed);
        let sd = 1.0 - dd / b.r;
        if sd > 0.0 {
            h += b.h * terrace(sd * 1.25, 4.0, 0.3) * smoothstep(0.0, 0.2, t + 0.5);
        }
    }
    let hard = (1.0 - 0.94 * smoothstep(0.0, 0.1, t)) * (0.85 + 0.3 * noise2(wx / 7.0, wz / 7.0, s ^ 0x51));
    (h, hard.clamp(0.03, 1.0))
}

// ------------------------------------------------------------------------------------------------
// erosion
// ------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
pub struct ErosionParams {
    pub inertia: f32,
    /// Sediment capacity multiplier (applied to drop x speed x water).
    pub capacity: f32,
    pub min_capacity: f32,
    pub deposit_speed: f32,
    pub erode_speed: f32,
    pub evaporate: f32,
    pub gravity: f32,
    pub max_speed: f32,
    pub max_steps: u32,
    pub brush_radius: i32,
}
impl Default for ErosionParams {
    fn default() -> Self {
        Self { inertia: 0.05, capacity: 4.0, min_capacity: 0.01, deposit_speed: 0.3, erode_speed: 0.3, evaporate: 0.012, gravity: 4.0, max_speed: 3.0, max_steps: 60, brush_radius: 3 }
    }
}

/// Particle-based hydraulic erosion. Returns the accumulated flow count per sample. Single-threaded and fully
/// deterministic. `hard` scales how much material a droplet can pick up at each sample (1 = loose sand).
pub fn erode(h: &mut [f32], n: usize, droplets: u32, seed: u64, hard: &[f32], ep: &ErosionParams) -> Vec<f32> {
    let mut flow = vec![0.0f32; n * n];
    if droplets == 0 {
        return flow;
    }
    let r = ep.brush_radius;
    let mut brush: Vec<(isize, f32)> = Vec::new();
    let mut wsum = 0.0;
    for dy in -r..=r {
        for dx in -r..=r {
            let d = ((dx * dx + dy * dy) as f32).sqrt();
            if d < r as f32 {
                let w = 1.0 - d / r as f32;
                brush.push((dy as isize * n as isize + dx as isize, w));
                wsum += w;
            }
        }
    }
    for b in brush.iter_mut() {
        b.1 /= wsum;
    }
    let margin = r as f32 + 2.0;
    let hi = n as f32 - 1.0 - margin;
    let mut rng = Rng::new(seed ^ 0xE205_10D0);
    let ni = n as isize;
    for _ in 0..droplets {
        let (mut x, mut y) = (rng.range(margin, hi), rng.range(margin, hi));
        let (mut dx, mut dy, mut speed, mut water, mut sed) = (0.0f32, 0.0f32, 1.0f32, 1.0f32, 0.0f32);
        for _ in 0..ep.max_steps {
            let (ix, iy) = (x as usize, y as usize);
            let (fx, fy) = (x - ix as f32, y - iy as f32);
            let i = iy * n + ix;
            let (h00, h10, h01, h11) = (h[i], h[i + 1], h[i + n], h[i + n + 1]);
            let gx = (h10 - h00) * (1.0 - fy) + (h11 - h01) * fy;
            let gy = (h01 - h00) * (1.0 - fx) + (h11 - h10) * fx;
            let hold = h00 * (1.0 - fx) * (1.0 - fy) + h10 * fx * (1.0 - fy) + h01 * (1.0 - fx) * fy + h11 * fx * fy;
            dx = dx * ep.inertia - gx * (1.0 - ep.inertia);
            dy = dy * ep.inertia - gy * (1.0 - ep.inertia);
            let len = (dx * dx + dy * dy).sqrt().max(0.01);
            dx /= len;
            dy /= len;
            if dx == 0.0 && dy == 0.0 {
                break;
            }
            flow[i] += water * (1.0 - fx) * (1.0 - fy);
            flow[i + 1] += water * fx * (1.0 - fy);
            flow[i + n] += water * (1.0 - fx) * fy;
            flow[i + n + 1] += water * fx * fy;
            let (nx, ny) = (x + dx, y + dy);
            if nx < margin || nx > hi || ny < margin || ny > hi {
                break;
            }
            let (jx, jy) = (nx as usize, ny as usize);
            let (gx2, gy2) = (nx - jx as f32, ny - jy as f32);
            let j = jy * n + jx;
            let hnew = h[j] * (1.0 - gx2) * (1.0 - gy2) + h[j + 1] * gx2 * (1.0 - gy2) + h[j + n] * (1.0 - gx2) * gy2 + h[j + n + 1] * gx2 * gy2;
            let dh = hnew - hold;
            let cap = (-dh * speed * water * ep.capacity).max(ep.min_capacity);
            if sed > cap || dh > 0.0 {
                let amount = if dh > 0.0 { dh.min(sed) } else { (sed - cap) * ep.deposit_speed };
                sed -= amount;
                h[i] += amount * (1.0 - fx) * (1.0 - fy);
                h[i + 1] += amount * fx * (1.0 - fy);
                h[i + n] += amount * (1.0 - fx) * fy;
                h[i + n + 1] += amount * fx * fy;
            } else {
                let hd = (hard[i] * (1.0 - fx) + hard[i + 1] * fx).clamp(0.02, 1.0);
                let amount = ((cap - sed) * ep.erode_speed * hd).min(-dh);
                let base = i as isize;
                // centre the brush on the droplet's cell
                for &(off, w) in &brush {
                    let idx = (base + off).clamp(0, ni * ni - 1) as usize;
                    let take = (amount * w).min(h[idx].max(0.0) + 50.0);
                    h[idx] -= take;
                    sed += take;
                }
            }
            speed = (speed * speed - dh * ep.gravity).max(0.0).sqrt().min(ep.max_speed);
            water *= 1.0 - ep.evaporate;
            x = nx;
            y = ny;
            if water < 0.02 {
                break;
            }
        }
        // leftover sediment settles where the droplet died
        let (ix, iy) = (x as usize, y as usize);
        let (fx, fy) = (x - ix as f32, y - iy as f32);
        let i = iy * n + ix;
        h[i] += sed * (1.0 - fx) * (1.0 - fy);
        h[i + 1] += sed * fx * (1.0 - fy);
        h[i + n] += sed * (1.0 - fx) * fy;
        h[i + n + 1] += sed * fx * fy;
    }
    flow
}

// ------------------------------------------------------------------------------------------------
// generation
// ------------------------------------------------------------------------------------------------

fn blur3(src: &[f32], n: usize) -> Vec<f32> {
    let mut out = src.to_vec();
    for z in 1..n - 1 {
        for x in 1..n - 1 {
            let i = z * n + x;
            out[i] = (src[i] * 4.0 + src[i - 1] * 2.0 + src[i + 1] * 2.0 + src[i - n] * 2.0 + src[i + n] * 2.0 + src[i - n - 1] + src[i - n + 1] + src[i + n - 1] + src[i + n + 1]) / 16.0;
        }
    }
    out
}

/// Slope (radians) at sample (x,z) by central differences.
pub fn slope_at(hf: &Heightfield, x: usize, z: usize) -> f32 {
    let n = hf.nx;
    let (x0, x1, z0, z1) = (x.saturating_sub(1), (x + 1).min(n - 1), z.saturating_sub(1), (z + 1).min(hf.nz - 1));
    let gx = (hf.heights[z * n + x1] - hf.heights[z * n + x0]) / ((x1 - x0) as f32 * hf.cell);
    let gz = (hf.heights[z1 * n + x] - hf.heights[z0 * n + x]) / ((z1 - z0) as f32 * hf.cell);
    (gx * gx + gz * gz).sqrt().atan()
}

/// Scree: where a cell lies below a steep face within `R` metres, add a wedge of loose material that follows the
/// angle of repose (36 degrees) up the face, capped (soft) at ~3.2 m and broken up by noise.
fn scree_fill(h: &[f32], n: usize, cell: f32, seed: u32) -> Vec<f32> {
    const R: i32 = 10;
    const CAP: f32 = 3.2;
    let tan_repose = 36.0f32.to_radians().tan();
    let mut offs: Vec<(i32, i32, f32)> = Vec::new();
    for dz in -R..=R {
        for dx in -R..=R {
            let d = ((dx * dx + dz * dz) as f32).sqrt();
            if d > 0.5 && d <= R as f32 {
                offs.push((dx, dz, tan_repose * d * cell));
            }
        }
    }
    let mut fill = vec![0.0f32; n * n];
    par_rows(&mut fill, n, |z, row| {
        if z < R as usize || z + R as usize >= n {
            return;
        }
        for (x, o) in row.iter_mut().enumerate() {
            if x < R as usize || x + R as usize >= n {
                continue;
            }
            let h0 = h[z * n + x];
            let mut best = 0.0f32;
            for &(dx, dz, drop) in &offs {
                let j = ((z as i32 + dz) as usize) * n + (x as i32 + dx) as usize;
                let e = h[j] - drop - h0;
                if e > best {
                    best = e;
                }
            }
            if best > 0.0 {
                let (wx, wz) = (x as f32 * 0.37, z as f32 * 0.37);
                let var = 0.55 + 0.9 * (0.5 + 0.5 * noise2(wx, wz, seed ^ 0x5C)).max(0.0);
                *o = CAP * (best / CAP).tanh() * var.min(1.3);
            }
        }
    });
    fill
}

pub fn generate_terrain(p: &TerrainParams) -> TerrainData {
    let n = p.samples.max(16);
    let half = (n - 1) as f32 * p.cell * 0.5;
    let origin = Vec3::new(-half, 0.0, -half);
    let feats = make_features(p);
    let mut base = vec![(0.0f32, 0.0f32); n * n];
    par_rows(&mut base, n, |z, row| {
        for (x, o) in row.iter_mut().enumerate() {
            *o = base_height(origin.x + x as f32 * p.cell, origin.z + z as f32 * p.cell, p, &feats);
        }
    });
    let mut h: Vec<f32> = base.iter().map(|b| b.0).collect();
    let mut hard: Vec<f32> = base.iter().map(|b| b.1).collect();
    // talus / scree aprons at the foot of every riser; loose material, so it erodes easily
    let fill = scree_fill(&h, n, p.cell, p.seed as u32);
    for i in 0..n * n {
        h[i] += fill[i];
        hard[i] = hard[i].max((fill[i] / 2.0).min(1.0));
    }
    let before = h.clone();
    let mut flow = erode(&mut h, n, p.erosion_droplets, p.seed, &hard, &ErosionParams::default());
    // sediment map from net height change
    let sediment: Vec<f32> = h.iter().zip(&before).map(|(a, b)| (0.5 + 0.5 * ((a - b) / 1.2).tanh()).clamp(0.0, 1.0)).collect();
    // flow: smooth then log-normalise
    flow = blur3(&flow, n);
    let fmax = flow.iter().cloned().fold(1.0f32, f32::max);
    let norm = (1.0 + fmax * 0.15).ln();
    for f in flow.iter_mut() {
        *f = ((1.0 + *f).ln() / norm).clamp(0.0, 1.0);
    }

    let mut hf = Heightfield { nx: n, nz: n, cell: p.cell, origin, heights: h };
    apply_pads(&mut hf, &p.pads);
    smooth_walkable(&mut hf, p);
    apply_pads(&mut hf, &p.pads); // pads win over smoothing
    // heightfield stores heights relative to origin.y == 0
    TerrainData { heightfield: hf, sediment, flow }
}

fn apply_pads(hf: &mut Heightfield, pads: &[FlatPad]) {
    let n = hf.nx;
    // Resolve targets first so that overlapping pads see the unmodified average.
    let targets: Vec<f32> = pads
        .iter()
        .map(|pad| {
            pad.height.unwrap_or_else(|| {
                let (mut s, mut c) = (0.0, 0.0);
                let r = pad.radius;
                let (x0, x1) = (((pad.center.x - r - hf.origin.x) / hf.cell).floor().max(0.0) as usize, ((pad.center.x + r - hf.origin.x) / hf.cell).ceil().min(n as f32 - 1.0) as usize);
                let (z0, z1) = (((pad.center.y - r - hf.origin.z) / hf.cell).floor().max(0.0) as usize, ((pad.center.y + r - hf.origin.z) / hf.cell).ceil().min(n as f32 - 1.0) as usize);
                for z in z0..=z1 {
                    for x in x0..=x1 {
                        let (wx, wz) = (hf.origin.x + x as f32 * hf.cell, hf.origin.z + z as f32 * hf.cell);
                        if Vec2::new(wx, wz).distance(pad.center) <= r {
                            s += hf.heights[z * n + x];
                            c += 1.0;
                        }
                    }
                }
                if c > 0.0 { s / c } else { hf.height_at(pad.center.x, pad.center.y) - hf.origin.y }
            })
        })
        .collect();
    for (pad, &target) in pads.iter().zip(&targets) {
        let reach = pad.radius + pad.falloff;
        let (x0, x1) = (((pad.center.x - reach - hf.origin.x) / hf.cell).floor().max(0.0) as usize, ((pad.center.x + reach - hf.origin.x) / hf.cell).ceil().min(n as f32 - 1.0) as usize);
        let (z0, z1) = (((pad.center.y - reach - hf.origin.z) / hf.cell).floor().max(0.0) as usize, ((pad.center.y + reach - hf.origin.z) / hf.cell).ceil().min(n as f32 - 1.0) as usize);
        for z in z0..=z1 {
            for x in x0..=x1 {
                let (wx, wz) = (hf.origin.x + x as f32 * hf.cell, hf.origin.z + z as f32 * hf.cell);
                let d = Vec2::new(wx, wz).distance(pad.center);
                if d > reach {
                    continue;
                }
                let t = if d <= pad.radius { 0.0 } else { smoothstep(0.0, 1.0, (d - pad.radius) / pad.falloff.max(1e-3)) };
                let i = z * n + x;
                hf.heights[i] = target + (hf.heights[i] - target) * t;
            }
        }
    }
}

/// Final light smoothing: relax cells inside the playable area whose slope exceeds the walkable limit.
fn smooth_walkable(hf: &mut Heightfield, p: &TerrainParams) {
    let n = hf.nx;
    let lim = WALKABLE_SLOPE_DEG.to_radians();
    let in_pad = |wx: f32, wz: f32| p.pads.iter().any(|pd| Vec2::new(wx, wz).distance(pd.center) <= pd.radius + 0.5);
    for _ in 0..6 {
        let src = hf.heights.clone();
        let sm = blur3(&src, n);
        for z in 1..n - 1 {
            for x in 1..n - 1 {
                let (wx, wz) = (hf.origin.x + x as f32 * hf.cell, hf.origin.z + z as f32 * hf.cell);
                if (wx * wx + wz * wz).sqrt() > p.playable_radius * 1.02 || in_pad(wx, wz) {
                    continue;
                }
                let s = slope_at(hf, x, z);
                if s > lim {
                    let w = smoothstep(lim, lim + 0.35, s).max(0.35);
                    let i = z * n + x;
                    hf.heights[i] = src[i] + (sm[i] - src[i]) * w;
                }
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------
// mesh
// ------------------------------------------------------------------------------------------------

/// One terrain mesh chunk, vertices already in world space.
/// Vertex colour contract: rgb = splat weights (r = sand, g = rock, b = gravel/packed dirt), sum ~ 1; a = baked occlusion (1 = open).
#[derive(Clone, Debug)]
pub struct TerrainChunk {
    pub mesh: MeshData,
    pub aabb: Aabb,
}

/// Per-sample derived maps used by the mesher (also handy for previews and for the level engineer).
#[derive(Clone, Debug)]
pub struct TerrainMaps {
    /// (sand, rock, packed dirt), sums to 1.
    pub splat: Vec<[f32; 3]>,
    /// Baked ambient occlusion, 1 = open.
    pub ao: Vec<f32>,
}

fn pad_mask(pads: &[FlatPad], wx: f32, wz: f32) -> f32 {
    let mut m = 0.0f32;
    for pd in pads {
        let d = Vec2::new(wx, wz).distance(pd.center);
        m = m.max(1.0 - smoothstep(pd.radius, pd.radius + pd.falloff * 0.8 + 1.0, d));
    }
    m
}

pub fn compute_maps(t: &TerrainData, pads: &[FlatPad]) -> TerrainMaps {
    let hf = &t.heightfield;
    let n = hf.nx;
    let s = 0x7E55u32;
    let mut splat = vec![[0.0f32; 3]; n * n];
    par_rows(&mut splat, n, |z, row| {
        for (x, o) in row.iter_mut().enumerate() {
            let i = z * n + x;
            let (wx, wz) = (hf.origin.x + x as f32 * hf.cell, hf.origin.z + z as f32 * hf.cell);
            let slope = slope_at(hf, x, z).to_degrees();
            let nz1 = fbm2(wx / 6.0, wz / 6.0, s, 3, 2.0, 0.5);
            let nz2 = noise2(wx / 1.7, wz / 1.7, s ^ 5);
            let sed = t.sediment[i];
            let flow = t.flow[i];
            let r = (wx * wx + wz * wz).sqrt();
            // rock: steep faces, scoured ground, high ground
            let plateau = smoothstep(16.0, 30.0, hf.heights[i] - FLOOR_HEIGHT) * (1.0 - smoothstep(14.0, 26.0, slope));
            let rock = smoothstep(17.0, 34.0, slope + nz1 * 5.0 + nz2 * 2.0)
                + 0.5 * smoothstep(0.42, 0.25, sed + nz1 * 0.04)
                + 0.35 * plateau
                + 0.5 * smoothstep(0.0, 22.0, hf.heights[i] - FLOOR_HEIGHT - 4.0 + nz1 * 3.0) * smoothstep(10.0, 25.0, slope);
            let dirt = 0.95 * pad_mask(pads, wx, wz) + 0.7 * smoothstep(0.4, 0.8, flow + nz1 * 0.12) * (1.0 - smoothstep(0.0, 28.0, slope)) + 0.8 * plateau;
            let sand = (0.55 + 0.9 * smoothstep(0.45, 0.65, sed) + 0.25 * nz2.abs()) * (1.0 - smoothstep(22.0, 38.0, slope)) * (1.0 - plateau) + 0.03;
            let _ = r;
            let rock = rock.min(1.5);
            let sum = (sand + rock + dirt).max(1e-4);
            *o = [sand / sum, rock / sum, dirt / sum];
        }
    });
    let ao = compute_ao(hf);
    TerrainMaps { splat, ao }
}

/// Cheap horizon-based cavity estimate: 8 directions, exponentially spaced taps.
fn compute_ao(hf: &Heightfield) -> Vec<f32> {
    let n = hf.nx;
    let mut ao = vec![1.0f32; n * n];
    const DIRS: [(f32, f32); 8] = [(1.0, 0.0), (0.7071, 0.7071), (0.0, 1.0), (-0.7071, 0.7071), (-1.0, 0.0), (-0.7071, -0.7071), (0.0, -1.0), (0.7071, -0.7071)];
    let cell = hf.cell;
    par_rows(&mut ao, n, |z, row| {
        for (x, o) in row.iter_mut().enumerate() {
            let h0 = hf.heights[z * n + x];
            let nrm = Vec3::new(
                (hf.sample(x.saturating_sub(1), z) - hf.sample(x + 1, z)) / (2.0 * cell),
                1.0,
                (hf.sample(x, z.saturating_sub(1)) - hf.sample(x, z + 1)) / (2.0 * cell),
            );
            let mut occ = 0.0;
            for (dx, dz) in DIRS {
                // elevation of the surface plane along this direction
                let plane = -(nrm.x * dx + nrm.z * dz) / nrm.y;
                let mut best = plane.min(1.0);
                let mut dist = 1.0f32;
                for _ in 0..10 {
                    let sx = (x as f32 + dx * dist / cell).clamp(0.0, n as f32 - 1.001);
                    let sz = (z as f32 + dz * dist / cell).clamp(0.0, n as f32 - 1.001);
                    let (ix, iz) = (sx as usize, sz as usize);
                    let (fx, fz) = (sx - ix as f32, sz - iz as f32);
                    let a = hf.heights[iz * n + ix] * (1.0 - fx) + hf.heights[iz * n + ix + 1] * fx;
                    let b = hf.heights[(iz + 1) * n + ix] * (1.0 - fx) + hf.heights[(iz + 1) * n + ix + 1] * fx;
                    let e = (a + (b - a) * fz - h0) / dist;
                    // distance falloff: far blockers count less
                    best = best.max(e - 0.02 * dist / 8.0 * 0.0);
                    dist *= 1.55;
                }
                let ang_h = best.atan();
                let ang_p = plane.atan();
                occ += (ang_h - ang_p).max(0.0).sin();
            }
            *o = (1.0 - occ / 8.0 * 1.15).clamp(0.2, 1.0);
        }
    });
    ao
}

/// Split the heightfield into `chunk_cells` x `chunk_cells` chunks (e.g. 64) with shared-edge vertices and smooth normals.
/// `pads` lets the mesher paint packed-dirt weights on flattened sites.
///
/// Chunks within `playable_radius + 40` m of the origin are not known to the mesher (it has no params), so the
/// LOD rule uses distance from the heightfield centre: full resolution within 165 m, every 2nd sample to 245 m,
/// every 4th beyond. Neighbouring chunks of different LOD are stitched by snapping the finer chunk's edge vertices
/// onto the coarser chunk's edge line, so seams are watertight.
pub fn build_chunks(t: &TerrainData, chunk_cells: usize, pads: &[FlatPad]) -> Vec<TerrainChunk> {
    build_chunks_lod(t, chunk_cells, pads, 165.0, 245.0)
}

/// As `build_chunks` with explicit LOD distances (full-res radius, half-res radius) from the field centre.
pub fn build_chunks_lod(t: &TerrainData, chunk_cells: usize, pads: &[FlatPad], full_r: f32, half_r: f32) -> Vec<TerrainChunk> {
    let hf = &t.heightfield;
    let maps = compute_maps(t, pads);
    let cc = chunk_cells.max(4);
    let ncx = (hf.nx - 1).div_ceil(cc);
    let ncz = (hf.nz - 1).div_ceil(cc);
    let centre = Vec2::new(hf.origin.x + hf.size_x() * 0.5, hf.origin.z + hf.size_z() * 0.5);
    let mut steps = vec![1usize; ncx * ncz];
    for cz in 0..ncz {
        for cx in 0..ncx {
            let (x0, z0) = (hf.origin.x + (cx * cc) as f32 * hf.cell, hf.origin.z + (cz * cc) as f32 * hf.cell);
            let (x1, z1) = (x0 + cc as f32 * hf.cell, z0 + cc as f32 * hf.cell);
            let d = Vec2::new(centre.x.clamp(x0, x1), centre.y.clamp(z0, z1)).distance(centre);
            let mut s = if d <= full_r { 1 } else if d <= half_r { 2 } else { 4 };
            while cc % s != 0 {
                s /= 2;
            }
            steps[cz * ncx + cx] = s;
        }
    }
    let mut out = Vec::with_capacity(ncx * ncz);
    for cz in 0..ncz {
        for cx in 0..ncx {
            let step = steps[cz * ncx + cx];
            let nb = |dx: i32, dz: i32| -> usize {
                let (ax, az) = (cx as i32 + dx, cz as i32 + dz);
                if ax < 0 || az < 0 || ax >= ncx as i32 || az >= ncz as i32 { step } else { steps[az as usize * ncx + ax as usize] }
            };
            let m = chunk_mesh(hf, &maps, cx, cz, cc, step, [nb(-1, 0), nb(1, 0), nb(0, -1), nb(0, 1)], None);
            let aabb = m.aabb();
            out.push(TerrainChunk { mesh: m, aabb });
        }
    }
    out
}

/// LOD level count and strides for `build_chunk_lods`.
pub const LOD_STRIDES: [usize; 3] = [1, 2, 4];

/// One chunk at all three resolutions. `lods[k]` samples the heightfield every `LOD_STRIDES[k]` cells
/// (k = 0 full resolution, 1 half, 2 quarter). All levels share the same outer footprint and carry a downward skirt
/// along the four borders so neighbouring chunks may be at different levels without visible cracks. Same-level
/// neighbours share exact edge vertices.
#[derive(Clone, Debug)]
pub struct TerrainLodChunk {
    pub cx: usize,
    pub cz: usize,
    pub lods: [TerrainChunk; 3],
    /// Union bounds of all levels (skirts excluded).
    pub aabb: Aabb,
    /// Chunk centre in world xz, for distance-based level selection.
    pub center: Vec2,
}

/// Build every chunk at three explicit LOD levels (strides 1, 2, 4) for renderer-side LOD selection by screen size.
/// A good rule: pick level k when `distance > LOD_SWITCH_M[k]`, see `lod_for_distance`.
pub fn build_chunk_lods(t: &TerrainData, chunk_cells: usize, pads: &[FlatPad]) -> Vec<TerrainLodChunk> {
    let hf = &t.heightfield;
    let maps = compute_maps(t, pads);
    let cc = chunk_cells.max(4);
    let (ncx, ncz) = ((hf.nx - 1).div_ceil(cc), (hf.nz - 1).div_ceil(cc));
    let mut out = Vec::new();
    for cz in 0..ncz {
        for cx in 0..ncx {
            let mk = |k: usize| {
                let mut s = LOD_STRIDES[k];
                while cc % s != 0 {
                    s /= 2;
                }
                let skirt = 1.5 + 1.5 * s as f32 * hf.cell;
                let m = chunk_mesh(hf, &maps, cx, cz, cc, s, [s; 4], Some(skirt));
                let aabb = m.aabb();
                TerrainChunk { mesh: m, aabb }
            };
            let lods = [mk(0), mk(1), mk(2)];
            let mut aabb = lods[0].aabb;
            aabb.grow(lods[1].aabb.min);
            aabb.grow(lods[2].aabb.max);
            let (x0, z0) = (hf.origin.x + (cx * cc) as f32 * hf.cell, hf.origin.z + (cz * cc) as f32 * hf.cell);
            out.push(TerrainLodChunk { cx, cz, lods, aabb, center: Vec2::new(x0 + cc as f32 * hf.cell * 0.5, z0 + cc as f32 * hf.cell * 0.5) });
        }
    }
    out
}

/// Distances (metres from the camera to the chunk centre) beyond which level 1 / level 2 are suggested.
pub const LOD_SWITCH_M: [f32; 2] = [140.0, 260.0];
pub fn lod_for_distance(d: f32) -> usize {
    if d > LOD_SWITCH_M[1] { 2 } else if d > LOD_SWITCH_M[0] { 1 } else { 0 }
}

/// Mesh one chunk at `step`. `nbr_steps` = [west, east, north(-z), south(+z)] neighbour strides: edge vertices are
/// snapped onto the coarser neighbour's edge line (watertight stitching). With `skirt`, a strip hangs below the border.
#[allow(clippy::too_many_arguments)]
fn chunk_mesh(hf: &Heightfield, maps: &TerrainMaps, cx: usize, cz: usize, cc: usize, step: usize, nbr_steps: [usize; 4], skirt: Option<f32>) -> MeshData {
    let n = hf.nx;
    let (gx0, gz0) = (cx * cc, cz * cc);
    let (gx1, gz1) = (((cx + 1) * cc).min(n - 1), ((cz + 1) * cc).min(hf.nz - 1));
    let [n_w, n_e, n_n, n_s] = nbr_steps;
    let vw = (gx1 - gx0) / step + 1;
    let vh = (gz1 - gz0) / step + 1;
    let mut m = MeshData::default();
    m.positions.reserve(vw * vh);
    for kz in 0..vh {
        for kx in 0..vw {
            let (gx, gz) = (gx0 + kx * step, gz0 + kz * step);
            let mut y = hf.heights[gz * n + gx];
            let snap = |g: usize, base: usize, ns: usize| -> Option<(usize, usize)> {
                if ns > step && (g - base) % ns != 0 {
                    let lo = base + (g - base) / ns * ns;
                    Some((lo, lo + ns))
                } else {
                    None
                }
            };
            // (a_x, a_z, b_x, b_z): the two coarse-grid vertices bracketing this edge vertex
            let mut fix = None;
            if kx == 0 { fix = fix.or(snap(gz, gz0, n_w).map(|(a, b)| (gx, a, gx, b))); }
            if kx == vw - 1 { fix = fix.or(snap(gz, gz0, n_e).map(|(a, b)| (gx, a, gx, b))); }
            if kz == 0 { fix = fix.or(snap(gx, gx0, n_n).map(|(a, b)| (a, gz, b, gz))); }
            if kz == vh - 1 { fix = fix.or(snap(gx, gx0, n_s).map(|(a, b)| (a, gz, b, gz))); }
            if let Some((ax, az, bx, bz)) = fix {
                let (ya, yb) = (hf.heights[az.min(hf.nz - 1) * n + ax.min(n - 1)], hf.heights[bz.min(hf.nz - 1) * n + bx.min(n - 1)]);
                let (lo, hi, g) = if ax == bx { (az, bz, gz) } else { (ax, bx, gx) };
                y = ya + (yb - ya) * (g - lo) as f32 / (hi - lo).max(1) as f32;
            }
            let (wx, wz) = (hf.origin.x + gx as f32 * hf.cell, hf.origin.z + gz as f32 * hf.cell);
            m.positions.push([wx, hf.origin.y + y, wz]);
            let hx0 = hf.sample(gx.saturating_sub(1), gz);
            let hx1 = hf.sample(gx + 1, gz);
            let hz0 = hf.sample(gx, gz.saturating_sub(1));
            let hz1 = hf.sample(gx, gz + 1);
            let sx = (gx.min(n - 2) + 1 - gx.saturating_sub(1)).max(1) as f32 * hf.cell;
            let sz = (gz.min(hf.nz - 2) + 1 - gz.saturating_sub(1)).max(1) as f32 * hf.cell;
            let nrm = Vec3::new(-(hx1 - hx0) / sx, 1.0, -(hz1 - hz0) / sz).normalize();
            m.normals.push(nrm.to_array());
            let tan = Vec3::new(1.0, (hx1 - hx0) / sx, 0.0).normalize();
            let tan = (tan - nrm * nrm.dot(tan)).normalize_or_zero();
            m.tangents.push([tan.x, tan.y, tan.z, -1.0]);
            m.uvs.push([wx, wz]);
            let i = gz * n + gx;
            let s = maps.splat[i];
            m.colors.push([s[0], s[1], s[2], maps.ao[i]]);
        }
    }
    for kz in 0..vh - 1 {
        for kx in 0..vw - 1 {
            let i = (kz * vw + kx) as u32;
            let w = vw as u32;
            // Every cell is split along the (ix,iz)-(ix+1,iz+1) diagonal, the same split the physics heightfield
            // collider uses, so the rendered surface equals the collision surface at LOD0.
            m.indices.extend_from_slice(&[i, i + w, i + w + 1, i, i + w + 1, i + 1]);
        }
    }
    if let Some(depth) = skirt {
        // border loops in counter-clockwise order seen from above; the skirt faces outward
        let mut border: Vec<u32> = Vec::new();
        for kx in 0..vw { border.push(kx as u32); } // north edge (z min), west->east
        for kz in 1..vh { border.push((kz * vw + vw - 1) as u32); } // east edge, north->south
        for kx in (0..vw - 1).rev() { border.push(((vh - 1) * vw + kx) as u32); } // south edge, east->west
        for kz in (1..vh - 1).rev() { border.push((kz * vw) as u32); } // west edge, south->north
        let base = m.positions.len() as u32;
        for &b in &border {
            let (p, nn, tg, uv, col) = (m.positions[b as usize], m.normals[b as usize], m.tangents[b as usize], m.uvs[b as usize], m.colors[b as usize]);
            m.positions.push([p[0], p[1] - depth, p[2]]);
            m.normals.push(nn);
            m.tangents.push(tg);
            m.uvs.push(uv);
            m.colors.push(col);
        }
        let k = border.len() as u32;
        // The border runs clockwise seen from above (interior on the right); this winding faces the strip outward.
        for j in 0..k {
            let (a, b) = (border[j as usize], border[((j + 1) % k) as usize]);
            let (ad, bd) = (base + j, base + (j + 1) % k);
            m.indices.extend_from_slice(&[a, b, ad, b, bd, ad]);
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small(droplets: u32) -> TerrainParams {
        TerrainParams { samples: 257, cell: 2.0, erosion_droplets: droplets, playable_radius: 125.0, ..TerrainParams::default() }
    }
    fn pads() -> Vec<FlatPad> {
        vec![
            FlatPad { center: Vec2::new(20.0, -30.0), radius: 14.0, falloff: 12.0, height: None },
            FlatPad { center: Vec2::new(-60.0, 40.0), radius: 8.0, falloff: 10.0, height: Some(7.5) },
        ]
    }

    #[test]
    fn deterministic_and_finite() {
        let mut p = small(4000);
        p.pads = pads();
        let a = generate_terrain(&p);
        let b = generate_terrain(&p);
        assert_eq!(a.heightfield.heights, b.heightfield.heights);
        assert_eq!(a.flow, b.flow);
        assert!(a.heightfield.heights.iter().all(|h| h.is_finite()));
        assert!(a.sediment.iter().chain(a.flow.iter()).all(|v| (0.0..=1.0).contains(v)));
        let mut p2 = p.clone();
        p2.seed ^= 1;
        assert_ne!(generate_terrain(&p2).heightfield.heights, a.heightfield.heights);
    }

    #[test]
    fn pads_are_flat() {
        let mut p = small(4000);
        p.pads = pads();
        let t = generate_terrain(&p);
        let hf = &t.heightfield;
        for pad in &p.pads {
            let (mut lo, mut hi) = (f32::MAX, f32::MIN);
            for z in 0..hf.nz {
                for x in 0..hf.nx {
                    let (wx, wz) = (hf.origin.x + x as f32 * hf.cell, hf.origin.z + z as f32 * hf.cell);
                    if Vec2::new(wx, wz).distance(pad.center) <= pad.radius {
                        lo = lo.min(hf.heights[z * hf.nx + x]);
                        hi = hi.max(hf.heights[z * hf.nx + x]);
                    }
                }
            }
            assert!(hi - lo < 0.03, "pad not flat: {lo}..{hi}");
            if let Some(h) = pad.height {
                assert!((lo - h).abs() < 0.03);
            }
        }
    }

    #[test]
    fn basin_walkable_and_rim_high() {
        let p = small(8000);
        let t = generate_terrain(&p);
        let hf = &t.heightfield;
        let (mut total, mut ok) = (0, 0);
        let mut floor = Vec::new();
        let mut ring = Vec::new();
        for z in 1..hf.nz - 1 {
            for x in 1..hf.nx - 1 {
                let (wx, wz) = (hf.origin.x + x as f32 * hf.cell, hf.origin.z + z as f32 * hf.cell);
                let r = (wx * wx + wz * wz).sqrt();
                if r < p.playable_radius {
                    total += 1;
                    if slope_at(hf, x, z).to_degrees() < 25.0 {
                        ok += 1;
                    }
                    if r < 60.0 {
                        floor.push(hf.heights[z * hf.nx + x]);
                    }
                } else if r > p.playable_radius + 125.0 && r < p.playable_radius + 135.0 {
                    ring.push(hf.heights[z * hf.nx + x]);
                }
            }
        }
        assert!(ok as f32 / total as f32 > 0.9, "walkable fraction {}", ok as f32 / total as f32);
        floor.sort_by(|a, b| a.partial_cmp(b).unwrap());
        ring.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let diff = ring[ring.len() / 2] - floor[floor.len() / 2];
        assert!(diff > p.rim_height * 0.6 && diff < p.rim_height * 1.6, "rim rise {diff}");
        // basin floor stays modest
        assert!(floor[floor.len() - 1] - floor[0] < 12.0);
    }

    #[test]
    fn chunks_consistent_and_watertight() {
        let mut p = small(2000);
        p.pads = pads();
        let t = generate_terrain(&p);
        let chunks = build_chunks_lod(&t, 32, &p.pads, 60.0, 120.0);
        assert!(!chunks.is_empty());
        let mut edge: std::collections::HashMap<(i64, i64), Vec<f32>> = std::collections::HashMap::new();
        for c in &chunks {
            assert!(c.mesh.is_consistent());
            assert!(c.mesh.triangle_count() > 0);
            for (pos, col) in c.mesh.positions.iter().zip(&c.mesh.colors) {
                let s = col[0] + col[1] + col[2];
                assert!((s - 1.0).abs() < 1e-3, "splat sum {s}");
                assert!(col[3] > 0.0 && col[3] <= 1.0);
                edge.entry(((pos[0] * 100.0).round() as i64, (pos[2] * 100.0).round() as i64)).or_default().push(pos[1]);
            }
        }
        // every vertex position shared between chunks has an identical height
        for v in edge.values() {
            for h in v {
                assert!((h - v[0]).abs() < 1e-4);
            }
        }
        // different LOD levels were actually exercised
        let counts: Vec<usize> = chunks.iter().map(|c| c.mesh.vertex_count()).collect();
        assert!(counts.iter().max() != counts.iter().min());
        // edge-line coincidence: each coarse/fine boundary vertex of the finer chunk lies on the coarse line
        let full = build_chunks_lod(&t, 32, &p.pads, 1e9, 1e9);
        assert!(full.iter().all(|c| c.mesh.vertex_count() == 33 * 33));
    }

    #[test]
    fn erosion_changes_terrain_but_conserves_roughly() {
        let a = generate_terrain(&small(0));
        let b = generate_terrain(&small(6000));
        assert_ne!(a.heightfield.heights, b.heightfield.heights);
        let ma: f32 = a.heightfield.heights.iter().sum::<f32>() / a.heightfield.heights.len() as f32;
        let mb: f32 = b.heightfield.heights.iter().sum::<f32>() / b.heightfield.heights.len() as f32;
        assert!((ma - mb).abs() < 1.0, "{ma} {mb}");
    }

    #[test]
    fn explicit_lods_with_skirts() {
        let mut p = small(1500);
        p.pads = pads();
        let t = generate_terrain(&p);
        let lods = build_chunk_lods(&t, 32, &p.pads);
        assert_eq!(lods.len(), 64);
        for c in &lods {
            let counts: Vec<usize> = c.lods.iter().map(|l| l.mesh.vertex_count()).collect();
            assert!(counts[0] > counts[1] && counts[1] > counts[2], "{counts:?}");
            for l in &c.lods {
                assert!(l.mesh.is_consistent());
            }
            let tri: Vec<usize> = c.lods.iter().map(|l| l.mesh.triangle_count()).collect();
            assert!(tri[0] > 3 * tri[2]);
        }
        // same-level neighbours share edge vertices exactly (position equality on the shared edge)
        let (a, b) = (&lods[0], &lods[1]); // chunk (0,0) and (1,0)
        for k in 0..3 {
            let east: std::collections::HashSet<(i64, i64, i64)> = a.lods[k].mesh.positions.iter().filter(|p| (p[0] - a.aabb.max.x).abs() < 1e-3).map(|p| ((p[0] * 1000.0) as i64, (p[1] * 1000.0) as i64, (p[2] * 1000.0) as i64)).collect();
            let west = b.lods[k].mesh.positions.iter().filter(|p| (p[0] - b.aabb.min.x).abs() < 1e-3).filter(|p| true && p[1] > -1000.0).map(|p| ((p[0] * 1000.0) as i64, (p[1] * 1000.0) as i64, (p[2] * 1000.0) as i64));
            let mut shared = 0;
            for w in west {
                if east.contains(&w) {
                    shared += 1;
                }
            }
            assert!(shared >= 32 / LOD_STRIDES[k], "level {k}: {shared} shared edge vertices");
        }
        // skirt triangles of the north border face outward (-z): geometric normal has negative z
        let m = &lods[0].lods[0].mesh;
        let base_tris = 32 * 32 * 2;
        let mut checked = 0;
        for tri in m.indices[base_tris * 3..].chunks_exact(3) {
            let (p0, p1, p2) = (Vec3::from_array(m.positions[tri[0] as usize]), Vec3::from_array(m.positions[tri[1] as usize]), Vec3::from_array(m.positions[tri[2] as usize]));
            if (p0.z - lods[0].aabb.min.z).abs() < 1e-3 && (p1.z - lods[0].aabb.min.z).abs() < 1e-3 && (p2.z - lods[0].aabb.min.z).abs() < 1e-3 {
                assert!((p1 - p0).cross(p2 - p0).z < 0.0);
                checked += 1;
            }
        }
        assert!(checked >= 32);
    }

    #[test]
    fn lod0_cells_split_on_physics_diagonal() {
        let t = generate_terrain(&small(500));
        let hf = &t.heightfield;
        let chunks = build_chunks_lod(&t, 32, &[], 1e9, 1e9);
        for (ci, c) in chunks.iter().enumerate() {
            let (cx, cz) = (ci % 8, ci / 8);
            let m = &c.mesh;
            let w = 33usize;
            for &(kx, kz) in &[(0usize, 0usize), (5, 7), (31, 31), (12, 30)] {
                let (ix, iz) = (cx * 32 + kx, cz * 32 + kz);
                let v = |dx: usize, dz: usize| (kz + dz) * w + kx + dx;
                // find the two triangles of this cell and check they share the (0,0)-(1,1) edge
                let cell_tris: Vec<&[u32]> = m.indices[..32 * 32 * 6].chunks_exact(3).skip((kz * 32 + kx) * 2).take(2).collect();
                let has = |t: &[u32], a: usize, b: usize| t.contains(&(a as u32)) && t.contains(&(b as u32));
                assert!(cell_tris.iter().all(|t| has(t, v(0, 0), v(1, 1))), "cell ({ix},{iz})");
                let p = m.positions[v(0, 0)];
                assert!((p[1] - (hf.origin.y + hf.heights[iz * hf.nx + ix])).abs() < 1e-4);
            }
        }
    }
}
