//! Budgeted background tile streaming.
//!
//! `TerrainStreamer` selects tiles and LOD rings around a moving `WorldPos`, generates missing tiles on a
//! bounded pool of `std::thread` workers (no third-party job crate), returns at most
//! `max_uploads_per_frame` finished tiles per `update`, and evicts far or excess tiles with an LRU policy.

use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

use nocturne_procgen::noise::worker_threads;

use crate::coords::{TileCoord, WorldPos};
use crate::field::WorldTerrain;
use crate::mesh::{build_tile_mesh, TileMeshData};

/// Streaming configuration.
#[derive(Clone, Debug, PartialEq)]
pub struct StreamConfig {
    /// Tile-centre distance thresholds for LOD 0..=4 in metres.
    pub lod_distances: [f64; 5],
    /// Tiles whose centre is further than this from focus are evicted.
    pub unload_distance: f64,
    /// Hard cap on tiles returned in one `update` call.
    pub max_uploads_per_frame: usize,
    /// Hard cap on cached (uploaded) tiles; LRU eviction keeps this bound.
    pub max_cached_tiles: usize,
    /// Worker thread count (bounded to at most 3 by default, honouring `NOCTURNE_MAX_THREADS`).
    pub worker_threads: usize,
}

impl Default for StreamConfig {
    fn default() -> Self {
        Self {
            lod_distances: [160.0, 340.0, 640.0, 960.0, 1300.0],
            unload_distance: 1600.0,
            max_uploads_per_frame: 2,
            max_cached_tiles: 320,
            worker_threads: worker_threads().clamp(1, 3),
        }
    }
}

/// Streaming counters reported after each update.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StreamStats {
    pub active_tiles: usize,
    pub pending_jobs: usize,
    pub ready_backlog: usize,
    pub total_generated: u64,
    pub total_evicted: u64,
}

/// Result of one `TerrainStreamer::update` call.
#[derive(Clone, Debug, Default)]
pub struct StreamStep {
    pub ready_tiles: Vec<TileMeshData>,
    pub unloaded: Vec<TileCoord>,
    pub stats: StreamStats,
}

#[derive(Clone, Copy, Debug)]
struct Job {
    coord: TileCoord,
    lod: u8,
}

#[derive(Clone, Copy, Debug)]
struct CachedTile {
    lod: u8,
    last_used: u64,
}

struct BacklogTile {
    coord: TileCoord,
    lod: u8,
    tile: TileMeshData,
}

struct Shared {
    queue: VecDeque<Job>,
    in_flight: HashMap<TileCoord, u8>,
    stop: bool,
}

struct Completed {
    coord: TileCoord,
    lod: u8,
    tile: TileMeshData,
}

fn worker_loop(terrain: Arc<WorldTerrain>, shared: Arc<(Mutex<Shared>, Condvar)>, tx: Sender<Completed>) {
    let (lock, cv) = &*shared;
    loop {
        let job = {
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if guard.stop {
                    return;
                }
                if let Some(job) = guard.queue.pop_front() {
                    guard.in_flight.insert(job.coord, job.lod);
                    break job;
                }
                guard = cv.wait(guard).unwrap_or_else(|e| e.into_inner());
            }
        };
        let tile = build_tile_mesh(&terrain, job.coord, job.lod);
        if tx.send(Completed { coord: job.coord, lod: job.lod, tile }).is_err() {
            return;
        }
    }
}

fn tile_center_distance(coord: TileCoord, focus: WorldPos, tile_size: f64) -> f64 {
    let cx = (coord.tx as f64 + 0.5) * tile_size;
    let cz = (coord.tz as f64 + 0.5) * tile_size;
    let dx = focus.x - cx;
    let dz = focus.z - cz;
    (dx * dx + dz * dz).sqrt()
}

/// Background terrain streamer. Dropping it stops and joins its worker threads.
pub struct TerrainStreamer {
    terrain: Arc<WorldTerrain>,
    config: StreamConfig,
    shared: Arc<(Mutex<Shared>, Condvar)>,
    result_rx: Receiver<Completed>,
    workers: Vec<JoinHandle<()>>,
    cached: HashMap<TileCoord, CachedTile>,
    backlog: VecDeque<BacklogTile>,
    backlog_map: HashMap<TileCoord, u8>,
    tick: u64,
    total_generated: u64,
    total_evicted: u64,
}

