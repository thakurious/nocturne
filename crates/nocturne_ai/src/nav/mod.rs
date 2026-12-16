//! Navigation grid: a compact 2D walkability + clearance grid over a `Heightfield`.
//!
//! Design (guides: OpenRA "region/domain" idea for O(1) unreachable answers; Recast/Godot only as
//! background, we use a grid not a navmesh because the world is a heightfield with a few hundred boxes):
//!
//! * Cells are nodes spaced `cell_size` apart (default 0.5 m => about 1M cells for the 512 m world).
//! * Per cell: height (f32), base flags (steep / static obstacle), dynamic-blocker counter, and a
//!   `clear` byte: distance to the nearest blocked cell in 1/16 m (0 = blocked). Any agent radius can use
//!   the same grid: a cell is walkable for radius `r` iff `clear >= r`.
//! * Connected components are labelled per "radius class" so that "unreachable" is an O(1) label compare.
//! * Dynamic changes go through `stamp_obstacle`, which patches flags and the clearance window locally and
//!   marks the component labels stale until `refresh_components`.

mod follow;
mod search;
mod flight;
mod queue;
mod tactics;
pub mod tiled;

pub use flight::FlightField;
pub use follow::{FollowOutput, FollowParams, FollowStatus, PathFollower};
pub use queue::{PathQueue, PathRequest, PathResult, Ticket};
pub use search::{path_length_xz, PathSearch, SearchStatus};
pub use tactics::{CoverParams, CoverResult};
pub use tiled::{
    NavPortal, NavSample, NavSide, NavTile, NavTileCoord, TiledNavConfig, TiledNavMesh,
};

use glam::{Vec2, Vec3};
use nocturne_core::{Heightfield, Obb};
use std::sync::Mutex;

/// Clearance is stored in 1/16 m units and capped at 8 m.
pub(crate) const CLEAR_UNITS_PER_M: f32 = 16.0;
pub(crate) const CLEAR_MAX_M: f32 = 8.0;

const FLAG_STEEP: u8 = 1;
const FLAG_STATIC: u8 = 2;

/// Neighbour offsets (dx, dz): 4 cardinals first, then 4 diagonals.
pub(crate) const DIRS: [(i32, i32); 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, 1), (1, -1), (-1, -1)];

#[derive(Clone, Debug)]
pub struct NavParams {
    /// Grid spacing in metres (0.5 to 1.0 typical).
    pub cell_size: f32,
    /// Terrain steeper than this is blocked.
    pub max_slope_deg: f32,
    /// Maximum height difference between two neighbouring cells an agent can traverse.
    pub max_step: f32,
    /// Obstacles whose vertical span overlaps `[ground + max_step, ground + agent_height]` block the cell.
    pub agent_height: f32,
    /// Default agent radius used by the plain `find_path` / `is_walkable` calls.
    pub agent_radius: f32,
    /// Extra radii (besides `agent_radius`) that get their own component labelling for O(1) reachability.
    pub extra_component_radii: Vec<f32>,
    /// How far `find_path` looks for a walkable cell when the start or goal is blocked.
    pub snap_radius: f32,
    /// Path cost multiplier added per unit of |slope|.
    pub slope_weight: f32,
    /// Paths prefer to keep this far from obstacles (metres); 0 disables.
    pub comfort_clearance: f32,
    /// Strength of the comfort penalty (cost multiplier at zero clearance = 1 + weight).
    pub comfort_weight: f32,
    /// A* heuristic weight (1.0 = optimal raw path; >1 expands far fewer nodes, smoothing recovers length).
    pub heuristic_weight: f32,
}

impl Default for NavParams {
    fn default() -> Self {
        Self {
            cell_size: 0.5,
            max_slope_deg: 40.0,
            max_step: 0.6,
            agent_height: 1.8,
            agent_radius: 0.4,
            extra_component_radii: Vec::new(),
            snap_radius: 8.0,
            slope_weight: 0.6,
            comfort_clearance: 1.2,
            comfort_weight: 0.6,
            heuristic_weight: 1.25,
        }
    }
}

pub(crate) struct ComponentSet {
    pub radius_units: u8,
    pub label: Vec<u32>,
    pub count: u32,
}

