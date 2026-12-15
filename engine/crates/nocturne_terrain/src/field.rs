//! Deterministic 5 x 5 km multi-biome terrain evaluator (`WorldTerrain`).
//!
//! Heights are a smooth blend of per-biome fields driven by the layout weights, then eroded with a
//! deterministic seeded macro hydraulic pass, micro-detailed, and carved by the lake, river,
//! proving-ground pad and roads. Every evaluation is a pure function of `(seed, x, z)` and is
//! identical bit-for-bit for identical f64 inputs, which is what makes tile seams exact.

use glam::Vec3;
use nocturne_core::{Heightfield, Rng};
use nocturne_procgen::noise::{fbm2, noise2, ridged2, warp2, WarpMode};

use crate::biomes::{
    compound_distance, lake_distance, layout_weights, map_surface, oasis_distance, rect_distance, snow_cover,
    BiomeKind, BiomeSample, RiverCourse, RiverSample, TerrainWaterBody, COMPOUND_RADIUS, LAKE_CENTER, LAKE_RADIUS,
    LAKE_SURFACE_Y, MAP_HALF_EXTENT, OASIS_BANK_RADIUS, OASIS_CENTER, OASIS_POND_RADIUS, OASIS_SURFACE_Y,
    PROVING_GROUND_HEIGHT, TILE_SIZE,
};
use crate::coords::{TileCoord, WorldPos};
use crate::roads::{RoadHit, RoadNetwork, RoadProximity};

/// Coarse erosion grid resolution (257 x 257 covers the 5 x 5 km map at 20 m spacing).
const EROSION_GRID_N: usize = 257;
/// Erosion grid half extent in metres (matches the map half extent).
const EROSION_HALF_EXTENT: f64 = 2560.0;
/// Erosion grid cell spacing in metres.
const EROSION_CELL: f64 = 20.0;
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
            map_half_extent: MAP_HALF_EXTENT,
            sea_level: 0.0,
            enable_erosion: true,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct LayoutAt {
    weights: [f32; 8],
    river: RiverSample,
    lake_d: f64,
    oasis_d: f64,
    road: RoadProximity,
}

/// Immutable terrain evaluator, shareable across streaming worker threads via `Arc`.
#[derive(Clone, Debug)]
pub struct WorldTerrain {
    config: TerrainConfig,
    seed: u32,
    roads: RoadNetwork,
    river: RiverCourse,
    /// Baked macro erosion delta grid (`EROSION_GRID_N` x `EROSION_GRID_N`), empty when disabled.
    erosion: Vec<f32>,
}

impl WorldTerrain {
    pub fn new(config: TerrainConfig) -> Self {
        let seed = (config.seed as u32) ^ ((config.seed >> 32) as u32).rotate_left(13) ^ 0x9E37_79B9;
        let mut terrain = Self {
            config,
            seed,
            roads: RoadNetwork::test_ground(),
            river: RiverCourse::test_ground(),
            erosion: Vec::new(),
        };
        if config.enable_erosion {
            let grid = terrain.build_erosion_grid();
            terrain.erosion = grid;
        }
        terrain
    }

    pub fn config(&self) -> &TerrainConfig {
        &self.config
    }

    pub fn roads(&self) -> &RoadNetwork {
        &self.roads
    }

    /// River centre-line samples `(x, z, water_y)`.
    pub fn river_points(&self) -> &[(f64, f64, f32)] {
        self.river.points()
    }

    /// Whether the macro erosion pass was baked into this terrain.
    pub fn erosion_enabled(&self) -> bool {
        self.config.enable_erosion
    }

    /// Baked macro erosion delta grid in metres (row-major `257 x 257`, 20 m spacing).
    /// Empty when erosion is disabled.
    pub fn erosion_grid(&self) -> &[f32] {
        &self.erosion
    }

    /// Interpolated eroded height delta in metres at a world point (0 when erosion is disabled).
    pub fn erosion_delta_at(&self, x: f64, z: f64) -> f32 {
        self.sample_erosion_delta(x, z)
    }

