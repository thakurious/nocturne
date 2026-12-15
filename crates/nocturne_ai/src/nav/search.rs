//! Resumable A* on the nav grid, plus any-angle smoothing by line-of-sight string pulling.
//!
//! * 8-connected, no corner cutting, octile heuristic (weighted by 1.001 as a tie-break toward the goal).
//! * Costs: slope-aware, plus a mild comfort penalty near obstacles so raw paths do not hug walls.
//! * Visited state is generation-stamped, so starting a new search is O(1): no buffer clears.
//! * The heap holds packed `(f bits, cell)` u64 keys in a std `BinaryHeap`; "decrease key" is avoided by
//!   pushing duplicates and skipping closed cells on pop.
//! * The search is resumable (`step(budget)`), which is what `PathQueue` uses to spread work over ticks
//!   deterministically (budget counted in node expansions, never wall-clock time).

use super::{radius_units, NavGrid, DIRS};
use glam::Vec3;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchStatus {
    Idle,
    Searching,
    Found,
    /// Proven unreachable (different components, or open list exhausted) or endpoint cannot be snapped.
    NoPath,
}

pub struct PathSearch {
    gen: u32,
    stamp: Vec<u32>,
    g: Vec<f32>,
    dir: Vec<u8>,
    heap: BinaryHeap<Reverse<u64>>,
    start: usize,
    goal: usize,
    ru: u8,
    gx: i32,
    gz: i32,
    status: SearchStatus,
    start_pos: Vec3,
    goal_pos: Vec3,
    start_exact: bool,
    goal_exact: bool,
    cells: Vec<u32>,
    stack: Vec<(usize, usize)>,
    /// Nodes expanded by the last/current search (diagnostics).
    pub expanded: u32,
    /// Grid version the search began on; `PathQueue` restarts when the grid changes underneath it.
    pub grid_version: u32,
    /// Hard cap on expansions for one search (None = unlimited).
    pub max_expansions: u32,
}

impl Default for PathSearch {
    fn default() -> Self {
        Self::new()
    }
}

impl PathSearch {
    pub fn new() -> Self {
        Self {
            gen: 0,
            stamp: Vec::new(),
            g: Vec::new(),
            dir: Vec::new(),
            heap: BinaryHeap::new(),
            start: 0,
            goal: 0,
            ru: 1,
            gx: 0,
            gz: 0,
            status: SearchStatus::Idle,
            start_pos: Vec3::ZERO,
            goal_pos: Vec3::ZERO,
            start_exact: false,
            goal_exact: false,
            cells: Vec::new(),
            stack: Vec::new(),
            expanded: 0,
            grid_version: 0,
            max_expansions: u32::MAX,
        }
    }

    pub fn status(&self) -> SearchStatus {
        self.status
    }

    /// Start a new search. Snaps endpoints to the nearest walkable cell and rejects unreachable goals
    /// by component label in O(1) before any search work happens.
    pub fn begin(&mut self, nav: &NavGrid, from: Vec3, to: Vec3, radius: f32) {
        let n = nav.nx * nav.nz;
        if self.stamp.len() != n {
            self.stamp = vec![0; n];
            self.g = vec![0.0; n];
            self.dir = vec![0; n];
            self.gen = 0;
        }
        self.gen += 1;
        if self.gen >= u32::MAX / 2 - 4 {
            self.stamp.iter_mut().for_each(|s| *s = 0);
            self.gen = 1;
        }
        self.heap.clear();
        self.expanded = 0;
        self.grid_version = nav.version;
        self.ru = radius_units(radius);
        self.status = SearchStatus::NoPath;
        let snap = nav.params.snap_radius;
        let (si, se) = match nav.idx_of(from) {
            Some(i) if nav.clear[i] >= self.ru => (Some(i), true),
            _ => (nav.nearest_idx(from, snap, self.ru), false),
        };
        let (gi, ge) = match nav.idx_of(to) {
            Some(i) if nav.clear[i] >= self.ru => (Some(i), true),
            _ => (nav.nearest_idx(to, snap, self.ru), false),
        };
        let (Some(s), Some(g)) = (si, gi) else { return };
        self.start = s;
        self.goal = g;
        self.start_exact = se;
        self.goal_exact = ge;
        self.start_pos = from;
        self.goal_pos = to;
        // O(1) reject via component labels
        if let Some(false) = nav.reachable(nav.idx_pos(s), nav.idx_pos(g), radius) {
            return;
        }
        if s == g {
            self.status = SearchStatus::Found;
            return;
        }
        self.gx = (g % nav.nx) as i32;
        self.gz = (g / nav.nx) as i32;
        let open = self.gen * 2;
        self.stamp[s] = open;
        self.g[s] = 0.0;
        self.dir[s] = 255;
        let h = self.heuristic(nav, (s % nav.nx) as i32, (s / nav.nx) as i32);
        self.heap.push(Reverse(pack(h, s)));
        self.status = SearchStatus::Searching;
    }

    #[inline]
    fn heuristic(&self, nav: &NavGrid, x: i32, z: i32) -> f32 {
        let dx = (x - self.gx).abs() as f32;
        let dz = (z - self.gz).abs() as f32;
        let (mx, mn) = if dx > dz { (dx, dz) } else { (dz, dx) };
        nav.cs * (mx + 0.414_213_57 * mn) * nav.params.heuristic_weight
    }