impl TerrainStreamer {
    pub fn new(terrain: Arc<WorldTerrain>, config: StreamConfig) -> Self {
        let shared = Arc::new((
            Mutex::new(Shared { queue: VecDeque::new(), in_flight: HashMap::new(), stop: false }),
            Condvar::new(),
        ));
        let (tx, result_rx) = mpsc::channel::<Completed>();
        let count = config.worker_threads.clamp(1, 16);
        let mut workers = Vec::with_capacity(count);
        for i in 0..count {
            let terrain = terrain.clone();
            let shared = shared.clone();
            let tx = tx.clone();
            let spawned = thread::Builder::new()
                .name(format!("nocturne-terrain-{i}"))
                .spawn(move || worker_loop(terrain, shared, tx));
            if let Ok(handle) = spawned {
                workers.push(handle);
            }
        }
        Self {
            terrain,
            config,
            shared,
            result_rx,
            workers,
            cached: HashMap::new(),
            backlog: VecDeque::new(),
            backlog_map: HashMap::new(),
            tick: 0,
            total_generated: 0,
            total_evicted: 0,
        }
    }

    pub fn config(&self) -> &StreamConfig {
        &self.config
    }

    pub fn stats(&self) -> StreamStats {
        let pending = {
            let (lock, _) = &*self.shared;
            let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            guard.queue.len() + guard.in_flight.len()
        };
        StreamStats {
            active_tiles: self.cached.len(),
            pending_jobs: pending,
            ready_backlog: self.backlog.len(),
            total_generated: self.total_generated,
            total_evicted: self.total_evicted,
        }
    }

    fn needs_job(&self, coord: TileCoord, lod: u8) -> bool {
        if self.backlog_map.contains_key(&coord) {
            return false;
        }
        match self.cached.get(&coord) {
            // A cached tile with a lower or equal LOD index is already detailed enough.
            Some(c) => c.lod > lod,
            None => true,
        }
    }

    /// Advance the streamer for one frame around `focus`.
    pub fn update(&mut self, focus: WorldPos) -> StreamStep {
        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        let tile_size = self.terrain.config().tile_size.max(1e-3);
        let half_extent = self.terrain.config().map_half_extent;
        let min_tile = (-half_extent / tile_size).floor() as i32;
        let max_tile_excl = (half_extent / tile_size).ceil() as i32;
        let max_dist = self.config.lod_distances[4].max(0.0);
        let unload_dist = self.config.unload_distance.max(0.0);

        // 1. Desired tiles and their LODs, sorted closest first.
        let mut desired: HashMap<TileCoord, u8> = HashMap::new();
        let mut desired_order: Vec<(f64, TileCoord, u8)> = Vec::new();
        if min_tile < max_tile_excl && max_dist.is_finite() {
            let tx0 = (((focus.x - max_dist) / tile_size).floor() as i32).clamp(min_tile, max_tile_excl - 1);
            let tx1 = (((focus.x + max_dist) / tile_size).floor() as i32).clamp(min_tile, max_tile_excl - 1);
            let tz0 = (((focus.z - max_dist) / tile_size).floor() as i32).clamp(min_tile, max_tile_excl - 1);
            let tz1 = (((focus.z + max_dist) / tile_size).floor() as i32).clamp(min_tile, max_tile_excl - 1);
            for tz in tz0..=tz1 {
                for tx in tx0..=tx1 {
                    let coord = TileCoord::new(tx, tz);
                    let dist = tile_center_distance(coord, focus, tile_size);
                    if let Some(lod) = self.config.lod_distances.iter().position(|&d| dist <= d) {
                        let lod = lod as u8;
                        desired.insert(coord, lod);
                        desired_order.push((dist, coord, lod));
                    }
                }
            }
        }
        desired_order.sort_by(|a, b| {
            a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.1.cmp(&b.1))
        });

        // 2. Drain finished worker results.
        while let Ok(done) = self.result_rx.try_recv() {
            {
                let (lock, _) = &*self.shared;
                let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                guard.in_flight.remove(&done.coord);
            }
            self.total_generated = self.total_generated.saturating_add(1);
            if desired.get(&done.coord) != Some(&done.lod) {
                continue;
            }
            if self.backlog_map.contains_key(&done.coord) {
                continue;
            }
            if let Some(c) = self.cached.get(&done.coord) {
                if c.lod <= done.lod {
                    continue;
                }
            }
            self.backlog_map.insert(done.coord, done.lod);
            self.backlog.push_back(BacklogTile { coord: done.coord, lod: done.lod, tile: done.tile });
        }

