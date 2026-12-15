//! Deterministic multi-biome terrain evaluator (`WorldTerrain`) driven by [`TerrainBlueprint`].
//!
//! Heights blend per-biome profiles driven by region weights, are eroded with a deterministic seeded
//! macro hydraulic pass evaluated in grid-cell units, micro-detailed, then shaped by flat pads, organic
//! warped lakes, rivers and roads. Every evaluation is a pure function of `(seed, x, z)` and is
//! identical bit-for-bit for identical f64 inputs, which is what makes tile seams exact.

use glam::Vec3;
use nocturne_core::{Heightfield, Rng, SurfaceKind};
use nocturne_procgen::noise::{fbm2, noise2, ridged2, warp2, WarpMode};

use crate::biomes::{
    rect_distance, smoothstep, smoothstep64, snow_cover, BiomeKind, BiomeSample, RiverCourse, RiverSample,
    TerrainWaterBody, TILE_SIZE,
};
use crate::blueprint::{
    warped_lake_distance, BiomeProfile, FlatPadSpec, LakeSpec, RegionShape, TerrainBlueprint,
};
use crate::coords::{TileCoord, WorldPos};
use crate::roads::{RoadControlPoint, RoadHit, RoadNetwork, RoadProximity, RoadSpline};

/// Coarse erosion grid resolution (257 x 257 covers the map at a uniform cell spacing).
const EROSION_GRID_N: usize = 257;
/// Seeded droplet count for the macro erosion pass.
const EROSION_DROPLETS: usize = 35_000;
/// Maximum simulation steps per droplet.
const EROSION_MAX_STEPS: usize = 30;
/// Brush radius in grid cells.
const EROSION_RADIUS: i32 = 3;
/// Droplet inertia (guide: 0.05).
const EROSION_INERTIA: f32 = 0.05;
/// Sediment capacity factor (guide: 4).
const EROSION_CAPACITY_FACTOR: f32 = 4.0;
/// Minimum sediment capacity (guide: 0.01).
const EROSION_MIN_CAPACITY: f32 = 0.01;
/// Fraction of excess sediment deposited per step (guide: 0.3).
const EROSION_DEPOSIT: f32 = 0.3;
/// Fraction of capacity deficit eroded per step (guide: 0.3).
const EROSION_ERODE: f32 = 0.3;
/// Water lost per step (evaporate = 0.99 multiplier).
const EROSION_EVAPORATE: f32 = 0.01;
/// Converts the raw droplet delta into realistic macro relief (keeps gully shapes without 10+ m holes).
const EROSION_OUTPUT_SCALE: f32 = 0.27;
/// Soft erosion delta limits in metres (raise/lower).
const EROSION_DELTA_LOW: f32 = -14.0;
const EROSION_DELTA_HIGH: f32 = 8.0;

/// Terrain generation settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainConfig {
    pub seed: u64,
    pub tile_size: f64,
    pub map_half_extent: f64,
    pub sea_level: f32,
    /// Bake the seeded macro hydraulic erosion pass into the raw heightfield before roads/carving.
    pub enable_erosion: bool,
}

