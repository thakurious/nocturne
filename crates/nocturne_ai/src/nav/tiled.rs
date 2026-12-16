//! Tiled navigation mesh for large streaming worlds.
//!
//! The world is split into square tiles of `tile_size_m` metres, each baked into a fixed
//! `cells_per_tile x cells_per_tile` walkability/height/cost grid. Tiles carry flood-filled
//! connected component IDs and contiguous border portals. Cross-tile queries use a coarse A* over
//! the `(tile, region)` portal graph to get the corridor, then refine with an 8-connected local A*
//! over corridor cells and smooth with walkable line-of-sight string pulling.
//!
//! All terrain/obstacle knowledge comes in through the caller's `Fn(f32, f32) -> NavSample`
//! closure, so this module has no dependency on the terrain or game crates. Everything is pure CPU
//! and deterministic.

use glam::{Vec2, Vec3};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

const TILED_DIRS: [(i32, i32); 8] = [
    (1, 0),
    (-1, 0),
    (0, 1),
    (0, -1),
    (1, 1),
    (-1, 1),
    (1, -1),
    (-1, -1),
];

/// Tile coordinates in tile units; `tx` increases east (+x), `tz` increases south (+z).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NavTileCoord {
    pub tx: i32,
    pub tz: i32,
}

/// Configuration for baking and streaming a [`TiledNavMesh`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TiledNavConfig {
    /// Side length of one square tile in metres.
    pub tile_size_m: f32,
    /// Cells per tile side (clamped to `[8, 128]`).
    pub cells_per_tile: u32,
    /// Samples with a slope above this are not walkable.
    pub max_slope_deg: f32,
    /// Maximum elevation delta between adjacent walkable cells.
    pub max_step_height_m: f32,
    /// Agent radius; when at least half a cell, walkable cells next to blocked cells are eroded.
    pub agent_radius_m: f32,
    /// Maximum number of baked tiles kept in memory while streaming.
    pub max_cached_tiles: usize,
}

impl Default for TiledNavConfig {
    fn default() -> Self {
        Self {
            tile_size_m: 64.0,
            cells_per_tile: 32,
            max_slope_deg: 35.0,
            max_step_height_m: 0.75,
            agent_radius_m: 0.5,
            max_cached_tiles: 256,
        }
    }
}

impl TiledNavConfig {
    /// Cell spacing in metres.
    pub fn cell_size(&self) -> f32 {
        let cfg = self.sanitized();
        cfg.tile_size_m / cfg.cells_per_tile as f32
    }

    fn sanitized(mut self) -> Self {
        if !self.tile_size_m.is_finite() || self.tile_size_m <= 0.0 {
            self.tile_size_m = 64.0;
        }
        self.cells_per_tile = self.cells_per_tile.clamp(8, 128);
        if !self.max_slope_deg.is_finite() {
            self.max_slope_deg = 35.0;
        }
        if !self.max_step_height_m.is_finite() || self.max_step_height_m < 0.0 {
            self.max_step_height_m = 0.75;
        }
        if !self.agent_radius_m.is_finite() || self.agent_radius_m < 0.0 {
            self.agent_radius_m = 0.5;
        }
        self.max_cached_tiles = self.max_cached_tiles.max(1);
        self
    }
}

/// Terrain sample returned by the caller's world-query closure.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavSample {
    pub height: f32,
    pub slope_deg: f32,
    /// Water too deep, building footprint, steep cliff, or rock obstacle.
    pub blocked: bool,
    /// Traversal cost multiplier (clamped to `>= 0.1` while baking).
    pub cost: f32,
}

/// Which tile edge a portal lies on. North is the low-z edge, South the high-z edge,
/// West the low-x edge, East the high-x edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NavSide {
    North,
    South,
    East,
    West,
}

/// A contiguous walkable span along one tile edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavPortal {
    pub side: NavSide,
    /// Inclusive start cell index along the edge (x for North/South, z for East/West).
    pub span_start: u32,
    /// Inclusive end cell index along the edge.
    pub span_end: u32,
    /// Connected region ID this span belongs to inside its tile.
    pub region: u16,
    /// Terrain height at the span midpoint.
    pub mid_height: f32,
}

/// One baked tile of the tiled navigation mesh.
#[derive(Clone, Debug)]
pub struct NavTile {
    pub coord: NavTileCoord,
    pub cells: u32,
    pub walkable: Vec<bool>,
    pub heights: Vec<f32>,
    pub costs: Vec<f32>,
    /// Connected component ID per cell (`0` for non-walkable cells).
    pub regions: Vec<u16>,
    pub portals: Vec<NavPortal>,
    /// Average traversal cost per region ID (index 0 unused), used by coarse pathfinding.
    pub region_costs: Vec<f32>,
}

