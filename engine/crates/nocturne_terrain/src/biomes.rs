//! Biome kinds, water/river geometry helpers and surface descriptors.
//!
//! The test-ground layout numbers live here as public constants for tools/tests; the actual terrain shape is
//! data in [`crate::blueprint::TerrainBlueprint`].

use nocturne_core::SurfaceKind;

use crate::blueprint::RiverSpec;
use crate::coords::WorldPos;

/// Half extent of the square map in metres (map spans `[-2560, 2560]` on X and Z).
pub const MAP_HALF_EXTENT: f64 = 2560.0;
/// Map side length in metres.
pub const MAP_SIZE: f64 = 5120.0;
/// Default tile side length in metres.
pub const TILE_SIZE: f64 = 128.0;
/// Number of tiles along each map axis (`40 x 40`).
pub const TILES_PER_SIDE: i32 = 40;
/// Sea level height in metres.
pub const SEA_LEVEL: f32 = 0.0;
/// Flat proving-ground pad height in metres.
pub const PROVING_GROUND_HEIGHT: f32 = 20.0;
/// Lake basin centre (x, z).
pub const LAKE_CENTER: (f64, f64) = (-100.0, -150.0);
/// Lake water radius in metres.
pub const LAKE_RADIUS: f64 = 220.0;
/// Lake water surface height in metres.
pub const LAKE_SURFACE_Y: f32 = 22.0;
/// Oasis pond centre (x, z).
pub const OASIS_CENTER: (f64, f64) = (1600.0, -100.0);
/// Oasis pond radius in metres.
pub const OASIS_POND_RADIUS: f64 = 60.0;
/// Oasis pond water surface height in metres.
pub const OASIS_SURFACE_Y: f32 = 14.0;
/// Oasis depression blend radius in metres.
pub const OASIS_BANK_RADIUS: f64 = 220.0;
/// Flat compound apron centre (x, z) for Kestrel Range.
pub const COMPOUND_CENTER: (f64, f64) = (1200.0, 300.0);
/// Flat compound apron radius in metres.
pub const COMPOUND_RADIUS: f64 = 140.0;
/// Low snow-line elevation in metres.
pub const SNOW_LINE_LOW: f32 = 150.0;
/// Full snow-line elevation in metres.
pub const SNOW_LINE_HIGH: f32 = 185.0;

/// The eight test-ground sections.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum BiomeKind {
    #[default]
    Mountains = 0,
    Forest = 1,
    Desert = 2,
    Grassland = 3,
    Coast = 4,
    RiverBed = 5,
    ProvingGround = 6,
    Oasis = 7,
}

impl BiomeKind {
    pub const COUNT: usize = 8;
    pub const ALL: [BiomeKind; 8] = [
        BiomeKind::Mountains,
        BiomeKind::Forest,
        BiomeKind::Desert,
        BiomeKind::Grassland,
        BiomeKind::Coast,
        BiomeKind::RiverBed,
        BiomeKind::ProvingGround,
        BiomeKind::Oasis,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    /// Base vertex-colour tint (grounded linear RGB albedo) for splat/vertex-coloured rendering.
    /// The renderer multiplies these in linear light, so values stay in a realistic ground range
    /// rather than bright sRGB-looking plastic.
    pub fn tint(self) -> [f32; 3] {
        match self {
            BiomeKind::Mountains => [0.18, 0.17, 0.16],
            BiomeKind::Forest => [0.068, 0.100, 0.042],
            BiomeKind::Desert => [0.42, 0.31, 0.18],
            BiomeKind::Grassland => [0.115, 0.175, 0.062],
            BiomeKind::Coast => [0.36, 0.31, 0.21],
            BiomeKind::RiverBed => [0.13, 0.11, 0.08],
            BiomeKind::ProvingGround => [0.22, 0.22, 0.21],
            BiomeKind::Oasis => [0.12, 0.20, 0.07],
        }
    }

    /// Default surface kind for this biome when no profile overrides it.
    pub fn default_surface(self) -> SurfaceKind {
        match self {
            BiomeKind::Mountains => SurfaceKind::Rock,
            BiomeKind::ProvingGround => SurfaceKind::Concrete,
            _ => SurfaceKind::Sand,
        }
    }
}

/// A water plane the terrain is carved around (sea/coast, lake, oasis pond, river patches).
///
/// Exposed so renderers and scenes can place matching water volumes without hardcoding the
/// test-ground layout constants.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainWaterBody {
    /// World-space centre of the water plane (XZ centre, Y = water surface height).
    pub center_world: WorldPos,
    /// Half extents on world X and Z in metres.
    pub half_extent: [f32; 2],
    /// Water surface height in metres.
    pub surface_y: f32,
    /// Maximum water depth below `surface_y` in metres.
    pub depth: f32,
}

