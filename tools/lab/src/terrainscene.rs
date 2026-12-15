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
use nocturne_core::time::FixedStep;
use nocturne_core::{TextureData, TextureKind};
use nocturne_procgen::noise::{pfbm2xy, pworley2xy};
use nocturne_render::*;
use nocturne_terrain::{
    OriginShifter, StreamConfig, StreamStats, TerrainConfig, TerrainStreamer, TileCoord, WorldPos, WorldTerrain, MAX_LOD,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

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
];

impl TerrainView {
    /// Evaluate the eye/target heights from the terrain so the shot stays above ground.
    pub fn camera(&self, terrain: &WorldTerrain) -> Camera {
        let eye_h = terrain.sample_height(self.eye_xz.0, self.eye_xz.1);
        let target_h = terrain.sample_height(self.target_xz.0, self.target_xz.1);
        let eye = Vec3::new(self.eye_xz.0 as f32, eye_h + self.eye_dy, self.eye_xz.1 as f32);
        let target = Vec3::new(self.target_xz.0 as f32, target_h + self.target_dy, self.target_xz.1 as f32);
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
                self.mesh_pool.release((old.lod as usize).min(MAX_LOD as usize), old.mesh);
                self.total_evictions += 1;
            }
        }
        for tile in &step.ready_tiles {
            let lod = tile.lod.min(MAX_LOD);
            let existing = self.active.get(&tile.coord).map(|old| (old.mesh, old.lod.min(MAX_LOD) as usize));
            match self.mesh_pool.acquire_or_update(renderer, lod as usize, existing, &tile.mesh) {
                Ok(mesh) => {
                    self.active.insert(tile.coord, ActiveTile { mesh, lod, origin: tile.origin });
                }
                Err(e) => {
                    eprintln!("[terrain] mesh pool update failed for tile {:?} LOD {lod}: {e}", tile.coord);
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
    pub fn rebuild_instances(&mut self, focus: WorldPos, material: MaterialId, instances: &mut Vec<MeshInstance>) -> bool {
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
            let prev_transform = if shifted { transform } else { Mat4::from_translation(t.origin.relative_to(prev_origin)) };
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
/// neutral high-key micro-grain albedo (linear 0.82..1.00) keeps the vertex biome colours true, the multi-frequency
/// normal gives crisp grazing-light relief, and ORM carries subtle micro-AO and varied roughness with zero metal.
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
    let at = |x: i32, y: i32| heights[(y.rem_euclid(n as i32) as usize) * n + x.rem_euclid(n as i32) as usize];
    let peb = |x: i32, y: i32| pebble[(y.rem_euclid(n as i32) as usize) * n + x.rem_euclid(n as i32) as usize];
    let enc = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    let to_srgb = |c: f32| {
        let c = c.clamp(0.0, 1.0);
        enc(if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 })
    };
    let mut albedo = TextureData::new(n as u32, n as u32, TextureKind::Srgb);
    let mut normal = TextureData::new(n as u32, n as u32, TextureKind::Linear);
    let mut orm = TextureData::new(n as u32, n as u32, TextureKind::Linear);
    const NORMAL_STRENGTH: f32 = 1.8;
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
            let g = 0.91 + 0.09 * fine_grit[y as usize * n + x as usize];
            albedo.put(x as u32, y as u32, [to_srgb(g * 0.995), to_srgb(g), to_srgb(g * 0.985), 255]);
            normal.put(x as u32, y as u32, [enc(nv.x * 0.5 + 0.5), enc(nv.y * 0.5 + 0.5), enc(nv.z * 0.5 + 0.5), 255]);
            let ao = 0.80 + 0.20 * (0.45 + 0.55 * hc).clamp(0.0, 1.0);
            let rough = (0.78 + 0.16 * (p * 0.6 + (1.0 - hc) * 0.4)).clamp(0.78, 0.94);
            orm.put(x as u32, y as u32, [enc(ao), enc(rough), 0, enc(hc)]);
        }
    }
    textures::PbrSet { albedo, normal, orm }
}

