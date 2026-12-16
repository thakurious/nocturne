//! Deterministic, data-driven 3D Wave Function Collapse solver.
//!
//! Tiles are pure data: socket-labelled modular pieces (`WfcTileDesc`) expanded into oriented
//! variants (`TileVariant`). The solver uses Shannon-entropy cell selection with deterministic
//! seeded tie-breaking, AC-3 constraint propagation over a queue and snapshot-based backtracking.
//! Nothing in this module knows about architecture or geometry; callers map solved tile ids and
//! rotations onto their own meshes.

use nocturne_core::Rng;
use std::collections::VecDeque;
use std::fmt;

/// Socket label on one face of a modular tile. Adjacent cells must agree exactly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SocketId(pub u16);

/// The six axis-aligned faces of a cell. Array indices in `WfcTileDesc::sockets` follow this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dir3D {
    PosX,
    NegX,
    PosY,
    NegY,
    PosZ,
    NegZ,
}

impl Dir3D {
    pub const ALL: [Dir3D; 6] = [
        Dir3D::PosX,
        Dir3D::NegX,
        Dir3D::PosY,
        Dir3D::NegY,
        Dir3D::PosZ,
        Dir3D::NegZ,
    ];

    pub fn index(self) -> usize {
        match self {
            Dir3D::PosX => 0,
            Dir3D::NegX => 1,
            Dir3D::PosY => 2,
            Dir3D::NegY => 3,
            Dir3D::PosZ => 4,
            Dir3D::NegZ => 5,
        }
    }

    pub fn from_index(i: usize) -> Dir3D {
        Dir3D::ALL[i % 6]
    }

    pub fn opposite(self) -> Dir3D {
        match self {
            Dir3D::PosX => Dir3D::NegX,
            Dir3D::NegX => Dir3D::PosX,
            Dir3D::PosY => Dir3D::NegY,
            Dir3D::NegY => Dir3D::PosY,
            Dir3D::PosZ => Dir3D::NegZ,
            Dir3D::NegZ => Dir3D::PosZ,
        }
    }

    pub fn delta(self) -> (i32, i32, i32) {
        match self {
            Dir3D::PosX => (1, 0, 0),
            Dir3D::NegX => (-1, 0, 0),
            Dir3D::PosY => (0, 1, 0),
            Dir3D::NegY => (0, -1, 0),
            Dir3D::PosZ => (0, 0, 1),
            Dir3D::NegZ => (0, 0, -1),
        }
    }
}

/// Rotation around the vertical axis in 90-degree steps.
///
/// Horizontal socket rotation follows the cycle `+X -> +Z -> -X -> -Z -> +X` for `+90°`
/// (`RotY::Deg90`). `to_radians` returns the matching `Mat4::from_rotation_y` angle so geometry
/// built with it lines up with the solved socket orientation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RotY {
    Deg0,
    Deg90,
    Deg180,
    Deg270,
}

impl RotY {
    pub const ALL: [RotY; 4] = [RotY::Deg0, RotY::Deg90, RotY::Deg180, RotY::Deg270];

    pub fn steps(self) -> u8 {
        match self {
            RotY::Deg0 => 0,
            RotY::Deg90 => 1,
            RotY::Deg180 => 2,
            RotY::Deg270 => 3,
        }
    }

    pub fn from_steps(steps: u8) -> RotY {
        match steps % 4 {
            0 => RotY::Deg0,
            1 => RotY::Deg90,
            2 => RotY::Deg180,
            _ => RotY::Deg270,
        }
    }

    /// Angle for `Mat4::from_rotation_y` that matches the socket rotation cycle.
    pub fn to_radians(self) -> f32 {
        -(self.steps() as f32) * std::f32::consts::FRAC_PI_2
    }

    /// Rotate a local face direction into the variant's world orientation.
    pub fn rotate_dir(self, d: Dir3D) -> Dir3D {
        match d {
            Dir3D::PosY | Dir3D::NegY => d,
            _ => {
                let idx = match d {
                    Dir3D::PosX => 0,
                    Dir3D::PosZ => 1,
                    Dir3D::NegX => 2,
                    Dir3D::NegZ => 3,
                    _ => unreachable!(),
                };
                match (idx + self.steps() as usize) % 4 {
                    0 => Dir3D::PosX,
                    1 => Dir3D::PosZ,
                    2 => Dir3D::NegX,
                    _ => Dir3D::NegZ,
                }
            }
        }
    }
}