        // 3. Drop stale or out-of-range backlog tiles (never delivered, so not reported as unloaded).
        if !self.backlog.is_empty() {
            let mut kept = VecDeque::with_capacity(self.backlog.len());
            while let Some(item) = self.backlog.pop_front() {
                let fresh = desired.get(&item.coord) == Some(&item.lod)
                    && tile_center_distance(item.coord, focus, tile_size) <= unload_dist;
                if fresh {
                    kept.push_back(item);
                } else {
                    self.backlog_map.remove(&item.coord);
                }
            }
            self.backlog = kept;
        }

        // 4. Touch desired cached tiles and evict everything beyond the unload radius.
        let mut unloaded = Vec::new();
        let cached_keys: Vec<TileCoord> = self.cached.keys().copied().collect();
        for coord in cached_keys {
            let dist = tile_center_distance(coord, focus, tile_size);
            if dist > unload_dist {
                self.cached.remove(&coord);
                unloaded.push(coord);
                self.total_evicted = self.total_evicted.saturating_add(1);
            } else if desired.contains_key(&coord) {
                if let Some(entry) = self.cached.get_mut(&coord) {
                    entry.last_used = tick;
                }
            }
        }

        // 5. Make room for the tiles we are about to upload, evicting the least-recently-used entries.
        let budget = self.config.max_uploads_per_frame;
        let cap = self.config.max_cached_tiles.max(1);
        let mut new_slots = 0usize;
        for item in self.backlog.iter().take(budget) {
            if !self.cached.contains_key(&item.coord) {
                new_slots += 1;
            }
        }
        while self.cached.len() + new_slots > cap {
            let victim = self
                .cached
                .iter()
                .min_by(|(ka, va), (kb, vb)| va.last_used.cmp(&vb.last_used).then_with(|| ka.cmp(kb)))
                .map(|(k, _)| *k);
            match victim {
                Some(coord) => {
                    self.cached.remove(&coord);
                    unloaded.push(coord);
                    self.total_evicted = self.total_evicted.saturating_add(1);
                }
                None => break,
            }
        }

        // 6. Upload at most `max_uploads_per_frame` finished tiles this frame.
        let mut ready_tiles = Vec::new();
        while ready_tiles.len() < budget {
            let Some(item) = self.backlog.pop_front() else { break };
            self.backlog_map.remove(&item.coord);
            self.cached.insert(item.coord, CachedTile { lod: item.lod, last_used: tick });
            ready_tiles.push(item.tile);
        }

        // 7. Rebuild the worker queue from the current desired set, closest tiles at the front.
        let mut candidates: Vec<(TileCoord, u8)> = Vec::new();
        for &(_, coord, lod) in &desired_order {
            if self.needs_job(coord, lod) {
                candidates.push((coord, lod));
            }
        }
        let pending_jobs = {
            let (lock, cv) = &*self.shared;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            let mut queue = VecDeque::with_capacity(candidates.len());
            for (coord, lod) in candidates {
                if !guard.in_flight.contains_key(&coord) {
                    queue.push_back(Job { coord, lod });
                }
            }
            guard.queue = queue;
            cv.notify_all();
            guard.queue.len() + guard.in_flight.len()
        };

        StreamStep {
            ready_tiles,
            unloaded,
            stats: StreamStats {
                active_tiles: self.cached.len(),
                pending_jobs,
                ready_backlog: self.backlog.len(),
                total_generated: self.total_generated,
                total_evicted: self.total_evicted,
            },
        }
    }
}

impl Drop for TerrainStreamer {
    fn drop(&mut self) {
        {
            let (lock, cv) = &*self.shared;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            guard.stop = true;
            guard.queue.clear();
            cv.notify_all();
        }
        for handle in self.workers.drain(..) {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_config_default_threads_are_bounded() {
        let c = StreamConfig::default();
        assert!(c.worker_threads >= 1 && c.worker_threads <= 3);
        assert!(c.lod_distances.windows(2).all(|w| w[0] < w[1]));
        assert!(c.max_uploads_per_frame >= 1);
        assert!(c.max_cached_tiles >= 1);
    }

    #[test]
    fn unload_distance_must_exceed_stream_radius_for_defaults() {
        let c = StreamConfig::default();
        assert!(c.unload_distance > c.lod_distances[4]);
    }
}