/// How trustworthy the component labels are after dynamic edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComponentState {
    /// Labels exactly match walkability.
    Exact,
    /// Only blocking edits happened: different labels still imply unreachable, equal labels prove nothing.
    MaybeSplit,
    /// Something was unblocked: labels cannot be trusted at all until refreshed.
    Stale,
}

pub struct NavGrid {
    pub(crate) nx: usize,
    pub(crate) nz: usize,
    pub(crate) cs: f32,
    pub(crate) ox: f32,
    pub(crate) oz: f32,
    pub(crate) height: Vec<f32>,
    base: Vec<u8>,
    dynb: Vec<u8>,
    pub(crate) clear: Vec<u8>,
    pub(crate) comps: Vec<ComponentSet>,
    pub(crate) comp_state: ComponentState,
    pub(crate) version: u32,
    pub(crate) params: NavParams,
    pub(crate) max_step: f32,
    pub(crate) scratch: Mutex<PathSearch>,
}

#[inline]
pub(crate) fn radius_units(r: f32) -> u8 {
    ((r.max(0.0) * CLEAR_UNITS_PER_M).ceil() as i32).clamp(1, 255) as u8
}

impl NavGrid {
    // ------------------------------------------------------------------ build

    pub fn build(hf: &Heightfield, obstacles: &[Obb], params: &NavParams) -> Self {
        let cs = params.cell_size.max(0.05);
        let nx = ((hf.size_x() / cs).floor() as usize + 1).max(3);
        let nz = ((hf.size_z() / cs).floor() as usize + 1).max(3);
        let n = nx * nz;
        let ox = hf.origin.x;
        let oz = hf.origin.z;
        let mut height = vec![0.0f32; n];
        let mut base = vec![0u8; n];
        let cos_lim = params.max_slope_deg.to_radians().cos();
        for iz in 0..nz {
            let z = oz + iz as f32 * cs;
            for ix in 0..nx {
                let x = ox + ix as f32 * cs;
                let i = iz * nx + ix;
                height[i] = hf.height_at(x, z);
                if hf.normal_at(x, z).y < cos_lim {
                    base[i] |= FLAG_STEEP;
                }
                if ix == 0 || iz == 0 || ix == nx - 1 || iz == nz - 1 {
                    base[i] |= FLAG_STEEP;
                }
            }
        }
        let mut g = Self {
            nx,
            nz,
            cs,
            ox,
            oz,
            height,
            base,
            dynb: vec![0; n],
            clear: vec![0; n],
            comps: Vec::new(),
            comp_state: ComponentState::Exact,
            version: 0,
            max_step: params.max_step,
            params: params.clone(),
            scratch: Mutex::new(PathSearch::new()),
        };
        for o in obstacles {
            g.raster_obb(o, |g, i| g.base[i] |= FLAG_STATIC);
        }
        g.compute_clearance_full();
        g.rebuild_components();
        g
    }