/// Data-driven description of one modular architectural tile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WfcTileDesc {
    pub id: u16,
    pub name: &'static str,
    pub weight: f32,
    /// Sockets in `Dir3D` order: `[PosX, NegX, PosY, NegY, PosZ, NegZ]`.
    pub sockets: [SocketId; 6],
    pub allow_rotations: bool,
    /// Marks tiles whose top/bottom sockets are interchangeable (e.g. symmetric columns). Used as a
    /// hint when deduplicating rotated variants; rotated socket duplicates are always pruned.
    pub vertical_symmetric: bool,
}

/// One oriented tile choice: the source tile and the rotation applied to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TileVariant {
    pub tile_id: u16,
    pub rot_y: RotY,
}

impl TileVariant {
    /// Socket array of this variant given the tile table.
    pub fn sockets(&self, tiles: &[WfcTileDesc]) -> Option<[SocketId; 6]> {
        tiles
            .iter()
            .find(|t| t.id == self.tile_id)
            .map(|t| rotate_sockets(t.sockets, self.rot_y))
    }
}

/// Rotate a socket array by `rot` following the horizontal `+X -> +Z -> -X -> -Z` cycle.
pub fn rotate_sockets(sockets: [SocketId; 6], rot: RotY) -> [SocketId; 6] {
    let mut out = sockets;
    for d in Dir3D::ALL {
        let dst = rot.rotate_dir(d);
        out[dst.index()] = sockets[d.index()];
    }
    out
}

/// Solver configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WfcGridConfig {
    /// Cell counts along x, y, z. Row-major index is `x + nx * (z + nz * y)`.
    pub dims: [usize; 3],
    pub seed: u64,
    pub max_backtracks: usize,
}

/// Clean error result from the solver. No panics on unsatisfiable inputs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WfcError {
    NoTiles,
    ZeroDimension,
    OutOfBounds,
    EmptyDomain,
    NoSolution,
    MaxBacktracks { limit: usize },
}

impl fmt::Display for WfcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WfcError::NoTiles => write!(f, "WFC tile set is empty"),
            WfcError::ZeroDimension => write!(f, "WFC grid dimension is zero"),
            WfcError::OutOfBounds => write!(f, "WFC cell coordinate is out of bounds"),
            WfcError::EmptyDomain => write!(f, "WFC cell domain is empty after pinning"),
            WfcError::NoSolution => write!(f, "WFC constraints are unsatisfiable"),
            WfcError::MaxBacktracks { limit } => {
                write!(f, "WFC backtrack limit reached ({limit})")
            }
        }
    }
}

impl std::error::Error for WfcError {}

/// Solved grid: one `TileVariant` per cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WfcSolution3D {
    pub dims: [usize; 3],
    /// Row-major cells: `x + nx * (z + nz * y)`.
    pub cells: Vec<TileVariant>,
}

impl WfcSolution3D {
    pub fn index(&self, x: usize, y: usize, z: usize) -> Option<usize> {
        let [nx, ny, nz] = self.dims;
        if x < nx && y < ny && z < nz {
            Some(x + nx * (z + nz * y))
        } else {
            None
        }
    }

    pub fn get(&self, x: usize, y: usize, z: usize) -> Option<TileVariant> {
        self.index(x, y, z).map(|i| self.cells[i])
    }
}

#[derive(Clone, Copy, Debug)]
struct VariantData {
    tile_id: u16,
    rot_y: RotY,
    sockets: [SocketId; 6],
    weight: f32,
}

/// Deterministic 3D Wave Function Collapse solver.
pub struct WfcSolver3D {
    tiles: Vec<WfcTileDesc>,
    variants: Vec<VariantData>,
    /// `compat[dir][variant_u]` = bitmask of variants allowed in the neighbour at `dir`.
    compat: Vec<Vec<Vec<u64>>>,
    words: usize,
    config: WfcGridConfig,
    pins: Vec<(usize, usize, usize, Vec<u16>)>,
}