    /// Water volumes the terrain is carved around: south sea/coast, mountain lake and oasis pond.
    pub fn water_bodies(&self) -> Vec<TerrainWaterBody> {
        let sea = self.config.sea_level;
        vec![
            TerrainWaterBody {
                center_world: WorldPos::new(0.0, sea as f64, 2290.0),
                half_extent: [MAP_HALF_EXTENT as f32, 320.0],
                surface_y: sea,
                depth: 18.0,
            },
            TerrainWaterBody {
                center_world: WorldPos::new(LAKE_CENTER.0, LAKE_SURFACE_Y as f64, LAKE_CENTER.1),
                half_extent: [LAKE_RADIUS as f32, LAKE_RADIUS as f32],
                surface_y: LAKE_SURFACE_Y,
                depth: 3.72,
            },
            TerrainWaterBody {
                center_world: WorldPos::new(OASIS_CENTER.0, OASIS_SURFACE_Y as f64, OASIS_CENTER.1),
                half_extent: [OASIS_POND_RADIUS as f32, OASIS_POND_RADIUS as f32],
                surface_y: OASIS_SURFACE_Y,
                depth: 2.4,
            },
        ]
    }

    fn layout(&self, x: f64, z: f64) -> LayoutAt {
        let river = self.river.query(x, z);
        let lake_d = lake_distance(x, z);
        let oasis_d = oasis_distance(x, z);
        let weights = layout_weights(x, z, river.dist, lake_d, oasis_d);
        let road = self.roads.sample_distance(x, z);
        LayoutAt { weights, river, lake_d, oasis_d, road }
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
            sum_macro += w * self.biome_macro_height(x, z, i);
            sum_micro += w * self.biome_micro_height(x, z, i);
            sum_w += w;
        }
        let (mut h_macro, h_micro) = if sum_w > 1e-6 {
            (sum_macro / sum_w, sum_micro / sum_w)
        } else {
            (self.forest_macro_height(x, z), self.forest_micro_height(x, z))
        };

        // Erosion is baked into the macro terrain before micro-detail and surface carving.
        h_macro += self.sample_erosion_delta(x, z);
        let mut h = h_macro + h_micro;

        // Flat compound apron for the Kestrel Range compound (kept outside erosion).
        let cd = compound_distance(x, z);
        if cd < (COMPOUND_RADIUS + 90.0) {
            let mask = (1.0 - smoothstep64(COMPOUND_RADIUS, COMPOUND_RADIUS + 90.0, cd)) as f32;
            h = 20.0 + (h - 20.0) * (1.0 - mask);
        }

        // Oasis depression: bowl with a flat pond surface and smooth banks.
        let od = oasis_distance(x, z);
        if od < OASIS_BANK_RADIUS {
            if od < OASIS_POND_RADIUS {
                let t = (od / OASIS_POND_RADIUS) as f32;
                h = OASIS_SURFACE_Y - 2.4 * (1.0 - t * t);
            } else {
                let t = ((od - OASIS_POND_RADIUS) / (OASIS_BANK_RADIUS - OASIS_POND_RADIUS)) as f32;
                let bank = t * t * (3.0 - 2.0 * t);
                h = OASIS_SURFACE_Y + (h - OASIS_SURFACE_Y) * bank;
            }
        }

        // Flatten the exact 1000 x 500 m proving-ground apron, blending smoothly outside its border.
        let pg_d = rect_distance(x, z, 0.0, 850.0, 500.0, 250.0);
        if pg_d < 160.0 {
            let mask = (1.0 - smoothstep64(0.0, 160.0, pg_d)) as f32;
            h = PROVING_GROUND_HEIGHT + (h - PROVING_GROUND_HEIGHT) * (1.0 - mask);
        }