/// Blended biome and surface properties at one world point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BiomeSample {
    pub dominant: BiomeKind,
    pub surface: SurfaceKind,
    /// Smooth blend weights indexed by `BiomeKind::index()`, non-negative and summing to 1.
    pub weights: [f32; 8],
    /// 0..=1 paved-road coverage (`1.0` on the paved surface).
    pub road_blend: f32,
    /// 0..=1 dirt-track coverage.
    pub dirt_track_blend: f32,
    /// Metres of water above the terrain surface (`0.0` when dry).
    pub water_depth: f32,
    /// Water surface height when `water_depth > 0.0`.
    pub water_surface_y: Option<f32>,
    /// 0..=1 ground moisture.
    pub moisture: f32,
    /// 0..=1 snow cover.
    pub snow: f32,
}

impl Default for BiomeSample {
    fn default() -> Self {
        let mut weights = [0.0; 8];
        weights[BiomeKind::Forest.index()] = 1.0;
        Self {
            dominant: BiomeKind::Forest,
            surface: SurfaceKind::Sand,
            weights,
            road_blend: 0.0,
            dirt_track_blend: 0.0,
            water_depth: 0.0,
            water_surface_y: None,
            moisture: 0.0,
            snow: 0.0,
        }
    }
}

#[inline]
pub(crate) fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() < 1e-12 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
pub(crate) fn smoothstep64(edge0: f64, edge1: f64, x: f64) -> f64 {
    if (edge1 - edge0).abs() < 1e-12 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
pub(crate) fn rect_distance(x: f64, z: f64, cx: f64, cz: f64, half_x: f64, half_z: f64) -> f64 {
    let dx = (x - cx).abs() - half_x;
    let dz = (z - cz).abs() - half_z;
    let ox = dx.max(0.0);
    let oz = dz.max(0.0);
    (ox * ox + oz * oz).sqrt()
}

/// Terrain part of a river sample: nearest centre-line distance, water surface height and channel width.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RiverSample {
    pub dist: f64,
    pub water_y: f32,
    pub half_width: f64,
    pub channel_depth: f32,
}

/// Downhill river centre-line with water surface heights and a coarse spatial index for fast nearest queries.
#[derive(Clone, Debug)]
pub(crate) struct RiverCourse {
    points: Vec<(f64, f64, f32)>,
    half_width: f64,
    channel_depth: f32,
    seg_min_x: Vec<f64>,
    seg_min_z: Vec<f64>,
    seg_max_x: Vec<f64>,
    seg_max_z: Vec<f64>,
    cells: Vec<Vec<u32>>,
    grid_min: f64,
    grid_cells: i32,
}

impl RiverCourse {
    const INFLUENCE: f64 = 450.0;
    const CELL: f64 = 64.0;

    /// Build a sampled river course from a blueprint river spec.
    pub fn from_spec(spec: &RiverSpec, map_half_extent: f64) -> Self {
        let control: Vec<(f64, f64, f32)> = spec
            .control_points
            .iter()
            .filter(|p| p.iter().all(|v| v.is_finite()))
            .map(|p| (p[0], p[1], p[2] as f32))
            .collect();
        let half_width = spec.half_width.max(0.1) as f64;
        let channel_depth = spec.channel_depth.max(0.0);
        let subdiv = 8usize;
        let mut points = Vec::new();
        if control.len() == 1 {
            points.push(control[0]);
        } else if control.len() >= 2 {
            let n = control.len();
            for i in 0..n - 1 {
                let p0 = control[i.saturating_sub(1)];
                let p1 = control[i];
                let p2 = control[i + 1];
                let p3 = control[(i + 2).min(n - 1)];
                for s in 0..subdiv {
                    let t = s as f64 / subdiv as f64;
                    let x = catmull_rom(p0.0, p1.0, p2.0, p3.0, t);
                    let z = catmull_rom(p0.1, p1.1, p2.1, p3.1, t);
                    // Linear water surface interpolation per span keeps the profile monotonic (no overshoot).
                    let y = p1.2 + (p2.2 - p1.2) * t as f32;
                    points.push((x, z, y));
                }
            }
            let last = control[n - 1];
            points.push((last.0, last.1, last.2));
        }

        let seg_count = points.len().saturating_sub(1);
        let mut seg_min_x = Vec::with_capacity(seg_count);
        let mut seg_min_z = Vec::with_capacity(seg_count);
        let mut seg_max_x = Vec::with_capacity(seg_count);
        let mut seg_max_z = Vec::with_capacity(seg_count);
        let half = map_half_extent.max(1.0);
        let grid_min = -half;
        let grid_cells = ((half * 2.0) / Self::CELL).ceil().max(1.0) as i32;
        let mut cells = vec![Vec::new(); (grid_cells * grid_cells) as usize];
        for i in 0..seg_count {
            let (ax, az, _) = points[i];
            let (bx, bz, _) = points[i + 1];
            let min_x = ax.min(bx) - Self::INFLUENCE;
            let max_x = ax.max(bx) + Self::INFLUENCE;
            let min_z = az.min(bz) - Self::INFLUENCE;
            let max_z = az.max(bz) + Self::INFLUENCE;
            seg_min_x.push(min_x);
            seg_min_z.push(min_z);
            seg_max_x.push(max_x);
            seg_max_z.push(max_z);
            let cx0 = (((min_x - grid_min) / Self::CELL).floor() as i32).clamp(0, grid_cells - 1);
            let cx1 = (((max_x - grid_min) / Self::CELL).floor() as i32).clamp(0, grid_cells - 1);
            let cz0 = (((min_z - grid_min) / Self::CELL).floor() as i32).clamp(0, grid_cells - 1);
            let cz1 = (((max_z - grid_min) / Self::CELL).floor() as i32).clamp(0, grid_cells - 1);
            for cz in cz0..=cz1 {
                for cx in cx0..=cx1 {
                    cells[(cz * grid_cells + cx) as usize].push(i as u32);
                }
            }
        }
        Self {
            points,
            half_width,
            channel_depth,
            seg_min_x,
            seg_min_z,
            seg_max_x,
            seg_max_z,
            cells,
            grid_min,
            grid_cells,
        }
    }

