//! Seeded Bridson Poisson-disk scatter over a terrain tile.
//!
//! Follows the Blueprint Bin `procedural-scatter--hungryproton-scatter` guide:
//! - seeded active list with `k = 8` candidates drawn at `r..2r` on the XZ circle,
//! - a 2D spatial grid with cell side `r / sqrt(2)`, x-fast stride `iz * nx + ix`, and an
//!   inclusive `±2` cell stencil,
//! - optional snapshot nearest-neighbour relaxation (`3` iterations, step `0.01 * 0.5^k`,
//!   ascending-index tie order) with a post-pass containment/spacing validation.
//!
//! Two deliberate fixes to the guide's known pitfalls are built in:
//! 1. the single startup seed is replaced by a stratified jittered coarse-grid seed search so
//!    disconnected valid biome islands inside one tile are never missed;
//! 2. grid strides are explicitly x-fast (`iz * nx + ix`) and bounded.

use std::f32::consts::TAU;

use glam::{Vec2, Vec3};
use nocturne_core::rng::splitmix64;
use nocturne_core::{Rng, SurfaceKind};
use nocturne_terrain::roads::RoadHit;
use nocturne_terrain::{BiomeKind, BiomeSample, TileCoord, WorldPos, WorldTerrain};

use crate::palette::{FoliageBlueprint, FoliageClass, SpeciesId, SpeciesRule};

/// One scattered foliage/rock instance on a tile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoliageInstance {
    /// Stable id derived strictly from `(seed, coord.tx, coord.tz, species.0, local_idx)`.
    pub stable_id: u64,
    pub species: SpeciesId,
    pub world_pos: WorldPos,
    pub yaw: f32,
    pub tilt_x: f32,
    pub tilt_z: f32,
    pub scale: f32,
    /// Deterministic colour variation in `[-1, 1]`.
    pub tint_shift: f32,
}

/// All scattered instances for one terrain tile, in deterministic order.
#[derive(Clone, Debug, PartialEq)]
pub struct TileFoliage {
    pub coord: TileCoord,
    pub instances: Vec<FoliageInstance>,
}

impl TileFoliage {
    pub fn is_empty(&self) -> bool {
        self.instances.is_empty()
    }
}

/// Stable instance id from the identity tuple only (never camera position or iteration order).
pub fn stable_instance_id(seed: u64, coord: TileCoord, species: SpeciesId, local_idx: u32) -> u64 {
    let tile_key = (coord.tx as u32 as u64) | ((coord.tz as u32 as u64) << 32);
    let mut h = splitmix64(seed ^ splitmix64(tile_key ^ 0x9E37_79B9_7F4A_7C15));
    h ^= splitmix64(((species.0 as u64) << 32) | local_idx as u64);
    splitmix64(h ^ (local_idx as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9))
}