impl NavTile {
    /// Bake one tile by sampling `sample` at every cell centre.
    pub fn bake(
        coord: NavTileCoord,
        config: &TiledNavConfig,
        sample: &impl Fn(f32, f32) -> NavSample,
    ) -> Self {
        let cfg = config.sanitized();
        let n = cfg.cells_per_tile as usize;
        let cs = cfg.tile_size_m / cfg.cells_per_tile as f32;
        let nx = n as i32;
        let base_x = coord.tx as f32 * n as f32;
        let base_z = coord.tz as f32 * n as f32;
        let total = n * n;
        let mut heights = vec![0.0f32; total];
        let mut costs = vec![1.0f32; total];
        let mut walkable = vec![false; total];

        for iz in 0..n {
            let z = (base_z + iz as f32 + 0.5) * cs;
            for ix in 0..n {
                let x = (base_x + ix as f32 + 0.5) * cs;
                let s = sample(x, z);
                let i = iz * n + ix;
                let height_ok = s.height.is_finite();
                heights[i] = if height_ok { s.height } else { 0.0 };
                costs[i] = if s.cost.is_finite() { s.cost.max(0.1) } else { 1.0 };
                let slope_ok = s.slope_deg.is_finite() && s.slope_deg <= cfg.max_slope_deg;
                walkable[i] = !s.blocked && slope_ok && height_ok;
            }
        }

        // Agents wide enough to care about cell corners get one cell of clearance eroded around
        // any impassable footprint.
        if cfg.agent_radius_m >= 0.5 * cs {
            let raw = walkable.clone();
            for iz in 0..n {
                for ix in 0..n {
                    let i = iz * n + ix;
                    if !raw[i] {
                        continue;
                    }
                    let mut touches_blocked = false;
                    for dz in -1i32..=1 {
                        for dx in -1i32..=1 {
                            if dx == 0 && dz == 0 {
                                continue;
                            }
                            let nx_i = ix as i32 + dx;
                            let nz_i = iz as i32 + dz;
                            if nx_i < 0 || nz_i < 0 || nx_i >= nx || nz_i >= nx {
                                continue;
                            }
                            let ni = nz_i as usize * n + nx_i as usize;
                            if !raw[ni] {
                                touches_blocked = true;
                            }
                        }
                    }
                    if touches_blocked {
                        walkable[i] = false;
                    }
                }
            }
        }

        // Flood-fill connected regions inside the tile using the same 8-connected,
        // no-corner-cutting and step-height rules as pathfinding.
        let mut regions = vec![0u16; total];
        let mut region_count: u16 = 0;
        let mut stack: Vec<u32> = Vec::new();
        for start in 0..total {
            if !walkable[start] || regions[start] != 0 {
                continue;
            }
            region_count = region_count.saturating_add(1);
            let rid = region_count;
            regions[start] = rid;
            stack.push(start as u32);
            while let Some(ci) = stack.pop() {
                let c = ci as usize;
                let cx = (c % n) as i32;
                let cz = (c / n) as i32;
                let hc = heights[c];
                for &(dx, dz) in &TILED_DIRS {
                    let nx_i = cx + dx;
                    let nz_i = cz + dz;
                    if nx_i < 0 || nz_i < 0 || nx_i >= nx || nz_i >= nx {
                        continue;
                    }
                    let ni = nz_i as usize * n + nx_i as usize;
                    if !walkable[ni] || regions[ni] != 0 {
                        continue;
                    }
                    if (heights[ni] - hc).abs() > cfg.max_step_height_m {
                        continue;
                    }
                    if dx != 0 && dz != 0 {
                        let o1 = cz as usize * n + nx_i as usize;
                        let o2 = nz_i as usize * n + cx as usize;
                        if !walkable[o1] || !walkable[o2] {
                            continue;
                        }
                    }
                    regions[ni] = rid;
                    stack.push(ni as u32);
                }
            }
        }

        let mut region_sum = vec![0.0f32; region_count as usize + 1];
        let mut region_cnt = vec![0u32; region_count as usize + 1];
        for i in 0..total {
            let rid = regions[i] as usize;
            if rid != 0 {
                region_sum[rid] += costs[i];
                region_cnt[rid] += 1;
            }
        }
        let mut region_costs = vec![1.0f32; region_count as usize + 1];
        for rid in 1..region_costs.len() {
            if region_cnt[rid] > 0 {
                region_costs[rid] = (region_sum[rid] / region_cnt[rid] as f32).max(0.1);
            }
        }

        let mut portals = Vec::new();
        for side in [NavSide::North, NavSide::South, NavSide::East, NavSide::West] {
            let edge_index = |k: usize| -> usize {
                match side {
                    NavSide::North => k,
                    NavSide::South => (n - 1) * n + k,
                    NavSide::West => k * n,
                    NavSide::East => k * n + (n - 1),
                }
            };
            let mut k = 0usize;
            while k < n {
                let rid = regions[edge_index(k)];
                if rid == 0 {
                    k += 1;
                    continue;
                }
                let start = k;
                while k + 1 < n && regions[edge_index(k + 1)] == rid {
                    k += 1;
                }
                let end = k;
                let mid = (start + end) / 2;
                let mid_idx = edge_index(mid);
                portals.push(NavPortal {
                    side,
                    span_start: start as u32,
                    span_end: end as u32,
                    region: rid,
                    mid_height: heights[mid_idx],
                });
                k += 1;
            }
        }

        Self {
            coord,
            cells: cfg.cells_per_tile,
            walkable,
            heights,
            costs,
            regions,
            portals,
            region_costs,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct PortalLink {
    a_tile: NavTileCoord,
    a_region: u16,
    b_tile: NavTileCoord,
    b_region: u16,
    mid_x: f32,
    mid_z: f32,
}

#[derive(Clone, Copy, Debug)]
struct Snap {
    gx: i32,
    gz: i32,
}

/// A streaming tiled navigation mesh for large open worlds.
pub struct TiledNavMesh {
    config: TiledNavConfig,
    tiles: HashMap<NavTileCoord, NavTile>,
    links: Vec<PortalLink>,
}

impl TiledNavMesh {
    pub fn new(config: TiledNavConfig) -> Self {
        Self {
            config: config.sanitized(),
            tiles: HashMap::new(),
            links: Vec::new(),
        }
    }

    pub fn config(&self) -> &TiledNavConfig {
        &self.config
    }

    pub fn tile(&self, coord: NavTileCoord) -> Option<&NavTile> {
        self.tiles.get(&coord)
    }

    #[inline]
    fn cells_per_side(&self) -> i32 {
        self.config.cells_per_tile as i32
    }

    #[inline]
    fn cell_size(&self) -> f32 {
        self.config.tile_size_m / self.config.cells_per_tile as f32
    }

    #[inline]
    fn tile_of_cell(&self, gx: i32, gz: i32) -> (NavTileCoord, usize, usize) {
        let n = self.cells_per_side();
        let tx = gx.div_euclid(n);
        let tz = gz.div_euclid(n);
        let ix = gx.rem_euclid(n) as usize;
        let iz = gz.rem_euclid(n) as usize;
        (NavTileCoord { tx, tz }, ix, iz)
    }

    fn world_cell_checked(&self, x: f32, z: f32) -> Option<(i32, i32)> {
        if !x.is_finite() || !z.is_finite() {
            return None;
        }
        let cs = self.cell_size();
        let gx_f = (x / cs).floor();
        let gz_f = (z / cs).floor();
        if !gx_f.is_finite() || !gz_f.is_finite() {
            return None;
        }
        if gx_f < -1.0e9 || gx_f > 1.0e9 || gz_f < -1.0e9 || gz_f > 1.0e9 {
            return None;
        }
        Some((gx_f as i32, gz_f as i32))
    }

    fn cell_walkable_height(&self, gx: i32, gz: i32) -> Option<f32> {
        let (coord, ix, iz) = self.tile_of_cell(gx, gz);
        let tile = self.tiles.get(&coord)?;
        let n = self.cells_per_side() as usize;
        let i = iz * n + ix;
        if tile.walkable[i] {
            Some(tile.heights[i])
        } else {
            None
        }
    }

    fn cell_any_height(&self, gx: i32, gz: i32) -> Option<f32> {
        let (coord, ix, iz) = self.tile_of_cell(gx, gz);
        let tile = self.tiles.get(&coord)?;
        let n = self.cells_per_side() as usize;
        Some(tile.heights[iz * n + ix])
    }

    fn cell_world_pos(&self, gx: i32, gz: i32) -> Option<Vec3> {
        let h = self.cell_any_height(gx, gz)?;
        let cs = self.cell_size();
        Some(Vec3::new((gx as f32 + 0.5) * cs, h, (gz as f32 + 0.5) * cs))
    }

    fn rebuild_links(&mut self) {
        let mut new_links = Vec::new();
        let mut coords: Vec<NavTileCoord> = self.tiles.keys().copied().collect();
        coords.sort();
        let n = self.cells_per_side();
        let cs = self.cell_size();
        let max_step = self.config.max_step_height_m;
        for coord in coords {
            let Some(a) = self.tiles.get(&coord) else { continue };
            let east = NavTileCoord { tx: coord.tx + 1, tz: coord.tz };
            if let Some(b) = self.tiles.get(&east) {
                link_pair(a, NavSide::East, b, NavSide::West, n, cs, max_step, &mut new_links);
            }
            let south = NavTileCoord { tx: coord.tx, tz: coord.tz + 1 };
            if let Some(b) = self.tiles.get(&south) {
                link_pair(a, NavSide::South, b, NavSide::North, n, cs, max_step, &mut new_links);
            }
        }
        self.links = new_links;
    }

    pub fn build_or_insert_tile(
        &mut self,
        coord: NavTileCoord,
        sample: &impl Fn(f32, f32) -> NavSample,
    ) -> &NavTile {
        let tile = NavTile::bake(coord, &self.config, sample);
        self.tiles.insert(coord, tile);
        self.rebuild_links();
        self.tiles.get(&coord).expect("tile was just inserted")
    }

    pub fn invalidate_tile(&mut self, coord: NavTileCoord) -> bool {
        self.remove_tile(coord)
    }

    pub fn remove_tile(&mut self, coord: NavTileCoord) -> bool {
        let removed = self.tiles.remove(&coord).is_some();
        if removed {
            self.rebuild_links();
        }
        removed
    }

    pub fn ensure_radius(
        &mut self,
        center_xz: Vec2,
        radius_m: f32,
        sample: &impl Fn(f32, f32) -> NavSample,
    ) -> usize {
        if !center_xz.x.is_finite() || !center_xz.y.is_finite() {
            return 0;
        }
        let radius = if radius_m.is_finite() { radius_m.max(0.0) } else { 0.0 };
        let ts = self.config.tile_size_m;
        let min_tx = ((center_xz.x - radius) / ts).floor() as i32 - 1;
        let max_tx = ((center_xz.x + radius) / ts).floor() as i32 + 1;
        let min_tz = ((center_xz.y - radius) / ts).floor() as i32 - 1;
        let max_tz = ((center_xz.y + radius) / ts).floor() as i32 + 1;
        let r2 = radius * radius + 1.0e-4;
        let mut built = 0usize;
        for tz in min_tz..=max_tz {
            for tx in min_tx..=max_tx {
                let x0 = tx as f32 * ts;
                let z0 = tz as f32 * ts;
                let nx = center_xz.x.clamp(x0, x0 + ts);
                let nz = center_xz.y.clamp(z0, z0 + ts);
                let dx = center_xz.x - nx;
                let dz = center_xz.y - nz;
                if dx * dx + dz * dz > r2 {
                    continue;
                }
                let coord = NavTileCoord { tx, tz };
                if !self.tiles.contains_key(&coord) {
                    let tile = NavTile::bake(coord, &self.config, sample);
                    self.tiles.insert(coord, tile);
                    built += 1;
                }
            }
        }
        let max_tiles = self.config.max_cached_tiles;
        let mut evicted = 0usize;
        if self.tiles.len() > max_tiles {
            let mut coords: Vec<NavTileCoord> = self.tiles.keys().copied().collect();
            let center = center_xz;
            coords.sort_by(|a, b| {
                let da = tile_distance_sq(*a, center, ts);
                let db = tile_distance_sq(*b, center, ts);
                db.partial_cmp(&da)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.cmp(b))
            });
            let excess = self.tiles.len() - max_tiles;
            for coord in coords.into_iter().take(excess) {
                if self.tiles.remove(&coord).is_some() {
                    evicted += 1;
                }
            }
        }
        if built > 0 || evicted > 0 {
            self.rebuild_links();
        }
        built
    }

    pub fn tile_count(&self) -> usize {
        self.tiles.len()
    }

    pub fn portal_link_count(&self) -> usize {
        self.links.len()
    }

    pub fn is_walkable(&self, world_xz: Vec2) -> bool {
        let Some((gx, gz)) = self.world_cell_checked(world_xz.x, world_xz.y) else {
            return false;
        };
        self.cell_walkable_height(gx, gz).is_some()
    }

    pub fn sample_height(&self, world_xz: Vec2) -> Option<f32> {
        let (gx, gz) = self.world_cell_checked(world_xz.x, world_xz.y)?;
        self.cell_any_height(gx, gz)
    }

    fn snap_walkable(&self, p: Vec3, max_cells: i32) -> Option<Snap> {
        if !p.x.is_finite() || !p.z.is_finite() {
            return None;
        }
        let cs = self.cell_size();
        let (cx, cz) = self.world_cell_checked(p.x, p.z)?;
        let fx = p.x / cs - 0.5;
        let fz = p.z / cs - 0.5;
        let maxr = max_cells.clamp(0, 4);
        let mut best: Option<(f32, i32, i32, f32)> = None;
        for r in 0..=maxr {
            let consider = |x: i32, z: i32, best: &mut Option<(f32, i32, i32, f32)>| {
                if let Some(h) = self.cell_walkable_height(x, z) {
                    let d = (x as f32 - fx).powi(2) + (z as f32 - fz).powi(2);
                    let better = match *best {
                        None => true,
                        Some((bd, bx, bz, _)) => {
                            d < bd || (d == bd && (x < bx || (x == bx && z < bz)))
                        }
                    };
                    if better {
                        *best = Some((d, x, z, h));
                    }
                }
            };
            if r == 0 {
                consider(cx, cz, &mut best);
            } else {
                for k in -r..=r {
                    consider(cx + k, cz - r, &mut best);
                    consider(cx + k, cz + r, &mut best);
                }
                for k in (-r + 1)..r {
                    consider(cx - r, cz + k, &mut best);
                    consider(cx + r, cz + k, &mut best);
                }
            }
        }
        let (_, gx, gz, _) = best?;
        Some(Snap { gx, gz })
    }

    /// Find a smoothed, walkable 3D path from `start` to `goal`, or `None` if unreachable or
    /// outside loaded tiles.
    pub fn find_path(&self, start: Vec3, goal: Vec3) -> Option<Vec<Vec3>> {
        let s = self.snap_walkable(start, 4)?;
        let g = self.snap_walkable(goal, 4)?;
        let (s_tile, s_ix, s_iz) = self.tile_of_cell(s.gx, s.gz);
        let (g_tile, g_ix, g_iz) = self.tile_of_cell(g.gx, g.gz);
        let n = self.cells_per_side() as usize;
        let s_region = self.tiles.get(&s_tile)?.regions[s_iz * n + s_ix];
        let g_region = self.tiles.get(&g_tile)?.regions[g_iz * n + g_ix];
        if s_region == 0 || g_region == 0 {
            return None;
        }
        if s.gx == g.gx && s.gz == g.gz {
            return Some(vec![self.cell_world_pos(s.gx, s.gz)?]);
        }
        let start_node = (s_tile, s_region);
        let goal_node = (g_tile, g_region);
        let corridor = if start_node == goal_node {
            vec![start_node]
        } else {
            self.coarse_astar(start_node, goal_node, (s.gx, s.gz), (g.gx, g.gz))?
        };
        let cells = self.local_astar(&s, &g, &corridor)?;
        Some(self.string_pull(&cells))
    }
}

fn tile_distance_sq(coord: NavTileCoord, center: Vec2, ts: f32) -> f32 {
    let cx = (coord.tx as f32 + 0.5) * ts;
    let cz = (coord.tz as f32 + 0.5) * ts;
    let dx = cx - center.x;
    let dz = cz - center.y;
    dx * dx + dz * dz
}

fn link_pair(
    a: &NavTile,
    side_a: NavSide,
    b: &NavTile,
    side_b: NavSide,
    n: i32,
    cs: f32,
    max_step: f32,
    out: &mut Vec<PortalLink>,
) {
    let nu = n as usize;
    for pa in a.portals.iter().filter(|p| p.side == side_a) {
        for pb in b.portals.iter().filter(|p| p.side == side_b) {
            let lo = pa.span_start.max(pb.span_start);
            let hi = pa.span_end.min(pb.span_end);
            if lo > hi {
                continue;
            }
            let mut compatible = false;
            for k in lo..=hi {
                let ku = k as usize;
                let (ha, hb) = match side_a {
                    NavSide::East => {
                        let ia = ku * nu + (nu - 1);
                        let ib = ku * nu;
                        (a.heights[ia], b.heights[ib])
                    }
                    NavSide::South => {
                        let ia = (nu - 1) * nu + ku;
                        let ib = ku;
                        (a.heights[ia], b.heights[ib])
                    }
                    _ => (0.0, 0.0),
                };
                if (ha - hb).abs() <= max_step {
                    compatible = true;
                    break;
                }
            }
            if !compatible {
                continue;
            }
            let mid_k = ((lo + hi) / 2) as f32 + 0.5;
            let (mid_x, mid_z) = match side_a {
                NavSide::East => {
                    let x = (a.coord.tx as f32 * n as f32 + n as f32) * cs;
                    let z = (a.coord.tz as f32 * n as f32 + mid_k) * cs;
                    (x, z)
                }
                NavSide::South => {
                    let x = (a.coord.tx as f32 * n as f32 + mid_k) * cs;
                    let z = (a.coord.tz as f32 * n as f32 + n as f32) * cs;
                    (x, z)
                }
                _ => (0.0, 0.0),
            };
            out.push(PortalLink {
                a_tile: a.coord,
                a_region: pa.region,
                b_tile: b.coord,
                b_region: pb.region,
                mid_x,
                mid_z,
            });
        }
    }
}

#[inline]
fn pack_key(f: f32, id: u32) -> u64 {
    let bits = if f.is_finite() && f >= 0.0 { f.to_bits() } else { f32::MAX.to_bits() };
    ((bits as u64) << 32) | id as u64
}

impl TiledNavMesh {
    fn coarse_astar(
        &self,
        start_node: (NavTileCoord, u16),
        goal_node: (NavTileCoord, u16),
        start_cell: (i32, i32),
        goal_cell: (i32, i32),
    ) -> Option<Vec<(NavTileCoord, u16)>> {
        let mut keys: Vec<(NavTileCoord, u16)> = Vec::with_capacity(self.links.len() * 2 + 2);
        for l in &self.links {
            keys.push((l.a_tile, l.a_region));
            keys.push((l.b_tile, l.b_region));
        }
        keys.push(start_node);
        keys.push(goal_node);
        keys.sort();
        keys.dedup();
        let sid = keys.binary_search(&start_node).ok()?;
        let gid = keys.binary_search(&goal_node).ok()?;
        if sid == gid {
            return Some(vec![start_node]);
        }
        let nids = keys.len();
        let mut rep_x = vec![0.0f32; nids];
        let mut rep_z = vec![0.0f32; nids];
        let mut rep_n = vec![0u32; nids];
        let mut edges: Vec<(u32, u32, f32, f32)> = Vec::with_capacity(self.links.len());
        for l in &self.links {
            let Ok(ua) = keys.binary_search(&(l.a_tile, l.a_region)) else { continue };
            let Ok(ub) = keys.binary_search(&(l.b_tile, l.b_region)) else { continue };
            rep_x[ua] += l.mid_x;
            rep_z[ua] += l.mid_z;
            rep_n[ua] += 1;
            rep_x[ub] += l.mid_x;
            rep_z[ub] += l.mid_z;
            rep_n[ub] += 1;
            edges.push((ua as u32, ub as u32, l.mid_x, l.mid_z));
        }
        let cs = self.cell_size();
        let start_pos = ((start_cell.0 as f32 + 0.5) * cs, (start_cell.1 as f32 + 0.5) * cs);
        let goal_pos = ((goal_cell.0 as f32 + 0.5) * cs, (goal_cell.1 as f32 + 0.5) * cs);
        let ts = self.config.tile_size_m;
        for (i, k) in keys.iter().enumerate() {
            if rep_n[i] > 0 {
                rep_x[i] /= rep_n[i] as f32;
                rep_z[i] /= rep_n[i] as f32;
            } else {
                rep_x[i] = (k.0.tx as f32 + 0.5) * ts;
                rep_z[i] = (k.0.tz as f32 + 0.5) * ts;
            }
        }
        rep_x[sid] = start_pos.0;
        rep_z[sid] = start_pos.1;
        rep_x[gid] = goal_pos.0;
        rep_z[gid] = goal_pos.1;
        let mut region_cost = vec![1.0f32; nids];
        for (i, k) in keys.iter().enumerate() {
            region_cost[i] = self
                .tiles
                .get(&k.0)
                .and_then(|t| t.region_costs.get(k.1 as usize).copied())
                .unwrap_or(1.0)
                .max(0.1);
        }
        let mut adj: Vec<Vec<(u32, f32)>> = vec![Vec::new(); nids];
        for (ua, ub, _, _) in edges {
            let ua = ua as usize;
            let ub = ub as usize;
            let dist = ((rep_x[ua] - rep_x[ub]).powi(2) + (rep_z[ua] - rep_z[ub]).powi(2))
                .sqrt()
                .max(cs);
            let w = dist * 0.5 * (region_cost[ua] + region_cost[ub]);
            adj[ua].push((ub as u32, w));
            adj[ub].push((ua as u32, w));
        }
        let min_cost = region_cost
            .iter()
            .copied()
            .fold(f32::INFINITY, f32::min)
            .max(0.1);
        let h = |i: usize| -> f32 {
            let dx = rep_x[i] - goal_pos.0;
            let dz = rep_z[i] - goal_pos.1;
            (dx * dx + dz * dz).sqrt() * min_cost
        };
        let mut gscore = vec![f32::INFINITY; nids];
        let mut parent = vec![u32::MAX; nids];
        let mut closed = vec![false; nids];
        let mut heap: BinaryHeap<Reverse<u64>> = BinaryHeap::new();
        gscore[sid] = 0.0;
        heap.push(Reverse(pack_key(h(sid), sid as u32)));
        while let Some(Reverse(key)) = heap.pop() {
            let u = (key & 0xFFFF_FFFF) as usize;
            if closed[u] {
                continue;
            }
            closed[u] = true;
            if u == gid {
                let mut path = vec![keys[gid]];
                let mut cur = gid;
                while cur != sid {
                    let p = parent[cur];
                    if p == u32::MAX {
                        return None;
                    }
                    cur = p as usize;
                    path.push(keys[cur]);
                }
                path.reverse();
                return Some(path);
            }
            for &(v, w) in &adj[u] {
                let vu = v as usize;
                if closed[vu] {
                    continue;
                }
                let ng = gscore[u] + w;
                if ng < gscore[vu] {
                    gscore[vu] = ng;
                    parent[vu] = u as u32;
                    heap.push(Reverse(pack_key(ng + h(vu), v)));
                }
            }
        }
        None
    }

    fn local_astar(
        &self,
        s: &Snap,
        g: &Snap,
        corridor: &[(NavTileCoord, u16)],
    ) -> Option<Vec<(i32, i32)>> {
        let n_i32 = self.cells_per_side();
        let n = n_i32 as usize;
        let mut allowed_by_tile: HashMap<NavTileCoord, Vec<u16>> = HashMap::new();
        let mut min_tx = i32::MAX;
        let mut max_tx = i32::MIN;
        let mut min_tz = i32::MAX;
        let mut max_tz = i32::MIN;
        for &(coord, region) in corridor {
            if !self.tiles.contains_key(&coord) {
                continue;
            }
            allowed_by_tile.entry(coord).or_default().push(region);
            min_tx = min_tx.min(coord.tx);
            max_tx = max_tx.max(coord.tx);
            min_tz = min_tz.min(coord.tz);
            max_tz = max_tz.max(coord.tz);
        }
        if min_tx > max_tx || min_tz > max_tz {
            return None;
        }
        for regions in allowed_by_tile.values_mut() {
            regions.sort();
            regions.dedup();
        }
        let bbox_gx0 = min_tx * n_i32;
        let bbox_gz0 = min_tz * n_i32;
        let w = ((max_tx - min_tx + 1) * n_i32) as usize;
        let h = ((max_tz - min_tz + 1) * n_i32) as usize;
        let total = w.checked_mul(h)?;
        let mut flags = vec![0u8; total];
        let mut heights = vec![0.0f32; total];
        let mut costs = vec![1.0f32; total];
        let mut min_cost = f32::INFINITY;
        for (&coord, regions) in &allowed_by_tile {
            let Some(tile) = self.tiles.get(&coord) else { continue };
            let off_x = ((coord.tx - min_tx) * n_i32) as usize;
            let off_z = ((coord.tz - min_tz) * n_i32) as usize;
            for iz in 0..n {
                let bz = off_z + iz;
                for ix in 0..n {
                    let li = iz * n + ix;
                    if !tile.walkable[li] {
                        continue;
                    }
                    let bx = off_x + ix;
                    let bi = bz * w + bx;
                    flags[bi] |= 1;
                    let reg = tile.regions[li];
                    if regions.binary_search(&reg).is_ok() {
                        flags[bi] |= 2;
                        min_cost = min_cost.min(tile.costs[li]);
                    }
                    heights[bi] = tile.heights[li];
                    costs[bi] = tile.costs[li];
                }
            }
        }
        let min_cost = if min_cost.is_finite() { min_cost.max(0.1) } else { 0.1 };
        let s_lx = s.gx - bbox_gx0;
        let s_lz = s.gz - bbox_gz0;
        let g_lx = g.gx - bbox_gx0;
        let g_lz = g.gz - bbox_gz0;
        if s_lx < 0 || s_lz < 0 || s_lx >= w as i32 || s_lz >= h as i32 {
            return None;
        }
        if g_lx < 0 || g_lz < 0 || g_lx >= w as i32 || g_lz >= h as i32 {
            return None;
        }
        let s_idx = s_lz as usize * w + s_lx as usize;
        let g_idx = g_lz as usize * w + g_lx as usize;
        if flags[s_idx] & 2 == 0 || flags[g_idx] & 2 == 0 {
            return None;
        }
        if s_idx == g_idx {
            return Some(vec![(s.gx, s.gz)]);
        }
        let cs = self.cell_size();
        let max_step = self.config.max_step_height_m;
        let sqrt2 = std::f32::consts::SQRT_2;
        let min_cost_h = min_cost * 1.0001;
        let heuristic = |lx: i32, lz: i32| -> f32 {
            let dx = (lx - g_lx).abs() as f32;
            let dz = (lz - g_lz).abs() as f32;
            let (mx, mn) = if dx > dz { (dx, dz) } else { (dz, dx) };
            cs * (mx + (sqrt2 - 1.0) * mn) * min_cost_h
        };
        let mut gscore = vec![f32::INFINITY; total];
        let mut state = vec![0u8; total];
        let mut dir = vec![255u8; total];
        let mut heap: BinaryHeap<Reverse<u64>> = BinaryHeap::new();
        gscore[s_idx] = 0.0;
        state[s_idx] = 1;
        heap.push(Reverse(pack_key(heuristic(s_lx, s_lz), s_idx as u32)));
        while let Some(Reverse(key)) = heap.pop() {
            let u = (key & 0xFFFF_FFFF) as usize;
            if state[u] == 2 {
                continue;
            }
            state[u] = 2;
            if u == g_idx {
                let mut cells = Vec::new();
                let mut cur = g_idx;
                let mut lx = g_lx;
                let mut lz = g_lz;
                cells.push((bbox_gx0 + lx, bbox_gz0 + lz));
                while cur != s_idx {
                    let d = dir[cur] as usize;
                    if d >= 8 {
                        return None;
                    }
                    let (dx, dz) = TILED_DIRS[d];
                    lx -= dx;
                    lz -= dz;
                    if lx < 0 || lz < 0 || lx >= w as i32 || lz >= h as i32 {
                        return None;
                    }
                    cur = lz as usize * w + lx as usize;
                    cells.push((bbox_gx0 + lx, bbox_gz0 + lz));
                }
                cells.reverse();
                return Some(cells);
            }
            let ux = (u % w) as i32;
            let uz = (u / w) as i32;
            let hu = heights[u];
            let gu = gscore[u];
            for d in 0..8 {
                let (dx, dz) = TILED_DIRS[d];
                let nx = ux + dx;
                let nz = uz + dz;
                if nx < 0 || nz < 0 || nx >= w as i32 || nz >= h as i32 {
                    continue;
                }
                let v = nz as usize * w + nx as usize;
                if flags[v] & 2 == 0 {
                    continue;
                }
                if d >= 4 {
                    let o1 = uz as usize * w + nx as usize;
                    let o2 = nz as usize * w + ux as usize;
                    if flags[o1] & 1 == 0 || flags[o2] & 1 == 0 {
                        continue;
                    }
                }
                if (heights[v] - hu).abs() > max_step {
                    continue;
                }
                if state[v] == 2 {
                    continue;
                }
                let len = if d < 4 { cs } else { cs * sqrt2 };
                let ng = gu + len * costs[v];
                if state[v] == 1 && ng >= gscore[v] {
                    continue;
                }
                state[v] = 1;
                gscore[v] = ng;
                dir[v] = d as u8;
                heap.push(Reverse(pack_key(ng + heuristic(nx, nz), v as u32)));
            }
        }
        None
    }

    fn los_world(&self, ax: f32, az: f32, bx: f32, bz: f32) -> bool {
        if !ax.is_finite() || !az.is_finite() || !bx.is_finite() || !bz.is_finite() {
            return false;
        }
        let cs = self.cell_size();
        let ux = ax / cs;
        let uz = az / cs;
        let vx = bx / cs;
        let vz = bz / cs;
        let mut x = ux.floor() as i32;
        let mut z = uz.floor() as i32;
        let ex = vx.floor() as i32;
        let ez = vz.floor() as i32;
        let Some(mut prev_h) = self.cell_walkable_height(x, z) else { return false };
        if (x, z) == (ex, ez) {
            return true;
        }
        if self.cell_walkable_height(ex, ez).is_none() {
            return false;
        }
        let dx = vx - ux;
        let dz = vz - uz;
        let sx = if dx > 0.0 { 1 } else { -1 };
        let sz = if dz > 0.0 { 1 } else { -1 };
        let tdx = if dx != 0.0 { (1.0 / dx).abs() } else { f32::INFINITY };
        let tdz = if dz != 0.0 { (1.0 / dz).abs() } else { f32::INFINITY };
        let mut tx = if dx > 0.0 {
            (x as f32 + 1.0 - ux) * tdx
        } else if dx < 0.0 {
            (ux - x as f32) * tdx
        } else {
            f32::INFINITY
        };
        let mut tz = if dz > 0.0 {
            (z as f32 + 1.0 - uz) * tdz
        } else if dz < 0.0 {
            (uz - z as f32) * tdz
        } else {
            f32::INFINITY
        };
        let max_step = self.config.max_step_height_m;
        let steps = (ex - x).abs() + (ez - z).abs();
        let mut guard = steps + 8;
        while (x, z) != (ex, ez) && guard > 0 {
            guard -= 1;
            if tx < tz {
                x += sx;
                tx += tdx;
            } else {
                z += sz;
                tz += tdz;
            }
            let Some(h) = self.cell_walkable_height(x, z) else { return false };
            if (h - prev_h).abs() > max_step {
                return false;
            }
            prev_h = h;
        }
        (x, z) == (ex, ez)
    }

    fn string_pull(&self, cells: &[(i32, i32)]) -> Vec<Vec3> {
        let mut pts = Vec::with_capacity(cells.len());
        for &(gx, gz) in cells {
            if let Some(p) = self.cell_world_pos(gx, gz) {
                pts.push(p);
            }
        }
        if pts.len() <= 2 {
            return pts;
        }
        let mut out = Vec::new();
        out.push(pts[0]);
        let n = pts.len();
        let mut anchor = 0usize;
        while anchor < n - 1 {
            let a = pts[anchor];
            let mut ok = anchor + 1;
            let mut fail = n;
            let mut step = 2usize;
            loop {
                let j = anchor + step;
                if j >= n {
                    if self.los_world(a.x, a.z, pts[n - 1].x, pts[n - 1].z) {
                        ok = n - 1;
                    } else {
                        fail = n - 1;
                    }
                    break;
                }
                if self.los_world(a.x, a.z, pts[j].x, pts[j].z) {
                    ok = j;
                    step *= 2;
                } else {
                    fail = j;
                    break;
                }
            }
            while fail > ok + 1 {
                let mid = (ok + fail) / 2;
                if self.los_world(a.x, a.z, pts[mid].x, pts[mid].z) {
                    ok = mid;
                } else {
                    fail = mid;
                }
            }
            anchor = ok;
            out.push(pts[anchor]);
        }
        out
    }
}