impl WfcSolver3D {
    pub fn new(tiles: &[WfcTileDesc], config: WfcGridConfig) -> Result<Self, WfcError> {
        if tiles.is_empty() {
            return Err(WfcError::NoTiles);
        }
        if config.dims.contains(&0) {
            return Err(WfcError::ZeroDimension);
        }
        let mut variants: Vec<VariantData> = Vec::new();
        for tile in tiles {
            let rotations: &[RotY] = if tile.allow_rotations {
                &RotY::ALL
            } else {
                &RotY::ALL[..1]
            };
            let mut added: Vec<[SocketId; 6]> = Vec::new();
            for &rot in rotations {
                let sockets = rotate_sockets(tile.sockets, rot);
                // Prune rotations that are indistinguishable on all six faces. This automatically
                // collapses symmetric tiles (including vertical-symmetric ones) to one variant.
                if added.contains(&sockets) {
                    continue;
                }
                added.push(sockets);
                variants.push(VariantData {
                    tile_id: tile.id,
                    rot_y: rot,
                    sockets,
                    weight: tile.weight.max(1e-4),
                });
            }
        }
        let nv = variants.len();
        let words = nv.div_ceil(64).max(1);
        let mut compat = vec![vec![vec![0u64; words]; nv]; 6];
        for di in 0..6 {
            let dir = Dir3D::from_index(di);
            let opp = dir.opposite().index();
            for u in 0..nv {
                let want = variants[u].sockets[di];
                let row = &mut compat[di][u];
                for (v, vd) in variants.iter().enumerate() {
                    if vd.sockets[opp] == want {
                        row[v / 64] |= 1u64 << (v % 64);
                    }
                }
            }
        }
        Ok(Self {
            tiles: tiles.to_vec(),
            variants,
            compat,
            words,
            config,
            pins: Vec::new(),
        })
    }

    pub fn tiles(&self) -> &[WfcTileDesc] {
        &self.tiles
    }

    /// Pin a cell to variants of the given tile ids (e.g. air at the top boundary, foundation at
    /// `y = 0`, doorway constraints). May be called multiple times; intersections are applied.
    pub fn pin_cell(
        &mut self,
        x: usize,
        y: usize,
        z: usize,
        allowed_tile_ids: &[u16],
    ) -> Result<(), WfcError> {
        let [nx, ny, nz] = self.config.dims;
        if x >= nx || y >= ny || z >= nz {
            return Err(WfcError::OutOfBounds);
        }
        self.pins.push((x, y, z, allowed_tile_ids.to_vec()));
        Ok(())
    }

    fn cell_index(&self, x: usize, y: usize, z: usize) -> usize {
        let [nx, _, nz] = self.config.dims;
        x + nx * (z + nz * y)
    }

    fn coords(&self, idx: usize) -> (usize, usize, usize) {
        let [nx, _, nz] = self.config.dims;
        let x = idx % nx;
        let t = idx / nx;
        let z = t % nz;
        let y = t / nz;
        (x, y, z)
    }

    fn domain_count(&self, domains: &[u64], cell: usize) -> u32 {
        let base = cell * self.words;
        domains[base..base + self.words]
            .iter()
            .map(|w| w.count_ones())
            .sum()
    }

    /// AC-3 propagation: every queued cell's shrunk domain filters its six neighbours.
    fn propagate(&self, domains: &mut [u64], queue: &mut VecDeque<usize>) -> bool {
        let [nx, ny, nz] = self.config.dims;
        let nv = self.variants.len();
        let words = self.words;
        let mut allowed = vec![0u64; words];
        while let Some(cell) = queue.pop_front() {
            let (x, y, z) = self.coords(cell);
            let base = cell * words;
            for di in 0..6 {
                let (dx, dy, dz) = Dir3D::from_index(di).delta();
                let nx_i = x as i32 + dx;
                let ny_i = y as i32 + dy;
                let nz_i = z as i32 + dz;
                if nx_i < 0
                    || ny_i < 0
                    || nz_i < 0
                    || nx_i as usize >= nx
                    || ny_i as usize >= ny
                    || nz_i as usize >= nz
                {
                    continue;
                }
                let ncell = self.cell_index(nx_i as usize, ny_i as usize, nz_i as usize);
                for a in allowed.iter_mut() {
                    *a = 0;
                }
                for u in 0..nv {
                    if (domains[base + u / 64] >> (u % 64)) & 1 != 0 {
                        let mask = &self.compat[di][u];
                        for w in 0..words {
                            allowed[w] |= mask[w];
                        }
                    }
                }
                let nbase = ncell * words;
                let mut changed = false;
                let mut empty = true;
                for w in 0..words {
                    let old = domains[nbase + w];
                    let new = old & allowed[w];
                    if new != old {
                        domains[nbase + w] = new;
                        changed = true;
                    }
                    if new != 0 {
                        empty = false;
                    }
                }
                if empty {
                    return false;
                }
                if changed {
                    queue.push_back(ncell);
                }
            }
        }
        true
    }