/// World-space water plane cached at scene start from `WorldTerrain::water_bodies()`.
#[derive(Clone, Copy, Debug)]
struct WaterWorld {
    level: f32,
    center_x: f64,
    center_z: f64,
    half_extent: Vec2,
    depth: f32,
    ocean: bool,
    wave_scale: f32,
}

/// Largest bounded (lake/oasis/river) water bodies drawn per frame. The water pass draws its full camera-centred
/// grid for every body, so the scene keeps the major basins and drops the thousands of tiny river micro-patches.
const MAX_BOUNDED_WATER_BODIES: usize = 4;

pub struct TerrainScene {
    pub pool: GpuTerrainPool,
    pub material: MaterialId,
    instances: Vec<MeshInstance>,
    water: Vec<WaterBody>,
    water_world: Vec<WaterWorld>,
    ui: UiDrawList,
    pub time_of_day: f32,
    render_origin: WorldPos,
    focus: WorldPos,
    /// Time spent inside the streaming/upload step of the latest frame (ms), for the bench `peak_upload_ms`.
    pub last_stream_ms: f32,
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
                        half_extent: Vec2::new(body.half_extent[0].max(0.5), body.half_extent[1].max(0.5)),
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
        water_world.extend(bounded.into_iter().take(MAX_BOUNDED_WATER_BODIES).map(|(_, w)| w));
        let pool = GpuTerrainPool::new(terrain, stream_config(), initial_focus);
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
        Self {
            pool,
            material,
            instances: Vec::new(),
            water: Vec::new(),
            water_world,
            ui: UiDrawList::default(),
            time_of_day,
            render_origin: WorldPos::ORIGIN,
            focus: initial_focus,
            last_stream_ms: 0.0,
        }
    }

    pub fn select_view(&mut self, name: &str) -> Option<Camera> {
        let view = VIEWS.iter().find(|v| v.name == name)?;
        Some(view.camera(self.pool.terrain.as_ref()))
    }

    pub fn start_camera(&self) -> Camera {
        VIEWS
            .iter()
            .find(|v| v.name == "river_lake")
            .map(|v| v.camera(self.pool.terrain.as_ref()))
            .unwrap_or_else(|| Camera::look_at(Vec3::new(-420.0, 120.0, -420.0), Vec3::ZERO, 62f32.to_radians()))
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

    /// Synchronously pull every desired tile for `focus` into the GPU pool (capture only; the bench streams live).
    pub fn prewarm(&mut self, renderer: &mut Renderer, focus: WorldPos, max_wait: Duration) -> StreamStats {
        let deadline = Instant::now() + max_wait;
        const MAX_STEPS: usize = 1200;
        for _ in 0..MAX_STEPS {
            let stats = self.pool.step(renderer, focus);
            if stats.pending_jobs == 0 && stats.ready_backlog == 0 {
                return stats;
            }
            if Instant::now() >= deadline {
                eprintln!(
                    "[terrain] prewarm timed out: {} active tiles, {} pending jobs, {} backlog",
                    stats.active_tiles, stats.pending_jobs, stats.ready_backlog
                );
                return stats;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        self.pool.streamer.stats()
    }

    /// Stream around the camera, update the floating origin, water planes and instances, then build the frame.
    pub fn frame<'a>(&'a mut self, renderer: &mut Renderer, camera_world: Camera, _alpha: f32, time: f32, dt: f32) -> RenderFrame<'a> {
        let focus = WorldPos::from_vec3(camera_world.pos);
        let t0 = Instant::now();
        let _stats = self.pool.step(renderer, focus);
        self.last_stream_ms = t0.elapsed().as_secs_f32() * 1000.0;
        self.focus = focus;
        let shifted = self.pool.rebuild_instances(focus, self.material, &mut self.instances);
        if shifted {
            // Origin snap teleports every relative transform: reset TAA history and shadow layers (including
            // WORLD_SLOT) so neither smears or keeps stale casters across the cut.
            renderer.reset_history();
        }
        self.render_origin = self.pool.shifter.origin();
        self.build_water();
        let rel_pos = WorldPos::from_vec3(camera_world.pos).relative_to(self.render_origin);
        let camera = Camera { pos: rel_pos, ..camera_world };
        RenderFrame {
            camera,
            time,
            dt,
            env: Environment::at_time(self.time_of_day),
            instances: &self.instances,
            lights: &[],
            particles: &[],
            decals: &[],
            lines: &[],
            ui: &self.ui,
            water: &self.water,
            grass: None,
            impostors: &[],
        }
    }

    fn build_water(&mut self) {
        self.water.clear();
        let origin = self.render_origin;
        for w in &self.water_world {
            let rel = WorldPos::new(w.center_x, 0.0, w.center_z).relative_to(origin);
            let center = Vec2::new(rel.x, rel.z);
            if w.ocean {
                let mut ocean = WaterBody::ocean(w.level);
                ocean.center = center;
                ocean.half_extent = w.half_extent;
                ocean.depth = w.depth;
                self.water.push(ocean);
            } else {
                let mut pond = WaterBody::pond(w.level, center, w.half_extent, w.depth);
                pond.wave_scale = w.wave_scale;
                self.water.push(pond);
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
    0.5 * ((2.0 * p1) + (-p0 + p2) * t + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2 + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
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
                pts.push((catmull_f64(p0.0, p1.0, p2.0, p3.0, t), catmull_f64(p0.1, p1.1, p2.1, p3.1, t)));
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
        Self { pts, cum, length: acc }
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

pub fn run_capture(cli: &Cli, view_names: &[String], out: &std::path::Path, warmup: u32) -> Result<(), String> {
    let (w, h) = cli.size.unwrap_or((1280, 800));
    let mut settings = RenderSettings::preset(cli.preset.unwrap_or(QualityPreset::High));
    if let Some(d) = cli.debug_view {
        settings.debug_view = d;
    }
    settings.auto_exposure = false;
    cli.apply_overrides(&mut settings);
    settings.dynamic_resolution = false;
    let gpu = create_device(None)?;
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, settings);
    let mut scene = TerrainScene::new(&mut renderer, cli.time_of_day.unwrap_or(10.0));
    let mut step = FixedStep::manual(1);
    for name in view_names {
        let cam = scene.select_view(name).ok_or_else(|| format!("unknown view '{name}' (see --list-views)"))?;
        let focus = WorldPos::from_vec3(cam.pos);
        let stats = scene.prewarm(&mut renderer, focus, Duration::from_secs(6));
        let mesh_stats = scene.pool.mesh_stats();
        println!("  terrain {name}: {} active tiles, {} uploaded, {} reused, {} evicted", stats.active_tiles, mesh_stats.allocated, mesh_stats.reused, scene.pool.total_evictions);
        for _ in 0..warmup {
            step.advance(0.0);
            scene.tick();
        }
        renderer.reset_history();
        scene.reset_history();
        let t = step.sim_time() as f32;
        let dt = step.dt();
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
        let path = out.join(format!("{name}.png"));
        crate::modes::capture::write_png(&path, w, h, &px)?;
        println!("captured {} ({}x{}) -> {}", name, w, h, path.display());
    }
    let errs = gpu.errors();
    if errs > 0 {
        return Err(format!("{errs} wgpu errors during capture"));
    }
    Ok(())
}

pub fn run_bench(cli: &Cli, seconds: f32) -> Result<(), String> {
    let (w, h) = cli.size.unwrap_or((1920, 1200));
    let mut settings = RenderSettings::preset(cli.preset.unwrap_or(QualityPreset::High));
    if let Some(d) = cli.debug_view {
        settings.debug_view = d;
    }
    cli.apply_overrides(&mut settings);
    let gpu = create_device(None)?;
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, settings);
    let pipelined = cli.pipelined;
    renderer.set_sync_timings(!pipelined);
    let mut scene = TerrainScene::new(&mut renderer, cli.time_of_day.unwrap_or(10.0));
    let target = renderer.device().create_texture(&wgpu::TextureDescriptor {
        label: Some("terrain bench target"),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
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
    let mut active_n = 0usize;
    let mut peak_upload_ms = 0.0f32;
    const MAX_IN_FLIGHT: usize = 2;
    let done = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut submitted = 0usize;
    let mut last = Instant::now();
    for fi in 0..total {
        let k = fi.saturating_sub(WARMUP_FRAMES);
        // Warm up only the starting point (camera held at route distance 0); then stream live while flying.
        let route_seconds = if fi < WARMUP_FRAMES { 0.0 } else { k as f32 * nocturne_core::SIM_DT };
        let cam = scene.bench_camera(route_seconds);
        let t0 = Instant::now();
        let frame = scene.frame(&mut renderer, cam, 1.0, route_seconds, nocturne_core::SIM_DT);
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
            active_n += 1;
            peak_upload_ms = peak_upload_ms.max(scene.last_stream_ms);
        }
        rec.push(ms, &stats);
    }
    if pipelined {
        renderer.wait_idle();
    }
    let errs = gpu.errors();
    let active_avg = if active_n > 0 { active_sum / active_n as f64 } else { 0.0 };
    let mesh_stats = scene.pool.mesh_stats();
    let extra = format!(
        "\"terrain_streaming\": {{\"active_tiles_avg\": {:.1}, \"tiles_uploaded\": {}, \"tiles_reused\": {}, \"tiles_evicted\": {}, \"origin_shifts\": {}, \"mesh_pool_count\": {}, \"peak_upload_ms\": {:.3}}}",
        active_avg,
        mesh_stats.allocated,
        mesh_stats.reused,
        scene.pool.total_evictions,
        scene.pool.origin_shifts,
        renderer.mesh_count(),
        peak_upload_ms
    );
    println!("{}", rec.json_with_extra(&gpu.info.name, &settings, (w, h), render_size, seconds, false, &extra));
    if errs > 0 {
        return Err(format!("{errs} wgpu errors during bench"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_names_are_unique_and_include_the_eight_shots() {
        let names: Vec<&str> = VIEWS.iter().map(|v| v.name).collect();
        assert_eq!(names.len(), 8);
        for (i, a) in names.iter().enumerate() {
            for b in &names[i + 1..] {
                assert_ne!(a, b);
            }
        }
        for want in ["mountains", "forest", "river_lake", "coast", "desert_oasis", "grassland", "proving_ground", "overview"] {
            assert!(names.contains(&want), "missing view {want}");
        }
    }

    #[test]
    fn view_cameras_stay_above_ground() {
        let terrain = WorldTerrain::new(TerrainConfig::default());
        for v in VIEWS {
            let cam = v.camera(&terrain);
            let gh = terrain.sample_height(cam.pos.x as f64, cam.pos.z as f64);
            assert!(cam.pos.y >= gh + 1.0, "{} eye y {} below ground {}", v.name, cam.pos.y, gh);
            let target_dir = (v.target_xz.0 as f32, v.target_xz.1 as f32);
            assert!((target_dir.0 - cam.pos.x).abs() + (target_dir.1 - cam.pos.z).abs() > 1.0, "{} coincident eye/target", v.name);
            assert!(cam.forward().is_finite());
        }
    }

    #[test]
    fn route_covers_multiple_biomes_and_keeps_camera_above_ground() {
        use nocturne_terrain::BiomeKind;
        let terrain = WorldTerrain::new(TerrainConfig::default());
        let scene_terrain = &terrain;
        let route = Route::new();
        assert!(route.length > 650.0 && route.length < 900.0, "route length {}", route.length);
        let mut kinds = std::collections::HashSet::new();
        for i in 0..=40 {
            let dist = 720.0 * i as f64 / 40.0;
            let (x, z) = route.point_at(dist);
            kinds.insert(terrain.sample_biome(x, z).dominant);
            let cam = camera_from_route(scene_terrain, &route, dist);
            let gh = terrain.sample_height(cam.pos.x as f64, cam.pos.z as f64);
            assert!((cam.pos.y - (gh + 60.0)).abs() < 0.05, "camera height off route at {dist}");
        }
        assert!(kinds.contains(&BiomeKind::ProvingGround), "route biomes: {kinds:?}");
        assert!(kinds.len() >= 3, "expected several biomes along the route, got {kinds:?}");
    }
}