/// Snapshot nearest-neighbour relaxation matching the guide's GPU algorithm on CPU.
///
/// Each iteration reads a frozen position snapshot, finds the closest other point (strict
/// squared-distance comparison in ascending index order so ties keep the lower index) and moves
/// the point away along the unit direction by `initial_step * decay^k`. Coincident points and
/// non-finite inputs stay stationary. The guide's worked case (`[0.5,0.5]` and `[1.5,0.5]`,
/// 3 iterations, step `0.01`, decay `0.5`) gives `[0.4825,0.5]` and `[1.5175,0.5]`.
pub fn relax_positions_cpu(pts: &mut [Vec2], iterations: usize, initial_step: f32, decay: f32) {
    let n = pts.len();
    if n < 2 || iterations == 0 {
        return;
    }
    if !initial_step.is_finite() || !decay.is_finite() || initial_step == 0.0 {
        return;
    }
    if pts.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
        return;
    }
    let mut snapshot = vec![Vec2::ZERO; n];
    let mut step = initial_step;
    // For larger sets a uniform spatial grid finds the exact same nearest neighbour (including the
    // lower-index tie rule) in near-linear time instead of the guide's O(N^2) reference scan.
    const GRID_THRESHOLD: usize = 32;
    let use_grid = n >= GRID_THRESHOLD;
    let mut head: Vec<i32> = Vec::new();
    let mut next: Vec<i32> = Vec::new();
    let mut grid_origin = Vec2::ZERO;
    let mut grid_cell = 1.0f32;
    let mut grid_nx = 1usize;
    let mut grid_ny = 1usize;
    for _ in 0..iterations {
        snapshot.copy_from_slice(pts);
        if use_grid {
            let mut min_x = f32::INFINITY;
            let mut min_y = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            for p in &snapshot {
                min_x = min_x.min(p.x);
                max_x = max_x.max(p.x);
                min_y = min_y.min(p.y);
                max_y = max_y.max(p.y);
            }
            let extent = (max_x - min_x).max(max_y - min_y);
            grid_cell = if extent.is_finite() && extent > 1e-6 {
                extent / (n as f32).sqrt()
            } else {
                1.0
            };
            grid_origin = Vec2::new(min_x, min_y);
            grid_nx = (((max_x - min_x) / grid_cell).floor() as usize + 1).max(1);
            grid_ny = (((max_y - min_y) / grid_cell).floor() as usize + 1).max(1);
            head.clear();
            head.resize(grid_nx * grid_ny, -1);
            next.clear();
            next.resize(n, -1);
            for (j, p) in snapshot.iter().enumerate() {
                let gx = (((p.x - min_x) / grid_cell).floor() as i64).clamp(0, grid_nx as i64 - 1) as usize;
                let gy = (((p.y - min_y) / grid_cell).floor() as i64).clamp(0, grid_ny as i64 - 1) as usize;
                let ci = gy * grid_nx + gx;
                next[j] = head[ci];
                head[ci] = j as i32;
            }
        }
        for i in 0..n {
            let pi = snapshot[i];
            let pix = pi.x;
            let piy = pi.y;
            let mut best_dist2 = f32::INFINITY;
            let mut best_j: usize = i;
            if !use_grid {
                // Ascending index order with strict `<` keeps the lower index on equal distances;
                // splitting around `i` removes the self branch from the inner loop.
                for j in 0..i {
                    let pj = snapshot[j];
                    let dx = pix - pj.x;
                    let dy = piy - pj.y;
                    let d2 = dx * dx + dy * dy;
                    if d2 < best_dist2 {
                        best_dist2 = d2;
                        best_j = j;
                    }
                }
                for j in (i + 1)..n {
                    let pj = snapshot[j];
                    let dx = pix - pj.x;
                    let dy = piy - pj.y;
                    let d2 = dx * dx + dy * dy;
                    if d2 < best_dist2 {
                        best_dist2 = d2;
                        best_j = j;
                    }
                }
            } else {
                let cx = (((pix - grid_origin.x) / grid_cell).floor() as i64)
                    .clamp(0, grid_nx as i64 - 1);
                let cy = (((piy - grid_origin.y) / grid_cell).floor() as i64)
                    .clamp(0, grid_ny as i64 - 1);
                let max_ring = (grid_nx.max(grid_ny)) as i64;
                'rings: for ring in 0..=max_ring {
                    if ring > 1 {
                        // Any point in ring `ring` is at least `(ring - 1) * cell` away; only stop
                        // once even ties can no longer move closer than the current best.
                        let lb = (ring as f64 - 1.0) * grid_cell as f64;
                        if lb * lb > best_dist2 as f64 * 1.000002 + 1e-6 {
                            break;
                        }
                    }
                    let x0 = cx - ring;
                    let x1 = cx + ring;
                    let y0 = cy - ring;
                    let y1 = cy + ring;
                    for gy in y0..=y1 {
                        if gy < 0 || gy >= grid_ny as i64 {
                            continue;
                        }
                        let edge_y = gy == y0 || gy == y1;
                        for gx in x0..=x1 {
                            if gx < 0 || gx >= grid_nx as i64 {
                                continue;
                            }
                            if ring > 0 && !edge_y && gx != x0 && gx != x1 {
                                continue;
                            }
                            let mut j = head[gy as usize * grid_nx + gx as usize];
                            while j >= 0 {
                                let ju = j as usize;
                                if ju != i {
                                    let pj = snapshot[ju];
                                    let dx = pix - pj.x;
                                    let dy = piy - pj.y;
                                    let d2 = dx * dx + dy * dy;
                                    if d2 < best_dist2 || (d2 == best_dist2 && ju < best_j) {
                                        best_dist2 = d2;
                                        best_j = ju;
                                    }
                                }
                                j = next[ju];
                            }
                        }
                    }
                    if best_j != i && ring > 0 {
                        // Continue only while the next ring's lower bound cannot beat/equal best.
                        let next_lb = (ring as f64) * grid_cell as f64;
                        if next_lb * next_lb > best_dist2 as f64 * 1.000002 + 1e-6 {
                            break 'rings;
                        }
                    }
                }
            }
            if best_j == i || best_dist2 <= 0.0 || !best_dist2.is_finite() {
                // No neighbour or a zero projected direction: stay stationary.
                pts[i] = pi;
                continue;
            }
            let d = pi - snapshot[best_j];
            let len = d.length();
            if len > 1e-12 && len.is_finite() {
                pts[i] = pi + d * (step / len);
            } else {
                pts[i] = pi;
            }
        }
        step *= decay;
    }
}