    /// Visit every cell an obstacle blocks (conservative cell-square vs box test, vertical band aware).
    fn raster_obb(&mut self, o: &Obb, mut f: impl FnMut(&mut NavGrid, usize)) {
        let bb = o.aabb();
        let (x0, z0) = self.cell_floor(bb.min.x, bb.min.z);
        let (x1, z1) = self.cell_floor(bb.max.x, bb.max.z);
        let (x0, z0) = ((x0 - 1).max(0), (z0 - 1).max(0));
        let (x1, z1) = ((x1 + 1).min(self.nx as i32 - 1), (z1 + 1).min(self.nz as i32 - 1));
        let axes = [
            o.rot * Vec3::X,
            o.rot * Vec3::Y,
            o.rot * Vec3::Z,
        ];
        let half = [o.half.x, o.half.y, o.half.z];
        let ry = half[0] * axes[0].y.abs() + half[1] * axes[1].y.abs() + half[2] * axes[2].y.abs();
        let (ymin, ymax) = (o.center.y - ry, o.center.y + ry);
        // 2D separating axes in the xz plane: world X, world Z, and the projected box axes.
        let mut sat: Vec<Vec2> = vec![Vec2::X, Vec2::Y];
        for a in [axes[0], axes[2]] {
            let v = Vec2::new(a.x, a.z);
            if v.length_squared() > 1e-6 {
                sat.push(v.normalize());
            }
        }
        let h = self.cs * 0.5;
        for iz in z0..=z1 {
            for ix in x0..=x1 {
                let i = iz as usize * self.nx + ix as usize;
                let g = self.height[i];
                if ymax < g + self.max_step || ymin > g + self.params.agent_height {
                    continue;
                }
                let c = Vec2::new(self.ox + ix as f32 * self.cs, self.oz + iz as f32 * self.cs);
                let d = Vec2::new(o.center.x, o.center.z) - c;
                let mut hit = true;
                for n in &sat {
                    let r = half[0] * (axes[0].x * n.x + axes[0].z * n.y).abs()
                        + half[1] * (axes[1].x * n.x + axes[1].z * n.y).abs()
                        + half[2] * (axes[2].x * n.x + axes[2].z * n.y).abs();
                    let cr = h * (n.x.abs() + n.y.abs());
                    if d.dot(*n).abs() > r + cr {
                        hit = false;
                        break;
                    }
                }
                if hit {
                    f(self, i);
                }
            }
        }
    }

    #[inline]
    pub(crate) fn blocked_idx(&self, i: usize) -> bool {
        self.base[i] != 0 || self.dynb[i] != 0
    }

    fn compute_clearance_full(&mut self) {
        let (nx, nz) = (self.nx, self.nz);
        const INF: f32 = 1.0e9;
        let mut d: Vec<f32> = (0..nx * nz).map(|i| if self.blocked_idx(i) { 0.0 } else { INF }).collect();
        let m = nx.max(nz);
        let mut v = vec![0usize; m];
        let mut z = vec![0.0f32; m + 1];
        let mut col = vec![0.0f32; m];
        let mut out = vec![0.0f32; m];
        // columns
        for x in 0..nx {
            for r in 0..nz {
                col[r] = d[r * nx + x];
            }
            edt_1d(&col[..nz], &mut out[..nz], &mut v, &mut z);
            for r in 0..nz {
                d[r * nx + x] = out[r];
            }
        }
        for r in 0..nz {
            col[..nx].copy_from_slice(&d[r * nx..(r + 1) * nx]);
            edt_1d(&col[..nx], &mut out[..nx], &mut v, &mut z);
            d[r * nx..(r + 1) * nx].copy_from_slice(&out[..nx]);
        }
        for i in 0..nx * nz {
            self.clear[i] = if self.blocked_idx(i) { 0 } else { self.clear_from_nodes(d[i].sqrt()) };
        }
    }

    #[inline]
    fn clear_from_nodes(&self, dist_nodes: f32) -> u8 {
        let m = (dist_nodes * self.cs - 0.5 * self.cs).clamp(0.0, CLEAR_MAX_M);
        ((m * CLEAR_UNITS_PER_M).round() as i32).clamp(1, 255) as u8
    }

