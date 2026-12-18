//! Live dynamic GPU-streamed 5 x 5 km terrain scene (`--scene terrain`, docs/wave5/W5-3c-terrain-gpu-streaming.md).
//!
//! Two Blueprint Bin guides shape this: `terrain-lod--reanschwarzer1-somniumengine` (nested LOD rings around the
//! viewer; cache pages in fixed slots and only replace the strips exposed by movement rather than rebuilding the
//! stack) and `planet-terrain--hoimar-planet-generator` (replace a visible patch only when its ready replacement
//! arrives, never show a half-built one; a generation/eviction step drops stale work). The CPU streamer builds tile
//! meshes on worker threads, `GpuTerrainPool` swaps them into fixed vertex/index slots with `Renderer::update_mesh`,
//! and every tile is drawn camera-relatively against `OriginShifter` (256 m snaps, 512 m threshold).

use crate::cli::Cli;
use crate::modes::bench::{Recorder, WARMUP_FRAMES};
use crate::testscene::textures;
use glam::{Mat4, Vec2, Vec3};
use nocturne_asset::{build_lods, load_glb_file, model_bounds, LodSettings};
use nocturne_core::time::FixedStep;
use nocturne_core::{Aabb, TextureData, TextureKind};
use nocturne_foliage::{
    scatter_tile, test_ground_foliage, FoliageBlueprint, FoliageCache, FoliageClass, GrassSample,
    SpeciesId,
};
use nocturne_procgen::arch::{
    build_cobble_strip, build_cottage, build_lantern_post, build_stone_well, CottageSpec,
};
use nocturne_procgen::meshkit::prims;
use nocturne_procgen::noise::{pfbm2xy, pworley2xy};
use nocturne_render::nocturne_trace::probes::ProbeLamp;
use nocturne_render::*;
use nocturne_terrain::{
    OriginShifter, StreamConfig, StreamStats, TerrainConfig, TerrainStreamer, TileCoord, WorldPos,
    WorldTerrain, MAX_LOD,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

// The environment controller lives in the foundation crate `nocturne_world`, which this lab binary does not
// declare as a Cargo dependency; include the pure-CPU module directly so `--season` wires through the real
// EnvironmentController without touching the workspace manifest.
#[path = "../../../crates/nocturne_world/src/environment.rs"]
#[allow(dead_code)]
mod environment_controller;
use environment_controller::EnvironmentController;

const GRASS_RADIUS_M: f32 = 44.0;
// Dual-ring toroidal grass (W5-9i): Ring 0 near plush carpet is ~224^2 anchors x 6 blades over ~30 m,
// Ring 1 mid/far rolling carpet is ~224^2 anchors x 4 blades over 88 m. 160 m span guarantees Ring 1's
// 60.7 m forward reach always stays inside the grass patch.
const GRASS_GRID_N: u32 = 288;
const GRASS_MAP_SIZE: u32 = 128;
const GRASS_SPAN_M: f32 = 160.0;
const GRASS_REBUILD_DIST_M: f64 = 14.0;
/// Blades drawn per anchor on Ring 0 (Ring 1 draws 4).
const GRASS_BLADES_PER_ANCHOR: u32 = 6;

/// Near ring anchor count per axis matching `GrassPass::ensure_anchors`.
fn grass_near_grid_n(grid_n: u32) -> u32 {
    ((grid_n.clamp(32, 320) as f32 * 0.78) as u32).clamp(32, 232)
}

/// Total grass blades drawn across Ring 0 (6/anchor) and Ring 1 (4/anchor).
fn grass_total_blades() -> u32 {
    let near_n = grass_near_grid_n(GRASS_GRID_N);
    let far_n = near_n;
    near_n * near_n * GRASS_BLADES_PER_ANCHOR + far_n * far_n * 4
}

/// Total persistent anchors across Ring 0 and Ring 1.
fn grass_total_anchors() -> u32 {
    let near_n = grass_near_grid_n(GRASS_GRID_N);
    near_n * near_n * 2
}

/// Render settings for the multi-biome terrain scenes: starts from the quality preset but disables Kestrel's
/// desert-compound dust overlay and dirt skirt (which otherwise paint beige stripes across green hills).
pub fn terrain_render_settings(preset: QualityPreset) -> RenderSettings {
    let mut settings = RenderSettings::preset(preset);
    settings.material.dust = 0.0;
    settings.material.skirt = 0.0;
    settings
}

/// One named camera shot. `eye_xz`/`target_xz` are world metres; the heights are evaluated against
/// `WorldTerrain::sample_height` each time so a camera never starts underground.
pub struct TerrainView {
    pub name: &'static str,
    pub eye_xz: (f64, f64),
    pub eye_dy: f32,
    pub target_xz: (f64, f64),
    pub target_dy: f32,
    pub fov_deg: f32,
}

pub const VIEWS: &[TerrainView] = &[
    TerrainView {
        name: "mountains",
        eye_xz: (-950.0, -950.0),
        eye_dy: 70.0,
        target_xz: (-1650.0, -1650.0),
        target_dy: 40.0,
        fov_deg: 66.0,
    },
    TerrainView {
        name: "forest",
        eye_xz: (350.0, -250.0),
        eye_dy: 32.0,
        target_xz: (-350.0, -850.0),
        target_dy: 10.0,
        fov_deg: 62.0,
    },
    TerrainView {
        name: "river_lake",
        eye_xz: (-520.0, -450.0),
        eye_dy: 85.0,
        target_xz: (100.0, -30.0),
        target_dy: 8.0,
        fov_deg: 65.0,
    },
    TerrainView {
        name: "coast",
        eye_xz: (0.0, 1890.0),
        eye_dy: 22.0,
        target_xz: (0.0, 2500.0),
        target_dy: 22.0,
        fov_deg: 64.0,
    },
    TerrainView {
        name: "desert_oasis",
        eye_xz: (1960.0, 360.0),
        eye_dy: 75.0,
        target_xz: (1410.0, 20.0),
        target_dy: 10.0,
        fov_deg: 64.0,
    },
    TerrainView {
        name: "grassland",
        eye_xz: (-1420.0, 260.0),
        eye_dy: 45.0,
        target_xz: (-700.0, 520.0),
        target_dy: 10.0,
        fov_deg: 63.0,
    },
    TerrainView {
        name: "proving_ground",
        eye_xz: (-400.0, 660.0),
        eye_dy: 35.0,
        target_xz: (300.0, 855.0),
        target_dy: 5.0,
        fov_deg: 62.0,
    },
    TerrainView {
        name: "overview",
        eye_xz: (100.0, 1450.0),
        eye_dy: 630.0,
        target_xz: (0.0, -300.0),
        target_dy: 5.0,
        fov_deg: 66.0,
    },
    TerrainView {
        name: "forest_floor",
        // Heart of a lush oak, beech & birch grove (Forest weight 1.0): the lens stands on a dense low
        // woodland grass carpet with overlapping sword fern beds, mossy fallen timber, craggy foreground
        // Poly Haven boulders, and broadleaf trunks framing both sides toward the misty forest depth.
        eye_xz: (80.7, -802.0),
        eye_dy: 2.2,
        target_xz: (45.7, -787.0),
        target_dy: 3.0,
        fov_deg: 68.0,
    },
    TerrainView {
        name: "grassland_low",
        // Open rolling meadow clearing: nearest tree is ~87 m away so the lens looks across lush
        // arching wild grass tussocks toward distant solitary meadow oaks and the NW mountains.
        eye_xz: (-1500.0, 900.0),
        eye_dy: 2.2,
        target_xz: (-1830.0, 525.0),
        target_dy: 8.0,
        fov_deg: 66.0,
    },
    TerrainView {
        name: "desert_close",
        eye_xz: (1900.0, 180.0),
        eye_dy: 3.5,
        target_xz: (1640.0, -70.0),
        target_dy: 2.0,
        fov_deg: 64.0,
    },
    TerrainView {
        name: "mountain_pines",
        eye_xz: (-1250.0, -1250.0),
        eye_dy: 6.0,
        target_xz: (-1750.0, -1750.0),
        target_dy: 35.0,
        fov_deg: 66.0,
    },
    TerrainView {
        name: "village_exterior",
        eye_xz: (-808.0, 208.0),
        eye_dy: 6.8,
        target_xz: (-783.0, 185.0),
        target_dy: 2.2,
        fov_deg: 62.0,
    },
    TerrainView {
        name: "village_lane",
        eye_xz: (-804.0, 203.0),
        eye_dy: 1.75,
        target_xz: (-782.0, 187.0),
        target_dy: 1.8,
        fov_deg: 66.0,
    },
    TerrainView {
        name: "cottage_interior",
        // Static entry stays above ground at Cottage A's footprint centre; select_view overrides it with the exact
        // room-interior camera computed from the placed cottage transform.
        eye_xz: (-781.0, 178.7),
        eye_dy: 2.0,
        target_xz: (-783.5, 176.0),
        target_dy: 1.5,
        fov_deg: 72.0,
    },
    TerrainView {
        name: "forest_canopy",
        eye_xz: (-748.0, 146.0),
        eye_dy: 1.65,
        target_xz: (-778.0, 174.0),
        target_dy: 2.0,
        fov_deg: 68.0,
    },
    // ---- Wave 6 W6-4 weather & ground-track showcase shots ----
    TerrainView {
        name: "rain_village_day",
        eye_xz: (-801.0, 204.0),
        eye_dy: 2.05,
        target_xz: (-784.0, 185.5),
        target_dy: 1.15,
        fov_deg: 64.0,
    },
    TerrainView {
        name: "storm_village_night",
        eye_xz: (-797.0, 199.0),
        eye_dy: 1.80,
        target_xz: (-783.0, 188.0),
        target_dy: 1.35,
        fov_deg: 64.0,
    },
    TerrainView {
        name: "storm_cottage_interior",
        // select_view overrides this with the exact room-interior camera computed from Cottage A.
        eye_xz: (-781.0, 178.7),
        eye_dy: 2.0,
        target_xz: (-783.5, 176.0),
        target_dy: 1.5,
        fov_deg: 72.0,
    },
    TerrainView {
        name: "snow_village_day",
        eye_xz: (-807.0, 215.0),
        eye_dy: 7.2,
        target_xz: (-785.0, 187.0),
        target_dy: 2.6,
        fov_deg: 62.0,
    },
    TerrainView {
        name: "tracks_closeup",
        eye_xz: (-792.2, 200.2),
        eye_dy: 1.05,
        target_xz: (-795.1, 197.3),
        target_dy: 0.05,
        fov_deg: 54.0,
    },
    // ---- Wave 6 W6-4b unified environment & AAA weather showcase shots ----
    TerrainView {
        name: "blizzard_village_day",
        eye_xz: (-807.0, 215.0),
        eye_dy: 7.2,
        target_xz: (-785.0, 187.0),
        target_dy: 2.6,
        fov_deg: 62.0,
    },
    TerrainView {
        name: "autumn_golden_hour",
        eye_xz: (-801.0, 204.0),
        eye_dy: 2.05,
        target_xz: (-784.0, 185.5),
        target_dy: 1.15,
        fov_deg: 64.0,
    },
];

impl TerrainView {
    /// Evaluate the eye/target heights from the terrain so the shot stays above ground.
    pub fn camera(&self, terrain: &WorldTerrain) -> Camera {
        let eye_h = terrain.sample_height(self.eye_xz.0, self.eye_xz.1);
        let target_h = terrain.sample_height(self.target_xz.0, self.target_xz.1);
        let eye = Vec3::new(
            self.eye_xz.0 as f32,
            eye_h + self.eye_dy,
            self.eye_xz.1 as f32,
        );
        let target = Vec3::new(
            self.target_xz.0 as f32,
            target_h + self.target_dy,
            self.target_xz.1 as f32,
        );
        Camera::look_at(eye, target, self.fov_deg.to_radians())
    }
}

/// The marker/field for `--scene terrain`; `--scene test|level|water` are untouched.
pub fn is_terrain_scene(cli: &Cli) -> bool {
    cli.scene_terrain
}

pub fn list_views() -> Result<(), String> {
    for v in VIEWS {
        println!("{}", v.name);
    }
    Ok(())
}

/// Streaming budget used by both captures (pre-warmed) and the live bench (2 uploads per frame).
/// Always keep `..Default::default()` so fields added by terrain hardening keep their defaults.
pub fn stream_config() -> StreamConfig {
    StreamConfig {
        lod_distances: [220.0, 480.0, 950.0, 1750.0, 3800.0],
        unload_distance: 4200.0,
        max_uploads_per_frame: 2,
        max_cached_tiles: 1700,
        ..Default::default()
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ActiveTile {
    pub mesh: MeshId,
    pub lod: u8,
    pub origin: WorldPos,
}

struct AssetPart {
    mesh: MeshId,
    material: MaterialId,
    local: Mat4,
    has_wind: bool,
}

struct LoadedAsset {
    parts: Vec<AssetPart>,
}

#[derive(Clone, Copy)]
struct SpeciesAsset {
    asset: usize,
    impostor: Option<ImpostorId>,
}

/// Fixed-capacity GPU tile pool: one free-list per LOD, in-place mesh updates, camera-relative transforms.
/// Slot bookkeeping is the engine's generic `nocturne_render::DynamicMeshPool`; this struct adds terrain
/// streaming, origin shifting and instance rebuilding on top of it.
pub struct GpuTerrainPool {
    pub terrain: Arc<WorldTerrain>,
    pub streamer: TerrainStreamer,
    pub shifter: OriginShifter,
    pub active: HashMap<TileCoord, ActiveTile>,
    mesh_pool: DynamicMeshPool,
    pub total_evictions: u64,
    pub origin_shifts: u64,
    prev_origin: WorldPos,
}

impl GpuTerrainPool {
    pub fn new(terrain: Arc<WorldTerrain>, config: StreamConfig, initial_focus: WorldPos) -> Self {
        let streamer = TerrainStreamer::new(terrain.clone(), config);
        let shifter = OriginShifter::from_camera(initial_focus, 256.0, 512.0);
        Self {
            terrain,
            streamer,
            prev_origin: shifter.origin(),
            shifter,
            active: HashMap::new(),
            mesh_pool: DynamicMeshPool::new((MAX_LOD as usize) + 1),
            total_evictions: 0,
            origin_shifts: 0,
        }
    }

    pub fn mesh_stats(&self) -> DynamicMeshPoolStats {
        self.mesh_pool.stats()
    }

    /// Advance the streamer one step and apply unloads/ready tiles to the GPU pool.
    pub fn step(&mut self, renderer: &mut Renderer, focus: WorldPos) -> StreamStats {
        let step = self.streamer.update(focus);
        for coord in &step.unloaded {
            if let Some(old) = self.active.remove(coord) {
                self.mesh_pool
                    .release((old.lod as usize).min(MAX_LOD as usize), old.mesh);
                self.total_evictions += 1;
            }
        }
        for tile in &step.ready_tiles {
            let lod = tile.lod.min(MAX_LOD);
            let existing = self
                .active
                .get(&tile.coord)
                .map(|old| (old.mesh, old.lod.min(MAX_LOD) as usize));
            match self
                .mesh_pool
                .acquire_or_update(renderer, lod as usize, existing, &tile.mesh)
            {
                Ok(mesh) => {
                    self.active.insert(
                        tile.coord,
                        ActiveTile {
                            mesh,
                            lod,
                            origin: tile.origin,
                        },
                    );
                }
                Err(e) => {
                    eprintln!(
                        "[terrain] mesh pool update failed for tile {:?} LOD {lod}: {e}",
                        tile.coord
                    );
                }
            }
        }
        step.stats
    }

    pub fn active_len(&self) -> usize {
        self.active.len()
    }

    /// Update the floating render origin and rebuild one camera-relative instance per active tile.
    /// Returns true when the origin snapped this frame (caller must reset history for TAA and shadows).
    pub fn rebuild_instances(
        &mut self,
        focus: WorldPos,
        material: MaterialId,
        instances: &mut Vec<MeshInstance>,
    ) -> bool {
        let shifted = self.shifter.update(WorldPos::new(focus.x, 0.0, focus.z));
        if shifted {
            self.origin_shifts += 1;
        }
        let origin = self.shifter.origin();
        let prev_origin = self.prev_origin;
        instances.clear();
        let mut coords: Vec<TileCoord> = self.active.keys().copied().collect();
        coords.sort_unstable();
        for coord in coords {
            let t = self.active[&coord];
            let rel = t.origin.relative_to(origin);
            let transform = Mat4::from_translation(rel);
            // On an origin-snap frame previous and current transforms coincide so TAA velocity does not smear.
            let prev_transform = if shifted {
                transform
            } else {
                Mat4::from_translation(t.origin.relative_to(prev_origin))
            };
            let mut inst = MeshInstance::new(t.mesh, material, transform);
            inst.prev_transform = prev_transform;
            // Every terrain tile casts shadows so LOD rings never show an artificial shadow boundary.
            inst.flags = InstanceFlags::CAST_SHADOW;
            instances.push(inst);
        }
        self.prev_origin = origin;
        shifted
    }
}

/// Tileable 512 x 512 triplanar rock/soil PBR material for the terrain.
///
/// Built only from periodic noise (`pfbm2xy` / `pworley2xy`), so every octave wraps exactly across the tile seam:
/// darker, richer micro-grain albedo (linear 0.82..0.98 with stronger fine contrast) keeps the vertex biome colours
/// true while any soil glimpse beneath the grass reads as rich dark earth/turf, the multi-frequency normal gives
/// crisp grazing-light relief, and ORM carries subtle micro-AO and varied roughness with zero metal.
fn terrain_pbr_texture(size: u32) -> textures::PbrSet {
    let n = size.max(4) as usize;
    let nf = n as f32;
    let mut heights = vec![0.0f32; n * n];
    let mut pebble = vec![0.0f32; n * n];
    let mut fine_grit = vec![0.0f32; n * n];
    for y in 0..n {
        for x in 0..n {
            let (u, v) = ((x as f32 + 0.5) / nf, (y as f32 + 0.5) / nf);
            // Tileable periodic fBm in lattice units: x in [0, period). Coarse soil roll, medium gravel and fine grit.
            let broad = pfbm2xy(u * 6.0, v * 6.0, 6, 6, 0x7E44_41A1, 4, 0.55);
            let mid = pfbm2xy(u * 24.0, v * 24.0, 24, 24, 0x51D3_9C27, 3, 0.5);
            let fine = pfbm2xy(u * 96.0, v * 96.0, 96, 96, 0x2B8F_0D13, 2, 0.5);
            let (f1a, f2a, _) = pworley2xy(u * 32.0, v * 32.0, 32, 32, 0x91C6_5E77);
            let (f1b, _, _) = pworley2xy(u * 64.0, v * 64.0, 64, 64, 0x4AF2_18B9);
            // Ridged Worley edges read as small embedded stones; F1 spots add fine grit.
            let stone = (1.0 - (f2a - f1a).clamp(0.0, 1.0)).powi(2);
            let grit = 1.0 - f1b.clamp(0.0, 1.0);
            // Broad roll stays subtle and only feeds normal/roughness relief, never albedo.
            let base = 0.5 + 0.5 * (broad * 0.18 + mid * 0.34 + fine * 0.30);
            heights[y * n + x] = (base * 0.66 + stone * 0.24 + grit * 0.10).clamp(0.0, 1.0);
            pebble[y * n + x] = (stone * 0.65 + grit * 0.35).clamp(0.0, 1.0);
            // Albedo uses only high-frequency isotropic grit (no broad/mid wave) so it cannot stripe at distance.
            let fine01 = (0.5 + 0.5 * fine).clamp(0.0, 1.0);
            fine_grit[y * n + x] = (0.55 * fine01 + 0.45 * pebble[y * n + x]).clamp(0.0, 1.0);
        }
    }
    let at = |x: i32, y: i32| {
        heights[(y.rem_euclid(n as i32) as usize) * n + x.rem_euclid(n as i32) as usize]
    };
    let peb = |x: i32, y: i32| {
        pebble[(y.rem_euclid(n as i32) as usize) * n + x.rem_euclid(n as i32) as usize]
    };
    let enc = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    let to_srgb = |c: f32| {
        let c = c.clamp(0.0, 1.0);
        enc(if c <= 0.0031308 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        })
    };
    let mut albedo = TextureData::new(n as u32, n as u32, TextureKind::Srgb);
    let mut normal = TextureData::new(n as u32, n as u32, TextureKind::Linear);
    let mut orm = TextureData::new(n as u32, n as u32, TextureKind::Linear);
    const NORMAL_STRENGTH: f32 = 0.65;
    for y in 0..n as i32 {
        for x in 0..n as i32 {
            let hc = at(x, y);
            let p = peb(x, y);
            let dx = 0.5 * (at(x + 1, y) - at(x - 1, y));
            let dy_up = 0.5 * (at(x, y - 1) - at(x, y + 1));
            // Strengthen the texel gradient into crisp tangent-space relief under grazing sun.
            let slope = dx * NORMAL_STRENGTH * 10.0;
            let slope_up = dy_up * NORMAL_STRENGTH * 10.0;
            let nv = Vec3::new(-slope, -slope_up, 1.0).normalize();
            let grit_c =
                (0.5 + (fine_grit[y as usize * n + x as usize] - 0.5) * 1.15).clamp(0.0, 1.0);
            let g = 0.82 + 0.16 * grit_c;
            albedo.put(
                x as u32,
                y as u32,
                [to_srgb(g * 0.995), to_srgb(g), to_srgb(g * 0.985), 255],
            );
            normal.put(
                x as u32,
                y as u32,
                [
                    enc(nv.x * 0.5 + 0.5),
                    enc(nv.y * 0.5 + 0.5),
                    enc(nv.z * 0.5 + 0.5),
                    255,
                ],
            );
            let ao = 0.80 + 0.20 * (0.45 + 0.55 * hc).clamp(0.0, 1.0);
            let rough = (0.78 + 0.16 * (p * 0.6 + (1.0 - hc) * 0.4)).clamp(0.78, 0.94);
            orm.put(x as u32, y as u32, [enc(ao), enc(rough), 0, enc(hc)]);
        }
    }
    textures::PbrSet {
        albedo,
        normal,
        orm,
    }
}

/// World-space water plane cached at scene start from `WorldTerrain::water_bodies()`.
#[derive(Clone, Copy, Debug)]
struct WaterWorld {
    #[allow(dead_code)]
    level: f32,
    center_x: f64,
    center_z: f64,
    half_extent: Vec2,
    depth: f32,
    #[allow(dead_code)]
    ocean: bool,
    wave_scale: f32,
}

/// Largest bounded (lake/oasis/river) water bodies drawn per frame. The water pass draws its full camera-centred
/// grid for every body, so the scene keeps the major basins and drops the thousands of tiny river micro-patches.
const MAX_BOUNDED_WATER_BODIES: usize = 2;

const HAMLET_CENTER: (f64, f64) = (-784.0, 188.0);
const HAMLET_CLEARING_RADIUS: f64 = 28.0;
const FOREST_CANOPY_CENTER: (f64, f64) = (-748.0, 146.0);
const WELL_LOCAL: (f64, f64) = (0.5, 2.2);
const WELL_RADIUS: f32 = 1.25;
const WELL_YAW: f32 = 0.35;
const LANE_HALF_WIDTH: f32 = 1.55;
const LANE_LOCAL: [(f64, f64); 9] = [
    (-24.0, 18.0),
    (-18.0, 12.0),
    (-12.0, 8.5),
    (-6.0, 7.2),
    (0.0, 6.6),
    (6.0, 4.2),
    (10.5, 0.5),
    (13.0, -4.5),
    (13.5, -9.5),
];

#[derive(Clone, Copy)]
struct CottagePlacement {
    local: (f64, f64),
    yaw: f32,
    spec: CottageSpec,
}

const COTTAGES: [CottagePlacement; 3] = [
    CottagePlacement {
        local: (3.0, -9.3),
        yaw: -0.32,
        spec: CottageSpec {
            width_m: 7.0,
            depth_m: 6.0,
            wall_height_m: 3.1,
            roof_pitch_m: 2.2,
            wall_thickness_m: 0.42,
            door_width_m: 1.35,
            door_height_m: 2.2,
            window_count: 3,
            seed: 101,
        },
    },
    CottagePlacement {
        local: (15.2, -1.0),
        yaw: -1.10,
        spec: CottageSpec {
            width_m: 6.4,
            depth_m: 5.6,
            wall_height_m: 2.95,
            roof_pitch_m: 1.92,
            wall_thickness_m: 0.40,
            door_width_m: 1.22,
            door_height_m: 2.1,
            window_count: 3,
            seed: 102,
        },
    },
    CottagePlacement {
        local: (-12.8, -2.0),
        yaw: -0.45,
        spec: CottageSpec {
            width_m: 6.8,
            depth_m: 5.8,
            wall_height_m: 3.02,
            roof_pitch_m: 2.04,
            wall_thickness_m: 0.40,
            door_width_m: 1.28,
            door_height_m: 2.15,
            window_count: 3,
            seed: 103,
        },
    },
];

fn cottage_center(p: &CottagePlacement) -> (f64, f64) {
    (HAMLET_CENTER.0 + p.local.0, HAMLET_CENTER.1 + p.local.1)
}

fn cottage_base_y(terrain: &WorldTerrain, p: &CottagePlacement) -> f32 {
    let (wx, wz) = cottage_center(p);
    let (s, c) = p.yaw.sin_cos();
    let hx = p.spec.width_m * 0.5 + 0.30;
    let hz = p.spec.depth_m * 0.5 + 0.30;
    let mut max_h = f32::NEG_INFINITY;
    for (sx, sz) in [(hx, hz), (-hx, hz), (hx, -hz), (-hx, -hz)] {
        let rx = wx + (sx * c + sz * s) as f64;
        let rz = wz + (-sx * s + sz * c) as f64;
        max_h = max_h.max(terrain.sample_height(rx, rz));
    }
    max_h + 0.02
}

fn well_world() -> (f64, f64) {
    (
        HAMLET_CENTER.0 + WELL_LOCAL.0,
        HAMLET_CENTER.1 + WELL_LOCAL.1,
    )
}

fn well_base_y(terrain: &WorldTerrain) -> f32 {
    let (wx, wz) = well_world();
    let r = WELL_RADIUS as f64 + 0.35;
    let mut max_h = f32::NEG_INFINITY;
    for k in 0..8 {
        let a = std::f64::consts::TAU * k as f64 / 8.0;
        max_h = max_h.max(terrain.sample_height(wx + a.cos() * r, wz + a.sin() * r));
    }
    max_h + 0.02
}

/// Sample the winding lane at fraction `t` along its polyline: returns local (x, z) and unit tangent (fx, fz).
fn lane_sample(t: f64) -> ((f64, f64), (f64, f64)) {
    let mut lengths = Vec::with_capacity(LANE_LOCAL.len() - 1);
    let mut total = 0.0;
    for w in LANE_LOCAL.windows(2) {
        let l = (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
        lengths.push(l);
        total += l;
    }
    let target = t.clamp(0.0, 1.0) * total;
    let mut acc = 0.0;
    for (i, len) in lengths.iter().enumerate() {
        if target <= acc + *len || i + 1 == lengths.len() {
            let f = ((target - acc) / len.max(1e-9)).clamp(0.0, 1.0);
            let a = LANE_LOCAL[i];
            let b = LANE_LOCAL[i + 1];
            let tx = (b.0 - a.0) / len.max(1e-9);
            let tz = (b.1 - a.1) / len.max(1e-9);
            return ((a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f), (tx, tz));
        }
        acc += *len;
    }
    (LANE_LOCAL[LANE_LOCAL.len() - 1], (0.0, 1.0))
}

fn dist_point_segment_2d(px: f64, pz: f64, a: (f64, f64), b: (f64, f64)) -> f64 {
    let dx = b.0 - a.0;
    let dz = b.1 - a.1;
    let l2 = dx * dx + dz * dz;
    if l2 < 1e-12 {
        return (px - a.0).hypot(pz - a.1);
    }
    let t = (((px - a.0) * dx + (pz - a.1) * dz) / l2).clamp(0.0, 1.0);
    (px - (a.0 + dx * t)).hypot(pz - (a.1 + dz * t))
}

/// True when a world point falls inside a cottage footprint, the cobble lane or the stone well (grass is cleared
/// from these so blades never poke through plank floors or paving).
fn hamlet_grass_excluded(wx: f64, wz: f64) -> bool {
    for p in &COTTAGES {
        let (cx, cz) = cottage_center(p);
        let dx = wx - cx;
        let dz = wz - cz;
        let (s, c) = p.yaw.sin_cos();
        let lx = dx * c as f64 - dz * s as f64;
        let lz = dx * s as f64 + dz * c as f64;
        if lx.abs() < p.spec.width_m as f64 * 0.5 + 0.65
            && lz.abs() < p.spec.depth_m as f64 * 0.5 + 0.65
        {
            return true;
        }
    }
    let lx = wx - HAMLET_CENTER.0;
    let lz = wz - HAMLET_CENTER.1;
    let (wwx, wwz) = well_world();
    if (wx - wwx).hypot(wz - wwz) < WELL_RADIUS as f64 + 1.0 {
        return true;
    }
    for w in LANE_LOCAL.windows(2) {
        if dist_point_segment_2d(lx, lz, w[0], w[1]) < LANE_HALF_WIDTH as f64 + 0.95 {
            return true;
        }
    }
    false
}

/// Indoor/roof exclusion volumes for the three hamlet cottages (inner footprint, floor .. just under eaves)
/// so rain/snow particles and surface wetness/puddles/snow stay 100% dry inside while roofs/exteriors weather.
fn village_shelter_boxes(terrain: &WorldTerrain) -> Vec<Aabb> {
    let mut out = Vec::with_capacity(COTTAGES.len());
    for p in &COTTAGES {
        let (wx, wz) = cottage_center(p);
        let base = cottage_base_y(terrain, p);
        let (s, c) = (p.yaw as f64).sin_cos();
        let hx = (p.spec.width_m * 0.5 - p.spec.wall_thickness_m * 0.85) as f64;
        let hz = (p.spec.depth_m * 0.5 - p.spec.wall_thickness_m * 0.85) as f64;
        // Axis-aligned bounds of the rotated inner footprint.
        let ex = (hx * c.abs() + hz * s.abs()) as f32;
        let ez = (hx * s.abs() + hz * c.abs()) as f32;
        out.push(Aabb::new(
            Vec3::new(wx as f32 - ex, base - 0.6, wz as f32 - ez),
            Vec3::new(wx as f32 + ex, base + p.spec.wall_height_m - 0.05, wz as f32 + ez),
        ));
    }
    out
}

fn hamlet_world_xz(local: (f64, f64)) -> Vec2 {
    Vec2::new((HAMLET_CENTER.0 + local.0) as f32, (HAMLET_CENTER.1 + local.1) as f32)
}

/// Lay wheel ruts (two parallel tracks) or alternating footsteps along a world-space polyline.
fn stamp_along_polyline_local(
    local: &[(f64, f64)],
    spacing: f32,
    wheel: bool,
    radius: f32,
    depth: f32,
    rim: f32,
    out: &mut Vec<GroundTrackStamp>,
) {
    let pts: Vec<Vec2> = local.iter().map(|&p| hamlet_world_xz(p)).collect();
    let mut step = 0u32;
    for w in pts.windows(2) {
        let a = w[0];
        let b = w[1];
        let seg = b - a;
        let len = seg.length();
        if len < 1e-4 {
            continue;
        }
        let dir = seg / len;
        let perp = Vec2::new(-dir.y, dir.x);
        let n = ((len / spacing).floor() as u32).max(1);
        for k in 0..n {
            let t = (k as f32 + 0.5) / n as f32;
            let p = a + seg * t;
            if wheel {
                out.push(GroundTrackStamp::new(p + perp * 0.60, radius, depth, rim, dir));
                out.push(GroundTrackStamp::new(p - perp * 0.60, radius, depth, rim, dir));
            } else {
                let side = if step % 2 == 0 { 1.0 } else { -1.0 };
                out.push(GroundTrackStamp::new(p + perp * (0.155 * side), radius, depth, rim, dir));
                step += 1;
            }
        }
    }
}

/// Deterministic curving cart ruts and footpaths around the village lane and hillside meadow.
fn village_track_stamps() -> Vec<GroundTrackStamp> {
    let mut out = Vec::new();
    // 1. Cart wheel ruts following the village lane approach (tight spacing keeps the troughs continuous).
    stamp_along_polyline_local(&LANE_LOCAL, 0.24, true, 0.22, 0.115, 0.045, &mut out);
    // 2. Curving vehicle track descending the hillside meadow toward the lane/close-up viewpoint.
    let hill_ruts: [(f64, f64); 5] = [(-27.0, 25.0), (-21.0, 18.2), (-16.0, 13.2), (-13.0, 10.8), (-11.2, 9.2)];
    stamp_along_polyline_local(&hill_ruts, 0.22, true, 0.23, 0.120, 0.048, &mut out);
    // 3. Footsteps from the lane toward Cottage A.
    let foot_a: [(f64, f64); 6] = [(-7.0, 7.2), (-5.6, 5.0), (-3.8, 2.4), (-1.6, -1.2), (0.6, -4.8), (1.8, -7.6)];
    stamp_along_polyline_local(&foot_a, 0.52, false, 0.102, 0.062, 0.026, &mut out);
    // 4. Footsteps crossing the hillside cart ruts in the close-up foreground.
    let foot_b: [(f64, f64); 6] = [(-9.4, 13.0), (-9.9, 11.4), (-10.4, 9.8), (-11.2, 8.4), (-12.0, 7.2), (-12.9, 6.2)];
    stamp_along_polyline_local(&foot_b, 0.50, false, 0.115, 0.070, 0.030, &mut out);
    out
}

struct VillagePart {
    mesh: MeshId,
    material: MaterialId,
    world: Mat4,
    casts_shadow: bool,
}

struct VillageGiMesh {
    positions: Vec<[f32; 3]>,
    indices: Vec<u32>,
}

struct VillageGiInstance {
    mesh: usize,
    world: Mat4,
    tag: usize,
}

struct VillageGiLamp {
    pos: Vec3,
    intensity: [f32; 3],
    radius: f32,
}

const GI_TAG_TERRAIN: usize = 0;
const GI_TAG_STONE: usize = 1;
const GI_TAG_PLASTER: usize = 2;
const GI_TAG_TIMBER: usize = 3;
const GI_TAG_ROOF: usize = 4;
const GI_TAG_CANOPY: usize = 5;

struct Village {
    parts: Vec<VillagePart>,
    gi_meshes: Vec<VillageGiMesh>,
    gi_instances: Vec<VillageGiInstance>,
    gi_lamps: Vec<VillageGiLamp>,
    gi_albedo: Vec<[f32; 3]>,
    light_defs: Vec<Light>,
    /// Parallel to `light_defs`: true for dusk-to-dawn exterior street/porch lanterns, false for hearths.
    light_exterior: Vec<bool>,
    interior_camera: Camera,
}

#[allow(clippy::too_many_arguments)]
fn add_render_gi_part(
    renderer: &mut Renderer,
    parts: &mut Vec<VillagePart>,
    gi_meshes: &mut Vec<VillageGiMesh>,
    gi_instances: &mut Vec<VillageGiInstance>,
    mesh: &nocturne_core::MeshData,
    material: MaterialId,
    world: Mat4,
    tag: usize,
    casts_shadow: bool,
) {
    let mesh_id = renderer.upload_mesh(mesh);
    parts.push(VillagePart {
        mesh: mesh_id,
        material,
        world,
        casts_shadow,
    });
    let gi_index = gi_meshes.len();
    gi_meshes.push(VillageGiMesh {
        positions: mesh.positions.clone(),
        indices: mesh.indices.clone(),
    });
    gi_instances.push(VillageGiInstance {
        mesh: gi_index,
        world,
        tag,
    });
}

fn add_render_part(
    renderer: &mut Renderer,
    parts: &mut Vec<VillagePart>,
    mesh: &nocturne_core::MeshData,
    material: MaterialId,
    world: Mat4,
    casts_shadow: bool,
) {
    let mesh_id = renderer.upload_mesh(mesh);
    parts.push(VillagePart {
        mesh: mesh_id,
        material,
        world,
        casts_shadow,
    });
}

/// Exterior lantern factor over a 24-hour clock: full at night (`t < 6.0 || t > 18.5`), smoothly ramped
/// across dawn (`6.0..8.0`) and dusk (`16.5..18.5`), and fully off at bright midday (`8.0..16.5`).
fn exterior_lamp_factor(t: f32) -> f32 {
    let t = t.rem_euclid(24.0);
    let smooth = |x: f32| x * x * (3.0 - 2.0 * x);
    if t < 6.0 || t > 18.5 {
        1.0
    } else if t < 8.0 {
        1.0 - smooth((t - 6.0) / 2.0)
    } else if t > 16.5 {
        smooth((t - 16.5) / 2.0)
    } else {
        0.0
    }
}

impl Village {
    fn new(renderer: &mut Renderer, terrain: &WorldTerrain, blueprint: &FoliageBlueprint) -> Self {
        let stdmat = |r: &mut Renderer,
                      set: &textures::PbrSet,
                      uv_scale: f32,
                      detail: f32,
                      f: &dyn Fn(&mut MaterialDesc)|
         -> MaterialId {
            let mut d = MaterialDesc::standard(&set.albedo, &set.normal, &set.orm);
            d.uv_scale = uv_scale;
            d.triplanar = false;
            d.detail_strength = detail;
            d.detail_scale = 4.0;
            d.height_scale = 0.0;
            f(&mut d);
            r.create_material(&d)
        };
        use nocturne_procgen::texgen::materials;
        let to_pbr =
            |set: nocturne_procgen::texgen::TextureSet| textures::PbrSet {
                albedo: set.albedo,
                normal: set.normal,
                orm: set.orm,
            };
        let mut stone_ts = materials::dry_stone_wall(512, 301);
        materials::apply_weathering(&mut stone_ts, 0.18, 0.15, 311);
        let stone_set = to_pbr(stone_ts);
        let mut plaster_ts = materials::aged_lime_plaster(512, 302);
        materials::apply_weathering(&mut plaster_ts, 0.0, 0.10, 312);
        let plaster_set = to_pbr(plaster_ts);
        let timber_set = to_pbr(materials::timber_planks(512, 303));
        let mut roof_ts = materials::slate_shingles(512, 304);
        materials::apply_weathering(&mut roof_ts, 0.14, 0.12, 314);
        let roof_set = to_pbr(roof_ts);
        let mut cobble_ts = materials::cobblestones(512, 305);
        materials::apply_weathering(&mut cobble_ts, 0.20, 0.10, 315);
        let cobble_set = to_pbr(cobble_ts);
        let iron_set = to_pbr(materials::forged_iron(256, 306));
        let flat_set = textures::make_set(
            64,
            textures::Pattern::Flat,
            [1.0; 3],
            [1.0; 3],
            1.0,
            0.0,
            0.0,
            307,
        );
        let m_stone = stdmat(renderer, &stone_set, 0.45, 0.35, &|d| {
            d.base_color = [1.38, 1.35, 1.30, 1.0];
        });
        let m_plaster = stdmat(renderer, &plaster_set, 0.40, 0.10, &|d| {
            d.base_color = [1.30, 1.27, 1.22, 1.0];
        });
        let m_timber = stdmat(renderer, &timber_set, 0.90, 0.30, &|d| {
            d.base_color = [1.85, 1.78, 1.70, 1.0];
        });
        let m_roof = stdmat(renderer, &roof_set, 0.50, 0.30, &|d| {
            d.base_color = [1.15, 1.15, 1.18, 1.0];
        });
        let m_cobble = stdmat(renderer, &cobble_set, 0.70, 0.35, &|d| {
            d.base_color = [1.18, 1.18, 1.15, 1.0];
        });
        let m_iron = stdmat(renderer, &iron_set, 1.0, 0.15, &|d| {
            d.base_color = [1.20, 1.18, 1.15, 1.0];
        });
        let m_ember = stdmat(renderer, &flat_set, 1.0, 0.0, &|d| {
            d.base_color = [0.16, 0.06, 0.02, 1.0];
            d.roughness = 0.65;
            d.metallic = 0.0;
            d.emissive = [2.8, 0.85, 0.16];
        });
        let m_glass = stdmat(renderer, &flat_set, 1.0, 0.0, &|d| {
            d.base_color = [0.30, 0.20, 0.10, 1.0];
            d.roughness = 0.35;
            d.metallic = 0.0;
            d.emissive = [6.5, 4.2, 1.8];
        });

        let mut parts = Vec::new();
        let mut gi_meshes = Vec::new();
        let mut gi_instances = Vec::new();
        let mut gi_lamps = Vec::new();
        let mut light_defs = Vec::new();
        let mut light_exterior = Vec::new();
        let mut gi_albedo = vec![[0.10, 0.15, 0.065]; GI_TAG_CANOPY + 1];
        gi_albedo[GI_TAG_TERRAIN] = [0.105, 0.155, 0.065];
        gi_albedo[GI_TAG_STONE] = [0.55, 0.52, 0.48];
        gi_albedo[GI_TAG_PLASTER] = [0.90, 0.85, 0.74];
        gi_albedo[GI_TAG_TIMBER] = [0.52, 0.36, 0.20];
        gi_albedo[GI_TAG_ROOF] = [0.28, 0.30, 0.36];
        gi_albedo[GI_TAG_CANOPY] = [0.06, 0.12, 0.05];

        // ---- local terrain bounce mesh around the hamlet and forest review area (not rendered).
        let base_y_center = terrain.sample_height(HAMLET_CENTER.0, HAMLET_CENTER.1);
        let half = 192.0f64;
        let step = 6.0f64;
        let n = 65usize;
        let mut t_positions = Vec::with_capacity(n * n);
        for j in 0..n {
            for i in 0..n {
                let dx = -half + step * i as f64;
                let dz = -half + step * j as f64;
                let h = terrain.sample_height(HAMLET_CENTER.0 + dx, HAMLET_CENTER.1 + dz);
                t_positions.push([dx as f32, h - base_y_center, dz as f32]);
            }
        }
        let mut t_indices = Vec::with_capacity((n - 1) * (n - 1) * 6);
        for j in 0..n - 1 {
            for i in 0..n - 1 {
                let a = (j * n + i) as u32;
                let b = ((j + 1) * n + i) as u32;
                let c = ((j + 1) * n + i + 1) as u32;
                let d = (j * n + i + 1) as u32;
                t_indices.extend_from_slice(&[a, b, c, a, c, d]);
            }
        }
        let terrain_mesh_idx = gi_meshes.len();
        gi_meshes.push(VillageGiMesh {
            positions: t_positions,
            indices: t_indices,
        });
        let terrain_world = Mat4::from_translation(Vec3::new(
            HAMLET_CENTER.0 as f32,
            base_y_center,
            HAMLET_CENTER.1 as f32,
        ));
        gi_instances.push(VillageGiInstance {
            mesh: terrain_mesh_idx,
            world: terrain_world,
            tag: GI_TAG_TERRAIN,
        });

        // ---- cottages: renderable role meshes + GI role meshes + animated lights.
        let mut interior_camera = None;
        for (ci, p) in COTTAGES.iter().enumerate() {
            let (wx, wz) = cottage_center(p);
            let base_y = cottage_base_y(terrain, p);
            let world = Mat4::from_translation(Vec3::new(wx as f32, base_y, wz as f32))
                * Mat4::from_rotation_y(p.yaw);
            let cms = build_cottage(&p.spec);
            add_render_gi_part(
                renderer,
                &mut parts,
                &mut gi_meshes,
                &mut gi_instances,
                &cms.stone,
                m_stone,
                world,
                GI_TAG_STONE,
                true,
            );
            add_render_gi_part(
                renderer,
                &mut parts,
                &mut gi_meshes,
                &mut gi_instances,
                &cms.plaster,
                m_plaster,
                world,
                GI_TAG_PLASTER,
                true,
            );
            add_render_gi_part(
                renderer,
                &mut parts,
                &mut gi_meshes,
                &mut gi_instances,
                &cms.timber,
                m_timber,
                world,
                GI_TAG_TIMBER,
                true,
            );
            add_render_gi_part(
                renderer,
                &mut parts,
                &mut gi_meshes,
                &mut gi_instances,
                &cms.roof,
                m_roof,
                world,
                GI_TAG_ROOF,
                true,
            );
            add_render_part(
                renderer,
                &mut parts,
                &cms.hearth_ember,
                m_ember,
                world,
                false,
            );
            add_render_part(
                renderer,
                &mut parts,
                &cms.lantern_glass,
                m_glass,
                world,
                false,
            );

            if ci == 0 {
                let eye_local = Vec3::new(-1.75, 1.92, 1.60);
                let target_local = Vec3::new(0.75, 1.30, -2.45);
                let eye_world = world.transform_point3(eye_local);
                let target_world = world.transform_point3(target_local);
                interior_camera =
                    Some(Camera::look_at(eye_world, target_world, 72f32.to_radians()));
            }
            let hearth_world = world.transform_point3(cms.hearth_local_pos);
            let porch_world = world.transform_point3(cms.porch_lantern_local_pos);
            // Cozy hearth: a shadow-casting warm firelight just in front of the embers aimed gently out and
            // slightly up across the wooden floorboards, plus a tight local ember fill that stays inside the
            // stone fireplace instead of bleeding through the walls onto the lawn.
            let fire_pos = world.transform_point3(cms.hearth_local_pos + Vec3::new(0.0, 0.18, 0.15));
            let fire_dir = world.transform_vector3(Vec3::new(0.0, 0.24, 1.0));
            let mut fire_spot = Light::spot(
                fire_pos,
                fire_dir,
                0.55,
                1.22,
                [1.0, 0.44, 0.13],
                0.55,
                5.2,
            );
            fire_spot.casts_shadow = true;
            light_defs.push(fire_spot);
            light_exterior.push(false);
            light_defs.push(Light::point(
                hearth_world,
                [1.0, 0.36, 0.09],
                0.18,
                2.8,
            ));
            light_exterior.push(false);
            // Gentle porch lantern pool so nearby plaster keeps its warm texture instead of clipping white.
            light_defs.push(Light::point(
                porch_world,
                [1.0, 0.52, 0.16],
                0.26,
                4.2,
            ));
            light_exterior.push(true);
            gi_lamps.push(VillageGiLamp {
                pos: hearth_world,
                intensity: [0.065, 0.028, 0.008],
                radius: 5.0,
            });
            gi_lamps.push(VillageGiLamp {
                pos: porch_world,
                intensity: [0.045, 0.022, 0.008],
                radius: 4.5,
            });
        }
        let interior_camera = interior_camera.expect("three cottages built");

        // ---- stone village well in the central green.
        let (well_x, well_z) = well_world();
        let well_base = well_base_y(terrain);
        let well_world_mat =
            Mat4::from_translation(Vec3::new(well_x as f32, well_base, well_z as f32))
                * Mat4::from_rotation_y(WELL_YAW);
        let (well_stone, well_timber) = build_stone_well(WELL_RADIUS);
        add_render_gi_part(
            renderer,
            &mut parts,
            &mut gi_meshes,
            &mut gi_instances,
            &well_stone,
            m_stone,
            well_world_mat,
            GI_TAG_STONE,
            true,
        );
        add_render_gi_part(
            renderer,
            &mut parts,
            &mut gi_meshes,
            &mut gi_instances,
            &well_timber,
            m_timber,
            well_world_mat,
            GI_TAG_TIMBER,
            true,
        );

        // ---- winding cobblestone lane conforming to the hillside.
        let mut lane_points: Vec<[f32; 3]> = Vec::new();
        for (wi, w) in LANE_LOCAL.windows(2).enumerate() {
            let len = (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
            let segs = (len / 2.5).ceil().max(1.0) as usize;
            let is_last_seg = wi + 2 == LANE_LOCAL.len();
            for k in 0..=segs {
                if k == segs && !is_last_seg {
                    continue;
                }
                let t = k as f64 / segs as f64;
                let lx = w[0].0 + (w[1].0 - w[0].0) * t;
                let lz = w[0].1 + (w[1].1 - w[0].1) * t;
                let h = terrain.sample_height(HAMLET_CENTER.0 + lx, HAMLET_CENTER.1 + lz);
                lane_points.push([lx as f32, h, lz as f32]);
            }
        }
        let mut lane_mesh = build_cobble_strip(&lane_points, LANE_HALF_WIDTH);
        // Sink the strip slightly into the hillside so its edge skirt sits flush in dirt/snow with no visible gap.
        for p in &mut lane_mesh.positions {
            p[1] -= 0.032;
        }
        let lane_world = Mat4::from_translation(Vec3::new(
            HAMLET_CENTER.0 as f32,
            0.0,
            HAMLET_CENTER.1 as f32,
        ));
        add_render_part(
            renderer, &mut parts, &lane_mesh, m_cobble, lane_world, false,
        );

        // ---- five warm wrought-iron street lanterns lining the lane, three with shadow-casting pools.
        let fractions = [0.10f64, 0.30, 0.50, 0.70, 0.90];
        let post_height = 3.3f32;
        for (i, &t) in fractions.iter().enumerate() {
            let ((px, pz), (tx, tz)) = lane_sample(t);
            let side = if i % 2 == 0 { 1.0 } else { -1.0 };
            let nx = -tz;
            let nz = tx;
            let local_x = px + nx * 2.35 * side;
            let local_z = pz + nz * 2.35 * side;
            let wx = HAMLET_CENTER.0 + local_x;
            let wz = HAMLET_CENTER.1 + local_z;
            let base_y = terrain.sample_height(wx, wz) as f32 - 0.05;
            // The arm (local +X) reaches toward the lane.
            let toward = (-nx * side, -nz * side);
            let yaw = (-toward.1).atan2(toward.0) as f32;
            let world = Mat4::from_translation(Vec3::new(wx as f32, base_y, wz as f32))
                * Mat4::from_rotation_y(yaw);
            let (post_mesh, glass_mesh, light_offset) = build_lantern_post(post_height);
            add_render_part(renderer, &mut parts, &post_mesh, m_iron, world, true);
            add_render_part(renderer, &mut parts, &glass_mesh, m_glass, world, false);
            let light_world = world.transform_point3(light_offset);
            // Primary downward amber cone pooled on the cobbles; the 3 central lanterns cast shadows so the
            // lantern pools stay rich amber and textured instead of washing out to white.
            let mut spot = Light::spot(
                light_world + Vec3::new(0.0, -0.08, 0.0),
                Vec3::NEG_Y,
                0.48,
                0.96,
                [1.0, 0.56, 0.20],
                1.65,
                10.5,
            );
            spot.casts_shadow = matches!(i, 1 | 2 | 3);
            light_defs.push(spot);
            light_exterior.push(true);
            // Subtle local fill so the wrought-iron cage glows gently without washing out the eaves.
            light_defs.push(Light::point(
                light_world,
                [1.0, 0.52, 0.18],
                0.22,
                4.5,
            ));
            light_exterior.push(true);
            gi_lamps.push(VillageGiLamp {
                pos: light_world,
                intensity: [0.16, 0.085, 0.030],
                radius: 8.5,
            });
        }

        // ---- forest canopy sky-occlusion proxies (GI-only low-poly umbrellas at nearby forest tree crowns).
        let tree_tile = WorldPos::new(FOREST_CANOPY_CENTER.0, 0.0, FOREST_CANOPY_CENTER.1)
            .tile_coord(terrain.config().tile_size);
        let proxy = prims::icosphere(1.0, 0);
        let canopy_mesh_idx = gi_meshes.len();
        gi_meshes.push(VillageGiMesh {
            positions: proxy.positions.clone(),
            indices: proxy.indices.clone(),
        });
        for tz in (tree_tile.tz - 1)..=(tree_tile.tz + 1) {
            for tx in (tree_tile.tx - 1)..=(tree_tile.tx + 1) {
                let scattered = scatter_tile(TileCoord::new(tx, tz), terrain, blueprint);
                for inst in &scattered.instances {
                    let Some(rule) = blueprint.species(inst.species) else {
                        continue;
                    };
                    if rule.class != FoliageClass::Tree {
                        continue;
                    }
                    let dx = inst.world_pos.x - FOREST_CANOPY_CENTER.0;
                    let dz = inst.world_pos.z - FOREST_CANOPY_CENTER.1;
                    if dx * dx + dz * dz > 48.0 * 48.0 {
                        continue;
                    }
                    let ground = terrain.sample_height(inst.world_pos.x, inst.world_pos.z);
                    let scale = inst.scale.clamp(0.65, 1.6);
                    let crown = Vec3::new(
                        inst.world_pos.x as f32,
                        ground + 5.6 * scale,
                        inst.world_pos.z as f32,
                    );
                    let world = Mat4::from_translation(crown)
                        * Mat4::from_scale(Vec3::new(4.4 * scale, 3.0 * scale, 4.4 * scale));
                    gi_instances.push(VillageGiInstance {
                        mesh: canopy_mesh_idx,
                        world,
                        tag: GI_TAG_CANOPY,
                    });
                }
            }
        }

        Self {
            parts,
            gi_meshes,
            gi_instances,
            gi_lamps,
            gi_albedo,
            light_defs,
            light_exterior,
            interior_camera,
        }
    }

    fn build_gi_source(&self, origin: WorldPos) -> GiSource {
        let shift = Vec3::new(-origin.x as f32, -origin.y as f32, -origin.z as f32);
        let rel = |m: Mat4| Mat4::from_translation(shift) * m;
        let meshes = self
            .gi_meshes
            .iter()
            .map(|m| (m.positions.as_slice(), m.indices.as_slice()));
        let instances = self
            .gi_instances
            .iter()
            .map(|i| (i.mesh, rel(i.world), i.tag));
        let lamps = self
            .gi_lamps
            .iter()
            .map(|l| ProbeLamp {
                pos: l.pos + shift,
                intensity: Vec3::from_array(l.intensity),
                radius: l.radius,
                spot: None,
            })
            .collect();
        GiSource::build(meshes, instances, self.gi_albedo.clone(), lamps)
    }

    fn emit_instances(
        &self,
        origin: WorldPos,
        prev_origin: WorldPos,
        shifted: bool,
        out: &mut Vec<MeshInstance>,
    ) {
        let cur_shift = Vec3::new(-origin.x as f32, -origin.y as f32, -origin.z as f32);
        let prev_shift = Vec3::new(
            -prev_origin.x as f32,
            -prev_origin.y as f32,
            -prev_origin.z as f32,
        );
        let cur_t = Mat4::from_translation(cur_shift);
        for part in &self.parts {
            let cur = cur_t * part.world;
            let prev = if shifted {
                cur
            } else {
                Mat4::from_translation(prev_shift) * part.world
            };
            let mut mi = MeshInstance::new(part.mesh, part.material, cur);
            mi.prev_transform = prev;
            mi.flags = if part.casts_shadow {
                InstanceFlags::CAST_SHADOW
            } else {
                InstanceFlags::NONE
            };
            out.push(mi);
        }
    }

    fn render_lights(&self, time_of_day: f32, origin: WorldPos, out: &mut Vec<Light>) {
        out.clear();
        let shift = Vec3::new(-origin.x as f32, -origin.y as f32, -origin.z as f32);
        let dusk = exterior_lamp_factor(time_of_day);
        for (l, &exterior) in self.light_defs.iter().zip(self.light_exterior.iter()) {
            let mut c = *l;
            // Exterior lanterns switch on only through dusk/night/dawn; hearths stay softly lit in daytime
            // embers and burn full at night.
            c.intensity *= if exterior { dusk } else { 0.45 + 0.55 * dusk };
            c.pos += shift;
            out.push(c);
        }
    }
}

pub struct TerrainScene {
    pub pool: GpuTerrainPool,
    pub material: MaterialId,
    instances: Vec<MeshInstance>,
    impostors: Vec<ImpostorInstance>,
    blueprint: FoliageBlueprint,
    foliage_cache: FoliageCache,
    foliage_assets: Vec<LoadedAsset>,
    species_assets: HashMap<SpeciesId, SpeciesAsset>,
    pub impostor_species: usize,
    prev_render_origin: WorldPos,
    grass_patch: Arc<GrassPatchData>,
    grass_field: GrassField,
    grass_patch_world_origin: (f64, f64),
    grass_patch_valid: bool,
    grass_revision: u64,
    pub grass_rebuilds: u64,
    pub last_foliage_instances: usize,
    pub last_foliage_tiles: usize,
    pub last_impostor_instances: usize,
    water: Vec<WaterBody>,
    water_world: Vec<WaterWorld>,
    ui: UiDrawList,
    village: Village,
    lights: Vec<Light>,
    pub time_of_day: f32,
    render_origin: WorldPos,
    focus: WorldPos,
    /// Time spent inside the streaming/upload step of the latest frame (ms), for the bench `peak_upload_ms`.
    pub last_stream_ms: f32,
    weather_target: WeatherState,
    weather_state: WeatherState,
    weather_seed: u32,
    environment: EnvironmentController,
    shelter_boxes_world: Vec<Aabb>,
    track_stamps_world: Vec<GroundTrackStamp>,
    last_track_origin: Option<(f64, f64)>,
}

fn workspace_asset_root() -> PathBuf {
    let manifest_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    if manifest_root.join("assets").is_dir() {
        manifest_root
    } else {
        std::env::current_dir().unwrap_or(manifest_root)
    }
}

impl TerrainScene {
    pub fn new(renderer: &mut Renderer, time_of_day: f32) -> Self {
        let terrain = Arc::new(WorldTerrain::new(TerrainConfig::default()));
        let initial_focus = WorldPos::new(0.0, 0.0, 850.0);
        let map_half_extent = terrain.config().map_half_extent as f32;
        let sea_level = terrain.config().sea_level;
        // Resolve water descriptors once: `WorldTerrain::water_bodies()` also lists steep river micro-patches, so
        // cache the sea and the largest bounded basins instead of rebuilding thousands of planes every frame.
        let mut sea_world: Option<WaterWorld> = None;
        let mut bounded: Vec<(f32, WaterWorld)> = Vec::new();
        for body in terrain.water_bodies() {
            let is_sea = body.surface_y <= sea_level + 0.01
                && body.center_world.z > 0.0
                && body.half_extent[0] >= map_half_extent * 0.5;
            if is_sea {
                // Start the sea plane at the south coast's north edge and extend it far south, never north under
                // the map edge: beyond the finite 5 km terrain edge an open plane would show ocean across the
                // northern horizon instead of only along the south coast.
                let sea_north = body.center_world.z - body.half_extent[1] as f64;
                sea_world = Some(WaterWorld {
                    level: body.surface_y,
                    center_x: body.center_world.x,
                    center_z: sea_north + 16000.0,
                    half_extent: Vec2::new(20000.0, 16000.0),
                    depth: body.depth.max(0.5),
                    ocean: true,
                    wave_scale: 1.0,
                });
            } else {
                let area = body.half_extent[0] * body.half_extent[1];
                bounded.push((
                    area,
                    WaterWorld {
                        level: body.surface_y,
                        center_x: body.center_world.x,
                        center_z: body.center_world.z,
                        half_extent: Vec2::new(
                            body.half_extent[0].max(0.5),
                            body.half_extent[1].max(0.5),
                        ),
                        depth: body.depth.max(0.5),
                        ocean: false,
                        wave_scale: 0.06,
                    },
                ));
            }
        }
        bounded.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut water_world = Vec::with_capacity(1 + MAX_BOUNDED_WATER_BODIES);
        if let Some(sea) = sea_world {
            water_world.push(sea);
        }
        water_world.extend(
            bounded
                .into_iter()
                .take(MAX_BOUNDED_WATER_BODIES)
                .map(|(_, w)| w),
        );
        let pool = GpuTerrainPool::new(terrain, stream_config(), initial_focus);
        let initial_origin = pool.shifter.origin();

        // Multi-biome foliage assets: deduplicate shared GLBs (craggy Poly Haven boulders), reserve the hero
        // texture arrays once, then upload every part and bake one hemisphere impostor atlas for each tree asset.
        let blueprint = test_ground_foliage(42);
        let asset_root = workspace_asset_root();
        let mut unique_paths: Vec<String> = Vec::new();
        let mut path_index: HashMap<String, usize> = HashMap::new();
        let mut species_asset_idx: HashMap<SpeciesId, usize> = HashMap::new();
        for rule in &blueprint.species {
            let idx = match path_index.get(&rule.asset_rel_path) {
                Some(&i) => i,
                None => {
                    let i = unique_paths.len();
                    unique_paths.push(rule.asset_rel_path.clone());
                    path_index.insert(rule.asset_rel_path.clone(), i);
                    i
                }
            };
            species_asset_idx.insert(rule.id, idx);
        }
        let mut models = Vec::with_capacity(unique_paths.len());
        let mut total_mats: u32 = 0;
        for rel in &unique_paths {
            let path = asset_root.join(rel);
            let model = load_glb_file(&path)
                .unwrap_or_else(|e| panic!("terrain foliage asset {}: {e}", path.display()));
            total_mats += model.materials.len() as u32;
            models.push(model);
        }
        renderer.reserve_materials(16);
        renderer.reserve_hero_materials(total_mats);
        // Tileable 512 px rock/soil micro-relief: vertex biome colours carry the biome look, the normal and ORM
        // give crisp grazing-light detail without the blurry cloth-like look of a low-frequency noise texture.
        let rock = terrain_pbr_texture(512);
        let mut desc = MaterialDesc::standard(&rock.albedo, &rock.normal, &rock.orm);
        desc.uv_scale = 0.125; // 8 m texture repeat: 256 m origin snaps are exact integer UV multiples
        desc.triplanar = true;
        desc.detail_scale = 1.5;
        desc.detail_strength = 0.35;
        desc.height_scale = 0.0; // skip parallax on full-screen terrain
        let material = renderer.create_material(&desc);

        let mut foliage_assets = Vec::with_capacity(models.len());
        let mut asset_impostors: Vec<Option<ImpostorId>> = vec![None; models.len()];
        for (asset_idx, model) in models.iter().enumerate() {
            let bounds = model_bounds(model);
            let cx = 0.5 * (bounds.min.x + bounds.max.x);
            let cz = 0.5 * (bounds.min.z + bounds.max.z);
            let placement = Mat4::from_translation(Vec3::new(-cx, -bounds.min.y, -cz));
            let mat_ids: Vec<MaterialId> = model
                .materials
                .iter()
                .map(|m| {
                    renderer.create_imported_material(&ImportedMaterialDesc {
                        albedo: m.albedo.as_ref(),
                        normal: m.normal.as_ref(),
                        orm: m.orm.as_ref(),
                        base_color: m.base_color,
                        roughness: m.roughness,
                        metallic: m.metallic,
                        emissive: m.emissive,
                        alpha_cutoff: m.alpha_cutoff,
                        double_sided: m.double_sided,
                        clearcoat: 0.0,
                        clearcoat_roughness: 0.08,
                    })
                })
                .collect();
            let mut parts = Vec::with_capacity(model.parts.len());
            let lod_settings = LodSettings {
                ratios: vec![0.5, 0.22, 0.09, 0.035],
                max_error: 0.12,
                lock_border: false,
            };
            for part in &model.parts {
                // Upload LOD0 plus simplified levels: the renderer picks a level per instance from projected
                // screen-space error, keeping full-detail trees close to the camera and distant 3D crowns cheap.
                let lods = build_lods(&part.mesh, &lod_settings);
                let lod_refs: Vec<&nocturne_core::MeshData> =
                    lods.iter().map(|l| &l.mesh).collect();
                let mesh = if lods.len() > 1 {
                    renderer.upload_mesh_lods(&lod_refs)
                } else {
                    renderer.upload_mesh(&part.mesh)
                };
                let material = mat_ids
                    .get(part.material)
                    .or_else(|| mat_ids.first())
                    .copied()
                    .unwrap_or_else(|| {
                        panic!(
                            "imported foliage model {} has no material",
                            unique_paths[asset_idx]
                        )
                    });
                parts.push(AssetPart {
                    mesh,
                    material,
                    local: placement * part.local.matrix(),
                    has_wind: part.has_wind,
                });
            }
            let needs_impostor = blueprint.species.iter().any(|r| {
                species_asset_idx.get(&r.id) == Some(&asset_idx) && r.impostor_start_m.is_some()
            });
            if needs_impostor && !parts.is_empty() {
                let bake_parts: Vec<ImpostorBakePart> = parts
                    .iter()
                    .map(|p| ImpostorBakePart {
                        mesh: p.mesh,
                        material: p.material,
                        local: p.local,
                    })
                    .collect();
                match renderer.bake_impostor(
                    &bake_parts,
                    &ImpostorDesc {
                        grid: 5,
                        tile_size: 128,
                        yaw_rad: 0.0,
                        alpha_cutoff: 0.45,
                    },
                ) {
                    Ok(id) => {
                        eprintln!(
                            "[terrain] baked impostor {} for {}",
                            id.0, unique_paths[asset_idx]
                        );
                        asset_impostors[asset_idx] = Some(id);
                    }
                    Err(e) => eprintln!(
                        "[terrain] impostor bake failed for {}: {e}",
                        unique_paths[asset_idx]
                    ),
                }
            }
            foliage_assets.push(LoadedAsset { parts });
        }
        let mut species_assets = HashMap::with_capacity(blueprint.species.len());
        let mut impostor_species = 0usize;
        for rule in &blueprint.species {
            let asset_idx = species_asset_idx[&rule.id];
            let impostor = if rule.impostor_start_m.is_some() {
                asset_impostors[asset_idx]
            } else {
                None
            };
            if impostor.is_some() {
                impostor_species += 1;
            }
            species_assets.insert(
                rule.id,
                SpeciesAsset {
                    asset: asset_idx,
                    impostor,
                },
            );
        }
        eprintln!(
            "[terrain] foliage: {} species, {} unique assets, {} materials, {} impostor species",
            blueprint.species.len(),
            foliage_assets.len(),
            total_mats,
            impostor_species
        );

        let grass_patch = Arc::new(GrassPatchData::new(
            GRASS_MAP_SIZE,
            [0.0, 0.0],
            GRASS_SPAN_M,
        ));
        let grass_field = GrassField {
            radius_m: GRASS_RADIUS_M,
            grid_n: GRASS_GRID_N,
            center_xz: [0.0, 0.0],
            patch: None,
        };
        let village = Village::new(renderer, pool.terrain.as_ref(), &blueprint);
        renderer.set_gi_source(Some(village.build_gi_source(initial_origin)));
        let shelter_boxes_world = village_shelter_boxes(pool.terrain.as_ref());
        let track_stamps_world = village_track_stamps();
        let environment = EnvironmentController::new().with_time_of_day(time_of_day);
        Self {
            pool,
            material,
            instances: Vec::new(),
            impostors: Vec::new(),
            blueprint,
            foliage_cache: FoliageCache::new(),
            foliage_assets,
            species_assets,
            impostor_species,
            prev_render_origin: initial_origin,
            grass_patch,
            grass_field,
            grass_patch_world_origin: (0.0, 0.0),
            grass_patch_valid: false,
            grass_revision: 0,
            grass_rebuilds: 0,
            last_foliage_instances: 0,
            last_foliage_tiles: 0,
            last_impostor_instances: 0,
            water: Vec::new(),
            water_world,
            ui: UiDrawList::default(),
            village,
            lights: Vec::new(),
            time_of_day,
            render_origin: initial_origin,
            focus: initial_focus,
            last_stream_ms: 0.0,
            weather_target: WeatherState::default(),
            weather_state: WeatherState::default(),
            weather_seed: 0x51EE_D001,
            environment,
            shelter_boxes_world,
            track_stamps_world,
            last_track_origin: None,
        }
    }

    /// Apply a wave 6 W6-4 weather preset to this scene (installs the target state and stamps tracks once the
    /// render origin settles in `frame`). Clear is the default.
    pub fn set_weather_preset(&mut self, renderer: &mut Renderer, preset: WeatherPreset) {
        self.weather_target = WeatherState::preset(preset);
        self.weather_state = self.weather_target;
        self.weather_seed = match preset {
            WeatherPreset::Thunderstorm => 0xC0FF_EE01,
            WeatherPreset::Blizzard => 0xB11A_2D03,
            WeatherPreset::LightSnow => 0x5E0F_1A05,
            _ => 0x51EE_D001,
        };
        use environment_controller::WeatherPreset as EnvWeatherPreset;
        let env_preset = match preset {
            WeatherPreset::Clear => EnvWeatherPreset::Clear,
            WeatherPreset::Overcast => EnvWeatherPreset::Overcast,
            WeatherPreset::LightRain => EnvWeatherPreset::LightRain,
            WeatherPreset::HeavyRain => EnvWeatherPreset::HeavyRain,
            WeatherPreset::Thunderstorm => EnvWeatherPreset::Thunderstorm,
            WeatherPreset::LightSnow => EnvWeatherPreset::LightSnow,
            WeatherPreset::Blizzard => EnvWeatherPreset::Blizzard,
            WeatherPreset::DustStorm => EnvWeatherPreset::DustStorm,
        };
        self.environment.set_weather_instant(env_preset);
        renderer.set_weather(&self.weather_state);
        renderer.set_season_tint(self.environment.snapshot().foliage_season_tint);
    }

    /// Select the active season through the unified `EnvironmentController` (foliage tint + environment state).
    pub fn set_season(&mut self, season: environment_controller::Season) {
        self.environment.set_season(season);
    }

    pub fn select_view(&mut self, name: &str) -> Option<Camera> {
        if name == "cottage_interior" || name == "storm_cottage_interior" {
            return Some(self.village.interior_camera);
        }
        let view = VIEWS.iter().find(|v| v.name == name)?;
        Some(view.camera(self.pool.terrain.as_ref()))
    }

    pub fn start_camera(&self) -> Camera {
        VIEWS
            .iter()
            .find(|v| v.name == "river_lake")
            .map(|v| v.camera(self.pool.terrain.as_ref()))
            .unwrap_or_else(|| {
                Camera::look_at(
                    Vec3::new(-420.0, 120.0, -420.0),
                    Vec3::ZERO,
                    62f32.to_radians(),
                )
            })
    }

    /// A camera on the multi-biome bench spline after `seconds` at 180 m/s (clamped near the route end).
    pub fn bench_camera(&self, seconds: f32) -> Camera {
        let route = Route::new();
        camera_from_route(self.pool.terrain.as_ref(), &route, seconds as f64 * 180.0)
    }

    pub fn tick(&mut self) {}

    pub fn reset_history(&mut self) {}

    pub fn set_time_of_day(&mut self, t: f32) {
        self.time_of_day = t;
    }

    pub fn time_of_day(&self) -> f32 {
        self.time_of_day
    }

    fn max_foliage_radius(&self) -> f32 {
        self.blueprint
            .species
            .iter()
            .map(|s| s.max_draw_distance_m)
            .fold(0.0f32, f32::max)
    }

    /// Foliage tiles within `radius` metres of the camera XZ, clipped to the terrain map and sorted nearest-first.
    /// `scatter_tile` lays tiles out on the terrain's `config().tile_size` grid (128 m by default).
    fn foliage_tile_list(&self, cam_x: f64, cam_z: f64, radius: f64) -> Vec<(f64, TileCoord)> {
        let half = self.pool.terrain.config().map_half_extent;
        let tile = self.pool.terrain.config().tile_size;
        let min_tx = (-half / tile).floor() as i32;
        let max_tx = (half / tile).ceil() as i32 - 1;
        let min_tz = min_tx;
        let max_tz = max_tx;
        let r2 = radius * radius;
        let mut out = Vec::new();
        for tz in min_tz..=max_tz {
            for tx in min_tx..=max_tx {
                let cx = (tx as f64 + 0.5) * tile;
                let cz = (tz as f64 + 0.5) * tile;
                let dx = cx - cam_x;
                let dz = cz - cam_z;
                let d2 = dx * dx + dz * dz;
                if d2 <= r2 {
                    out.push((d2, TileCoord::new(tx, tz)));
                }
            }
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        out
    }

    /// Populate missing foliage tiles near `focus`. Prewarm generates every desired tile synchronously so captures
    /// never show missing trees; live frames generate at most one nearest missing tile so scatter time stays bounded.
    fn update_foliage_tiles(&mut self, focus: WorldPos, all: bool) {
        let max_radius = self.max_foliage_radius() as f64;
        let desired = self.foliage_tile_list(focus.x, focus.z, max_radius + 200.0);
        if all {
            for (_, coord) in &desired {
                if self.foliage_cache.get(*coord).is_none() {
                    let _ = self.foliage_cache.get_or_generate(
                        *coord,
                        self.pool.terrain.as_ref(),
                        &self.blueprint,
                    );
                }
            }
        } else {
            let missing = desired
                .iter()
                .find(|(_, coord)| self.foliage_cache.get(*coord).is_none())
                .map(|(_, coord)| *coord);
            if let Some(coord) = missing {
                let _ = self.foliage_cache.get_or_generate(
                    coord,
                    self.pool.terrain.as_ref(),
                    &self.blueprint,
                );
            }
        }
        let keep: Vec<TileCoord> = self
            .foliage_tile_list(focus.x, focus.z, max_radius + 320.0)
            .into_iter()
            .map(|(_, coord)| coord)
            .collect();
        self.foliage_cache.retain_coords(&keep);
    }

    fn rebuild_grass_patch(&mut self, cam_world: WorldPos) {
        let center_x = (cam_world.x / 4.0).round() * 4.0;
        let center_z = (cam_world.z / 4.0).round() * 4.0;
        let span = GRASS_SPAN_M as f64;
        let origin_x = center_x - 0.5 * span;
        let origin_z = center_z - 0.5 * span;
        let n = GRASS_MAP_SIZE as usize;
        let mut patch = GrassPatchData::new(GRASS_MAP_SIZE, [0.0, 0.0], GRASS_SPAN_M);
        self.grass_revision += 1;
        patch.revision = self.grass_revision;
        let terrain = self.pool.terrain.as_ref();
        let blueprint = &self.blueprint;
        let enc = |c: f32| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        // `sample_grass_at` evaluates the full biome/height/normal stack (~6-10 us), so 16k direct samples would
        // stall a moving camera. Sample a 32 x 32 world grid in four parallel row strips (256 samples/thread,
        // ~2 ms) and bilinearly upsample every field to the 128 x 128 GPU data map: height, density, blade size,
        // base/tip colour and wind all vary smoothly across a 5 m cell, while the shader itself bilinearly filters.
        const SAMPLE_N: usize = 64;
        let sample_texel_m = span / SAMPLE_N as f64;
        let blank = GrassSample {
            height_y: 0.0,
            density: 0.0,
            blade_height: 0.0,
            blade_width: 0.0,
            base_rgb: [0.0; 3],
            tip_rgb: [0.0; 3],
            wind_bend: 0.0,
        };
        let mut coarse = vec![blank; SAMPLE_N * SAMPLE_N];
        const STRIPS: usize = 4;
        let coarse_rows = SAMPLE_N / STRIPS;
        std::thread::scope(|scope| {
            for (strip, rows) in coarse.chunks_mut(coarse_rows * SAMPLE_N).enumerate() {
                let row_start = strip * coarse_rows;
                scope.spawn(move || {
                    for local_row in 0..coarse_rows {
                        let iz = row_start + local_row;
                        let wz = origin_z + (iz as f64 + 0.5) * sample_texel_m;
                        for ix in 0..SAMPLE_N {
                            let wx = origin_x + (ix as f64 + 0.5) * sample_texel_m;
                            let mut sample = blueprint.sample_grass_at(terrain, wx, wz);
                            if hamlet_grass_excluded(wx, wz) {
                                sample.density = 0.0;
                                sample.blade_height = 0.0;
                            }
                            rows[local_row * SAMPLE_N + ix] = sample;
                        }
                    }
                });
            }
        });
        let rows_per_strip = n / STRIPS;
        let coarse = &coarse;
        std::thread::scope(|scope| {
            let hd_strips = patch.height_density.chunks_mut(rows_per_strip * n);
            let cw_strips = patch.color_wind.chunks_mut(rows_per_strip * n);
            let tip_strips = patch.tip_color.chunks_mut(rows_per_strip * n);
            for (strip, ((hd, cw), tip)) in hd_strips.zip(cw_strips).zip(tip_strips).enumerate() {
                let row_start = strip * rows_per_strip;
                let coarse = &*coarse;
                scope.spawn(move || {
                    let scale = SAMPLE_N as f32 / n as f32;
                    let max_g = (SAMPLE_N - 1) as f32;
                    for local_row in 0..rows_per_strip {
                        let iz = row_start + local_row;
                        let gz = ((iz as f32 + 0.5) * scale - 0.5).clamp(0.0, max_g);
                        let z0 = gz.floor() as usize;
                        let z1 = (z0 + 1).min(SAMPLE_N - 1);
                        let fz = gz - z0 as f32;
                        for ix in 0..n {
                            let gx = ((ix as f32 + 0.5) * scale - 0.5).clamp(0.0, max_g);
                            let x0 = gx.floor() as usize;
                            let x1 = (x0 + 1).min(SAMPLE_N - 1);
                            let fx = gx - x0 as f32;
                            let g00 = coarse[z0 * SAMPLE_N + x0];
                            let g10 = coarse[z0 * SAMPLE_N + x1];
                            let g01 = coarse[z1 * SAMPLE_N + x0];
                            let g11 = coarse[z1 * SAMPLE_N + x1];
                            let bilerp = |a: f32, b: f32, c: f32, d: f32| -> f32 {
                                let top = a + (b - a) * fx;
                                let bot = c + (d - c) * fx;
                                top + (bot - top) * fz
                            };
                            let i = local_row * n + ix;
                            hd[i] = [
                                bilerp(g00.height_y, g10.height_y, g01.height_y, g11.height_y),
                                bilerp(g00.density, g10.density, g01.density, g11.density),
                                bilerp(
                                    g00.blade_height,
                                    g10.blade_height,
                                    g01.blade_height,
                                    g11.blade_height,
                                ),
                                bilerp(
                                    g00.blade_width,
                                    g10.blade_width,
                                    g01.blade_width,
                                    g11.blade_width,
                                ),
                            ];
                            let base = [
                                bilerp(
                                    g00.base_rgb[0],
                                    g10.base_rgb[0],
                                    g01.base_rgb[0],
                                    g11.base_rgb[0],
                                ),
                                bilerp(
                                    g00.base_rgb[1],
                                    g10.base_rgb[1],
                                    g01.base_rgb[1],
                                    g11.base_rgb[1],
                                ),
                                bilerp(
                                    g00.base_rgb[2],
                                    g10.base_rgb[2],
                                    g01.base_rgb[2],
                                    g11.base_rgb[2],
                                ),
                            ];
                            let tip_rgb = [
                                bilerp(
                                    g00.tip_rgb[0],
                                    g10.tip_rgb[0],
                                    g01.tip_rgb[0],
                                    g11.tip_rgb[0],
                                ),
                                bilerp(
                                    g00.tip_rgb[1],
                                    g10.tip_rgb[1],
                                    g01.tip_rgb[1],
                                    g11.tip_rgb[1],
                                ),
                                bilerp(
                                    g00.tip_rgb[2],
                                    g10.tip_rgb[2],
                                    g01.tip_rgb[2],
                                    g11.tip_rgb[2],
                                ),
                            ];
                            let wind =
                                bilerp(g00.wind_bend, g10.wind_bend, g01.wind_bend, g11.wind_bend);
                            cw[i] = [enc(base[0]), enc(base[1]), enc(base[2]), enc(wind)];
                            tip[i] = [enc(tip_rgb[0]), enc(tip_rgb[1]), enc(tip_rgb[2]), 255];
                        }
                    }
                });
            }
        });
        self.grass_patch = Arc::new(patch);
        self.grass_patch_world_origin = (origin_x, origin_z);
        self.grass_patch_valid = true;
        self.grass_rebuilds += 1;
    }

    /// Rebuild the camera-centered grass data map only when the camera has left its 14 m patch radius, then sync
    /// `origin_xz` to the current render origin so the toroidal grass stays world-locked across origin snaps.
    fn update_grass(&mut self, cam_world: WorldPos, origin: WorldPos, cam_rel: Vec3) {
        let needs_rebuild = if !self.grass_patch_valid {
            true
        } else {
            let cx = self.grass_patch_world_origin.0 + 0.5 * GRASS_SPAN_M as f64;
            let cz = self.grass_patch_world_origin.1 + 0.5 * GRASS_SPAN_M as f64;
            (cam_world.x - cx).hypot(cam_world.z - cz) > GRASS_REBUILD_DIST_M
        };
        if needs_rebuild {
            self.rebuild_grass_patch(cam_world);
        }
        self.grass_field.patch = None;
        let origin_xz = [
            (self.grass_patch_world_origin.0 - origin.x) as f32,
            (self.grass_patch_world_origin.1 - origin.z) as f32,
        ];
        if let Some(patch) = Arc::get_mut(&mut self.grass_patch) {
            if patch.origin_xz != origin_xz {
                patch.origin_xz = origin_xz;
            }
        } else {
            let mut copy = (*self.grass_patch).clone();
            copy.origin_xz = origin_xz;
            self.grass_revision += 1;
            copy.revision = self.grass_revision;
            self.grass_patch = Arc::new(copy);
        }
        self.grass_field.center_xz = [cam_rel.x, cam_rel.z];
        self.grass_field.patch = Some(self.grass_patch.clone());
    }

    /// Synchronously pull every desired tile for `focus` into the GPU pool and foliage cache (capture only; the
    /// live bench streams terrain and foliage at its per-frame budget).
    pub fn prewarm(
        &mut self,
        renderer: &mut Renderer,
        focus: WorldPos,
        max_wait: Duration,
    ) -> StreamStats {
        let deadline = Instant::now() + max_wait;
        const MAX_STEPS: usize = 1200;
        let mut last = self.pool.streamer.stats();
        for _ in 0..MAX_STEPS {
            let stats = self.pool.step(renderer, focus);
            last = stats;
            if stats.pending_jobs == 0 && stats.ready_backlog == 0 {
                break;
            }
            if Instant::now() >= deadline {
                eprintln!(
                    "[terrain] prewarm timed out: {} active tiles, {} pending jobs, {} backlog",
                    stats.active_tiles, stats.pending_jobs, stats.ready_backlog
                );
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        self.update_foliage_tiles(focus, true);
        let origin = self.pool.shifter.origin();
        let cam_rel = focus.relative_to(origin);
        self.update_grass(focus, origin, cam_rel);
        self.last_foliage_tiles = self.foliage_cache.active_tiles();
        last
    }

    /// Stream around the camera, update the floating origin, water planes and instances, then build the frame.
    pub fn frame<'a>(
        &'a mut self,
        renderer: &mut Renderer,
        camera_world: Camera,
        _alpha: f32,
        time: f32,
        dt: f32,
    ) -> RenderFrame<'a> {
        let focus = WorldPos::from_vec3(camera_world.pos);
        self.weather_state.advance(&self.weather_target, dt, self.weather_seed);
        renderer.set_weather(&self.weather_state);
        self.environment.set_time_of_day(self.time_of_day);
        let env_snapshot = self.environment.advance(dt);
        renderer.set_season_tint(env_snapshot.foliage_season_tint);
        let t0 = Instant::now();
        let _stats = self.pool.step(renderer, focus);
        self.last_stream_ms = t0.elapsed().as_secs_f32() * 1000.0;
        self.update_foliage_tiles(focus, false);
        self.focus = focus;
        let shifted = self
            .pool
            .rebuild_instances(focus, self.material, &mut self.instances);
        if shifted {
            // Origin snap teleports every relative transform: reset TAA history and shadow layers (including
            // WORLD_SLOT) so neither smears or keeps stale casters across the cut.
            renderer.reset_history();
        }
        let origin = self.pool.shifter.origin();
        let prev_origin = self.prev_render_origin;
        self.render_origin = origin;
        if shifted {
            renderer.set_gi_source(Some(self.village.build_gi_source(origin)));
        }
        // Wave 6 W6-4: render-space shelter boxes follow the floating render origin.
        let shift3 = Vec3::new(origin.x as f32, 0.0, origin.z as f32);
        let boxes_rel: Vec<Aabb> = self
            .shelter_boxes_world
            .iter()
            .map(|b| Aabb::new(b.min - shift3, b.max - shift3))
            .collect();
        renderer.set_shelter_boxes(&boxes_rel);
        // Stamp the village lane / hillside tracks once per render-origin cell (re-stamped after an origin snap).
        let origin_key = (origin.x, origin.z);
        if self.last_track_origin != Some(origin_key) {
            if self.last_track_origin.is_some() {
                renderer.clear_ground_tracks();
            }
            let sh = Vec2::new(origin.x as f32, origin.z as f32);
            for stamp in &self.track_stamps_world {
                let mut rel = *stamp;
                rel.pos_xz -= sh;
                renderer.stamp_ground_track(rel);
            }
            self.last_track_origin = Some(origin_key);
        }
        let rel_pos = WorldPos::from_vec3(camera_world.pos).relative_to(origin);
        self.impostors.clear();
        let mut foliage_count = 0usize;
        let max_radius = self.max_foliage_radius() as f64;
        let mut coords: Vec<TileCoord> = self
            .foliage_tile_list(focus.x, focus.z, max_radius + 320.0)
            .into_iter()
            .map(|(_, coord)| coord)
            .collect();
        coords.sort_unstable();
        emit_foliage(
            &self.foliage_cache,
            &self.blueprint,
            &self.species_assets,
            &self.foliage_assets,
            &coords,
            origin,
            prev_origin,
            rel_pos,
            shifted,
            (HAMLET_CENTER.0, HAMLET_CENTER.1, HAMLET_CLEARING_RADIUS),
            &mut self.instances,
            &mut self.impostors,
            &mut foliage_count,
        );
        self.village
            .emit_instances(origin, prev_origin, shifted, &mut self.instances);
        self.village
            .render_lights(self.time_of_day, origin, &mut self.lights);
        self.prev_render_origin = origin;
        self.last_foliage_instances = foliage_count;
        self.last_foliage_tiles = self.foliage_cache.active_tiles();
        self.last_impostor_instances = self.impostors.len();
        self.build_water(camera_world, rel_pos);
        self.update_grass(focus, origin, rel_pos);
        let ground_focus = Vec3::new(
            rel_pos.x,
            self.pool.terrain.sample_height(focus.x, focus.z) + 2.0,
            rel_pos.z,
        );
        renderer.set_lighting_focus(Some(ground_focus));
        let camera = Camera {
            pos: rel_pos,
            ..camera_world
        };
        RenderFrame {
            camera,
            time,
            dt,
            env: Environment::at_time(self.time_of_day),
            instances: &self.instances,
            lights: &self.lights,
            particles: &[],
            decals: &[],
            lines: &[],
            ui: &self.ui,
            water: &self.water,
            grass: Some(&self.grass_field),
            impostors: &self.impostors,
        }
    }

    fn build_water(&mut self, camera_world: Camera, cam_rel: Vec3) {
        self.water.clear();
        let origin = self.render_origin;
        // Horizontal view-cone cull for water bodies: the water pass rasterises a 16 km camera-centred
        // grid per body, so skip ponds/lakes/ocean regions with no part inside the horizontal FOV.
        // Test a fan of rays across the horizontal field of view against each body's XZ rectangle.
        let fwd = camera_world.forward();
        let fl = (fwd.x * fwd.x + fwd.z * fwd.z).sqrt();
        let (fx, fz) = if fl > 1e-4 {
            (fwd.x / fl, fwd.z / fl)
        } else {
            (0.0, -1.0)
        };
        let aspect = 16.0f32 / 10.0;
        let htan = (camera_world.fov_y * 0.5).tan().abs() * aspect * 1.15 + 0.12;
        let base_ang = fz.atan2(fx);
        let half_ang = htan.atan();
        // Ray/AABB hit in 2D (camera XZ relative to origin; box center + half extent).
        let ray_hits =
            |cx: f32, cz: f32, hx: f32, hz: f32, ox: f32, oz: f32, dx: f32, dz: f32| -> bool {
                let mut tmin = 0.0f32;
                let mut tmax = 1.0e9f32;
                for (o, d, c, h) in [(ox, dx, cx, hx), (oz, dz, cz, hz)] {
                    let lo = c - h;
                    let hi = c + h;
                    if d.abs() < 1e-6 {
                        if o < lo || o > hi {
                            return false;
                        }
                    } else {
                        let t1 = (lo - o) / d;
                        let t2 = (hi - o) / d;
                        tmin = tmin.max(t1.min(t2));
                        tmax = tmax.min(t1.max(t2));
                        if tmin > tmax {
                            return false;
                        }
                    }
                }
                tmax > 0.0
            };
        let visible = |cx: f32, cz: f32, hx: f32, hz: f32| -> bool {
            for k in 0..=8 {
                let a = base_ang + half_ang * (k as f32 / 4.0 - 1.0);
                let (dx, dz) = (a.cos(), a.sin());
                if ray_hits(cx, cz, hx, hz, cam_rel.x, cam_rel.z, dx, dz) {
                    return true;
                }
            }
            // Also test the straight-ahead ray when it lies exactly between fan rays.
            ray_hits(cx, cz, hx, hz, cam_rel.x, cam_rel.z, fx, fz)
        };
        for w in &self.water_world {
            let rel = WorldPos::new(w.center_x, 0.0, w.center_z).relative_to(origin);
            let center = Vec2::new(rel.x, rel.z);
            if !(w.half_extent.x.is_finite() && w.half_extent.y.is_finite()) {
                // Ocean: skip when the whole sea rectangle is outside the view cone (e.g. heading inland).
                if !visible(center.x, center.y, w.half_extent.x, w.half_extent.y) {
                    continue;
                }
                let mut ocean = WaterBody::ocean(w.level);
                ocean.center = center;
                ocean.half_extent = w.half_extent;
                ocean.depth = w.depth;
                self.water.push(ocean);
            } else {
                if cam_rel.y + camera_world.pos.y < w.level {
                    continue;
                }
                if !visible(center.x, center.y, w.half_extent.x, w.half_extent.y) {
                    continue;
                }
                let mut pond = WaterBody::pond(w.level, center, w.half_extent, w.depth);
                pond.wave_scale = w.wave_scale;
                self.water.push(pond);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_foliage(
    cache: &FoliageCache,
    blueprint: &FoliageBlueprint,
    species_assets: &HashMap<SpeciesId, SpeciesAsset>,
    assets: &[LoadedAsset],
    coords: &[TileCoord],
    origin: WorldPos,
    prev_origin: WorldPos,
    cam_rel: Vec3,
    shifted: bool,
    clearing: (f64, f64, f64),
    instances: &mut Vec<MeshInstance>,
    impostors: &mut Vec<ImpostorInstance>,
    foliage_count: &mut usize,
) {
    for &coord in coords {
        let Some(tile) = cache.get(coord) else {
            continue;
        };
        for inst in &tile.instances {
            let cdx = inst.world_pos.x - clearing.0;
            let cdz = inst.world_pos.z - clearing.1;
            if cdx * cdx + cdz * cdz < clearing.2 * clearing.2 {
                continue;
            }
            let Some(rule) = blueprint.species(inst.species) else {
                continue;
            };
            let Some(asset_ref) = species_assets.get(&inst.species) else {
                continue;
            };
            let Some(asset) = assets.get(asset_ref.asset) else {
                continue;
            };
            let rel = inst.world_pos.relative_to(origin);
            let prev_rel = if shifted {
                rel
            } else {
                inst.world_pos.relative_to(prev_origin)
            };
            let dist = (rel - cam_rel).length();
            if !dist.is_finite() || dist >= rule.max_draw_distance_m {
                continue;
            }
            let s = inst.tint_shift * 0.07;
            let mut rgb = [1.0 + s * 0.6, 1.0 + s, 1.0 - s * 0.5];
            // Subtle cool-evergreen tint modulation so mountain Scots Pine timberlines read lush
            // evergreen rather than rusty brown.
            if inst.species == SpeciesId(5) {
                rgb = [rgb[0] * 0.78, rgb[1] * 1.08, rgb[2] * 0.84];
            }
            // Craggy Poly Haven boulders: cool mossy granite in the Forest, cool alpine slate on the Mountains,
            // never pale pink potatoes.
            let boulder_tint = match inst.species {
                SpeciesId(4) | SpeciesId(16) => Some([0.54, 0.59, 0.50]),
                SpeciesId(14) => Some([0.62, 0.64, 0.66]),
                _ => None,
            };
            if let Some(t) = boulder_tint {
                rgb = [rgb[0] * t[0], rgb[1] * t[1], rgb[2] * t[2]];
            }
            let rot_scale = Mat4::from_rotation_z(inst.tilt_z)
                * Mat4::from_rotation_x(inst.tilt_x)
                * Mat4::from_rotation_y(inst.yaw)
                * Mat4::from_scale(Vec3::splat(inst.scale));
            let base = Mat4::from_translation(rel) * rot_scale;
            let prev_base = Mat4::from_translation(prev_rel) * rot_scale;
            if let (Some(imp_start), Some(impostor_id)) =
                (rule.impostor_start_m, asset_ref.impostor)
            {
                // The imported tree GLBs are dense (40k-220k triangles); hold full 3D crowns out to 58 m
                // (24 m IGN cross-fade band 46..70 m) where one 128 px atlas tile still matches the
                // on-screen texel density, keeping dense forests above 60 FPS while close-ups keep full 3D crowns.
                let imp_start = imp_start.min(58.0);
                let x0 = (imp_start - 12.0).max(20.0);
                let x1 = imp_start + 12.0;
                if dist < x1 {
                    let mesh_alpha = ((x1 - dist) / (x1 - x0)).clamp(0.0, 1.0);
                    for part in &asset.parts {
                        let mut mi = MeshInstance::new(part.mesh, part.material, base * part.local);
                        mi.prev_transform = prev_base * part.local;
                        mi.tint = [rgb[0], rgb[1], rgb[2], mesh_alpha];
                        let mut flags = InstanceFlags::NONE;
                        // 3D crowns cast shadows out to 50 m (capped below the 75 m spec ceiling to hold 60 FPS;
                        // farther crowns still match the impostor lighting and read as soft canopy shade).
                        if rule.casts_shadow && dist < 50.0 {
                            flags = flags | InstanceFlags::CAST_SHADOW;
                        }
                        if part.has_wind && rule.wind_scale > 0.01 && dist < 110.0 {
                            flags = flags | InstanceFlags::WIND;
                        }
                        mi.flags = flags;
                        if mesh_alpha > 1e-3 {
                            instances.push(mi);
                            *foliage_count += 1;
                        }
                    }
                }
                if dist > x0 {
                    let mut imp = ImpostorInstance::new(impostor_id, rel, inst.scale, inst.yaw);
                    imp.prev_position = prev_rel;
                    imp.tint = rgb;
                    if dist < x1 {
                        imp = imp.with_fade_in(((dist - x0) / (x1 - x0)).clamp(0.0, 1.0));
                    } else if dist > rule.max_draw_distance_m - 100.0 {
                        imp = imp.with_fade_out(
                            ((rule.max_draw_distance_m - dist) / 100.0).clamp(0.0, 1.0),
                        );
                    }
                    impostors.push(imp);
                }
            } else {
                let alpha = ((rule.max_draw_distance_m - dist) / 20.0).clamp(0.0, 1.0);
                if alpha <= 1e-3 {
                    continue;
                }
                for part in &asset.parts {
                    let mut mi = MeshInstance::new(part.mesh, part.material, base * part.local);
                    mi.prev_transform = prev_base * part.local;
                    mi.tint = [rgb[0], rgb[1], rgb[2], alpha];
                    let mut flags = InstanceFlags::NONE;
                    if rule.casts_shadow && dist < 25.0 {
                        flags = flags | InstanceFlags::CAST_SHADOW;
                    }
                    if part.has_wind && rule.wind_scale > 0.01 && dist < 55.0 {
                        flags = flags | InstanceFlags::WIND;
                    }
                    mi.flags = flags;
                    instances.push(mi);
                    *foliage_count += 1;
                }
            }
        }
    }
}

/// Multi-biome bench route from the Proving Ground north edge through the river/forest to the lake basin.
/// Segments sum to ~870 m; four seconds at 180 m/s covers the first 720 m.
const ROUTE: &[(f64, f64)] = &[
    (420.0, 560.0),
    (370.0, 420.0),
    (280.0, 290.0),
    (180.0, 150.0),
    (70.0, 10.0),
    (-80.0, -140.0),
];

fn catmull_f64(p0: f64, p1: f64, p2: f64, p3: f64, t: f64) -> f64 {
    let (t2, t3) = (t * t, t * t * t);
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

struct Route {
    pts: Vec<(f64, f64)>,
    cum: Vec<f64>,
    length: f64,
}

impl Route {
    fn new() -> Self {
        let n = ROUTE.len();
        let subdiv = 16usize;
        let mut pts = Vec::with_capacity((n - 1) * subdiv + 1);
        for i in 0..n - 1 {
            let p0 = ROUTE[i.saturating_sub(1)];
            let p1 = ROUTE[i];
            let p2 = ROUTE[i + 1];
            let p3 = ROUTE[(i + 2).min(n - 1)];
            for s in 0..subdiv {
                let t = s as f64 / subdiv as f64;
                pts.push((
                    catmull_f64(p0.0, p1.0, p2.0, p3.0, t),
                    catmull_f64(p0.1, p1.1, p2.1, p3.1, t),
                ));
            }
        }
        pts.push(*ROUTE.last().unwrap_or(&(0.0, 0.0)));
        let mut cum = Vec::with_capacity(pts.len());
        let mut acc = 0.0;
        cum.push(0.0);
        for w in pts.windows(2) {
            acc += ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt();
            cum.push(acc);
        }
        Self {
            pts,
            cum,
            length: acc,
        }
    }

    fn point_at(&self, dist: f64) -> (f64, f64) {
        if self.pts.is_empty() {
            return (0.0, 0.0);
        }
        let d = dist.clamp(0.0, self.length);
        let mut lo = 0usize;
        let mut hi = self.cum.len() - 1;
        while lo + 1 < hi {
            let mid = (lo + hi) / 2;
            if self.cum[mid] <= d {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let span = (self.cum[hi] - self.cum[lo]).max(1e-6);
        let t = ((d - self.cum[lo]) / span).clamp(0.0, 1.0);
        let a = self.pts[lo];
        let b = self.pts[hi];
        (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
    }
}

fn camera_from_route(terrain: &WorldTerrain, route: &Route, dist: f64) -> Camera {
    let d = dist.clamp(0.0, route.length - 1.0);
    let (x, z) = route.point_at(d);
    let eye = Vec3::new(x as f32, terrain.sample_height(x, z) + 60.0, z as f32);
    let (tx, tz) = route.point_at(d + 140.0);
    let target = Vec3::new(tx as f32, terrain.sample_height(tx, tz) + 20.0, tz as f32);
    Camera::look_at(eye, target, 65f32.to_radians())
}

/// Wire `--season` through the `EnvironmentController` and push its seasonal foliage tint to the renderer.
fn apply_cli_season(scene: &mut TerrainScene, renderer: &mut Renderer, cli: &Cli) {
    use environment_controller::Season;
    let season = match cli.season {
        Some(crate::cli::SeasonArg::Spring) => Season::Spring,
        Some(crate::cli::SeasonArg::Summer) => Season::Summer,
        Some(crate::cli::SeasonArg::Autumn) => Season::Autumn,
        Some(crate::cli::SeasonArg::Winter) => Season::Winter,
        None => return,
    };
    scene.set_season(season);
    renderer.set_season_tint(scene.environment.snapshot().foliage_season_tint);
}

pub fn run_capture(
    cli: &Cli,
    view_names: &[String],
    out: &std::path::Path,
    warmup: u32,
) -> Result<(), String> {
    let (w, h) = cli.size.unwrap_or((1280, 800));
    let mut settings = terrain_render_settings(cli.preset.unwrap_or(QualityPreset::High));
    if let Some(d) = cli.debug_view {
        settings.debug_view = d;
    }
    settings.auto_exposure = false;
    cli.apply_overrides(&mut settings);
    settings.dynamic_resolution = false;
    let motion_frames: usize = std::env::var("NOCTURNE_TERRAIN_MOTION_FRAMES")
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(1);
    let gpu = create_device(None)?;
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, settings);
    let mut scene = TerrainScene::new(&mut renderer, cli.time_of_day.unwrap_or(10.0));
    scene.set_weather_preset(&mut renderer, cli.weather.unwrap_or(WeatherPreset::Clear));
    apply_cli_season(&mut scene, &mut renderer, cli);
    let terrain = scene.pool.terrain.clone();
    let mut step = FixedStep::manual(1);
    for name in view_names {
        let view_def = VIEWS
            .iter()
            .find(|v| v.name == name.as_str())
            .ok_or_else(|| format!("unknown view '{name}' (see --list-views)"))?;
        let cam = scene
            .select_view(name)
            .ok_or_else(|| format!("unknown view '{name}' (see --list-views)"))?;
        let focus = WorldPos::from_vec3(cam.pos);
        let stats = scene.prewarm(&mut renderer, focus, Duration::from_secs(6));
        let mesh_stats = scene.pool.mesh_stats();
        println!(
            "  terrain {name}: {} active tiles, {} uploaded, {} reused, {} evicted",
            stats.active_tiles, mesh_stats.allocated, mesh_stats.reused, scene.pool.total_evictions
        );
        for _ in 0..warmup {
            step.advance(0.0);
            scene.tick();
        }
        renderer.reset_history();
        scene.reset_history();
        let t = step.sim_time() as f32;
        let dt = step.dt();
        // Settle multi-bounce GI before the stills (bounded loop so captures always show settled probe light).
        let t_gi = Instant::now();
        let mut gi_iters = 0u32;
        loop {
            let f = scene.frame(&mut renderer, cam, 1.0, t, dt);
            let _ = renderer.render_to_rgba8(&f);
            gi_iters += 1;
            if !renderer.gi_pending() || gi_iters >= 40 || t_gi.elapsed().as_secs_f32() >= 3.0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        println!(
            "  gi {name}: {} iterations ({:.2}s, pending {})",
            gi_iters,
            t_gi.elapsed().as_secs_f32(),
            renderer.gi_pending()
        );
        for _ in 0..cli.converge.max(1) {
            let f = scene.frame(&mut renderer, cam, 1.0, t, dt);
            let _ = renderer.render_to_rgba8(&f);
        }
        let (px, st) = {
            let f = scene.frame(&mut renderer, cam, 1.0, t, dt);
            renderer.render_to_rgba8_with_stats(&f)
        };
        println!(
            "  geometry {}: main view {:.3} M tris, all passes {:.2} M, {} draw calls, {} instances drawn / {} culled",
            name,
            st.triangles_main_view as f64 / 1e6,
            st.triangles as f64 / 1e6,
            st.draw_calls,
            st.instances_drawn,
            st.instances_culled
        );
        println!(
            "  foliage {}: {} foliage tiles, {} 3D foliage instances, {} impostor instances, {} grass blades ({} anchors), {} grass rebuilds",
            name,
            scene.last_foliage_tiles,
            scene.last_foliage_instances,
            scene.last_impostor_instances,
            grass_total_blades(),
            grass_total_anchors(),
            scene.grass_rebuilds
        );
        let path = out.join(format!("{name}.png"));
        crate::modes::capture::write_png(&path, w, h, &px)?;
        println!("captured {} ({}x{}) -> {}", name, w, h, path.display());
        if motion_frames > 1 {
            let dx = view_def.target_xz.0 - view_def.eye_xz.0;
            let dz = view_def.target_xz.1 - view_def.eye_xz.1;
            let len = (dx * dx + dz * dz).sqrt().max(1e-6);
            let (fwd_x, fwd_z) = (dx / len, dz / len);
            let (mut wx, mut wz) = view_def.eye_xz;
            let target_h = terrain.sample_height(view_def.target_xz.0, view_def.target_xz.1);
            let target = Vec3::new(
                view_def.target_xz.0 as f32,
                target_h + view_def.target_dy,
                view_def.target_xz.1 as f32,
            );
            for k in 0..motion_frames {
                let (cam_k, t_k) = if k == 0 {
                    (cam, t)
                } else {
                    wx += fwd_x * 1.2;
                    wz += fwd_z * 1.2;
                    step.advance(0.0);
                    step.advance(0.0);
                    let eye_h = terrain.sample_height(wx, wz);
                    let eye = Vec3::new(wx as f32, eye_h + view_def.eye_dy, wz as f32);
                    let cam_k = Camera::look_at(eye, target, view_def.fov_deg.to_radians());
                    scene.prewarm(
                        &mut renderer,
                        WorldPos::from_vec3(cam_k.pos),
                        Duration::from_secs(2),
                    );
                    (cam_k, step.sim_time() as f32)
                };
                let px_k = {
                    let f = scene.frame(&mut renderer, cam_k, 1.0, t_k, step.dt());
                    renderer.render_to_rgba8(&f)
                };
                let mpath = out.join(format!("{name}_f{k:02}.png"));
                crate::modes::capture::write_png(&mpath, w, h, &px_k)?;
                println!("  motion {} f{:02} -> {}", name, k, mpath.display());
            }
        }
    }
    if cli.video_frames > 0 {
        let name = if view_names.iter().any(|n| n == "rain_village_day") {
            "rain_village_day"
        } else {
            view_names.first().map(String::as_str).unwrap_or("village_lane")
        };
        let cam = scene
            .select_view(name)
            .ok_or_else(|| format!("unknown view '{name}' for --video"))?;
        let focus = WorldPos::from_vec3(cam.pos);
        scene.prewarm(&mut renderer, focus, Duration::from_secs(6));
        renderer.reset_history();
        for k in 0..cli.video_frames {
            let t = k as f32 / 30.0;
            let f = scene.frame(&mut renderer, cam, 1.0, t, 1.0 / 30.0);
            let px = renderer.render_to_rgba8(&f);
            let path = out.join(format!("video_{k:04}.png"));
            crate::modes::capture::write_png(&path, w, h, &px)?;
        }
        println!("rendered {} video frames ({}x{}) -> {}", cli.video_frames, w, h, out.display());
    }
    let errs = gpu.errors();
    if errs > 0 {
        return Err(format!("{errs} wgpu errors during capture"));
    }
    Ok(())
}

pub fn run_bench(cli: &Cli, seconds: f32) -> Result<(), String> {
    let (w, h) = cli.size.unwrap_or((1920, 1200));
    let mut settings = terrain_render_settings(cli.preset.unwrap_or(QualityPreset::High));
    if let Some(d) = cli.debug_view {
        settings.debug_view = d;
    }
    cli.apply_overrides(&mut settings);
    let gpu = create_device(None)?;
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, settings);
    let pipelined = cli.pipelined;
    renderer.set_sync_timings(!pipelined);
    let mut scene = TerrainScene::new(&mut renderer, cli.time_of_day.unwrap_or(10.0));
    scene.set_weather_preset(&mut renderer, cli.weather.unwrap_or(WeatherPreset::Clear));
    apply_cli_season(&mut scene, &mut renderer, cli);
    let target = renderer.device().create_texture(&wgpu::TextureDescriptor {
        label: Some("terrain bench target"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = target.create_view(&Default::default());
    let timed = (seconds * 60.0) as usize;
    let total = timed + WARMUP_FRAMES;
    let mut rec = Recorder::default();
    let mut render_size = (0, 0);
    let mut active_sum = 0.0f64;
    let mut foliage_mesh_sum = 0.0f64;
    let mut impostor_sum = 0.0f64;
    let mut active_n = 0usize;
    let mut peak_upload_ms = 0.0f32;
    const MAX_IN_FLIGHT: usize = 2;
    let done = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut submitted = 0usize;
    let mut last = Instant::now();
    for fi in 0..total {
        let k = fi.saturating_sub(WARMUP_FRAMES);
        // Warm up only the starting point (camera held at route distance 0); then stream live while flying.
        let route_seconds = if fi < WARMUP_FRAMES {
            0.0
        } else {
            k as f32 * nocturne_core::SIM_DT
        };
        let cam = scene.bench_camera(route_seconds);
        let t0 = Instant::now();
        let frame = scene.frame(
            &mut renderer,
            cam,
            1.0,
            route_seconds,
            nocturne_core::SIM_DT,
        );
        let stats = renderer.render(&frame, &view);
        let ms = if pipelined {
            submitted += 1;
            let d = done.clone();
            renderer.queue().on_submitted_work_done(move || {
                d.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            });
            while submitted - done.load(std::sync::atomic::Ordering::Acquire) > MAX_IN_FLIGHT {
                let _ = renderer.device().poll(wgpu::PollType::Poll);
                std::thread::sleep(std::time::Duration::from_micros(100));
            }
            let now = Instant::now();
            let ms = now.duration_since(last).as_secs_f32() * 1000.0;
            last = now;
            ms
        } else {
            renderer.wait_idle();
            t0.elapsed().as_secs_f32() * 1000.0
        };
        render_size = stats.render_size;
        if fi >= WARMUP_FRAMES {
            active_sum += scene.pool.active_len() as f64;
            foliage_mesh_sum += scene.last_foliage_instances as f64;
            impostor_sum += scene.last_impostor_instances as f64;
            active_n += 1;
            peak_upload_ms = peak_upload_ms.max(scene.last_stream_ms);
        }
        rec.push(ms, &stats);
    }
    if pipelined {
        renderer.wait_idle();
    }
    let errs = gpu.errors();
    let active_avg = if active_n > 0 {
        active_sum / active_n as f64
    } else {
        0.0
    };
    let foliage_mesh_avg = if active_n > 0 {
        foliage_mesh_sum / active_n as f64
    } else {
        0.0
    };
    let impostor_avg = if active_n > 0 {
        impostor_sum / active_n as f64
    } else {
        0.0
    };
    let mesh_stats = scene.pool.mesh_stats();
    let extra = format!(
        "\"terrain_streaming\": {{\"active_tiles_avg\": {:.1}, \"tiles_uploaded\": {}, \"tiles_reused\": {}, \"tiles_evicted\": {}, \"origin_shifts\": {}, \"mesh_pool_count\": {}, \"peak_upload_ms\": {:.3}}}, \"foliage\": {{\"tiles_cached\": {}, \"mesh_instances_avg\": {:.1}, \"impostor_instances_avg\": {:.1}, \"grass_blades\": {}, \"grass_rebuilds\": {}, \"impostor_species\": {}}}",
        active_avg,
        mesh_stats.allocated,
        mesh_stats.reused,
        scene.pool.total_evictions,
        scene.pool.origin_shifts,
        renderer.mesh_count(),
        peak_upload_ms,
        scene.foliage_cache.active_tiles(),
        foliage_mesh_avg,
        impostor_avg,
        grass_total_blades(),
        scene.grass_rebuilds,
        scene.impostor_species
    );
    println!(
        "{}",
        rec.json_with_extra(
            &gpu.info.name,
            &settings,
            (w, h),
            render_size,
            seconds,
            false,
            &extra
        )
    );
    if errs > 0 {
        return Err(format!("{errs} wgpu errors during bench"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_names_are_unique_and_include_all_sixteen_shots() {
        let names: Vec<&str> = VIEWS.iter().map(|v| v.name).collect();
        assert_eq!(names.len(), 23);
        for (i, a) in names.iter().enumerate() {
            for b in &names[i + 1..] {
                assert_ne!(a, b);
            }
        }
        for want in [
            "mountains",
            "forest",
            "river_lake",
            "coast",
            "desert_oasis",
            "grassland",
            "proving_ground",
            "overview",
            "forest_floor",
            "grassland_low",
            "desert_close",
            "mountain_pines",
            "village_exterior",
            "village_lane",
            "cottage_interior",
            "forest_canopy",
            "rain_village_day",
            "storm_village_night",
            "storm_cottage_interior",
            "snow_village_day",
            "tracks_closeup",
            "blizzard_village_day",
            "autumn_golden_hour",
        ] {
            assert!(names.contains(&want), "missing view {want}");
        }
    }

    #[test]
    fn close_up_views_sit_in_their_intended_biomes_and_biome_areas_are_populated() {
        use nocturne_foliage::{scatter_tile, test_ground_foliage};
        use nocturne_terrain::BiomeKind;
        let terrain = WorldTerrain::new(TerrainConfig::default());
        let bp = test_ground_foliage(42);
        let expected = [
            ("forest_floor", BiomeKind::Forest),
            ("grassland_low", BiomeKind::Grassland),
            ("desert_close", BiomeKind::Desert),
            ("mountain_pines", BiomeKind::Mountains),
        ];
        for (name, biome) in expected {
            let v = VIEWS
                .iter()
                .find(|v| v.name == name)
                .expect("close-up view present");
            let s = terrain.sample_biome(v.eye_xz.0, v.eye_xz.1);
            assert_eq!(
                s.dominant, biome,
                "{name} eye sits in {:?}, expected {biome:?}",
                s.dominant
            );
            assert_eq!(s.road_blend, 0.0, "{name} eye is on a road");
            assert_eq!(s.water_depth, 0.0, "{name} eye is underwater");
            let tile =
                WorldPos::new(v.eye_xz.0, 0.0, v.eye_xz.1).tile_coord(terrain.config().tile_size);
            let scattered = scatter_tile(tile, &terrain, &bp);
            assert!(
                !scattered.instances.is_empty(),
                "{name} tile has no scattered foliage"
            );
            let g = bp.sample_grass_at(&terrain, v.eye_xz.0, v.eye_xz.1);
            if biome != BiomeKind::Desert {
                assert!(
                    g.density > 0.25,
                    "{name} ground grass density {} too low",
                    g.density
                );
            }
        }
        // Grassland close-up is a full-density meadow.
        let gv = VIEWS.iter().find(|v| v.name == "grassland_low").unwrap();
        let gg = bp.sample_grass_at(&terrain, gv.eye_xz.0, gv.eye_xz.1);
        assert!(
            gg.density > 0.8,
            "grassland_low grass density {}",
            gg.density
        );
    }

    #[test]
    fn close_up_view_lenses_are_clear_of_tree_trunks() {
        use nocturne_foliage::{scatter_tile, test_ground_foliage, FoliageClass};
        let terrain = WorldTerrain::new(TerrainConfig::default());
        let bp = test_ground_foliage(42);
        for name in [
            "forest_floor",
            "grassland_low",
            "desert_close",
            "mountain_pines",
        ] {
            let v = VIEWS
                .iter()
                .find(|v| v.name == name)
                .expect("close-up view present");
            let cam = v.camera(&terrain);
            let fwd = cam.forward();
            let flen = (fwd.x * fwd.x + fwd.z * fwd.z).sqrt().max(1e-6);
            let (fx, fz) = (fwd.x / flen, fwd.z / flen);
            let tile_size = terrain.config().tile_size;
            let eye_tile = WorldPos::new(v.eye_xz.0, 0.0, v.eye_xz.1).tile_coord(tile_size);
            for tz in (eye_tile.tz - 1)..=(eye_tile.tz + 1) {
                for tx in (eye_tile.tx - 1)..=(eye_tile.tx + 1) {
                    let tile = scatter_tile(TileCoord::new(tx, tz), &terrain, &bp);
                    for inst in &tile.instances {
                        let Some(rule) = bp.species(inst.species) else {
                            continue;
                        };
                        if rule.class != FoliageClass::Tree {
                            continue;
                        }
                        let dx = inst.world_pos.x - v.eye_xz.0;
                        let dz = inst.world_pos.z - v.eye_xz.1;
                        let dist = (dx * dx + dz * dz).sqrt();
                        let along = dx * fx as f64 + dz * fz as f64;
                        let lateral = (dx * fz as f64 - dz * fx as f64).abs();
                        assert!(
                            dist > 4.0,
                            "{name}: {} tree at {:.1} m from lens",
                            rule.name,
                            dist
                        );
                        assert!(
                            !(along > 0.0 && along < 28.0 && lateral < 2.2),
                            "{name}: {} tree blocks lens centre at {along:.1} m ahead, lateral {lateral:.2} m",
                            rule.name
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn view_cameras_stay_above_ground() {
        let terrain = WorldTerrain::new(TerrainConfig::default());
        for v in VIEWS {
            let cam = v.camera(&terrain);
            let gh = terrain.sample_height(cam.pos.x as f64, cam.pos.z as f64);
            assert!(
                cam.pos.y >= gh + 1.0,
                "{} eye y {} below ground {}",
                v.name,
                cam.pos.y,
                gh
            );
            let target_dir = (v.target_xz.0 as f32, v.target_xz.1 as f32);
            assert!(
                (target_dir.0 - cam.pos.x).abs() + (target_dir.1 - cam.pos.z).abs() > 1.0,
                "{} coincident eye/target",
                v.name
            );
            assert!(cam.forward().is_finite());
        }
    }

    #[test]
    fn exported_plant_glbs_load_with_nonzero_triangles_and_finite_bounds() {
        let root = workspace_asset_root();
        for rel in [
            "assets/plants/european-beech/european-beech-53.glb",
            "assets/plants/paper-birch/paper-birch-67.glb",
            "assets/plants/douglas-fir/douglas-fir-79.glb",
            "assets/plants/mossy-fallen-timber/mossy-fallen-timber-31.glb",
            "assets/plants/oxeye-daisy/oxeye-daisy-19.glb",
            "assets/plants/blue-agave/blue-agave-41.glb",
        ] {
            let path = root.join(rel);
            let model = load_glb_file(&path)
                .unwrap_or_else(|e| panic!("{} failed to load: {e}", path.display()));
            let tris: usize = model.parts.iter().map(|p| p.mesh.triangle_count()).sum();
            assert!(tris > 0, "{rel} has zero triangles");
            let bounds = model_bounds(&model);
            let finite = bounds.min.is_finite() && bounds.max.is_finite();
            assert!(finite, "{rel} has non-finite bounds: {:?}", bounds);
            println!(
                "{rel}: {} parts, {} materials, {tris} tris, bounds {:?}..{:?}",
                model.parts.len(),
                model.materials.len(),
                bounds.min,
                bounds.max
            );
        }
    }

    #[test]
    fn route_covers_multiple_biomes_and_keeps_camera_above_ground() {
        use nocturne_terrain::BiomeKind;
        let terrain = WorldTerrain::new(TerrainConfig::default());
        let scene_terrain = &terrain;
        let route = Route::new();
        assert!(
            route.length > 650.0 && route.length < 900.0,
            "route length {}",
            route.length
        );
        let mut kinds = std::collections::HashSet::new();
        for i in 0..=40 {
            let dist = 720.0 * i as f64 / 40.0;
            let (x, z) = route.point_at(dist);
            kinds.insert(terrain.sample_biome(x, z).dominant);
            let cam = camera_from_route(scene_terrain, &route, dist);
            let gh = terrain.sample_height(cam.pos.x as f64, cam.pos.z as f64);
            assert!(
                (cam.pos.y - (gh + 60.0)).abs() < 0.05,
                "camera height off route at {dist}"
            );
        }
        assert!(
            kinds.contains(&BiomeKind::ProvingGround),
            "route biomes: {kinds:?}"
        );
        assert!(
            kinds.len() >= 3,
            "expected several biomes along the route, got {kinds:?}"
        );
    }

    #[test]
    fn village_site_is_gentle_grounded_and_clearing_keeps_cottages_clear() {
        use nocturne_foliage::{scatter_tile, test_ground_foliage};
        use nocturne_terrain::TerrainConfig;
        let terrain = WorldTerrain::new(TerrainConfig::default());
        let bp = test_ground_foliage(42);
        for (i, p) in COTTAGES.iter().enumerate() {
            let (wx, wz) = cottage_center(p);
            let (s, c) = p.yaw.sin_cos();
            let hx = p.spec.width_m * 0.5 + 0.30;
            let hz = p.spec.depth_m * 0.5 + 0.30;
            let mut hmin = f32::INFINITY;
            let mut hmax = f32::NEG_INFINITY;
            for (sx, sz) in [(hx, hz), (-hx, hz), (hx, -hz), (-hx, -hz)] {
                let rx = wx + (sx * c + sz * s) as f64;
                let rz = wz + (-sx * s + sz * c) as f64;
                let h = terrain.sample_height(rx, rz);
                hmin = hmin.min(h);
                hmax = hmax.max(h);
            }
            let base = cottage_base_y(&terrain, p);
            assert!(
                hmin - (base - 1.0) > -0.05,
                "cottage {i} floating corner: min {hmin} base-1 {}",
                base - 1.0
            );
            assert!(
                hmax <= base && base - hmax < 0.08,
                "cottage {i} sits below terrain"
            );
            let b = terrain.sample_biome(wx, wz);
            assert!(
                b.road_blend == 0.0 && b.dirt_track_blend == 0.0 && b.water_depth == 0.0,
                "cottage {i} on road/water"
            );
            let n = terrain.sample_normal(wx, wz, 2.0);
            let slope = n.y.clamp(-1.0, 1.0).acos().to_degrees();
            assert!(slope < 12.0, "cottage {i} slope {slope:.1} deg");
        }
        assert!(hamlet_grass_excluded(
            cottage_center(&COTTAGES[0]).0,
            cottage_center(&COTTAGES[0]).1
        ));
        assert!(!hamlet_grass_excluded(
            HAMLET_CENTER.0 - 40.0,
            HAMLET_CENTER.1
        ));
        // Foliage scatter clears the hamlet radius but forest remains nearby.
        let mut trees_near = 0;
        let tile = WorldPos::new(FOREST_CANOPY_CENTER.0, 0.0, FOREST_CANOPY_CENTER.1)
            .tile_coord(terrain.config().tile_size);
        for tz in (tile.tz - 1)..=(tile.tz + 1) {
            for tx in (tile.tx - 1)..=(tile.tx + 1) {
                let st = scatter_tile(TileCoord::new(tx, tz), &terrain, &bp);
                for inst in &st.instances {
                    if let Some(rule) = bp.species(inst.species) {
                        if rule.class == FoliageClass::Tree {
                            let dx = inst.world_pos.x - FOREST_CANOPY_CENTER.0;
                            let dz = inst.world_pos.z - FOREST_CANOPY_CENTER.1;
                            if dx * dx + dz * dz < 35.0 * 35.0 {
                                trees_near += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(
            trees_near >= 10,
            "forest_canopy view has only {trees_near} nearby trees"
        );
    }

    #[test]
    fn legacy_views_catalog_remains_described() {
        assert!(!crate::views::VIEWS.is_empty());
        for view in crate::views::VIEWS {
            assert!(!view.name.is_empty() && !view.about.is_empty(), "view {} lost its description", view.name);
        }
    }

}