impl Default for TerrainConfig {
    fn default() -> Self {
        Self {
            seed: 0x4E4F_4354_5552_4E45,
            tile_size: TILE_SIZE,
            map_half_extent: crate::biomes::MAP_HALF_EXTENT,
            sea_level: 0.0,
            enable_erosion: true,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct LayoutAt {
    weights: [f32; 8],
    river: RiverSample,
    road: RoadProximity,
}

/// Immutable terrain evaluator, shareable across streaming worker threads via `Arc`.
#[derive(Clone, Debug)]
pub struct WorldTerrain {
    config: TerrainConfig,
    seed: u32,
    blueprint: TerrainBlueprint,
    profiles: [BiomeProfile; BiomeKind::COUNT],
    fallback_profile: BiomeProfile,
    rivers: Vec<RiverCourse>,
    roads: RoadNetwork,
    /// Baked macro erosion delta grid (`EROSION_GRID_N` x `EROSION_GRID_N`), empty when disabled.
    erosion: Vec<f32>,
    erosion_cell: f64,
}

#[inline]
fn default_profile(kind: BiomeKind) -> BiomeProfile {
    BiomeProfile {
        kind,
        base_height: 0.0,
        massif_amp: 0.0,
        massif_scale: 600.0,
        ridge_amp: 0.0,
        ridge_scale: 300.0,
        detail_amp: 0.0,
        dune_amp: 0.0,
        snowline_y: None,
        tint: kind.tint(),
        surface: kind.default_surface(),
        erosion_weight: 0.0,
    }
}

#[inline]
fn kind_salt(kind: BiomeKind, channel: u32) -> u32 {
    (kind.index() as u32 + 1).wrapping_mul(0x9E37_79B9) ^ channel.wrapping_mul(0x85EB_CA6B)
}

#[inline]
fn lake_warp_seed(seed: u32, index: usize) -> u32 {
    seed ^ 0x4C41_4B45u32.wrapping_mul(index as u32 + 1)
}

/// Soft limiter that is linear in `(lo + soft, hi - soft)` and saturates smoothly toward `lo`/`hi`.
#[inline]
fn soft_clamp(v: f32, lo: f32, hi: f32, soft: f32) -> f32 {
    let s = soft.max(1e-3);
    let lo_in = lo + s;
    let hi_in = hi - s;
    if v < lo_in {
        lo + s * ((v - lo_in) / s).exp()
    } else if v > hi_in {
        hi - s * ((hi_in - v) / s).exp()
    } else {
        v
    }
}

impl WorldTerrain {
    /// Build the 5 x 5 km test ground from the data preset, overridden with `config`.
    pub fn new(config: TerrainConfig) -> Self {
        Self::from_blueprint(TerrainBlueprint::test_ground(config.seed).with_config(config))
    }

    /// Build any world purely from a [`TerrainBlueprint`].
    pub fn from_blueprint(blueprint: TerrainBlueprint) -> Self {
        let config = blueprint.config;
        let seed = (config.seed as u32) ^ ((config.seed >> 32) as u32).rotate_left(13) ^ 0x9E37_79B9;
        let mut profiles: [BiomeProfile; BiomeKind::COUNT] =
            std::array::from_fn(|i| default_profile(BiomeKind::ALL[i]));
        let mut priorities = [i32::MIN; BiomeKind::COUNT];
        for region in &blueprint.regions {
            let idx = region.profile.kind.index();
            if region.priority > priorities[idx] {
                priorities[idx] = region.priority;
                profiles[idx] = region.profile.clone();
            }
        }
        let fallback_profile = blueprint
            .regions
            .iter()
            .find(|r| matches!(r.shape, RegionShape::GlobalBase))
            .map(|r| r.profile.clone())
            .or_else(|| {
                blueprint
                    .regions
                    .iter()
                    .find(|r| r.profile.kind.index() != BiomeKind::RiverBed.index() && r.profile.kind.index() != BiomeKind::ProvingGround.index())
                    .map(|r| r.profile.clone())
            })
            .unwrap_or_else(|| profiles[BiomeKind::Forest.index()].clone());

        let map_half = config.map_half_extent.max(1.0);
        let rivers: Vec<RiverCourse> = blueprint
            .rivers
            .iter()
            .map(|spec| RiverCourse::from_spec(spec, map_half))
            .collect();
        let erosion_cell = (map_half * 2.0) / (EROSION_GRID_N - 1) as f64;
        let mut terrain = Self {
            config,
            seed,
            blueprint,
            profiles,
            fallback_profile,
            rivers,
            roads: RoadNetwork::empty(),
            erosion: Vec::new(),
            erosion_cell,
        };
        if terrain.config.enable_erosion {
            terrain.erosion = terrain.build_erosion_grid();
        }
        let road_specs = terrain.blueprint.roads.clone();
        terrain.roads = terrain.build_road_network(&road_specs);
        terrain
    }

    fn build_road_network(&self, specs: &[crate::blueprint::RoadSpec]) -> RoadNetwork {
        if specs.is_empty() {
            return RoadNetwork::empty();
        }
        let mut splines = Vec::with_capacity(specs.len());
        for spec in specs {
            let mut control = Vec::with_capacity(spec.control_points.len());
            for p in &spec.control_points {
                if !p.iter().all(|v| v.is_finite()) {
                    continue;
                }
                let y = self.sample_height(p[0], p[1]);
                control.push(RoadControlPoint::new(p[0], p[1], y));
            }
            if control.is_empty() {
                continue;
            }
            let half_width = spec.half_width.max(0.1);
            let blend_width = if spec.paved { half_width * 6.0 } else { half_width * 5.5 };
            let spline = if spec.closed_loop {
                RoadSpline::new_closed(&control, half_width, blend_width, spec.paved)
            } else {
                RoadSpline::new(&control, half_width, blend_width, spec.paved)
            };
            splines.push(spline);
        }
        RoadNetwork::from_spline_list(splines)
    }

    pub fn config(&self) -> &TerrainConfig {
        &self.config
    }

    pub fn roads(&self) -> &RoadNetwork {
        &self.roads
    }

    /// River centre-line samples `(x, z, water_y)` of the first river.
    pub fn river_points(&self) -> &[(f64, f64, f32)] {
        self.rivers.first().map(|r| r.points()).unwrap_or(&[])
    }

    /// Whether the macro erosion pass was baked into this terrain.
    pub fn erosion_enabled(&self) -> bool {
        self.config.enable_erosion
    }

    /// Baked macro erosion delta grid in metres (row-major `257 x 257`, uniform cell spacing).
    /// Empty when erosion is disabled.
    pub fn erosion_grid(&self) -> &[f32] {
        &self.erosion
    }

    /// Interpolated eroded height delta in metres at a world point (0 when erosion is disabled).
    pub fn erosion_delta_at(&self, x: f64, z: f64) -> f32 {
        self.sample_erosion_delta(x, z)
    }

    pub(crate) fn biome_tint(&self, kind: BiomeKind) -> [f32; 3] {
        self.profiles[kind.index()].tint
    }

    /// Blend flat-pad surface tints over a base ground colour (used by the tile mesher).
    pub(crate) fn blend_pad_tint(&self, x: f64, z: f64, rgb: &mut [f32; 3]) {
        for pad in &self.blueprint.flat_pads {
            let w = pad_weight(pad, x, z);
            if w > 0.0 {
                for c in 0..3 {
                    rgb[c] += (pad.tint[c] - rgb[c]) * w;
                }
            }
        }
    }

    fn lake_distance_at(&self, index: usize, x: f64, z: f64) -> f64 {
        let lake = &self.blueprint.lakes[index];
        warped_lake_distance(lake, lake_warp_seed(self.seed, index), x, z)
    }

    fn nearest_river(&self, x: f64, z: f64) -> RiverSample {
        let mut best = RiverSample {
            dist: f64::INFINITY,
            water_y: 0.0,
            half_width: 0.0,
            channel_depth: 0.0,
        };
        for course in &self.rivers {
            let s = course.query(x, z);
            if s.dist < best.dist {
                best = s;
            }
        }
        best
    }

    fn compute_weights(&self, x: f64, z: f64, river: &RiverSample) -> [f32; 8] {
        let mut raw = [0.0f32; 8];
        let mut fallback_weight = 0.0f64;
        // Gentle low-frequency domain warp on biome shapes so region edges wind across terrain instead of
        // tracing straight blueprint lines. Scaled with world extent so small maps keep proportional shapes.
        let map_scale = (self.config.map_half_extent / 2560.0).clamp(0.25, 1.0) as f32;
        let (wx, wz) = warp2(
            x as f32,
            z as f32,
            self.seed ^ 0x18D5_0E73,
            210.0 * map_scale,
            1.0 / (900.0 * map_scale),
            2,
            0.5,
            2.0,
            WarpMode::Progressive,
        );
        let (wx, wz) = (wx as f64, wz as f64);
        for region in &self.blueprint.regions {
            if matches!(region.shape, RegionShape::GlobalBase) {
                fallback_weight += region.weight.max(0.0) as f64;
                continue;
            }
            // Keep the Proving Ground biome boundary exact; its flat pad stays a crisp geometric pad.
            let warp_shape = !matches!(region.profile.kind, BiomeKind::ProvingGround | BiomeKind::Oasis);
            let (sx, sz) = if warp_shape { (wx, wz) } else { (x, z) };
            let w = region.shape.weight(sx, sz) * region.weight.max(0.0) as f64;
            if w > 0.0 {
                raw[region.profile.kind.index()] += w as f32;
            }
        }
        for (i, lake) in self.blueprint.lakes.iter().enumerate() {
            let d = self.lake_distance_at(i, x, z);
            let mask = 1.0 - smoothstep64(lake.radius, lake.radius + lake.bank_width.max(80.0), d);
            if mask > 0.0 {
                raw[BiomeKind::RiverBed.index()] += 1.6 * mask as f32;
            }
        }
        if river.dist.is_finite() && river.half_width > 0.0 {
            let river_mask = 1.0
                - smoothstep64(
                    river.half_width + 3.0,
                    river.half_width + 3.0 + 81.0,
                    river.dist,
                );
            if river_mask > 0.0 {
                raw[BiomeKind::RiverBed.index()] += 1.6 * river_mask as f32;
            }
        }
        let sum_raw: f32 = raw.iter().sum();
        if sum_raw < 1.0 {
            // Wide falloff keeps the backdrop biome transition smooth instead of forming a cliff.
            let fade = 1.0 - smoothstep(0.0, 1.0, sum_raw);
            if fallback_weight > 0.0 {
                let fill = fade / fallback_weight.max(1e-6) as f32;
                for region in &self.blueprint.regions {
                    if matches!(region.shape, RegionShape::GlobalBase) {
                        raw[region.profile.kind.index()] += region.weight.max(0.0) * fill;
                    }
                }
            } else {
                raw[self.fallback_profile.kind.index()] += fade;
            }
        }
        let total: f32 = raw.iter().sum::<f32>().max(1e-6);
        let mut weights = [0.0f32; 8];
        for (w, r) in weights.iter_mut().zip(raw.iter()) {
            *w = (*r / total).max(0.0);
        }
        weights
    }

    fn layout(&self, x: f64, z: f64) -> LayoutAt {
        let river = self.nearest_river(x, z);
        let weights = self.compute_weights(x, z, &river);
        let road = self.roads.sample_distance(x, z);
        LayoutAt { weights, river, road }
    }

    /// Terrain height in metres. Finite, deterministic and continuous everywhere.
    pub fn sample_height(&self, x: f64, z: f64) -> f32 {
        let layout = self.layout(x, z);
        self.height_with_layout(x, z, &layout)
    }

    /// Unit-length surface normal with `y > 0.0`.
    pub fn sample_normal(&self, x: f64, z: f64, eps: f64) -> Vec3 {
        let e = if eps.is_finite() && eps > 0.0 { eps } else { 1.0 };
        let hx0 = self.sample_height(x - e, z) as f64;
        let hx1 = self.sample_height(x + e, z) as f64;
        let hz0 = self.sample_height(x, z - e) as f64;
        let hz1 = self.sample_height(x, z + e) as f64;
        let dx = ((hx1 - hx0) / (2.0 * e)) as f32;
        let dz = ((hz1 - hz0) / (2.0 * e)) as f32;
        Vec3::new(-dx, 1.0, -dz).normalize_or_zero()
    }

    /// Build a renderer-ready tile mesh at `lod` (clamped to `0..=MAX_LOD`).
    pub fn build_tile_mesh(&self, coord: TileCoord, lod: u8) -> crate::mesh::TileMeshData {
        crate::mesh::build_tile_mesh(self, coord, lod)
    }

    /// Full biome/surface/water/moisture/snow sample at a world point.
    pub fn sample_biome(&self, x: f64, z: f64) -> BiomeSample {
        let layout = self.layout(x, z);
        let h = self.height_with_layout(x, z, &layout);
        let n = self.sample_normal(x, z, 1.0);
        self.biome_from_layout(x, z, h, n.y, &layout)
    }

    pub(crate) fn sample_biome_with_normal(&self, x: f64, z: f64, h: f32, normal_y: f32) -> BiomeSample {
        let layout = self.layout(x, z);
        self.biome_from_layout(x, z, h, normal_y, &layout)
    }

    /// Heightfield slice for a tile at `samples_per_side` samples per edge. Boundary samples match the
    /// neighbouring tile bit-for-bit because both evaluate the exact same integer grid coordinate.
    pub fn sample_heightfield_tile(&self, coord: TileCoord, samples_per_side: usize) -> Heightfield {
        let n = samples_per_side.max(2);
        let tile_size = self.config.tile_size.max(1e-3);
        let cell_f64 = tile_size / (n - 1) as f64;
        let base_ix = coord.tx as i64 * (n - 1) as i64;
        let base_iz = coord.tz as i64 * (n - 1) as i64;
        let mut heights = vec![0.0f32; n * n];
        for iz in 0..n {
            let z = (base_iz + iz as i64) as f64 * cell_f64;
            for ix in 0..n {
                let x = (base_ix + ix as i64) as f64 * cell_f64;
                heights[iz * n + ix] = self.sample_height(x, z);
            }
        }
        let origin = Vec3::new(
            coord.tx as f32 * tile_size as f32,
            0.0,
            coord.tz as f32 * tile_size as f32,
        );
        Heightfield { nx: n, nz: n, cell: cell_f64 as f32, origin, heights }
    }

    fn height_with_layout(&self, x: f64, z: f64, layout: &LayoutAt) -> f32 {
        let weights = &layout.weights;
        let mut sum_w = 0.0f32;
        let mut sum_macro = 0.0f32;
        let mut sum_micro = 0.0f32;
        for i in 0..BiomeKind::COUNT {
            if i == BiomeKind::RiverBed.index() || i == BiomeKind::ProvingGround.index() {
                continue;
            }
            let w = weights[i];
            if w <= 1e-6 {
                continue;
            }
            let p = &self.profiles[i];
            sum_macro += w * self.profile_macro_height(p, x, z);
            sum_micro += w * self.profile_micro_height(p, x, z);
            sum_w += w;
        }
        let (mut h_macro, h_micro) = if sum_w > 1e-6 {
            (sum_macro / sum_w, sum_micro / sum_w)
        } else {
            (
                self.profile_macro_height(&self.fallback_profile, x, z),
                self.profile_micro_height(&self.fallback_profile, x, z),
            )
        };

        // Erosion is baked into the macro terrain before micro-detail and surface shaping.
        h_macro += self.sample_erosion_delta(x, z);
        let mut h = h_macro + h_micro;

        for pad in &self.blueprint.flat_pads {
            let m = pad_weight(pad, x, z);
            if m > 0.0 {
                h = pad.height_y + (h - pad.height_y) * (1.0 - m);
            }
        }

        for (i, lake) in self.blueprint.lakes.iter().enumerate() {
            let d = self.lake_distance_at(i, x, z);
            h = carve_lake(h, lake, d);
        }

        h = carve_river(h, &layout.river);
        h = carve_roads(h, &layout.road);
        h
    }

    fn profile_macro_height(&self, profile: &BiomeProfile, x: f64, z: f64) -> f32 {
        let xf = x as f32;
        let zf = z as f32;
        let s = self.seed;
        let kind = profile.kind;
        let mut h = profile.base_height;

        if profile.dune_amp > 0.0 {
            // Smooth sweeping transverse/barchan dunes along the prevailing wind.
            let (wx, wz) = warp2(xf, zf, s ^ kind_salt(kind, 1), 28.0, 1.0 / 190.0, 2, 0.5, 2.0, WarpMode::Progressive);
            let along = wx * 0.94 + wz * 0.34;
            let across = -wx * 0.34 + wz * 0.94;
            let phase = across / 55.0
                + 1.7 * fbm2(along / 320.0, across / 320.0, s ^ kind_salt(kind, 2), 2, 2.0, 0.5);
            let wave = (0.5 + 0.5 * phase.sin()).clamp(0.0, 1.0).powf(1.4);
            let modul = 0.82 + 0.18 * fbm2(along / 320.0, across / 240.0, s ^ kind_salt(kind, 3), 2, 2.0, 0.5);
            h += profile.dune_amp * modul * wave;
            if profile.massif_amp != 0.0 && profile.massif_scale > 0.0 {
                let m = fbm2(xf / profile.massif_scale, zf / profile.massif_scale, s ^ kind_salt(kind, 4), 3, 2.0, 0.48);
                h += profile.massif_amp * (0.5 + 0.5 * m);
            }
        } else {
            if profile.massif_amp != 0.0 && profile.massif_scale > 0.0 {
                let m = fbm2(
                    xf / profile.massif_scale,
                    zf / profile.massif_scale,
                    s ^ kind_salt(kind, 1),
                    3,
                    2.0,
                    0.48,
                );
                h += profile.massif_amp * (0.5 + 0.5 * m);
            }
            if profile.ridge_amp != 0.0 && profile.ridge_scale > 0.0 {
                let warp_amp = profile.ridge_scale * 0.176;
                let warp_freq = 1.0 / (profile.ridge_scale * 0.956);
                let (wx, wz) = warp2(
                    xf,
                    zf,
                    s ^ kind_salt(kind, 2),
                    warp_amp,
                    warp_freq,
                    2,
                    0.5,
                    2.0,
                    WarpMode::Progressive,
                );
                let r = ridged2(
                    wx / profile.ridge_scale,
                    wz / profile.ridge_scale,
                    s ^ kind_salt(kind, 3),
                    4,
                    2.0,
                    0.46,
                );
                // Gentle shaped ridgeline: no powf spike amplification.
                h += profile.ridge_amp * (0.7 * r + 0.3 * r * r);
            }
        }

        if kind == BiomeKind::Mountains {
            // Subtle strata terracing (15% blend) breaks up uniform slopes without harsh cliffs.
            let band = h / 42.0;
            let b = band.floor();
            let f = band - b;
            let terr = (b + smoothstep(0.0, 1.0, f)) * 42.0;
            h = h * 0.85 + terr * 0.15;
        }
        h
    }

    fn profile_micro_height(&self, profile: &BiomeProfile, x: f64, z: f64) -> f32 {
        let amp = profile.detail_amp;
        if amp == 0.0 {
            return 0.0;
        }
        let xf = x as f32;
        let zf = z as f32;
        let s = self.seed;
        match profile.kind {
            BiomeKind::Mountains => {
                amp * fbm2(xf / 60.0, zf / 60.0, s ^ kind_salt(BiomeKind::Mountains, 7), 2, 2.0, 0.5)
            }
            BiomeKind::Desert | BiomeKind::Oasis => {
                amp * noise2(xf / 14.0, zf / 14.0, s ^ kind_salt(profile.kind, 7))
            }
            _ => amp * fbm2(xf / 140.0, zf / 140.0, s ^ kind_salt(profile.kind, 7), 2, 2.0, 0.5),
        }
    }

    fn raw_macro_and_mask(&self, x: f64, z: f64) -> (f32, f32) {
        let river = self.nearest_river(x, z);
        let weights = self.compute_weights(x, z, &river);
        let mut sum_w = 0.0f32;
        let mut sum_h = 0.0f32;
        for i in 0..BiomeKind::COUNT {
            if i == BiomeKind::RiverBed.index() || i == BiomeKind::ProvingGround.index() {
                continue;
            }
            let w = weights[i];
            if w <= 1e-6 {
                continue;
            }
            sum_h += w * self.profile_macro_height(&self.profiles[i], x, z);
            sum_w += w;
        }
        let h = if sum_w > 1e-6 {
            sum_h / sum_w
        } else {
            self.profile_macro_height(&self.fallback_profile, x, z)
        };
        let mut mask = 0.0f32;
        for i in 0..BiomeKind::COUNT {
            mask += weights[i] * self.profiles[i].erosion_weight;
        }
        for pad in &self.blueprint.flat_pads {
            mask *= pad_erosion_fade(pad, x, z) as f32;
        }
        for (i, lake) in self.blueprint.lakes.iter().enumerate() {
            let d = self.lake_distance_at(i, x, z);
            mask *= smoothstep64(lake.radius, lake.radius + lake.bank_width.max(80.0), d) as f32;
        }
        mask = mask.clamp(0.0, 1.0);
        (h, mask)
    }

    /// Pre-bake the seeded macro hydraulic erosion delta grid.
    ///
    /// SebLague hydraulic erosion works in grid-cell height units (slopes ~O(0.1..2)), so heights are
    /// divided by the cell spacing before droplet simulation and the resulting delta is converted back
    /// to metres, soft-limited and faded smoothly to zero toward the grid border (no border cliff wall).
    fn build_erosion_grid(&self) -> Vec<f32> {
        let n = EROSION_GRID_N;
        let cell = self.erosion_cell;
        let half = self.config.map_half_extent.max(1.0);
        let mut base = vec![0.0f32; n * n];
        let mut mask = vec![0.0f32; n * n];
        for iz in 0..n {
            let z = -half + iz as f64 * cell;
            for ix in 0..n {
                let x = -half + ix as f64 * cell;
                let (h, m) = self.raw_macro_and_mask(x, z);
                base[iz * n + ix] = h;
                mask[iz * n + ix] = m;
            }
        }
        let inv_cell = 1.0 / cell as f32;
        let base_norm: Vec<f32> = base.iter().map(|h| h * inv_cell).collect();
        let mut height = base_norm.clone();

        // Precompute the radius-3 normalized brush (weights proportional to 1 - dist / radius).
        let r = EROSION_RADIUS;
        let mut brush: Vec<(i32, i32, f32)> = Vec::new();
        let mut weight_sum = 0.0f32;
        for oz in -r..=r {
            for ox in -r..=r {
                let dist = ((ox * ox + oz * oz) as f32).sqrt();
                let w = (1.0 - dist / r as f32).max(0.0);
                if w > 0.0 {
                    brush.push((ox, oz, w));
                    weight_sum += w;
                }
            }
        }
        for item in &mut brush {
            item.2 /= weight_sum;
        }

        let mut rng = Rng::new(self.config.seed ^ 0x4552_4F53_494F_4E31);
        let margin = (EROSION_RADIUS + 1) as f32;
        let max_pos = (n - 1) as f32 - margin;
        let max_node = n as i32 - 1 - EROSION_RADIUS;

        for _ in 0..EROSION_DROPLETS {
            let mut px = rng.range(margin, max_pos);
            let mut pz = rng.range(margin, max_pos);
            let mut dir_x = 0.0f32;
            let mut dir_z = 0.0f32;
            let mut speed = 1.0f32;
            let mut water = 1.0f32;
            let mut sediment = 0.0f32;
            for _step in 0..EROSION_MAX_STEPS {
                let node_x = px.floor() as i32;
                let node_z = pz.floor() as i32;
                if node_x < EROSION_RADIUS
                    || node_z < EROSION_RADIUS
                    || node_x > max_node
                    || node_z > max_node
                {
                    break;
                }
                let cx = px - node_x as f32;
                let cz = pz - node_z as f32;
                let base_idx = node_z as usize * n + node_x as usize;
                let h00 = height[base_idx];
                let h10 = height[base_idx + 1];
                let h01 = height[base_idx + n];
                let h11 = height[base_idx + n + 1];
                let h_old = h00 * (1.0 - cx) * (1.0 - cz)
                    + h10 * cx * (1.0 - cz)
                    + h01 * (1.0 - cx) * cz
                    + h11 * cx * cz;
                let gx = (h10 - h00) * (1.0 - cz) + (h11 - h01) * cz;
                let gz = (h01 - h00) * (1.0 - cx) + (h11 - h10) * cx;
                dir_x = dir_x * EROSION_INERTIA - gx * (1.0 - EROSION_INERTIA);
                dir_z = dir_z * EROSION_INERTIA - gz * (1.0 - EROSION_INERTIA);
                let len = (dir_x * dir_x + dir_z * dir_z).sqrt();
                if len < 1e-8 {
                    break;
                }
                dir_x /= len;
                dir_z /= len;
                let new_px = px + dir_x;
                let new_pz = pz + dir_z;
                if new_px < margin || new_pz < margin || new_px >= max_pos || new_pz >= max_pos {
                    break;
                }
                let nnx = new_px.floor() as i32;
                let nnz = new_pz.floor() as i32;
                if nnx < EROSION_RADIUS
                    || nnz < EROSION_RADIUS
                    || nnx > max_node
                    || nnz > max_node
                {
                    break;
                }
                let ncx = new_px - nnx as f32;
                let ncz = new_pz - nnz as f32;
                let nidx = nnz as usize * n + nnx as usize;
                let n00 = height[nidx];
                let n10 = height[nidx + 1];
                let n01 = height[nidx + n];
                let n11 = height[nidx + n + 1];
                let h_new = n00 * (1.0 - ncx) * (1.0 - ncz)
                    + n10 * ncx * (1.0 - ncz)
                    + n01 * (1.0 - ncx) * ncz
                    + n11 * ncx * ncz;
                let delta_h = h_new - h_old;
                let capacity = (-delta_h * speed * water * EROSION_CAPACITY_FACTOR).max(EROSION_MIN_CAPACITY);
                if sediment > capacity || delta_h > 0.0 {
                    let amount = if delta_h > 0.0 {
                        delta_h.min(sediment)
                    } else {
                        (sediment - capacity) * EROSION_DEPOSIT
                    };
                    let amount = amount.max(0.0);
                    height[base_idx] += amount * (1.0 - cx) * (1.0 - cz);
                    height[base_idx + 1] += amount * cx * (1.0 - cz);
                    height[base_idx + n] += amount * (1.0 - cx) * cz;
                    height[base_idx + n + 1] += amount * cx * cz;
                    sediment -= amount;
                } else {
                    let requested = ((capacity - sediment) * EROSION_ERODE).min(-delta_h).max(0.0);
                    let mut eroded = 0.0f32;
                    for &(ox, oz, w) in &brush {
                        let idx = (node_z + oz) as usize * n + (node_x + ox) as usize;
                        let want = requested * w;
                        let available = height[idx].max(0.0);
                        let take = want.min(available);
                        height[idx] -= take;
                        eroded += take;
                    }
                    sediment += eroded;
                }
                speed = (speed * speed - 4.0 * delta_h).max(0.0).sqrt();
                water *= 1.0 - EROSION_EVAPORATE;
                px = new_px;
                pz = new_pz;
            }
        }

        let mut delta = vec![0.0f32; n * n];
        for iz in 0..n {
            let z = -half + iz as f64 * cell;
            for ix in 0..n {
                let x = -half + ix as f64 * cell;
                let i = iz * n + ix;
                let d_norm = height[i] - base_norm[i];
                let d_m = d_norm * cell as f32 * EROSION_OUTPUT_SCALE;
                let d_soft = soft_clamp(d_m, EROSION_DELTA_LOW, EROSION_DELTA_HIGH, 2.0);
                let edge = (half - x.abs()).min(half - z.abs());
                let edge_fade = smoothstep64(0.0, 140.0, edge) as f32;
                delta[i] = if d_soft.is_finite() && mask[i].is_finite() {
                    d_soft * mask[i] * edge_fade
                } else {
                    0.0
                };
            }
        }
        delta
    }

    /// Smooth Catmull-Rom bicubic interpolation of the baked erosion delta grid.
    fn sample_erosion_delta(&self, x: f64, z: f64) -> f32 {
        if self.erosion.is_empty() {
            return 0.0;
        }
        let n = EROSION_GRID_N;
        let half = self.config.map_half_extent.max(1.0);
        let cell = self.erosion_cell.max(1e-6);
        let max_coord = (n - 1) as f64;
        let gx = ((x + half) / cell).clamp(0.0, max_coord);
        let gz = ((z + half) / cell).clamp(0.0, max_coord);
        let ix = gx.floor() as i64;
        let iz = gz.floor() as i64;
        let fx = gx - ix as f64;
        let fz = gz - iz as f64;
        let wx = cubic_weights(fx);
        let wz = cubic_weights(fz);
        let mut sum = 0.0f64;
        for j in 0..4 {
            let zj = (iz + j as i64 - 1).clamp(0, n as i64 - 1) as usize;
            let mut row = 0.0f64;
            for i in 0..4 {
                let xi = (ix + i as i64 - 1).clamp(0, n as i64 - 1) as usize;
                row += wx[i] * self.erosion[zj * n + xi] as f64;
            }
            sum += wz[j] * row;
        }
        sum as f32
    }

    fn biome_from_layout(&self, x: f64, z: f64, h: f32, normal_y: f32, layout: &LayoutAt) -> BiomeSample {
        let weights = layout.weights;
        let mut dominant = BiomeKind::ALL[0];
        let mut best_w = -1.0f32;
        for (i, &w) in weights.iter().enumerate() {
            if w > best_w {
                best_w = w;
                dominant = BiomeKind::ALL[i];
            }
        }

        let road_blend = if layout.road.paved.dist <= layout.road.paved.half_width {
            1.0
        } else if layout.road.paved.dist.is_finite() {
            (1.0 - smoothstep(layout.road.paved.half_width, layout.road.paved.half_width + 2.0, layout.road.paved.dist))
                .clamp(0.0, 1.0)
        } else {
            0.0
        };
        let dirt_track_blend = if layout.road.dirt.dist <= layout.road.dirt.half_width {
            1.0
        } else if layout.road.dirt.dist.is_finite() {
            (1.0 - smoothstep(layout.road.dirt.half_width, layout.road.dirt.half_width + 1.5, layout.road.dirt.dist))
                .clamp(0.0, 1.0)
        } else {
            0.0
        };

        let mut water_depth = 0.0f32;
        let mut water_surface_y = None;
        let mut consider = |surface: f32, depth: f32| {
            if depth.is_finite() && depth > water_depth && depth > 0.0 {
                water_depth = depth;
                water_surface_y = Some(surface);
            }
        };
        for (i, lake) in self.blueprint.lakes.iter().enumerate() {
            let d = self.lake_distance_at(i, x, z);
            if d < lake.radius + 12.0 && h < lake.surface_y {
                consider(lake.surface_y, lake.surface_y - h);
            }
        }
        if layout.river.dist < layout.river.half_width + 30.0 && h < layout.river.water_y {
            consider(layout.river.water_y, layout.river.water_y - h);
        }
        let sea = self.config.sea_level;
        if weights[BiomeKind::Coast.index()] > 0.02 && h < sea {
            consider(sea, sea - h);
        }

        let mut snow = 0.0f32;
        for i in 0..BiomeKind::COUNT {
            let w = weights[i];
            if w <= 1e-6 {
                continue;
            }
            if let Some(low) = self.profiles[i].snowline_y {
                snow += w * snow_cover(h, normal_y, low, low + 35.0);
            }
        }
        snow = snow.clamp(0.0, 1.0);

        let mut m = weights[BiomeKind::Forest.index()] * 0.78
            + weights[BiomeKind::Grassland.index()] * 0.48
            + weights[BiomeKind::Desert.index()] * 0.10
            + weights[BiomeKind::Coast.index()] * 0.75
            + weights[BiomeKind::RiverBed.index()] * 0.92
            + weights[BiomeKind::ProvingGround.index()] * 0.25
            + weights[BiomeKind::Oasis.index()] * 0.88
            + weights[BiomeKind::Mountains.index()] * 0.35;
        for (i, lake) in self.blueprint.lakes.iter().enumerate() {
            if lake.oasis_green_ring {
                let d = self.lake_distance_at(i, x, z);
                let ring = 1.0
                    - smoothstep64(lake.radius, lake.radius + lake.bank_width.max(120.0), d) as f32;
                m += 0.45 * ring;
            }
        }
        let moisture = (m + (water_depth * 0.12).min(0.25)).clamp(0.0, 1.0);

        let mut surface = self.profiles[dominant.index()].surface;
        if snow >= 0.35 {
            surface = SurfaceKind::Rock;
        }
        let mut best_pad = 0.0f32;
        let mut pad_surface = None;
        for pad in &self.blueprint.flat_pads {
            let w = pad_weight(pad, x, z);
            if w > best_pad {
                best_pad = w;
                pad_surface = Some(pad.surface);
            }
        }
        if best_pad >= 0.5 {
            if let Some(s) = pad_surface {
                surface = s;
            }
        }
        if road_blend >= 0.5 {
            surface = SurfaceKind::Concrete;
        }
        BiomeSample { dominant, surface, weights, road_blend, dirt_track_blend, water_depth, water_surface_y, moisture, snow }
    }

    /// Water volumes the terrain is carved around: south sea/coast, every blueprint lake/oasis pond, and
    /// river channel water patches flowing from the upper river through the lake outlet to the coast.
    pub fn water_bodies(&self) -> Vec<TerrainWaterBody> {
        let sea = self.config.sea_level;
        let half = self.config.map_half_extent.max(1.0);
        let mut out = Vec::new();
        if half >= 2000.0 {
            out.push(TerrainWaterBody {
                center_world: WorldPos::new(0.0, sea as f64, 2290.0),
                half_extent: [half as f32, 320.0],
                surface_y: sea,
                depth: 18.0,
            });
        } else {
            out.push(TerrainWaterBody {
                center_world: WorldPos::new(0.0, sea as f64, 0.0),
                half_extent: [half as f32, half as f32],
                surface_y: sea,
                depth: 18.0,
            });
        }

        for (i, lake) in self.blueprint.lakes.iter().enumerate() {
            let mut max_x = 0.0f64;
            let mut max_z = 0.0f64;
            let seed = lake_warp_seed(self.seed, i);
            let samples = 128usize;
            for k in 0..samples {
                let ang = k as f64 / samples as f64 * std::f64::consts::TAU;
                let (sx, sz) = (ang.cos(), ang.sin());
                let mut lo = lake.radius * 0.5;
                let mut hi = lake.radius * 1.5;
                for _ in 0..28 {
                    let mid = 0.5 * (lo + hi);
                    let d = warped_lake_distance(lake, seed, lake.center[0] + sx * mid, lake.center[1] + sz * mid);
                    if d < lake.radius {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                let r = lo.max(1.0);
                max_x = max_x.max((sx * r).abs());
                max_z = max_z.max((sz * r).abs());
            }
            let margin = 6.0;
            out.push(TerrainWaterBody {
                center_world: WorldPos::new(lake.center[0], lake.surface_y as f64, lake.center[1]),
                half_extent: [(max_x + margin) as f32, (max_z + margin) as f32],
                surface_y: lake.surface_y,
                depth: lake.max_depth + 0.1,
            });
        }

        out.extend(self.river_water_bodies());
        out
    }

    /// Stepped water patches tucked inside every carved river channel (skipping lake basins and roads).
    pub fn river_water_bodies(&self) -> Vec<TerrainWaterBody> {
        let mut out = Vec::new();
        let sea = self.config.sea_level;
        for (ri, course) in self.rivers.iter().enumerate() {
            let _ = ri;
            let pts = course.points();
            if pts.len() < 2 {
                continue;
            }
            let w = course.query(pts[0].0, pts[0].1).half_width.max(0.5);
            let depth = course.query(pts[0].0, pts[0].1).channel_depth.max(0.1);
            let margin = 0.62 * w;
            let max_corner = 0.95 * w;
            for seg in pts.windows(2) {
                let (ax, az, ay) = seg[0];
                let (bx, bz, by) = seg[1];
                emit_river_chunk(
                    &mut out,
                    self,
                    (ax, az, ay),
                    (bx, bz, by),
                    w,
                    margin,
                    max_corner,
                    depth,
                    sea,
                    0,
                );
            }
        }
        out
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_river_chunk(
    out: &mut Vec<TerrainWaterBody>,
    terrain: &WorldTerrain,
    a: (f64, f64, f32),
    b: (f64, f64, f32),
    half_width: f64,
    margin: f64,
    _max_corner: f64,
    depth: f32,
    sea: f32,
    recursion: u32,
) {
    let dx = b.0 - a.0;
    let dz = b.1 - a.1;
    let len = (dx * dx + dz * dz).sqrt();
    let drop = (a.2 - b.2).abs();
    let cx = 0.5 * (a.0 + b.0);
    let cz = 0.5 * (a.1 + b.1);
    let hx = dx.abs() * 0.5 + margin;
    let hz = dz.abs() * 0.5 + margin;
    let surface_y = a.2.min(b.2) - 0.05;
    let mut needs_split = drop > 1.8 || len > 140.0;
    if !needs_split && surface_y > sea {
        let (ux, uz) = if len > 1e-9 { (dx / len, dz / len) } else { (0.0, 0.0) };
        let boundary = [
            (-1.0, -1.0),
            (1.0, -1.0),
            (-1.0, 1.0),
            (1.0, 1.0),
            (0.0, -1.0),
            (0.0, 1.0),
            (-1.0, 0.0),
            (1.0, 0.0),
        ];
        for &(sx, sz) in &boundary {
            let px = sx * hx;
            let pz = sz * hz;
            let proj = if len > 1e-9 { (px * ux + pz * uz).clamp(-0.5, 0.5) * len } else { 0.0 };
            let qx = ux * proj;
            let qz = uz * proj;
            let dist = ((px - qx) * (px - qx) + (pz - qz) * (pz - qz)).sqrt();
            if dist > half_width + 0.5 {
                let wx = cx + px;
                let wz = cz + pz;
                if terrain.sample_height(wx, wz) < surface_y - 0.01 {
                    needs_split = true;
                    break;
                }
            }
        }
    }
    if needs_split && recursion < 10 {
        let mid = (0.5 * (a.0 + b.0), 0.5 * (a.1 + b.1), 0.5 * (a.2 + b.2));
        emit_river_chunk(out, terrain, a, mid, half_width, margin, _max_corner, depth, sea, recursion + 1);
        emit_river_chunk(out, terrain, mid, b, half_width, margin, _max_corner, depth, sea, recursion + 1);
        return;
    }
    if len < 1e-6 && a.2 == b.2 {
        return;
    }
    if surface_y <= sea {
        return;
    }
    // Skip stretches under a lake basin where the lake plane already provides the water surface.
    for (i, lake) in terrain.blueprint.lakes.iter().enumerate() {
        let d = terrain.lake_distance_at(i, cx, cz);
        if d < lake.radius + 2.0 {
            return;
        }
    }
    // Skip road crossings where the carved roadbed sits at or above the river surface.
    if terrain.sample_height(cx, cz) >= surface_y - 0.02 {
        return;
    }
    out.push(TerrainWaterBody {
        center_world: WorldPos::new(cx, surface_y as f64, cz),
        half_extent: [hx.max(0.5) as f32, hz.max(0.5) as f32],
        surface_y,
        depth: depth.max(0.1),
    });
}

#[inline]
fn pad_weight(pad: &FlatPadSpec, x: f64, z: f64) -> f32 {
    let d = rect_distance(x, z, pad.center[0], pad.center[1], pad.half_extent[0], pad.half_extent[1]);
    if d <= 0.0 {
        1.0
    } else if pad.blend_m <= 1e-9 || d >= pad.blend_m {
        0.0
    } else {
        (1.0 - smoothstep64(0.0, pad.blend_m, d)) as f32
    }
}

#[inline]
fn pad_erosion_fade(pad: &FlatPadSpec, x: f64, z: f64) -> f64 {
    let d = rect_distance(x, z, pad.center[0], pad.center[1], pad.half_extent[0], pad.half_extent[1]);
    if pad.blend_m <= 1e-6 {
        if d <= 0.0 { 0.0 } else { 1.0 }
    } else {
        smoothstep64(pad.blend_m, pad.blend_m * 2.0, d)
    }
}

#[inline]
fn cubic_weights(t: f64) -> [f64; 4] {
    let t2 = t * t;
    let t3 = t2 * t;
    [
        -0.5 * t3 + t2 - 0.5 * t,
        1.5 * t3 - 2.5 * t2 + 1.0,
        -1.5 * t3 + 2.0 * t2 + 0.5 * t,
        0.5 * t3 - 0.5 * t2,
    ]
}

fn carve_lake(h: f32, lake: &LakeSpec, warped_d: f64) -> f32 {
    let r = lake.radius.max(1e-3);
    let bank = lake.bank_width.max(20.0);
    if warped_d < r {
        let t = (warped_d / r).clamp(0.0, 1.0) as f32;
        let depth = lake.max_depth.max(0.0) * (1.0 - t * t) + 0.1;
        let bed = lake.surface_y - depth;
        h.min(bed)
    } else if warped_d < r + bank {
        let t = ((warped_d - r) / bank) as f32;
        let s = t * t * (3.0 - 2.0 * t);
        let edge = lake.surface_y - 0.1;
        edge + (h - edge) * s
    } else {
        h
    }
}

fn carve_river(h: f32, river: &RiverSample) -> f32 {
    if !river.dist.is_finite() || river.half_width <= 0.0 {
        return h;
    }
    let w = river.half_width;
    let wy = river.water_y;
    if river.dist >= w + 400.0 {
        return h;
    }
    // Widen the bank blend on high valley walls so river canyons stay driveable instead of cliffs.
    let diff = (h - wy).max(0.0) as f64;
    let blend = 50.0f64.max(diff * 2.8).min(400.0);
    if river.dist >= w + blend {
        return h;
    }
    let max_depth = river.channel_depth.max(0.1);
    if river.dist < w {
        let t = (river.dist / w).clamp(0.0, 1.0) as f32;
        let depth = max_depth * (1.0 - t * t);
        let bed = wy - depth;
        h.min(bed)
    } else {
        let t = ((river.dist - w) / blend) as f32;
        let s = t * t * (3.0 - 2.0 * t);
        if h < wy {
            h
        } else {
            wy + (h - wy) * s
        }
    }
}

fn carve_roads(mut h: f32, road: &RoadProximity) -> f32 {
    if road.paved.dist < road.paved.half_width + road.paved_blend_width {
        h = blend_road(h, &road.paved, road.paved_blend_width);
    }
    if road.dirt.dist < road.dirt.half_width + road.dirt_blend_width {
        h = blend_road(h, &road.dirt, road.dirt_blend_width);
    }
    h
}

fn blend_road(h: f32, hit: &RoadHit, blend: f32) -> f32 {
    if hit.dist <= hit.half_width {
        hit.target_y
    } else {
        let t = ((hit.dist - hit.half_width) / blend.max(1e-3)).clamp(0.0, 1.0);
        let s = t * t * (3.0 - 2.0 * t);
        hit.target_y + (h - hit.target_y) * s
    }
}
