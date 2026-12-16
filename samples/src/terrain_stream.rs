//! terrain_stream: build a seeded streaming terrain with f64 world coordinates, stream a short camera path through
//! background workers into tile meshes, and report deterministic counts. CPU only: no GPU device is created.

use nocturne_terrain::{
    OriginShifter, StreamConfig, StreamStats, TerrainConfig, TerrainStreamer, WorldPos, WorldTerrain, MAX_LOD,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Camera path in world XZ metres across several biomes; the last point is far enough from the first for the
/// floating origin to snap once.
const PATH: &[(f64, f64)] = &[
    (0.0, 850.0),
    (160.0, 700.0),
    (320.0, 560.0),
    (480.0, 420.0),
    (640.0, 280.0),
    (760.0, 160.0),
];

pub struct TerrainStreamResult {
    pub seed: u64,
    pub water_bodies: usize,
    pub height_min_m: f32,
    pub height_max_m: f32,
    pub path_stages: usize,
    pub tile_meshes: usize,
    pub vertices: usize,
    pub triangles: usize,
    pub lods_seen: u32,
    pub active_tiles: usize,
    pub total_generated: u64,
    pub total_evicted: u64,
    pub origin_shifts: u32,
    pub all_meshes_consistent: bool,
}

/// Build a custom-seeded `WorldTerrain`, stream it along `PATH` with a bounded worker pool, and verify the tile
/// meshes and floating-origin shifts.
pub fn run() -> Result<TerrainStreamResult, String> {
    let seed = 2026u64;
    let terrain = Arc::new(WorldTerrain::new(TerrainConfig { seed, ..TerrainConfig::default() }));
    let water_bodies = terrain.water_bodies().len();
    if water_bodies == 0 {
        return Err("terrain exposes no water bodies".into());
    }

    // Deterministic height probe across the 5 x 5 km map.
    let (mut height_min_m, mut height_max_m) = (f32::INFINITY, f32::NEG_INFINITY);
    for iz in 0..16 {
        for ix in 0..16 {
            let x = -2400.0 + ix as f64 * 320.0;
            let z = -2400.0 + iz as f64 * 320.0;
            let h = terrain.sample_height(x, z);
            if !h.is_finite() {
                return Err(format!("non-finite height {h} at ({x}, {z})"));
            }
            height_min_m = height_min_m.min(h);
            height_max_m = height_max_m.max(h);
        }
    }

    // Small custom streamer budget so the sample converges quickly and deterministically.
    let config = StreamConfig {
        lod_distances: [90.0, 150.0, 230.0, 320.0, 440.0],
        unload_distance: 512.0,
        max_uploads_per_frame: 8,
        max_cached_tiles: 96,
        worker_threads: 2,
        hysteresis_m: 16.0,
    };
    let start = WorldPos::new(PATH[0].0, 0.0, PATH[0].1);
    let mut shifter = OriginShifter::from_camera(start, 256.0, 512.0);
    let mut streamer = TerrainStreamer::new(terrain.clone(), config);
    let mut origin_shifts = 0u32;
    let (mut tile_meshes, mut vertices, mut triangles) = (0usize, 0usize, 0usize);
    let mut lods_seen = 0u32;
    let mut all_meshes_consistent = true;
    let mut final_stats = StreamStats::default();
    let deadline = Instant::now() + Duration::from_secs(15);

    for &(x, z) in PATH {
        let focus = WorldPos::new(x, 0.0, z);
        if shifter.update(focus) {
            origin_shifts += 1;
        }
        loop {
            let step = streamer.update(focus);
            for tile in &step.ready_tiles {
                tile_meshes += 1;
                vertices += tile.mesh.vertex_count();
                triangles += tile.mesh.triangle_count();
                all_meshes_consistent &= tile.mesh.is_consistent();
                lods_seen |= 1u32 << tile.lod.min(MAX_LOD);
            }
            final_stats = step.stats;
            if final_stats.pending_jobs == 0 && final_stats.ready_backlog == 0 {
                break;
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "terrain_stream timed out at ({x}, {z}): {} pending, {} backlog",
                    final_stats.pending_jobs, final_stats.ready_backlog
                ));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    if tile_meshes == 0 {
        return Err("terrain_stream produced no tile meshes".into());
    }

    Ok(TerrainStreamResult {
        seed,
        water_bodies,
        height_min_m,
        height_max_m,
        path_stages: PATH.len(),
        tile_meshes,
        vertices,
        triangles,
        lods_seen: lods_seen.count_ones(),
        active_tiles: final_stats.active_tiles,
        total_generated: final_stats.total_generated,
        total_evicted: final_stats.total_evicted,
        origin_shifts,
        all_meshes_consistent,
    })
}

impl TerrainStreamResult {
    pub fn to_json(&self) -> String {
        format!(
            "{{\"sample\":\"terrain_stream\",\"seed\":{},\"water_bodies\":{},\"height_min_m\":{:.3},\"height_max_m\":{:.3},\"path_stages\":{},\"tile_meshes\":{},\"vertices\":{},\"triangles\":{},\"lods_seen\":{},\"active_tiles\":{},\"total_generated\":{},\"total_evicted\":{},\"origin_shifts\":{},\"all_meshes_consistent\":{}}}",
            self.seed,
            self.water_bodies,
            self.height_min_m,
            self.height_max_m,
            self.path_stages,
            self.tile_meshes,
            self.vertices,
            self.triangles,
            self.lods_seen,
            self.active_tiles,
            self.total_generated,
            self.total_evicted,
            self.origin_shifts,
            self.all_meshes_consistent
        )
    }
}