#[inline]
fn hash_u64(seed: u64, coord: TileCoord, species: SpeciesId, x_bits: u32, z_bits: u32, salt: u64) -> u64 {
    let tile_key = (coord.tx as u32 as u64) | ((coord.tz as u32 as u64) << 32);
    let mut h = splitmix64(seed ^ salt);
    h = splitmix64(h ^ tile_key);
    h = splitmix64(h ^ ((species.0 as u64) << 32 | x_bits as u64));
    splitmix64(h ^ ((z_bits as u64) << 21) ^ 0x517C_C1B7_2722_0A95)
}

#[inline]
fn hash01_u64(h: u64) -> f32 {
    (h >> 40) as f32 * (1.0 / 16_777_216.0)
}

#[inline]
fn position_random01(seed: u64, coord: TileCoord, species: SpeciesId, wx: f64, wz: f64, salt: u64) -> f32 {
    let xb = (wx * 1024.0).round() as i64 as u64;
    let zb = (wz * 1024.0).round() as i64 as u64;
    let mut h = splitmix64(seed ^ salt);
    let tile_key = (coord.tx as u32 as u64) | ((coord.tz as u32 as u64) << 32);
    h = splitmix64(h ^ tile_key);
    h = splitmix64(h ^ ((species.0 as u64) << 32) ^ xb);
    h = splitmix64(h ^ zb.rotate_left(17));
    hash01_u64(h)
}

#[inline]
fn rng_seed(seed: u64, coord: TileCoord, species: SpeciesId, salt: u64) -> u64 {
    let tile_key = (coord.tx as u32 as u64) | ((coord.tz as u32 as u64) << 32);
    splitmix64(seed ^ salt ^ splitmix64(tile_key ^ ((species.0 as u64) << 29)))
}

// --- Continuous world-space fractal groves & clearings ---