    /// Recompute clearance inside the window of cells `[x0,x1] x [z0,z1]`.
    ///
    /// Exact squared-distance transform over the window grown by the clearance radius (every blocked cell that can
    /// influence a window cell lies inside the grown region), so the cost is linear in the region size: about 50 us
    /// for a crate stamp, instead of ~3 ms for the old per-cell brute force (kestrel_sim stamps settled props).
    fn recompute_clearance_window(&mut self, x0: i32, z0: i32, x1: i32, z1: i32) {
        let rr = (CLEAR_MAX_M / self.cs).ceil() as i32 + 1;
        let (nx, nz) = (self.nx as i32, self.nz as i32);
        let (wx0, wz0, wx1, wz1) = (x0.max(0), z0.max(0), x1.min(nx - 1), z1.min(nz - 1));
        if wx0 > wx1 || wz0 > wz1 {
            return;
        }
        let (rx0, rz0, rx1, rz1) = ((wx0 - rr).max(0), (wz0 - rr).max(0), (wx1 + rr).min(nx - 1), (wz1 + rr).min(nz - 1));
        let (w, h) = ((rx1 - rx0 + 1) as usize, (rz1 - rz0 + 1) as usize);
        const INF: f32 = 1.0e9;
        let mut d = vec![INF; w * h];
        for r in 0..h {
            for c in 0..w {
                let gi = ((rz0 as usize + r) * self.nx) + rx0 as usize + c;
                if self.blocked_idx(gi) {
                    d[r * w + c] = 0.0;
                }
            }
        }
        let m = w.max(h);
        let mut v = vec![0usize; m];
        let mut z = vec![0.0f32; m + 1];
        let mut col = vec![0.0f32; m];
        let mut out = vec![0.0f32; m];
        for c in 0..w {
            for r in 0..h {
                col[r] = d[r * w + c];
            }
            edt_1d(&col[..h], &mut out[..h], &mut v, &mut z);
            for r in 0..h {
                d[r * w + c] = out[r];
            }
        }
        for r in 0..h {
            col[..w].copy_from_slice(&d[r * w..(r + 1) * w]);
            edt_1d(&col[..w], &mut out[..w], &mut v, &mut z);
            d[r * w..(r + 1) * w].copy_from_slice(&out[..w]);
        }
        for iz in wz0..=wz1 {
            for ix in wx0..=wx1 {
                let gi = (iz * nx + ix) as usize;
                let di = ((iz - rz0) as usize) * w + (ix - rx0) as usize;
                self.clear[gi] = if self.blocked_idx(gi) { 0 } else { self.clear_from_nodes(d[di].sqrt()) };
            }
        }
    }

    /// Reference implementation of the window recompute (per-cell scan), kept for the equivalence test.
    #[cfg(test)]
    fn recompute_clearance_window_brute(&mut self, x0: i32, z0: i32, x1: i32, z1: i32) {
        let rr = (CLEAR_MAX_M / self.cs).ceil() as i32 + 1;
        let (nx, nz) = (self.nx as i32, self.nz as i32);
        for iz in z0.max(0)..=z1.min(nz - 1) {
            for ix in x0.max(0)..=x1.min(nx - 1) {
                let i = (iz * nx + ix) as usize;
                if self.blocked_idx(i) {
                    self.clear[i] = 0;
                    continue;
                }
                let mut best = (rr * rr + 1) as f32;
                for jz in (iz - rr).max(0)..=(iz + rr).min(nz - 1) {
                    let dz = (jz - iz) as f32;
                    for jx in (ix - rr).max(0)..=(ix + rr).min(nx - 1) {
                        let dx = (jx - ix) as f32;
                        let d2 = dx * dx + dz * dz;
                        if d2 < best && self.blocked_idx((jz * nx + jx) as usize) {
                            best = d2;
                        }
                    }
                }
                self.clear[i] = self.clear_from_nodes(best.sqrt());
            }
        }
    }

    /// Recompute connected components for every radius class (flood fill). ~10 ms per class at 1M cells.
    pub fn rebuild_components(&mut self) {
        let mut radii = vec![self.params.agent_radius];
        radii.extend(self.params.extra_component_radii.iter().copied());
        radii.sort_by(|a, b| a.partial_cmp(b).unwrap());
        radii.dedup();
        let mut comps = Vec::new();
        for r in radii {
            let ru = radius_units(r);
            let (label, count) = self.label_components(ru);
            comps.push(ComponentSet { radius_units: ru, label, count });
        }
        self.comps = comps;
        self.comp_state = ComponentState::Exact;
    }

    /// Recompute the labels only if a dynamic edit made them stale.
    pub fn refresh_components(&mut self) {
        if self.comp_state != ComponentState::Exact {
            self.rebuild_components();
        }
    }

    fn label_components(&self, ru: u8) -> (Vec<u32>, u32) {
        let n = self.nx * self.nz;
        let mut label = vec![0u32; n];
        let mut stack: Vec<u32> = Vec::new();
        let mut count = 0u32;
        for s in 0..n {
            if label[s] != 0 || self.clear[s] < ru {
                continue;
            }
            count += 1;
            label[s] = count;
            stack.push(s as u32);
            while let Some(c) = stack.pop() {
                let c = c as usize;
                for d in 0..8 {
                    if let Some(nb) = self.step_ok(c, d, ru) {
                        if label[nb] == 0 {
                            label[nb] = count;
                            stack.push(nb as u32);
                        }
                    }
                }
            }
        }
        (label, count)
    }