    pub fn query(&self, x: f64, z: f64) -> RiverSample {
        let empty = RiverSample {
            dist: f64::INFINITY,
            water_y: 0.0,
            half_width: self.half_width,
            channel_depth: self.channel_depth,
        };
        if self.points.len() < 2 {
            return empty;
        }
        let cell = ((x - self.grid_min) / Self::CELL).floor() as i32;
        let cz = ((z - self.grid_min) / Self::CELL).floor() as i32;
        let inside = cell >= 0 && cz >= 0 && cell < self.grid_cells && cz < self.grid_cells;
        let mut best_dist2 = f64::INFINITY;
        let mut best_y = 0.0f32;
        let mut consider = |i: usize| {
            if x < self.seg_min_x[i] || x > self.seg_max_x[i] || z < self.seg_min_z[i] || z > self.seg_max_z[i] {
                return;
            }
            let (ax, az, ay) = self.points[i];
            let (bx, bz, by) = self.points[i + 1];
            let dx = bx - ax;
            let dz = bz - az;
            let len2 = dx * dx + dz * dz;
            let t = if len2 > 1e-12 { (((x - ax) * dx + (z - az) * dz) / len2).clamp(0.0, 1.0) } else { 0.0 };
            let px = ax + dx * t;
            let pz = az + dz * t;
            let d2 = (x - px) * (x - px) + (z - pz) * (z - pz);
            if d2 < best_dist2 {
                best_dist2 = d2;
                best_y = ay + (by - ay) * t as f32;
            }
        };
        if inside {
            for &i in &self.cells[(cz * self.grid_cells + cell) as usize] {
                consider(i as usize);
            }
        } else {
            for i in 0..self.points.len() - 1 {
                consider(i);
            }
        }
        if best_dist2.is_finite() {
            RiverSample {
                dist: best_dist2.sqrt(),
                water_y: best_y,
                half_width: self.half_width,
                channel_depth: self.channel_depth,
            }
        } else {
            empty
        }
    }

    /// Sampled points (x, z, water_y) along the river, exposed for tests and tools.
    pub fn points(&self) -> &[(f64, f64, f32)] {
        &self.points
    }
}

#[inline]
fn catmull_rom(p0: f64, p1: f64, p2: f64, p3: f64, t: f64) -> f64 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * p1) + (-p0 + p2) * t + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2 + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

/// Smooth biome weights across the whole map for the default test ground blueprint.
pub fn biome_weights(x: f64, z: f64) -> [f32; 8] {
    use std::sync::OnceLock;
    static TEST_GROUND: OnceLock<crate::field::WorldTerrain> = OnceLock::new();
    let terrain = TEST_GROUND.get_or_init(|| {
        crate::field::WorldTerrain::new(crate::field::TerrainConfig { enable_erosion: false, ..Default::default() })
    });
    terrain.sample_biome(x, z).weights
}

/// Snow fraction from elevation and surface normal-Y (cliffs keep less snow).
pub(crate) fn snow_cover(height: f32, normal_y: f32, snowline_low: f32, snowline_high: f32) -> f32 {
    let elev = smoothstep(snowline_low, snowline_high, height);
    let slope_factor = 0.45 + 0.55 * smoothstep(0.30, 0.62, normal_y);
    (elev * slope_factor).clamp(0.0, 1.0)
}