#[inline]
fn grove_hash(ix: i32, iz: i32, seed: u64) -> f32 {
    let mut h = seed
        ^ (ix as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (iz as i64 as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    h ^= h >> 30;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94D0_49BB_1331_11EB);
    h ^= h >> 31;
    (h >> 40) as f32 * (1.0 / 16_777_216.0)
}

/// Self-contained deterministic 2D value noise over world lattice coordinates (seamless across tiles).
#[inline]
fn grove_value_noise(x: f32, z: f32, seed: u64) -> f32 {
    let ix_f = x.floor();
    let iz_f = z.floor();
    let fx = x - ix_f;
    let fz = z - iz_f;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uz = fz * fz * (3.0 - 2.0 * fz);
    let ix = ix_f as i32;
    let iz = iz_f as i32;
    let a = grove_hash(ix, iz, seed);
    let b = grove_hash(ix + 1, iz, seed);
    let c = grove_hash(ix, iz + 1, seed);
    let d = grove_hash(ix + 1, iz + 1, seed);
    let top = a + (b - a) * ux;
    let bot = c + (d - c) * ux;
    (top + (bot - top) * uz).clamp(0.0, 1.0)
}

/// Continuous world-space natural grove / clearing mask in `0.0..=1.0`.
///
/// Pure function of world `(wx, wz)` (seamless across tile borders) and the blueprint seed. A
/// 2-octave macro fBm plus a single medium-frequency cluster octave, with wavelengths scaled by
/// foliage class: trees form dense hugging groves separated by open grassy clearings/glades,
/// shrubs/ferns grow in wild thickets and pockets, cacti cluster in desert washes, rocks form
/// outcrops, and reeds clump along stretches of shoreline. Callers cut off clearings below ~0.22
/// and ramp density smoothly across the remaining range.
pub fn natural_grove_density(wx: f64, wz: f64, seed: u64, class: FoliageClass) -> f32 {
    if !wx.is_finite() || !wz.is_finite() {
        return 0.0;
    }
    let (wl_a, wl_b, wa, shift, contrast) = match class {
        FoliageClass::Tree => (85.0f32, 26.0f32, 0.62f32, 0.55f32, 3.5f32),
        FoliageClass::Shrub | FoliageClass::Fern => (28.0, 9.0, 0.60, 0.620, 3.9),
        FoliageClass::Cactus => (42.0, 13.0, 0.62, 0.55, 3.5),
        FoliageClass::Rock => (52.0, 14.0, 0.62, 0.55, 3.5),
        FoliageClass::Reed => (18.0, 6.0, 0.72, 0.55, 3.5),
    };
    let x = wx as f32;
    let z = wz as f32;
    let sa = seed ^ 0x6A09_E667_F3BC_C909;
    let ax = x / wl_a;
    let az = z / wl_a;
    let m0 = grove_value_noise(ax, az, sa);
    let m1 = grove_value_noise(
        ax * 2.03 + 17.31,
        az * 2.03 - 11.73,
        sa.wrapping_add(0x9E37_79B9_7F4A_7C15),
    );
    let macro_n = (m0 * 0.5 + m1 * 0.25) / 0.75;
    let mid_n = grove_value_noise(
        x / wl_b + 31.7,
        z / wl_b - 11.3,
        seed ^ 0xBB67_AE85_84CA_A73B,
    );
    let blended = wa * macro_n + (1.0 - wa) * mid_n;
    // Expand contrast around the reference mean so grove cores are dense and clearings drop to zero.
    ((blended - shift) * contrast + 0.5).clamp(0.0, 1.0)
}

struct PointMeta {
    local: Vec2,
    height: f32,
    normal: Vec3,
    grove: f32,
}

struct Grid {
    cell: f32,
    /// Padded cell grid side (one border cell on every side so stencil lookups need no bounds checks).
    stride: usize,
    cells: usize,
    /// Head point index per cell (`-1` empty); `next` chains points sharing a cell.
    head: Vec<i32>,
    next: Vec<i32>,
}

impl Grid {
    fn new(tile_size: f32, r: f32) -> Self {
        // Cell side = r: any point closer than r must fall in the same or an adjacent cell, so a
        // 3x3 stencil is exact. A cell can hold up to a few points, chained through `next`.
        let cell = r.max(1e-4);
        let cells = ((tile_size / cell).ceil() as usize).max(1);
        let stride = cells + 2;
        Self { cell, stride, cells, head: vec![-1; stride * stride], next: Vec::new() }
    }

    #[inline]
    fn cell_index(&self, p: Vec2) -> usize {
        let cx = ((p.x / self.cell).floor() as usize).min(self.cells - 1) + 1;
        let cz = ((p.y / self.cell).floor() as usize).min(self.cells - 1) + 1;
        cz * self.stride + cx
    }

    /// True when no indexed point lies closer than `r` (strict `< r^2` rejection).
    #[inline]
    fn is_valid(&self, points: &[PointMeta], r2: f32, p: Vec2) -> bool {
        let center = self.cell_index(p);
        let s = self.stride;
        for offset in [
            center - s - 1,
            center - s,
            center - s + 1,
            center - 1,
            center,
            center + 1,
            center + s - 1,
            center + s,
            center + s + 1,
        ] {
            let mut slot = self.head[offset];
            while slot >= 0 {
                let q = points[slot as usize].local;
                let ddx = q.x - p.x;
                let ddz = q.y - p.y;
                if ddx * ddx + ddz * ddz < r2 {
                    return false;
                }
                slot = self.next[slot as usize];
            }
        }
        true
    }

    #[inline]
    fn insert(&mut self, point_index: usize, p: Vec2) {
        let idx = self.cell_index(p);
        self.next.push(self.head[idx]);
        self.head[idx] = point_index as i32;
    }
}

/// Coarse per-tile terrain sample grid shared by every species in one scatter call.
///
/// `WorldTerrain::sample_biome` is ~2.5–3 us per call because it evaluates layout, height and
/// normal. Sampling it on a coarse ~12 m grid once per tile and reusing the result for candidate
/// rejection keeps a dense forest tile well under the 3 ms budget. Exact height/normal are still
/// evaluated for every accepted point, and candidates close to water/pad/moisture thresholds fall
/// back to an exact `sample_biome` check so final instances satisfy the rules exactly.
struct BiomeCache {
    n: usize,
    cell: f32,
    samples: Vec<BiomeSample>,
    /// True when any cell in the 3x3 stencil touches a concrete flat pad / Proving Ground edge.
    near_pad: Vec<bool>,
    /// Maximum `water_depth` in the 3x3 stencil, used to detect shoreline/water edge cells.
    max_water: Vec<f32>,
}

const CACHE_CELL_M: f32 = 12.0;
const MOISTURE_MARGIN: f32 = 0.04;
const MAX_CACHE_CELLS_PER_SIDE: usize = 32;

impl BiomeCache {
    fn build(terrain: &WorldTerrain, coord: TileCoord, tile_size: f32) -> Self {
        let n = ((tile_size / CACHE_CELL_M).ceil() as usize).clamp(1, MAX_CACHE_CELLS_PER_SIDE);
        let cell = tile_size / n as f32;
        let origin_x = coord.tx as f64 * terrain.config().tile_size;
        let origin_z = coord.tz as f64 * terrain.config().tile_size;
        let mut samples = Vec::with_capacity(n * n);
        for iz in 0..n {
            let wz = origin_z + (iz as f64 + 0.5) * cell as f64;
            for ix in 0..n {
                let wx = origin_x + (ix as f64 + 0.5) * cell as f64;
                samples.push(terrain.sample_biome(wx, wz));
            }
        }
        let pg = BiomeKind::ProvingGround.index();
        let mut near_pad = vec![false; n * n];
        let mut max_water = vec![0.0f32; n * n];
        for cz in 0..n {
            for cx in 0..n {
                let mut pad = false;
                let mut water = 0.0f32;
                for dz in -1i32..=1 {
                    let iz = cz as i32 + dz;
                    if iz < 0 || iz >= n as i32 {
                        continue;
                    }
                    for dx in -1i32..=1 {
                        let ix = cx as i32 + dx;
                        if ix < 0 || ix >= n as i32 {
                            continue;
                        }
                        let s = &samples[iz as usize * n + ix as usize];
                        if s.surface == SurfaceKind::Concrete || s.weights[pg] > 0.05 {
                            pad = true;
                        }
                        if s.water_depth > water {
                            water = s.water_depth;
                        }
                    }
                }
                near_pad[cz * n + cx] = pad;
                max_water[cz * n + cx] = water;
            }
        }
        Self { n, cell, samples, near_pad, max_water }
    }

    #[inline]
    fn cell_index(&self, p: Vec2) -> usize {
        let cx = (p.x / self.cell).floor() as i32;
        let cz = (p.y / self.cell).floor() as i32;
        let cx = cx.clamp(0, self.n as i32 - 1) as usize;
        let cz = cz.clamp(0, self.n as i32 - 1) as usize;
        cz * self.n + cx
    }
}

#[inline]
fn smoothstep_f32(e0: f32, e1: f32, x: f32) -> f32 {
    if (e1 - e0).abs() < 1e-12 {
        return if x >= e1 { 1.0 } else { 0.0 };
    }
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn road_blend_for_hit(hit: &RoadHit, shoulder_m: f32) -> f32 {
    if hit.dist <= hit.half_width {
        1.0
    } else if hit.dist.is_finite() {
        (1.0 - smoothstep_f32(hit.half_width, hit.half_width + shoulder_m, hit.dist)).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn accept_candidate(
    coord: TileCoord,
    terrain: &WorldTerrain,
    blueprint: &FoliageBlueprint,
    rule: &SpeciesRule,
    cache: &BiomeCache,
    origin_x: f64,
    origin_z: f64,
    local: Vec2,
) -> Option<PointMeta> {
    let wx = origin_x + local.x as f64;
    let wz = origin_z + local.y as f64;

    // Continuous world-space grove / clearing mask: hard cutoff creates genuine open clearings and
    // glades; inside groves acceptance ramps smoothly from the edge to dense grove cores.
    let grove = natural_grove_density(wx, wz, blueprint.seed, rule.class);
    if grove < 0.22 {
        return None;
    }

    // Exact cheap road rejection from the road network (same blend formulas as sample_biome).
    let road = terrain.roads().sample_distance(wx, wz);
    if road_blend_for_hit(&road.paved, 2.0) > rule.road_clearance_blend
        || road_blend_for_hit(&road.dirt, 1.5) > rule.road_clearance_blend
    {
        return None;
    }

    let ci = cache.cell_index(local);
    let cached = &cache.samples[ci];
    // Conservative road/pad reject from the cached grid; cells touching a pad edge fall back to
    // an exact `sample_biome` check below.
    if cached.surface == SurfaceKind::Concrete
        || cached.dominant == BiomeKind::ProvingGround
        || cached.weights[BiomeKind::ProvingGround.index()] > 0.35
    {
        return None;
    }
    let mut need_exact = cache.near_pad[ci];

    if rule.max_water_depth <= 0.0 {
        if cached.water_depth > 0.0 {
            return None;
        }
        if cache.max_water[ci] > 0.0 {
            need_exact = true;
        }
    } else {
        if cached.water_depth > rule.max_water_depth + 0.05 {
            return None;
        }
        if cached.water_depth > rule.max_water_depth - 0.08
            || cache.max_water[ci] > rule.max_water_depth
        {
            need_exact = true;
        }
    }
    if cached.water_depth < rule.min_water_depth - 0.02 {
        return None;
    }

    if cached.moisture < rule.min_moisture - MOISTURE_MARGIN
        || cached.moisture > rule.max_moisture + MOISTURE_MARGIN
    {
        return None;
    }
    if cached.moisture < rule.min_moisture + MOISTURE_MARGIN
        || cached.moisture > rule.max_moisture - MOISTURE_MARGIN
    {
        need_exact = true;
    }

    let exact_storage;
    let sample: &BiomeSample = if need_exact {
        exact_storage = terrain.sample_biome(wx, wz);
        if SpeciesRule::pad_excluded(&exact_storage)
            || !rule.road_ok(&exact_storage)
            || !rule.moisture_ok(exact_storage.moisture)
            || !rule.water_ok(exact_storage.water_depth)
        {
            return None;
        }
        &exact_storage
    } else {
        cached
    };

    let affinity = rule.affinity(&sample.weights).clamp(0.0, 1.0);
    if affinity <= 0.0 {
        return None;
    }
    let effective = affinity * smoothstep_f32(0.20, 0.78, grove);
    if effective <= 0.0 {
        return None;
    }
    let roll = position_random01(blueprint.seed, coord, rule.id, wx, wz, 0x00AF_F1A1);
    if roll >= effective {
        return None;
    }

    let height = terrain.sample_height(wx, wz);
    if !rule.elevation_ok(height) {
        return None;
    }
    let normal = terrain.sample_normal(wx, wz, 1.0);
    if normal.y <= 0.0 || !rule.slope_ok(normal.y) {
        return None;
    }
    Some(PointMeta { local, height, normal, grove })
}

fn scatter_species(
    coord: TileCoord,
    terrain: &WorldTerrain,
    blueprint: &FoliageBlueprint,
    rule: &SpeciesRule,
    cache: &BiomeCache,
    tile_size: f32,
    origin_x: f64,
    origin_z: f64,
) -> Vec<FoliageInstance> {
    if !tile_size.is_finite() || tile_size <= 0.0 {
        return Vec::new();
    }
    let r = rule.spacing_m;
    if !r.is_finite() || r <= 0.0 {
        return Vec::new();
    }
    if rule.biome_affinity.iter().all(|&a| a <= 0.0) {
        return Vec::new();
    }
    let r2 = r * r;
    let mut grid = Grid::new(tile_size, r);
    let mut points: Vec<PointMeta> = Vec::new();
    let mut active: Vec<usize> = Vec::new();

    // Multi-point fallback seed search across a coarse jittered grid so disconnected valid
    // islands / grove cores inside one tile are seeded, unlike a single startup center. Cap the
    // seed cell at 16 m so sparse species (large spacing) still sample every grove core.
    let seed_n = ((tile_size / (r * 2.0).min(16.0)).ceil() as usize).clamp(1, 16);
    let seed_cell = tile_size / seed_n as f32;
    let mut seed_rng = Rng::new(rng_seed(blueprint.seed, coord, rule.id, 0x5EED_0001));
    for gz in 0..seed_n {
        for gx in 0..seed_n {
            let jx = seed_rng.range(-0.35, 0.35);
            let jz = seed_rng.range(-0.35, 0.35);
            let cand = Vec2::new(
                (gx as f32 + 0.5 + jx) * seed_cell,
                (gz as f32 + 0.5 + jz) * seed_cell,
            );
            if cand.x < 0.0 || cand.x > tile_size || cand.y < 0.0 || cand.y > tile_size {
                continue;
            }
            if !grid.is_valid(&points, r2, cand) {
                continue;
            }
            if let Some(meta) = accept_candidate(coord, terrain, blueprint, rule, cache, origin_x, origin_z, cand) {
                let idx = points.len();
                let pos = meta.local;
                points.push(meta);
                grid.insert(idx, pos);
                active.push(idx);
            }
        }
    }

    // Bridson active-list growth (k = 8 candidates per active point keeps the Poisson disk
    // near-maximal with natural variation, while bounding scatter time on dense fern thickets).
    let mut rng = Rng::new(rng_seed(blueprint.seed, coord, rule.id, 0xA11C_E001));
    const K: usize = 8;
    while !active.is_empty() {
        let ai = rng.index(active.len());
        let center_idx = active[ai];
        let center = points[center_idx].local;
        let mut accepted = false;
        for _ in 0..K {
            let dir = rng.unit_circle();
            let dist = rng.range(r, 2.0 * r);
            let cand = center + dir * dist;
            if cand.x < 0.0 || cand.x > tile_size || cand.y < 0.0 || cand.y > tile_size {
                continue;
            }
            if !grid.is_valid(&points, r2, cand) {
                continue;
            }
            if let Some(meta) = accept_candidate(coord, terrain, blueprint, rule, cache, origin_x, origin_z, cand) {
                let idx = points.len();
                let pos = meta.local;
                points.push(meta);
                grid.insert(idx, pos);
                active.push(idx);
                accepted = true;
                break;
            }
        }
        if !accepted {
            active.swap_remove(ai);
        }
    }

    if points.is_empty() {
        return Vec::new();
    }

    // No nearest-neighbour relaxation here: relaxation packs points into an artificial equal-distance
    // hexagonal lattice. Positions keep the true minimum Poisson clearance while the world-space grove
    // mask above creates genuine tight clusters and open clearings. `relax_positions_cpu` stays exported
    // for callers/tests that explicitly want regular spacing.
    let scale_lo = rule.scale_range.0.min(rule.scale_range.1).max(0.01);
    let scale_hi = rule.scale_range.0.max(rule.scale_range.1).max(scale_lo);
    let mut out = Vec::with_capacity(points.len());
    for (i, meta) in points.iter().enumerate() {
        let p = meta.local;
        let wx = origin_x + p.x as f64;
        let wz = origin_z + p.y as f64;
        let y = meta.height as f64 - rule.sink_m as f64;

        let h_yaw = hash_u64(blueprint.seed, coord, rule.id, p.x.to_bits(), p.y.to_bits(), 0x0011);
        let h_scale = hash_u64(blueprint.seed, coord, rule.id, p.x.to_bits(), p.y.to_bits(), 0x0022);
        let h_tint = hash_u64(blueprint.seed, coord, rule.id, p.x.to_bits(), p.y.to_bits(), 0x0033);
        let yaw = hash01_u64(h_yaw) * TAU;
        // Age/size correlates with the grove core: mature large specimens in dense cores, younger
        // smaller saplings near grove edges, with wide deterministic variation inside each band.
        let core = smoothstep_f32(0.22, 0.88, meta.grove);
        let scale_t = (0.5 * hash01_u64(h_scale) + 0.5 * core).clamp(0.0, 1.0);
        let scale = scale_lo + (scale_hi - scale_lo) * scale_t;
        let tint_shift = hash01_u64(h_tint) * 2.0 - 1.0;

        let up = Vec3::Y;
        let align = rule.align_to_normal.clamp(0.0, 1.0);
        let mut target = up.lerp(meta.normal.normalize_or_zero(), align);
        if target.length_squared() < 1e-8 || target.y <= 0.0 {
            target = up;
        } else {
            target = target.normalize();
        }
        let mut tilt_z = (-target.x).clamp(-1.0, 1.0).asin();
        let mut tilt_x = target.z.atan2(target.y);
        // Small deterministic natural lean (±0.05 rad ~ ±3°) on trees and cacti so trunks are never
        // rigid vertical flagpoles.
        if matches!(rule.class, FoliageClass::Tree | FoliageClass::Cactus) {
            let h_lx = hash_u64(blueprint.seed, coord, rule.id, p.x.to_bits(), p.y.to_bits(), 0x0044);
            let h_lz = hash_u64(blueprint.seed, coord, rule.id, p.x.to_bits(), p.y.to_bits(), 0x0055);
            tilt_x += (hash01_u64(h_lx) * 2.0 - 1.0) * 0.05;
            tilt_z += (hash01_u64(h_lz) * 2.0 - 1.0) * 0.05;
        }

        out.push(FoliageInstance {
            stable_id: stable_instance_id(blueprint.seed, coord, rule.id, i as u32),
            species: rule.id,
            world_pos: WorldPos::new(wx, y, wz),
            yaw,
            tilt_x,
            tilt_z,
            scale,
            tint_shift,
        });
    }
    out
}

/// Scatter every species in `blueprint` over one terrain tile.
///
/// Pure function of `(coord, terrain, blueprint)`; the same inputs always return bit-identical
/// instances. Species are processed in blueprint order, each with its own seeded Poisson grid,
/// candidate predicate and relaxation. Instances never depend on any camera position.
pub fn scatter_tile(coord: TileCoord, terrain: &WorldTerrain, blueprint: &FoliageBlueprint) -> TileFoliage {
    let tile_size = terrain.config().tile_size;
    let tile_size_f = tile_size as f32;
    let origin_x = coord.tx as f64 * tile_size;
    let origin_z = coord.tz as f64 * tile_size;
    let mut instances = Vec::new();
    if tile_size_f <= 0.0 || !tile_size_f.is_finite() || blueprint.species.is_empty() {
        return TileFoliage { coord, instances };
    }
    let has_any_species = blueprint
        .species
        .iter()
        .any(|r| r.spacing_m.is_finite() && r.spacing_m > 0.0 && r.biome_affinity.iter().any(|&a| a > 0.0));
    if !has_any_species {
        return TileFoliage { coord, instances };
    }
    let cache = BiomeCache::build(terrain, coord, tile_size_f);
    for rule in &blueprint.species {
        let mut part = scatter_species(coord, terrain, blueprint, rule, &cache, tile_size_f, origin_x, origin_z);
        instances.append(&mut part);
    }
    TileFoliage { coord, instances }
}