    /// Single edge legality shared by A*, LOS and the component labelling (so they always agree).
    /// Returns the neighbour index if moving from walkable cell `c` in direction `d` is legal.
    #[inline]
    pub(crate) fn step_ok(&self, c: usize, d: usize, ru: u8) -> Option<usize> {
        let (dx, dz) = DIRS[d];
        let nxi = self.nx as isize;
        let b = (c as isize + dz as isize * nxi + dx as isize) as usize;
        if b >= self.clear.len() || self.clear[b] < ru {
            return None;
        }
        if (self.height[b] - self.height[c]).abs() > self.max_step {
            return None;
        }
        if d >= 4 {
            let o1 = (c as isize + dx as isize) as usize;
            let o2 = (c as isize + dz as isize * nxi) as usize;
            if self.clear[o1] < ru || self.clear[o2] < ru {
                return None;
            }
        }
        Some(b)
    }

    // ------------------------------------------------------------------ dynamic edits

    /// Block (`blocked = true`) or unblock a dynamic obstacle. Unblocking must pass the same `Obb`
    /// that was stamped. Clearance is patched locally; component labels become stale until
    /// `refresh_components` (see `component_state`).
    pub fn stamp_obstacle(&mut self, obb: &Obb, blocked: bool) {
        let mut cells: Vec<usize> = Vec::new();
        self.raster_obb(obb, |_, i| cells.push(i));
        if cells.is_empty() {
            return;
        }
        let (mut x0, mut z0, mut x1, mut z1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for &i in &cells {
            let (x, z) = ((i % self.nx) as i32, (i / self.nx) as i32);
            x0 = x0.min(x);
            x1 = x1.max(x);
            z0 = z0.min(z);
            z1 = z1.max(z);
            if blocked {
                self.dynb[i] = self.dynb[i].saturating_add(1);
            } else {
                self.dynb[i] = self.dynb[i].saturating_sub(1);
            }
        }
        let rr = (CLEAR_MAX_M / self.cs).ceil() as i32 + 1;
        self.recompute_clearance_window(x0 - rr, z0 - rr, x1 + rr, z1 + rr);
        self.version = self.version.wrapping_add(1);
        self.comp_state = match (self.comp_state, blocked) {
            (ComponentState::Stale, _) | (_, false) => ComponentState::Stale,
            _ => ComponentState::MaybeSplit,
        };
    }

    pub fn component_state(&self) -> ComponentState {
        self.comp_state
    }

    /// Increments on every dynamic edit; followers use it to know when to re-validate their path.
    pub fn version(&self) -> u32 {
        self.version
    }

    // ------------------------------------------------------------------ geometry helpers

    pub fn dims(&self) -> (usize, usize) {
        (self.nx, self.nz)
    }
    pub fn cell_size(&self) -> f32 {
        self.cs
    }
    pub fn params(&self) -> &NavParams {
        &self.params
    }
    #[inline]
    pub(crate) fn cell_floor(&self, x: f32, z: f32) -> (i32, i32) {
        (((x - self.ox) / self.cs + 0.5).floor() as i32, ((z - self.oz) / self.cs + 0.5).floor() as i32)
    }
    /// Unclamped cell coordinates of a world position (for debug drawing).
    pub fn cell_floor_pub(&self, p: Vec3) -> (i32, i32) {
        self.cell_floor(p.x, p.z)
    }
    /// Cell containing the world xz position, or None if outside the grid.
    pub fn cell_of(&self, p: Vec3) -> Option<(usize, usize)> {
        let (x, z) = self.cell_floor(p.x, p.z);
        if x < 0 || z < 0 || x >= self.nx as i32 || z >= self.nz as i32 {
            None
        } else {
            Some((x as usize, z as usize))
        }
    }
    #[inline]
    pub(crate) fn idx_of(&self, p: Vec3) -> Option<usize> {
        self.cell_of(p).map(|(x, z)| z * self.nx + x)
    }
    /// World position of a cell centre (y = ground height).
    #[inline]
    pub fn cell_pos(&self, ix: usize, iz: usize) -> Vec3 {
        Vec3::new(self.ox + ix as f32 * self.cs, self.height[iz * self.nx + ix], self.oz + iz as f32 * self.cs)
    }
    #[inline]
    pub(crate) fn idx_pos(&self, i: usize) -> Vec3 {
        self.cell_pos(i % self.nx, i / self.nx)
    }
    /// Clearance (metres, capped at 8) of the cell under `p`; 0 if blocked or outside.
    pub fn clearance_at(&self, p: Vec3) -> f32 {
        match self.idx_of(p) {
            Some(i) => {
                if self.clear[i] == 0 {
                    0.0
                } else {
                    self.clear[i] as f32 / CLEAR_UNITS_PER_M
                }
            }
            None => 0.0,
        }
    }
    /// Is the cell under `p` hard-blocked (obstacle, steep, or outside)?
    pub fn is_blocked(&self, p: Vec3) -> bool {
        self.idx_of(p).map_or(true, |i| self.clear[i] == 0)
    }
    /// Ground height at the cell under `p` (falls back to p.y outside the grid).
    pub fn ground_height(&self, p: Vec3) -> f32 {
        self.idx_of(p).map_or(p.y, |i| self.height[i])
    }

    // ------------------------------------------------------------------ queries

    pub fn is_walkable(&self, p: Vec3) -> bool {
        self.is_walkable_r(p, self.params.agent_radius)
    }
    pub fn is_walkable_r(&self, p: Vec3, radius: f32) -> bool {
        self.idx_of(p).map_or(false, |i| self.clear[i] >= radius_units(radius))
    }

    pub fn nearest_walkable(&self, p: Vec3, max_radius: f32) -> Option<Vec3> {
        self.nearest_walkable_r(p, max_radius, self.params.agent_radius)
    }

    pub fn nearest_walkable_r(&self, p: Vec3, max_radius: f32, radius: f32) -> Option<Vec3> {
        let ru = radius_units(radius);
        self.nearest_idx(p, max_radius, ru).map(|i| self.idx_pos(i))
    }

    pub(crate) fn nearest_idx(&self, p: Vec3, max_radius: f32, ru: u8) -> Option<usize> {
        let (cx, cz) = self.cell_floor(p.x, p.z);
        let (nx, nz) = (self.nx as i32, self.nz as i32);
        let maxr = (max_radius / self.cs).ceil() as i32;
        let mut best: Option<(f32, usize)> = None;
        let px = (p.x - self.ox) / self.cs;
        let pz = (p.z - self.oz) / self.cs;
        for r in 0..=maxr {
            if let Some((bd, _)) = best {
                if (r as f32 - 1.0) > bd.sqrt() {
                    break;
                }
            }
            let visit = |x: i32, z: i32, best: &mut Option<(f32, usize)>| {
                if x < 0 || z < 0 || x >= nx || z >= nz {
                    return;
                }
                let i = (z * nx + x) as usize;
                if self.clear[i] >= ru {
                    let d = (x as f32 - px).powi(2) + (z as f32 - pz).powi(2);
                    if best.map_or(true, |(bd, bi)| d < bd || (d == bd && i < bi)) {
                        *best = Some((d, i));
                    }
                }
            };
            if r == 0 {
                visit(cx, cz, &mut best);
            } else {
                for k in -r..=r {
                    visit(cx + k, cz - r, &mut best);
                    visit(cx + k, cz + r, &mut best);
                }
                for k in (-r + 1)..r {
                    visit(cx - r, cz + k, &mut best);
                    visit(cx + r, cz + k, &mut best);
                }
            }
        }
        let (d, i) = best?;
        if d.sqrt() * self.cs > max_radius + self.cs {
            return None;
        }
        Some(i)
    }

    /// Component label of the cell under `p` for the best radius class (0 = not walkable / unknown).
    /// Returns `(class_index, label)`.
    pub(crate) fn class_for(&self, radius: f32) -> Option<usize> {
        let ru = radius_units(radius);
        // largest class whose radius <= requested radius (its labels over-approximate connectivity)
        let mut best = None;
        for (k, c) in self.comps.iter().enumerate() {
            if c.radius_units <= ru {
                best = Some(k);
            }
        }
        best
    }

    /// O(1) reachability: `Some(true/false)` when labels can answer for this radius, `None` if unknown.
    /// `Some(false)` is always definitive. `Some(true)` is exact only when the radius equals a class
    /// radius and the labels are `Exact`.
    pub fn reachable(&self, a: Vec3, b: Vec3, radius: f32) -> Option<bool> {
        let k = self.class_for(radius)?;
        if self.comp_state == ComponentState::Stale {
            return None;
        }
        let (ia, ib) = (self.idx_of(a)?, self.idx_of(b)?);
        let (la, lb) = (self.comps[k].label[ia], self.comps[k].label[ib]);
        if la == 0 || lb == 0 {
            return None;
        }
        if la != lb {
            return Some(false);
        }
        if self.comp_state == ComponentState::Exact && self.comps[k].radius_units == radius_units(radius) {
            Some(true)
        } else {
            None
        }
    }

    pub fn component_count(&self) -> u32 {
        self.comps.first().map_or(0, |c| c.count)
    }

    /// Straight-line walkability using the default agent radius.
    pub fn raycast_walkable(&self, from: Vec3, to: Vec3) -> bool {
        self.raycast_walkable_r(from, to, self.params.agent_radius)
    }

    /// Grid-DDA line test: every cell the segment touches must be walkable for `radius` and consecutive
    /// cells may differ in height by at most `max_step`.
    pub fn raycast_walkable_r(&self, from: Vec3, to: Vec3, radius: f32) -> bool {
        self.los_ru(from.x, from.z, to.x, to.z, radius_units(radius))
    }

    pub(crate) fn los_ru(&self, ax: f32, az: f32, bx: f32, bz: f32, ru: u8) -> bool {
        let ux = (ax - self.ox) / self.cs + 0.5;
        let uz = (az - self.oz) / self.cs + 0.5;
        let vx = (bx - self.ox) / self.cs + 0.5;
        let vz = (bz - self.oz) / self.cs + 0.5;
        let (mut x, mut z) = (ux.floor() as i32, uz.floor() as i32);
        let (ex, ez) = (vx.floor() as i32, vz.floor() as i32);
        let (nx, nz) = (self.nx as i32, self.nz as i32);
        if x < 0 || z < 0 || x >= nx || z >= nz || ex < 0 || ez < 0 || ex >= nx || ez >= nz {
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
        let mut prev = (z * nx + x) as usize;
        if self.clear[prev] < ru {
            return false;
        }
        let mut guard = (nx + nz) * 2;
        while (x, z) != (ex, ez) && guard > 0 {
            guard -= 1;
            if tx < tz {
                x += sx;
                tx += tdx;
            } else {
                z += sz;
                tz += tdz;
            }
            if x < 0 || z < 0 || x >= nx || z >= nz {
                return false;
            }
            let i = (z * nx + x) as usize;
            if self.clear[i] < ru || (self.height[i] - self.height[prev]).abs() > self.max_step {
                return false;
            }
            prev = i;
        }
        true
    }

    // ------------------------------------------------------------------ paths

    /// A* + string pulling with the default agent radius. Uses an internal reusable scratch buffer
    /// (guarded by a mutex; for threads or budgeted work use `PathSearch` / `PathQueue` directly).
    pub fn find_path(&self, from: Vec3, to: Vec3, out: &mut Vec<Vec3>) -> bool {
        self.find_path_r(from, to, self.params.agent_radius, out)
    }

    pub fn find_path_r(&self, from: Vec3, to: Vec3, radius: f32, out: &mut Vec<Vec3>) -> bool {
        let mut s = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        self.find_path_with(&mut s, from, to, radius, out)
    }

    /// Like `find_path_r` but with caller-owned scratch (no lock, no allocation once warmed up).
    pub fn find_path_with(&self, s: &mut PathSearch, from: Vec3, to: Vec3, radius: f32, out: &mut Vec<Vec3>) -> bool {
        s.begin(self, from, to, radius);
        loop {
            match s.step(self, u32::MAX) {
                SearchStatus::Searching => continue,
                SearchStatus::Found => {
                    s.extract(self, out, true);
                    return true;
                }
                _ => {
                    out.clear();
                    return false;
                }
            }
        }
    }

    /// Memory used by the grid in bytes (for budgeting / logging).
    pub fn memory_bytes(&self) -> usize {
        let n = self.nx * self.nz;
        n * (4 + 1 + 1 + 1) + self.comps.iter().map(|c| c.label.len() * 4).sum::<usize>()
    }
}

/// Felzenszwalb squared Euclidean distance transform, one dimension.
fn edt_1d(f: &[f32], d: &mut [f32], v: &mut [usize], z: &mut [f32]) {
    let n = f.len();
    let mut k = 0usize;
    v[0] = 0;
    z[0] = f32::NEG_INFINITY;
    z[1] = f32::INFINITY;
    for q in 1..n {
        loop {
            let p = v[k];
            let s = ((f[q] + (q * q) as f32) - (f[p] + (p * p) as f32)) / (2.0 * (q as f32 - p as f32));
            if s <= z[k] {
                if k == 0 {
                    v[0] = q;
                    z[0] = f32::NEG_INFINITY;
                    z[1] = f32::INFINITY;
                    break;
                }
                k -= 1;
            } else {
                k += 1;
                v[k] = q;
                z[k] = s;
                z[k + 1] = f32::INFINITY;
                break;
            }
        }
    }
    k = 0;
    for q in 0..n {
        while z[k + 1] < q as f32 {
            k += 1;
        }
        let p = v[k];
        let dq = q as f32 - p as f32;
        d[q] = dq * dq + f[p];
    }
}

#[cfg(test)]
mod window_tests {
    use super::*;
    use glam::Vec3;
    use nocturne_core::{Heightfield, Obb};

    /// The EDT-based window recompute must agree with the old per-cell scan, after stamping and unstamping.
    #[test]
    fn stamp_window_matches_brute_force_clearance() {
        let hf = Heightfield::new_flat(81, 81, 1.0, Vec3::new(-40.0, 0.0, -40.0));
        let walls = [Obb::axis_aligned(Vec3::new(10.0, 1.0, 5.0), Vec3::new(2.0, 1.0, 6.0))];
        let mut fast = NavGrid::build(&hf, &walls, &NavParams::default());
        let mut slow = NavGrid::build(&hf, &walls, &NavParams::default());
        let edits = [
            (Obb::axis_aligned(Vec3::new(0.0, 0.5, 0.0), Vec3::new(0.5, 0.5, 0.5)), true),
            (Obb::new(Vec3::new(-12.0, 0.5, 7.0), Vec3::new(1.2, 0.6, 0.3), glam::Quat::from_rotation_y(0.7)), true),
            (Obb::axis_aligned(Vec3::new(37.5, 0.5, -37.0), Vec3::new(0.4, 0.5, 0.4)), true),
            (Obb::axis_aligned(Vec3::new(0.0, 0.5, 0.0), Vec3::new(0.5, 0.5, 0.5)), false),
        ];
        for (o, blocked) in edits {
            fast.stamp_obstacle(&o, blocked);
            // reference: same flag edits, brute-force window
            let mut cells = Vec::new();
            slow.raster_obb(&o, |_, i| cells.push(i));
            let (mut x0, mut z0, mut x1, mut z1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
            for &i in &cells {
                let (x, z) = ((i % slow.nx) as i32, (i / slow.nx) as i32);
                x0 = x0.min(x);
                x1 = x1.max(x);
                z0 = z0.min(z);
                z1 = z1.max(z);
                slow.dynb[i] = if blocked { slow.dynb[i].saturating_add(1) } else { slow.dynb[i].saturating_sub(1) };
            }
            let rr = (CLEAR_MAX_M / slow.cs).ceil() as i32 + 1;
            slow.recompute_clearance_window_brute(x0 - rr, z0 - rr, x1 + rr, z1 + rr);
            assert_eq!(fast.clear, slow.clear, "clearance diverged after edit blocked={blocked}");
        }
    }
}