    /// Solve the grid from the configured seed. Deterministic: identical inputs produce
    /// byte-identical solutions.
    pub fn solve(&mut self) -> Result<WfcSolution3D, WfcError> {
        let [nx, ny, nz] = self.config.dims;
        let n_cells = nx * ny * nz;
        let nv = self.variants.len();
        let words = self.words;
        if n_cells == 0 {
            return Err(WfcError::ZeroDimension);
        }

        let mut full = vec![u64::MAX; words];
        let rem = nv % 64;
        if rem != 0 {
            full[words - 1] = (1u64 << rem) - 1;
        }
        let mut domains = vec![0u64; n_cells * words];
        for cell in 0..n_cells {
            domains[cell * words..(cell + 1) * words].copy_from_slice(&full);
        }

        // Apply pins as domain restrictions.
        for (px, py, pz, allowed_ids) in &self.pins {
            let cell = self.cell_index(*px, *py, *pz);
            let mut mask = vec![0u64; words];
            for (v, vd) in self.variants.iter().enumerate() {
                if allowed_ids.contains(&vd.tile_id) {
                    mask[v / 64] |= 1u64 << (v % 64);
                }
            }
            if mask.iter().all(|&w| w == 0) {
                return Err(WfcError::EmptyDomain);
            }
            let base = cell * words;
            let mut empty = true;
            for w in 0..words {
                domains[base + w] &= mask[w];
                if domains[base + w] != 0 {
                    empty = false;
                }
            }
            if empty {
                return Err(WfcError::EmptyDomain);
            }
        }

        let mut queue: VecDeque<usize> = (0..n_cells).collect();
        if !self.propagate(&mut domains, &mut queue) {
            return Err(WfcError::NoSolution);
        }

        let mut rng = Rng::new(self.config.seed);
        let max_backtracks = self.config.max_backtracks;
        let mut backtracks = 0usize;
        let mut stack: Vec<(Vec<u64>, usize, usize)> = Vec::new();

        loop {
            // Choose the minimum-entropy undecided cell; deterministic seeded tie-breaking.
            let mut best_entropy = f64::INFINITY;
            let mut best_cells: Vec<usize> = Vec::new();
            for cell in 0..n_cells {
                let count = self.domain_count(&domains, cell);
                if count <= 1 {
                    continue;
                }
                let base = cell * words;
                let mut sum_w = 0.0f64;
                let mut sum_wlw = 0.0f64;
                for v in 0..nv {
                    if (domains[base + v / 64] >> (v % 64)) & 1 != 0 {
                        let w = self.variants[v].weight as f64;
                        sum_w += w;
                        sum_wlw += w * w.ln();
                    }
                }
                let entropy = if sum_w > 0.0 {
                    sum_w.ln() - sum_wlw / sum_w
                } else {
                    0.0
                };
                if entropy < best_entropy - 1e-9 {
                    best_entropy = entropy;
                    best_cells.clear();
                    best_cells.push(cell);
                } else if (entropy - best_entropy).abs() <= 1e-9 {
                    best_cells.push(cell);
                }
            }

            if best_cells.is_empty() {
                // Solved: every cell has exactly one variant.
                let mut cells = Vec::with_capacity(n_cells);
                for cell in 0..n_cells {
                    let base = cell * words;
                    let mut chosen = 0usize;
                    for v in 0..nv {
                        if (domains[base + v / 64] >> (v % 64)) & 1 != 0 {
                            chosen = v;
                            break;
                        }
                    }
                    let vd = &self.variants[chosen];
                    cells.push(TileVariant {
                        tile_id: vd.tile_id,
                        rot_y: vd.rot_y,
                    });
                }
                return Ok(WfcSolution3D {
                    dims: self.config.dims,
                    cells,
                });
            }

            let cell = if best_cells.len() == 1 {
                best_cells[0]
            } else {
                best_cells[rng.index(best_cells.len())]
            };

            // Weighted collapse.
            let base = cell * words;
            let mut total = 0.0f32;
            for v in 0..nv {
                if (domains[base + v / 64] >> (v % 64)) & 1 != 0 {
                    total += self.variants[v].weight;
                }
            }
            let mut pick = rng.f32() * total;
            let mut chosen = 0usize;
            for v in 0..nv {
                if (domains[base + v / 64] >> (v % 64)) & 1 != 0 {
                    chosen = v;
                    pick -= self.variants[v].weight;
                    if pick <= 0.0 {
                        break;
                    }
                }
            }

            stack.push((domains.clone(), cell, chosen));
            for w in 0..words {
                domains[base + w] = 0;
            }
            domains[base + chosen / 64] |= 1u64 << (chosen % 64);
            let mut q = VecDeque::with_capacity(16);
            q.push_back(cell);
            let mut ok = self.propagate(&mut domains, &mut q);

            // Snapshot-based backtracking on contradiction.
            while !ok {
                let mut recovered = false;
                while let Some((snap_domains, snap_cell, snap_chosen)) = stack.pop() {
                    backtracks += 1;
                    if backtracks > max_backtracks {
                        return Err(WfcError::MaxBacktracks { limit: max_backtracks });
                    }
                    domains = snap_domains;
                    let sbase = snap_cell * words;
                    domains[sbase + snap_chosen / 64] &= !(1u64 << (snap_chosen % 64));
                    if self.domain_count(&domains, snap_cell) == 0 {
                        continue;
                    }
                    let mut q2 = VecDeque::with_capacity(16);
                    q2.push_back(snap_cell);
                    if self.propagate(&mut domains, &mut q2) {
                        recovered = true;
                        break;
                    }
                }
                if !recovered {
                    return Err(WfcError::NoSolution);
                }
                ok = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two_tiles() -> Vec<WfcTileDesc> {
        // A = open/air, B = stone: identical faces on both so any uniform mix is solvable.
        vec![
            WfcTileDesc {
                id: 0,
                name: "air",
                weight: 1.0,
                sockets: [SocketId(0); 6],
                allow_rotations: false,
                vertical_symmetric: true,
            },
            WfcTileDesc {
                id: 1,
                name: "stone",
                weight: 1.0,
                sockets: [SocketId(1); 6],
                allow_rotations: false,
                vertical_symmetric: true,
            },
        ]
    }

    #[test]
    fn rotation_cycle_is_consistent() {
        let s = [
            SocketId(0),
            SocketId(1),
            SocketId(2),
            SocketId(3),
            SocketId(4),
            SocketId(5),
        ];
        let r = rotate_sockets(s, RotY::Deg90);
        // +X moves to +Z; +Z moves to -X; -X moves to -Z; -Z moves to +X.
        assert_eq!(r[Dir3D::PosZ.index()], SocketId(0));
        assert_eq!(r[Dir3D::NegX.index()], SocketId(4));
        assert_eq!(r[Dir3D::NegZ.index()], SocketId(1));
        assert_eq!(r[Dir3D::PosX.index()], SocketId(5));
        // Vertical faces are untouched.
        assert_eq!(r[Dir3D::PosY.index()], SocketId(2));
        assert_eq!(r[Dir3D::NegY.index()], SocketId(3));
    }

    #[test]
    fn solves_and_matches_sockets() {
        let tiles = two_tiles();
        let cfg = WfcGridConfig {
            dims: [4, 3, 4],
            seed: 7,
            max_backtracks: 500,
        };
        let mut solver = WfcSolver3D::new(&tiles, cfg).unwrap();
        let sol = solver.solve().unwrap();
        assert_eq!(sol.cells.len(), 48);
        for y in 0..3 {
            for z in 0..4 {
                for x in 0..4 {
                    let a = sol.get(x, y, z).unwrap();
                    for (dx, dy, dz) in [(1usize, 0, 0), (0, 1, 0), (0, 0, 1)] {
                        if let Some(b) = sol.get(x + dx, y + dy, z + dz) {
                            let sa = a.sockets(&tiles).unwrap();
                            let sb = b.sockets(&tiles).unwrap();
                            let dir = if dx == 1 {
                                Dir3D::PosX
                            } else if dy == 1 {
                                Dir3D::PosY
                            } else {
                                Dir3D::PosZ
                            };
                            assert_eq!(sa[dir.index()], sb[dir.opposite().index()]);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn unsolvable_pins_return_clean_error() {
        let tiles = two_tiles();
        let cfg = WfcGridConfig {
            dims: [2, 1, 1],
            seed: 1,
            max_backtracks: 50,
        };
        let mut solver = WfcSolver3D::new(&tiles, cfg).unwrap();
        solver.pin_cell(0, 0, 0, &[0]).unwrap();
        solver.pin_cell(1, 0, 0, &[1]).unwrap();
        assert_eq!(solver.solve(), Err(WfcError::NoSolution));
    }
}