        h = carve_lake(h, layout.lake_d);
        h = carve_river(h, &layout.river);
        h = carve_roads(h, &layout.road);
        h
    }

    fn biome_macro_height(&self, x: f64, z: f64, biome_index: usize) -> f32 {
        let kind = BiomeKind::ALL[biome_index];
        match kind {
            BiomeKind::Mountains => self.mountain_macro_height(x, z),
            BiomeKind::Forest => self.forest_macro_height(x, z),
            BiomeKind::Desert | BiomeKind::Oasis => self.desert_macro_height(x, z),
            BiomeKind::Grassland => self.grassland_macro_height(x, z),
            BiomeKind::Coast => self.coast_macro_height(x, z),
            BiomeKind::RiverBed | BiomeKind::ProvingGround => PROVING_GROUND_HEIGHT,
        }
    }

    fn biome_micro_height(&self, x: f64, z: f64, biome_index: usize) -> f32 {
        let kind = BiomeKind::ALL[biome_index];
        match kind {
            BiomeKind::Mountains => self.mountain_micro_height(x, z),
            BiomeKind::Forest => self.forest_micro_height(x, z),
            BiomeKind::Grassland => self.grassland_micro_height(x, z),
            BiomeKind::Desert | BiomeKind::Oasis | BiomeKind::Coast => 0.0,
            BiomeKind::RiverBed | BiomeKind::ProvingGround => 0.0,
        }
    }

    fn mountain_macro_height(&self, x: f64, z: f64) -> f32 {
        let xf = x as f32;
        let zf = z as f32;
        let s = self.seed;
        let d = ((-x - 300.0).max(0.0)).min((-z - 300.0).max(0.0)) as f32;
        let ridge = ridged2(xf / 380.0, zf / 380.0, s ^ 0x11, 5, 2.0, 0.52);
        let detail = fbm2(xf / 95.0, zf / 95.0, s ^ 0x12, 4, 2.0, 0.5);
        let h0 = 16.0 + 0.075 * d + 112.0 * ridge.powf(1.4) + 22.0 * detail;
        // Cliff strata: terrace the mid-elevation profile while keeping stair transitions smooth.
        let band = h0 / 42.0;
        let b = band.floor();
        let f = band - b;
        let terr = (b + smoothstep(0.55, 0.85, f)) * 42.0;
        h0 * 0.55 + terr * 0.45
    }

    fn mountain_micro_height(&self, x: f64, z: f64) -> f32 {
        let xf = x as f32;
        let zf = z as f32;
        let s = self.seed;
        4.0 * fbm2(xf / 28.0, zf / 28.0, s ^ 0x13, 2, 2.0, 0.5)
    }

    fn forest_macro_height(&self, x: f64, z: f64) -> f32 {
        let xf = x as f32;
        let zf = z as f32;
        let s = self.seed;
        let broad = fbm2(xf / 700.0, zf / 700.0, s ^ 0x21, 4, 2.0, 0.5);
        let ridge = ridged2(xf / 420.0, zf / 420.0, s ^ 0x22, 3, 2.0, 0.5);
        52.0 + 17.0 * broad + 15.0 * (ridge - 0.5)
    }

    fn forest_micro_height(&self, x: f64, z: f64) -> f32 {
        let xf = x as f32;
        let zf = z as f32;
        let s = self.seed;
        6.0 * fbm2(xf / 160.0, zf / 160.0, s ^ 0x23, 3, 2.0, 0.5)
    }

    fn grassland_macro_height(&self, x: f64, z: f64) -> f32 {
        let xf = x as f32;
        let zf = z as f32;
        let s = self.seed;
        let broad = fbm2(xf / 600.0, zf / 600.0, s ^ 0x31, 3, 2.0, 0.5);
        let roll = ridged2(xf / 300.0, zf / 300.0, s ^ 0x33, 2, 2.0, 0.5);
        26.0 + 8.5 * broad + 4.0 * (roll - 0.5)
    }

    fn grassland_micro_height(&self, x: f64, z: f64) -> f32 {
        let xf = x as f32;
        let zf = z as f32;
        let s = self.seed;
        4.0 * fbm2(xf / 190.0, zf / 190.0, s ^ 0x32, 2, 2.0, 0.5)
    }

    fn desert_macro_height(&self, x: f64, z: f64) -> f32 {
        let xf = x as f32;
        let zf = z as f32;
        let s = self.seed;
        let (wx, wz) = warp2(xf, zf, s ^ 0x41, 24.0, 1.0 / 190.0, 2, 0.5, 2.0, WarpMode::Progressive);
        let (wind_x, wind_z) = (0.94f32, 0.34f32);
        let along = wx * wind_x + wz * wind_z;
        let across = -wx * wind_z + wz * wind_x;
        let long = fbm2(along / 150.0, across / 95.0, s ^ 0x42, 3, 2.0, 0.5);
        let crest = ridged2(along / 85.0, across / 38.0, s ^ 0x43, 3, 2.0, 0.5);
        let ripple = 0.35 * noise2(along / 9.0, across / 9.0, s ^ 0x44);
        29.0 + 9.0 * long + 12.0 * (crest - 0.35) + ripple
    }

    fn coast_macro_height(&self, x: f64, z: f64) -> f32 {
        let xf = x as f32;
        let zf = z as f32;
        let sea = self.config.sea_level;
        let base = if z <= 2050.0 {
            sea + 22.0 * (1.0 - smoothstep(1750.0, 2050.0, zf))
        } else {
            let t = ((zf - 2050.0) / 510.0).clamp(0.0, 1.0);
            sea - 18.0 * t * t * (3.0 - 2.0 * t)
        };
        let beach = 1.5 * fbm2(xf / 220.0, zf / 120.0, self.seed ^ 0x51, 2, 2.0, 0.5) * (1.0 - smoothstep(1950.0, 2060.0, zf));
        base + beach
    }

    fn raw_macro_and_mask(&self, x: f64, z: f64) -> (f32, f32) {
        let river = self.river.query(x, z);
        let lake_d = lake_distance(x, z);
        let oasis_d = oasis_distance(x, z);
        let weights = layout_weights(x, z, river.dist, lake_d, oasis_d);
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
            sum_h += w * self.biome_macro_height(x, z, i);
            sum_w += w;
        }
        let h = if sum_w > 1e-6 { sum_h / sum_w } else { self.forest_macro_height(x, z) };
        let mask = erosion_mask(x, z, lake_d, oasis_d, &weights);
        (h, mask)
    }

    /// Pre-bake the seeded macro hydraulic erosion delta grid (255 x 255 interior, 20 m cells).
    ///
    /// Follows the SebLague hydraulic erosion rule: erode in terrain units and bake the resulting
    /// heights before roads, collision and foliage are generated. We reverse the guide's downhill
    /// speed sign so falling droplets accelerate (`sqrt(max(0, speed^2 - 4 * delta))`).
    fn build_erosion_grid(&self) -> Vec<f32> {
        let n = EROSION_GRID_N;
        let mut base = vec![0.0f32; n * n];
        let mut mask = vec![0.0f32; n * n];
        for iz in 0..n {
            let z = -EROSION_HALF_EXTENT + iz as f64 * EROSION_CELL;
            for ix in 0..n {
                let x = -EROSION_HALF_EXTENT + ix as f64 * EROSION_CELL;
                let (h, m) = self.raw_macro_and_mask(x, z);
                base[iz * n + ix] = h;
                mask[iz * n + ix] = m;
            }
        }
        let mut height = base.clone();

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
                // Gravitational acceleration (guided deviation: reversed sign from the guide's
                // `sqrt(max(0, speed^2 + 4 * delta))`, which slows downhill motion).
                speed = (speed * speed - 4.0 * delta_h).max(0.0).sqrt();
                water *= 1.0 - EROSION_EVAPORATE;
                px = new_px;
                pz = new_pz;
            }
        }

        let mut delta = vec![0.0f32; n * n];
        for i in 0..n * n {
            let d = height[i] - base[i];
            delta[i] = if d.is_finite() { d * mask[i] } else { 0.0 };
        }
        delta
    }

    /// Smooth Catmull-Rom bicubic interpolation of the baked erosion delta grid.
    fn sample_erosion_delta(&self, x: f64, z: f64) -> f32 {
        if self.erosion.is_empty() {
            return 0.0;
        }
        let n = EROSION_GRID_N;
        let max_coord = (n - 1) as f64;
        let gx = ((x + EROSION_HALF_EXTENT) / EROSION_CELL).clamp(0.0, max_coord);
        let gz = ((z + EROSION_HALF_EXTENT) / EROSION_CELL).clamp(0.0, max_coord);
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
            (1.0 - smoothstep(layout.road.paved.half_width, layout.road.paved.half_width + 2.0, layout.road.paved.dist)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let dirt_track_blend = if layout.road.dirt.dist <= layout.road.dirt.half_width {
            1.0
        } else if layout.road.dirt.dist.is_finite() {
            (1.0 - smoothstep(layout.road.dirt.half_width, layout.road.dirt.half_width + 1.5, layout.road.dirt.dist)).clamp(0.0, 1.0)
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
        if layout.lake_d < LAKE_RADIUS + 8.0 && h < LAKE_SURFACE_Y {
            consider(LAKE_SURFACE_Y, LAKE_SURFACE_Y - h);
        }
        if layout.river.dist < layout.river.half_width + 30.0 && h < layout.river.water_y {
            consider(layout.river.water_y, layout.river.water_y - h);
        }
        if layout.oasis_d < OASIS_POND_RADIUS + 8.0 && h < OASIS_SURFACE_Y {
            consider(OASIS_SURFACE_Y, OASIS_SURFACE_Y - h);
        }
        let sea = self.config.sea_level;
        if weights[BiomeKind::Coast.index()] > 0.02 && h < sea {
            consider(sea, sea - h);
        }

        let snow = snow_cover(h, normal_y);
        let m = weights[BiomeKind::Forest.index()] * 0.78
            + weights[BiomeKind::Grassland.index()] * 0.48
            + weights[BiomeKind::Desert.index()] * 0.10
            + weights[BiomeKind::Coast.index()] * 0.75
            + weights[BiomeKind::RiverBed.index()] * 0.92
            + weights[BiomeKind::ProvingGround.index()] * 0.25
            + weights[BiomeKind::Oasis.index()] * 0.88
            + weights[BiomeKind::Mountains.index()] * 0.35;
        let moisture = (m + (water_depth * 0.12).min(0.25)).clamp(0.0, 1.0);
        let surface = map_surface(&weights, dominant, road_blend, snow, normal_y);
        let _ = (x, z);
        BiomeSample { dominant, surface, weights, road_blend, dirt_track_blend, water_depth, water_surface_y, moisture, snow }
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

/// Erosion mask: strongest on Mountain and Forest hills, lighter on Grassland/Desert, and zero inside
/// the Proving Ground, oasis bank, compound apron, lake basin and coast sea floor.
fn erosion_mask(x: f64, z: f64, lake_d: f64, oasis_d: f64, weights: &[f32; 8]) -> f32 {
    let mut m = weights[BiomeKind::Mountains.index()] * 1.0
        + weights[BiomeKind::Forest.index()] * 1.0
        + weights[BiomeKind::Grassland.index()] * 0.40
        + weights[BiomeKind::Desert.index()] * 0.12;
    let pg_d = rect_distance(x, z, 0.0, 850.0, 500.0, 250.0);
    m *= smoothstep64(140.0, 300.0, pg_d) as f32;
    if oasis_d < OASIS_BANK_RADIUS + 120.0 {
        m *= smoothstep64(OASIS_BANK_RADIUS, OASIS_BANK_RADIUS + 120.0, oasis_d) as f32;
    }
    let cd = compound_distance(x, z);
    if cd < COMPOUND_RADIUS + 180.0 {
        m *= smoothstep64(COMPOUND_RADIUS + 90.0, COMPOUND_RADIUS + 180.0, cd) as f32;
    }
    if lake_d < LAKE_RADIUS + 80.0 {
        m *= smoothstep64(LAKE_RADIUS, LAKE_RADIUS + 80.0, lake_d) as f32;
    }
    m *= (1.0 - smoothstep64(1900.0, 2050.0, z)) as f32;
    m.clamp(0.0, 1.0)
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() < 1e-12 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn smoothstep64(edge0: f64, edge1: f64, x: f64) -> f64 {
    if (edge1 - edge0).abs() < 1e-12 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn carve_lake(h: f32, lake_d: f64) -> f32 {
    const BLEND: f64 = 80.0;
    if lake_d < LAKE_RADIUS {
        let t = (lake_d / LAKE_RADIUS) as f32;
        let depth = 3.6 * (1.0 - t * t) + 0.12;
        let bed = LAKE_SURFACE_Y - depth;
        h.min(bed)
    } else if lake_d < LAKE_RADIUS + BLEND {
        let t = ((lake_d - LAKE_RADIUS) / BLEND) as f32;
        let s = t * t * (3.0 - 2.0 * t);
        let edge = LAKE_SURFACE_Y - 0.12;
        edge + (h - edge) * s
    } else {
        h
    }
}

fn carve_river(h: f32, river: &RiverSample) -> f32 {
    const BLEND: f64 = 50.0;
    let w = river.half_width;
    if river.dist >= w + BLEND {
        return h;
    }
    let wy = river.water_y;
    if river.dist < w {
        let t = (river.dist / w) as f32;
        let depth = 2.4 * (1.0 - t * t);
        let bed = wy - depth;
        h.min(bed)
    } else {
        let t = ((river.dist - w) / BLEND) as f32;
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