    /// Expand up to `budget` nodes.
    pub fn step(&mut self, nav: &NavGrid, budget: u32) -> SearchStatus {
        if self.status != SearchStatus::Searching {
            return self.status;
        }
        let open = self.gen * 2;
        let closed = open + 1;
        let comfort_u = (nav.params.comfort_clearance * super::CLEAR_UNITS_PER_M) as f32;
        let comfort_w = nav.params.comfort_weight;
        let slope_w = nav.params.slope_weight;
        let nxi = nav.nx as i32;
        let mut left = budget;
        while let Some(Reverse(key)) = self.heap.pop() {
            let c = (key & 0xFFFF_FFFF) as usize;
            if self.stamp[c] == closed {
                continue;
            }
            self.stamp[c] = closed;
            if c == self.goal {
                self.status = SearchStatus::Found;
                return self.status;
            }
            self.expanded += 1;
            let cx = (c as i32) % nxi;
            let cz = (c as i32) / nxi;
            let gc = self.g[c];
            let hc = nav.height[c];
            for d in 0..8 {
                let Some(b) = nav.step_ok(c, d, self.ru) else { continue };
                if self.stamp[b] == closed {
                    continue;
                }
                let len = if d < 4 { nav.cs } else { nav.cs * std::f32::consts::SQRT_2 };
                let slope = (nav.height[b] - hc).abs() / len;
                let mut cost = len * (1.0 + slope_w * slope);
                let cb = nav.clear[b] as f32;
                if cb < comfort_u {
                    cost *= 1.0 + comfort_w * (comfort_u - cb) / comfort_u;
                }
                let ng = gc + cost;
                if self.stamp[b] == open && ng >= self.g[b] {
                    continue;
                }
                self.stamp[b] = open;
                self.g[b] = ng;
                self.dir[b] = d as u8;
                let (dx, dz) = DIRS[d];
                let h = self.heuristic(nav, cx + dx, cz + dz);
                self.heap.push(Reverse(pack(ng + h, b)));
            }
            left = left.saturating_sub(1);
            if self.expanded >= self.max_expansions {
                self.status = SearchStatus::NoPath;
                return self.status;
            }
            if left == 0 {
                return SearchStatus::Searching;
            }
        }
        self.status = SearchStatus::NoPath;
        self.status
    }

    /// Write the found path into `out`. With `smooth`, string-pull it into few any-angle waypoints,
    /// every segment of which passes `raycast_walkable_r` for the search radius.
    pub fn extract(&mut self, nav: &NavGrid, out: &mut Vec<Vec3>, smooth: bool) {
        out.clear();
        if self.status != SearchStatus::Found {
            return;
        }
        // walk back goal -> start
        self.cells.clear();
        let mut c = self.goal;
        self.cells.push(c as u32);
        while c != self.start {
            let d = self.dir[c] as usize;
            let (dx, dz) = DIRS[d];
            c = (c as isize - dz as isize * nav.nx as isize - dx as isize) as usize;
            self.cells.push(c as u32);
        }
        self.cells.reverse();
        let n = self.cells.len();
        let first = if self.start_exact { Vec3::new(self.start_pos.x, nav.height[self.start], self.start_pos.z) } else { nav.idx_pos(self.start) };
        let last = if self.goal_exact { Vec3::new(self.goal_pos.x, nav.height[self.goal], self.goal_pos.z) } else { nav.idx_pos(self.goal) };
        out.push(first);
        if n == 1 {
            if (last - first).length_squared() > 1e-6 {
                out.push(last);
            }
            return;
        }
        if !smooth {
            for &c in &self.cells[1..n - 1] {
                out.push(nav.idx_pos(c as usize));
            }
            out.push(last);
            return;
        }
        let los = |a: u32, b: u32| {
            let (pa, pb) = (nav.idx_pos(a as usize), nav.idx_pos(b as usize));
            nav.los_ru(pa.x, pa.z, pb.x, pb.z, self.ru)
        };
        let mut anchor = 0usize;
        while anchor < n - 1 {
            // gallop then bisect for the furthest visible cell
            let a = self.cells[anchor];
            let mut ok = anchor + 1; // always visible: adjacent cells
            let mut step = 2usize;
            let mut fail = n; // first known-not-visible
            loop {
                let j = anchor + step;
                if j >= n {
                    if los(a, self.cells[n - 1]) {
                        ok = n - 1;
                    } else {
                        fail = n - 1;
                    }
                    break;
                }
                if los(a, self.cells[j]) {
                    ok = j;
                    step *= 2;
                } else {
                    fail = j;
                    break;
                }
            }
            while fail > ok + 1 {
                let mid = (ok + fail) / 2;
                if los(a, self.cells[mid]) {
                    ok = mid;
                } else {
                    fail = mid;
                }
            }
            anchor = ok;
            if anchor < n - 1 {
                out.push(nav.idx_pos(self.cells[anchor] as usize));
            }
        }
        out.push(last);
        let _ = &self.stack;
    }
}

#[inline]
fn pack(f: f32, idx: usize) -> u64 {
    ((f.max(0.0).to_bits() as u64) << 32) | idx as u64
}

/// Horizontal (xz) length of a polyline.
pub fn path_length_xz(p: &[Vec3]) -> f32 {
    p.windows(2).map(|w| Vec3::new(w[1].x - w[0].x, 0.0, w[1].z - w[0].z).length()).sum()
}
