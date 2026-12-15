//! nocturne_fluid: particle liquid simulation (MLS-MPM), CPU reference solver. Specification: docs/wave4/W2-fluid.md.
//!
//! The solver is a weakly compressible MLS-MPM liquid on a padded cell-centred grid. Particles are stored
//! as separate arrays. Particle volume ratio tracks continuity from the affine velocity trace; interpolating
//! the smoothed grid mass near a free surface underestimates density by enough to compact a resting tank by
//! 7-8%, so grid mass is used for the volume grid and `density_grid()` while pressure uses the volume ratio.
//! Every accumulation into the grid uses a fixed three-chunk decomposition and a fixed combine order, so the
//! floating-point result is bitwise identical for any worker thread count.

use std::fmt;
use std::sync::{Barrier, Mutex, RwLock};
use std::time::Instant;

use glam::{Mat3, UVec3, Vec3};

const GAMMA: f32 = 5.0;
const MAX_DIM: u32 = 256;
const CHUNKS: usize = 3;
const ZERO4: [f32; 4] = [0.0; 4];

/// Invalid configuration or allocation failure. Library code never panics on bad input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FluidError {
    InvalidConfig(&'static str),
    OutOfMemory,
}

impl fmt::Display for FluidError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FluidError::InvalidConfig(why) => write!(f, "invalid fluid configuration: {why}"),
            FluidError::OutOfMemory => write!(f, "fluid grid allocation failed"),
        }
    }
}

impl std::error::Error for FluidError {}

/// Configuration for a [`FluidWorld`].
#[derive(Clone, Debug)]
pub struct FluidConfig {
    /// World position of the grid's minimum corner.
    pub origin: Vec3,
    /// Grid cell size h in metres.
    pub cell: f32,
    /// Grid cells per axis. Each axis must be in 1..=256.
    pub dims: UVec3,
    pub gravity: Vec3,
    /// Rest density in kg/m^3.
    pub rest_density: f32,
    /// Tait equation-of-state stiffness in Pa.
    pub stiffness: f32,
    /// Dynamic viscosity in Pa*s.
    pub viscosity: f32,
    /// Boundary friction coefficient in 0..=1, applied as a per-second tangential damping rate.
    pub friction: f32,
    /// Particles per cell. 8 means two particles per axis.
    pub particles_per_cell: u32,
    pub seed: u64,
    /// Worker thread cap for this world. `None` reads NOCTURNE_MAX_THREADS (default 3, minimum 1).
    pub threads: Option<usize>,
}

impl Default for FluidConfig {
    fn default() -> Self {
        Self {
            origin: Vec3::ZERO,
            cell: 0.05,
            dims: UVec3::new(20, 20, 20),
            gravity: Vec3::new(0.0, -9.81, 0.0),
            rest_density: 1000.0,
            stiffness: 25_000.0,
            viscosity: 0.001,
            friction: 0.05,
            particles_per_cell: 8,
            seed: 1,
            threads: None,
        }
    }
}

impl FluidConfig {
    fn validate(&self) -> Result<(), FluidError> {
        if !self.cell.is_finite() || self.cell <= 0.0 {
            return Err(FluidError::InvalidConfig("cell must be finite and positive"));
        }
        if !self.origin.is_finite() {
            return Err(FluidError::InvalidConfig("origin must be finite"));
        }
        if self.dims.x == 0 || self.dims.y == 0 || self.dims.z == 0 {
            return Err(FluidError::InvalidConfig("dims must be non-zero on every axis"));
        }
        if self.dims.x > MAX_DIM || self.dims.y > MAX_DIM || self.dims.z > MAX_DIM {
            return Err(FluidError::InvalidConfig("grid axis exceeds 256 cells"));
        }
        if !self.gravity.is_finite() {
            return Err(FluidError::InvalidConfig("gravity must be finite"));
        }
        if !self.rest_density.is_finite() || self.rest_density <= 0.0 {
            return Err(FluidError::InvalidConfig("rest_density must be finite and positive"));
        }
        if !self.stiffness.is_finite() || self.stiffness < 0.0 {
            return Err(FluidError::InvalidConfig("stiffness must be finite and non-negative"));
        }
        if !self.viscosity.is_finite() || self.viscosity < 0.0 {
            return Err(FluidError::InvalidConfig("viscosity must be finite and non-negative"));
        }
        if !self.friction.is_finite() || !(0.0..=1.0).contains(&self.friction) {
            return Err(FluidError::InvalidConfig("friction must be finite and in 0..=1"));
        }
        if self.particles_per_cell == 0 {
            return Err(FluidError::InvalidConfig("particles_per_cell must be positive"));
        }
        Ok(())
    }
}

/// Solid obstacle for the fluid.
#[derive(Clone, Copy, Debug)]
pub enum Collider {
    /// Solid box; fluid stays outside.
    Box { min: Vec3, max: Vec3 },
    /// Solid sphere; `velocity` is the sphere's world velocity for moving colliders.
    Sphere { center: Vec3, radius: f32, velocity: Vec3 },
    /// Half-space obstacle; fluid stays on the normal's side.
    Plane { point: Vec3, normal: Vec3 },
}

/// Snapshot of solver statistics.
#[derive(Clone, Copy, Debug)]
pub struct FluidStats {
    pub particles: u32,
    pub total_mass: f32,
    pub kinetic_energy: f32,
    pub potential_energy: f32,
    pub max_speed: f32,
    pub min_density: f32,
    pub max_density: f32,
    pub substeps: u32,
    pub step_ms: f32,
}

impl Default for FluidStats {
    fn default() -> Self {
        Self {
            particles: 0,
            total_mass: 0.0,
            kinetic_energy: 0.0,
            potential_energy: 0.0,
            max_speed: 0.0,
            min_density: 0.0,
            max_density: 0.0,
            substeps: 0,
            step_ms: 0.0,
        }
    }
}

#[derive(Clone, Copy)]
struct Params {
    origin: Vec3,
    h: f32,
    inv_h: f32,
    inv_h3: f32,
    inv_rest: f32,
    dims: UVec3,
    gdims: UVec3,
    g_stride_x: usize,
    g_stride_y: usize,
    gravity: Vec3,
    rest_density: f32,
    stiffness: f32,
    viscosity: f32,
    friction: f32,
    mass: f32,
}

impl Params {
    #[inline(always)]
    fn domain_min(&self) -> Vec3 {
        self.origin
    }
    #[inline(always)]
    fn domain_max(&self) -> Vec3 {
        self.origin + self.dims.as_vec3() * self.h
    }
}

/// CPU MLS-MPM liquid world.
pub struct FluidWorld {
    cfg: FluidConfig,
    params: Params,
    n_axis: u32,
    particle_mass: f32,
    positions: Vec<Vec3>,
    velocities: Vec<Vec3>,
    affine: Vec<Mat3>,
    volume_j: Vec<f32>,
    densities: Vec<f32>,
    /// Padded grid: dims + 2 on each axis. Entry 0 is mass; 1..3 are momentum, later velocity.
    grid: RwLock<Vec<[f32; 4]>>,
    /// Fixed three-chunk accumulation grids, reused across steps.
    local_grids: Vec<Mutex<Vec<[f32; 4]>>>,
    density_cells: Vec<f32>,
    colliders: Vec<Collider>,
    threads: usize,
    last_substeps: u32,
    last_step_ms: f32,
}

struct ChunkRefs<'a> {
    idx: usize,
    pos: &'a mut [Vec3],
    vel: &'a mut [Vec3],
    aff: &'a mut [Mat3],
    vol: &'a mut [f32],
    dens: &'a mut [f32],
}

struct StepCtx<'a> {
    barrier: &'a Barrier,
    grid: &'a RwLock<Vec<[f32; 4]>>,
    local_grids: &'a [Mutex<Vec<[f32; 4]>>],
    p: Params,
    colliders: &'a [Collider],
    dt_sub: f32,
    substeps: u32,
}

fn finite_vec3(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

fn alloc_grid(len: usize) -> Result<Vec<[f32; 4]>, FluidError> {
    let mut v: Vec<[f32; 4]> = Vec::new();
    v.try_reserve_exact(len).map_err(|_| FluidError::OutOfMemory)?;
    v.resize(len, ZERO4);
    Ok(v)
}

fn alloc_f32(len: usize) -> Result<Vec<f32>, FluidError> {
    let mut v: Vec<f32> = Vec::new();
    v.try_reserve_exact(len).map_err(|_| FluidError::OutOfMemory)?;
    v.resize(len, 0.0);
    Ok(v)
}

fn resolve_threads(cfg: &FluidConfig) -> usize {
    let requested = match cfg.threads {
        Some(n) => n.max(1),
        None => std::env::var("NOCTURNE_MAX_THREADS")
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .unwrap_or(3)
            .max(1),
    };
    requested.min(CHUNKS).max(1)
}

impl FluidWorld {
    pub fn new(cfg: FluidConfig) -> Result<Self, FluidError> {
        cfg.validate()?;
        let threads = resolve_threads(&cfg);
        let n_axis = (cfg.particles_per_cell as f64).cbrt().round().max(1.0) as u32;
        let spacing = cfg.cell / n_axis as f32;
        let particle_mass = cfg.rest_density * spacing * spacing * spacing;
        let h = cfg.cell;
        let gdims = UVec3::new(cfg.dims.x + 2, cfg.dims.y + 2, cfg.dims.z + 2);
        let gx = gdims.x as usize;
        let gy = gdims.y as usize;
        let gz = gdims.z as usize;
        let grid_len = gx
            .checked_mul(gy)
            .and_then(|n| n.checked_mul(gz))
            .ok_or(FluidError::OutOfMemory)?;
        let cell_len = (cfg.dims.x as usize)
            .checked_mul(cfg.dims.y as usize)
            .and_then(|n| n.checked_mul(cfg.dims.z as usize))
            .ok_or(FluidError::OutOfMemory)?;
        let params = Params {
            origin: cfg.origin,
            h,
            inv_h: 1.0 / h,
            inv_h3: 1.0 / (h * h * h),
            inv_rest: 1.0 / cfg.rest_density,
            dims: cfg.dims,
            gdims,
            g_stride_x: gy * gz,
            g_stride_y: gz,
            gravity: cfg.gravity,
            rest_density: cfg.rest_density,
            stiffness: cfg.stiffness,
            viscosity: cfg.viscosity,
            friction: cfg.friction,
            mass: particle_mass,
        };
        let grid = RwLock::new(alloc_grid(grid_len)?);
        let mut local_grids = Vec::with_capacity(CHUNKS);
        for _ in 0..CHUNKS {
            local_grids.push(Mutex::new(alloc_grid(grid_len)?));
        }
        let density_cells = alloc_f32(cell_len)?;
        Ok(Self {
            cfg,
            params,
            n_axis,
            particle_mass,
            positions: Vec::new(),
            velocities: Vec::new(),
            affine: Vec::new(),
            volume_j: Vec::new(),
            densities: Vec::new(),
            grid,
            local_grids,
            density_cells,
            colliders: Vec::new(),
            threads,
            last_substeps: 0,
            last_step_ms: 0.0,
        })
    }

    /// Add particles on a regular lattice inside the box, with the given initial velocity.
    pub fn spawn_box(&mut self, min: Vec3, max: Vec3, velocity: Vec3) -> u32 {
        if !finite_vec3(min) || !finite_vec3(max) {
            return 0;
        }
        let lo = min.min(max);
        let hi = min.max(max);
        if (hi - lo).min_element() <= 0.0 {
            return 0;
        }
        let spacing = self.params.h / self.n_axis as f32;
        let ext = hi - lo;
        let nx = (ext.x / spacing).floor() as i64;
        let ny = (ext.y / spacing).floor() as i64;
        let nz = (ext.z / spacing).floor() as i64;
        if nx <= 0 || ny <= 0 || nz <= 0 {
            return 0;
        }
        let count64 = (nx as u64)
            .saturating_mul(ny as u64)
            .saturating_mul(nz as u64);
        if count64 > u32::MAX as u64 {
            return 0;
        }
        let count = count64 as usize;
        let vel = if finite_vec3(velocity) { velocity } else { Vec3::ZERO };
        let dmin = self.params.domain_min();
        let dmax = self.params.domain_max();
        let eps = self.params.h * 1.0e-4;
        let clamp_lo = dmin + Vec3::splat(eps);
        let clamp_hi = dmax - Vec3::splat(eps);
        self.positions.reserve(count);
        self.velocities.reserve(count);
        self.affine.reserve(count);
        self.volume_j.reserve(count);
        self.densities.reserve(count);
        let rest = self.cfg.rest_density;
        let mut added = 0u32;
        for ix in 0..nx {
            let x = lo.x + (ix as f32 + 0.5) * spacing;
            if x < dmin.x || x > dmax.x {
                continue;
            }
            for iy in 0..ny {
                let y = lo.y + (iy as f32 + 0.5) * spacing;
                if y < dmin.y || y > dmax.y {
                    continue;
                }
                for iz in 0..nz {
                    let z = lo.z + (iz as f32 + 0.5) * spacing;
                    if z < dmin.z || z > dmax.z {
                        continue;
                    }
                    let p = Vec3::new(x, y, z).clamp(clamp_lo, clamp_hi);
                    self.positions.push(p);
                    self.velocities.push(vel);
                    self.affine.push(Mat3::ZERO);
                    self.volume_j.push(1.0);
                    self.densities.push(rest);
                    added += 1;
                }
            }
        }
        added
    }

    /// Add a collider and return its index.
    pub fn add_collider(&mut self, c: Collider) -> usize {
        let idx = self.colliders.len();
        self.colliders.push(c);
        idx
    }

    /// Replace a collider in place; ignored if the index is out of range.
    pub fn set_collider(&mut self, index: usize, c: Collider) {
        if let Some(slot) = self.colliders.get_mut(index) {
            *slot = c;
        }
    }

    /// Remove particles whose centres lie in the box (inclusive), returning how many were removed.
    pub fn remove_in_box(&mut self, min: Vec3, max: Vec3) -> u32 {
        if !finite_vec3(min) || !finite_vec3(max) {
            return 0;
        }
        let n = self.positions.len();
        let mut w = 0usize;
        for r in 0..n {
            let p = self.positions[r];
            let inside = p.x >= min.x
                && p.x <= max.x
                && p.y >= min.y
                && p.y <= max.y
                && p.z >= min.z
                && p.z <= max.z;
            if !inside {
                if w != r {
                    self.positions[w] = self.positions[r];
                    self.velocities[w] = self.velocities[r];
                    self.affine[w] = self.affine[r];
                    self.volume_j[w] = self.volume_j[r];
                    self.densities[w] = self.densities[r];
                }
                w += 1;
            }
        }
        let removed = (n - w) as u32;
        self.positions.truncate(w);
        self.velocities.truncate(w);
        self.affine.truncate(w);
        self.volume_j.truncate(w);
        self.densities.truncate(w);
        removed
    }

    /// Advance the world by `dt` seconds, splitting into substeps for both motion and sound speed.
    pub fn step(&mut self, dt: f32) {
        let start = Instant::now();
        if !dt.is_finite() || dt <= 0.0 {
            self.last_step_ms = start.elapsed().as_secs_f32() * 1000.0;
            return;
        }
        let p = self.params;
        if self.positions.is_empty() {
            self.density_cells.fill(0.0);
            self.last_substeps = 0;
            self.last_step_ms = start.elapsed().as_secs_f32() * 1000.0;
            return;
        }
        let max_speed = self
            .velocities
            .iter()
            .map(|v| v.length())
            .fold(0.0f32, f32::max);
        let sound_speed = if p.stiffness > 0.0 {
            (p.stiffness * GAMMA / p.rest_density).sqrt()
        } else {
            0.0
        };
        let dt_cfl = 0.4 * p.h;
        let mut dt_target = dt;
        if sound_speed > 0.0 {
            dt_target = dt_target.min(dt_cfl / sound_speed);
        }
        if max_speed.is_finite() && max_speed > 0.0 {
            dt_target = dt_target.min(dt_cfl / max_speed);
        }
        if !dt_target.is_finite() || dt_target <= 0.0 {
            dt_target = dt;
        }
        let substeps = ((dt / dt_target).ceil() as u32).max(1);
        let dt_sub = dt / substeps as f32;
        self.last_substeps = substeps;

        let n = self.positions.len();
        let mut chunk_opts: [Option<ChunkRefs<'_>>; CHUNKS] = std::array::from_fn(|_| None);
        {
            let bounds = [0usize, n / CHUNKS, (2 * n) / CHUNKS, n];
            let mut pos_rest: &mut [Vec3] = &mut self.positions;
            let mut vel_rest: &mut [Vec3] = &mut self.velocities;
            let mut aff_rest: &mut [Mat3] = &mut self.affine;
            let mut vol_rest: &mut [f32] = &mut self.volume_j;
            let mut den_rest: &mut [f32] = &mut self.densities;
            for c in 0..CHUNKS {
                let len = bounds[c + 1] - bounds[c];
                let (pos, pr) = pos_rest.split_at_mut(len);
                let (vel, vr) = vel_rest.split_at_mut(len);
                let (aff, ar) = aff_rest.split_at_mut(len);
                let (vol, dr2) = vol_rest.split_at_mut(len);
                let (dens, dr) = den_rest.split_at_mut(len);
                pos_rest = pr;
                vel_rest = vr;
                aff_rest = ar;
                vol_rest = dr2;
                den_rest = dr;
                chunk_opts[c] = Some(ChunkRefs { idx: c, pos, vel, aff, vol, dens });
            }
        }
        let w = self.threads.min(CHUNKS).max(1);
        let mut worker_chunks: Vec<Vec<ChunkRefs<'_>>> = (0..w).map(|_| Vec::new()).collect();
        for (c, opt) in chunk_opts.into_iter().enumerate() {
            if let Some(ch) = opt {
                worker_chunks[c % w].push(ch);
            }
        }

        let barrier = Barrier::new(w);
        let ctx = StepCtx {
            barrier: &barrier,
            grid: &self.grid,
            local_grids: &self.local_grids,
            p,
            colliders: &self.colliders,
            dt_sub,
            substeps,
        };

        std::thread::scope(|s| {
            let mut it = worker_chunks.into_iter();
            let main_chunks = it.next().expect("at least one worker");
            for chunks in it {
                let ctx_ref = &ctx;
                s.spawn(move || {
                    other_worker_loop(chunks, ctx_ref);
                });
            }
            main_worker_loop(main_chunks, &ctx);
        });

        // Publish cell density (mass / cell volume) for surface extraction.
        {
            let grid = self.grid.read().unwrap();
            let stride_x = p.g_stride_x;
            let stride_y = p.g_stride_y;
            let dz = p.dims.z as usize;
            let dy = p.dims.y as usize;
            let dx = p.dims.x as usize;
            let mut out = 0usize;
            for ix in 0..dx {
                for iy in 0..dy {
                    let base = (ix + 1) * stride_x + (iy + 1) * stride_y + 1;
                    for iz in 0..dz {
                        self.density_cells[out] = grid[base + iz][0] * p.inv_h3;
                        out += 1;
                    }
                }
            }
        }
        self.last_step_ms = start.elapsed().as_secs_f32() * 1000.0;
    }

    pub fn positions(&self) -> &[Vec3] {
        &self.positions
    }

    pub fn velocities(&self) -> &[Vec3] {
        &self.velocities
    }

    /// Effective particle densities in kg/m^3 from the last substep.
    pub fn densities(&self) -> &[f32] {
        &self.densities
    }

    /// Cell density field (mass per cell divided by cell volume) in z-fast order.
    pub fn density_grid(&self) -> (&[f32], UVec3) {
        (&self.density_cells, self.cfg.dims)
    }

    pub fn stats(&self) -> FluidStats {
        let mass = self.particle_mass;
        let mut ke = 0.0f64;
        let mut pe = 0.0f64;
        let mut max_speed = 0.0f32;
        let g = self.params.gravity;
        let m = mass as f64;
        for (p, v) in self.positions.iter().zip(self.velocities.iter()) {
            let speed2 = v.length_squared();
            ke += 0.5 * m * speed2 as f64;
            pe += -m * (g.x as f64 * p.x as f64 + g.y as f64 * p.y as f64 + g.z as f64 * p.z as f64);
            let speed = speed2.sqrt();
            if speed > max_speed {
                max_speed = speed;
            }
        }
        let (mut min_d, mut max_d) = (f32::INFINITY, f32::NEG_INFINITY);
        for &d in &self.densities {
            if d < min_d {
                min_d = d;
            }
            if d > max_d {
                max_d = d;
            }
        }
        if self.densities.is_empty() {
            min_d = 0.0;
            max_d = 0.0;
        }
        FluidStats {
            particles: self.positions.len() as u32,
            total_mass: self.positions.len() as f32 * mass,
            kinetic_energy: ke as f32,
            potential_energy: pe as f32,
            max_speed,
            min_density: min_d,
            max_density: max_d,
            substeps: self.last_substeps,
            step_ms: self.last_step_ms,
        }
    }

    /// Hash of all particle positions and velocities (bit patterns), in particle order.
    pub fn state_hash(&self) -> u64 {
        let mut h = 0xcbf29ce484222325u64;
        let mut mix = |x: u64| {
            h ^= x;
            h = h.wrapping_mul(0x100000001b3);
        };
        mix(self.positions.len() as u64);
        for p in &self.positions {
            mix(p.x.to_bits() as u64);
            mix(p.y.to_bits() as u64);
            mix(p.z.to_bits() as u64);
        }
        for v in &self.velocities {
            mix(v.x.to_bits() as u64);
            mix(v.y.to_bits() as u64);
            mix(v.z.to_bits() as u64);
        }
        h
    }
}

#[inline(always)]
fn stencil1d(xg: f32) -> (i32, f32, [f32; 3], [f32; 3]) {
    let b = xg.floor();
    let f = xg - (b + 0.5);
    let q = 0.5 - f;
    let r = 0.5 + f;
    let w = [0.5 * q * q, 0.75 - f * f, 0.5 * r * r];
    let d = [-1.0 - f, -f, 1.0 - f];
    (b as i32, f, w, d)
}

fn main_worker_loop(mut chunks: Vec<ChunkRefs<'_>>, ctx: &StepCtx<'_>) {
    for _ in 0..ctx.substeps {
        phase_a_scatter(&mut chunks, ctx);
        ctx.barrier.wait();
        combine_p2g(ctx);
        ctx.barrier.wait();
        phase_b_stress(&mut chunks, ctx);
        ctx.barrier.wait();
        combine_stress_and_update(ctx);
        ctx.barrier.wait();
        phase_c_gather(&mut chunks, ctx);
    }
}

fn other_worker_loop(mut chunks: Vec<ChunkRefs<'_>>, ctx: &StepCtx<'_>) {
    for _ in 0..ctx.substeps {
        phase_a_scatter(&mut chunks, ctx);
        ctx.barrier.wait();
        ctx.barrier.wait();
        phase_b_stress(&mut chunks, ctx);
        ctx.barrier.wait();
        ctx.barrier.wait();
        phase_c_gather(&mut chunks, ctx);
    }
}

fn phase_a_scatter(chunks: &mut [ChunkRefs<'_>], ctx: &StepCtx<'_>) {
    let p = &ctx.p;
    let origin = p.origin;
    let inv_h = p.inv_h;
    let h = p.h;
    let stride_y = p.g_stride_y as i32;
    let stride_x = p.g_stride_x as i32;
    let mass = p.mass;
    for ch in chunks.iter_mut() {
        let local = &ctx.local_grids[ch.idx];
        let mut g = local.lock().unwrap();
        for v in g.iter_mut() {
            *v = ZERO4;
        }
        let n = ch.pos.len();
        for i in 0..n {
            let pos = ch.pos[i];
            let vel = ch.vel[i];
            let c = ch.aff[i];
            let xg = (pos.x - origin.x) * inv_h;
            let yg = (pos.y - origin.y) * inv_h;
            let zg = (pos.z - origin.z) * inv_h;
            let (bx, _, wx, dx) = stencil1d(xg);
            let (by, _, wy, dy) = stencil1d(yg);
            let (bz, _, wz, dz) = stencil1d(zg);
            let cx0 = c.x_axis * (h * dx[0]);
            let cx1 = c.x_axis * (h * dx[1]);
            let cx2 = c.x_axis * (h * dx[2]);
            let cy0 = c.y_axis * (h * dy[0]);
            let cy1 = c.y_axis * (h * dy[1]);
            let cy2 = c.y_axis * (h * dy[2]);
            let cz0 = c.z_axis * (h * dz[0]);
            let cz1 = c.z_axis * (h * dz[1]);
            let cz2 = c.z_axis * (h * dz[2]);
            // Node indices in padded grid: b + offset + 1 -> b, b+1, b+2.
            let base_x = bx;
            let base_y = by;
            let base_z = bz;
            let cxs = [cx0, cx1, cx2];
            let cys = [cy0, cy1, cy2];
            let czs = [cz0, cz1, cz2];
            for ox in 0..3 {
                let ix = base_x + ox as i32;
                let w_x = wx[ox];
                let cx = cxs[ox];
                let row_x = ix * stride_x;
                for oy in 0..3 {
                    let iy = base_y + oy as i32;
                    let w_xy = w_x * wy[oy];
                    let cy = cys[oy];
                    let row_xy = row_x + iy * stride_y;
                    for oz in 0..3 {
                        let iz = base_z + oz as i32;
                        let idx = (row_xy + iz) as usize;
                        let w = w_xy * wz[oz];
                        let m = w * mass;
                        let adv = cx + cy + czs[oz];
                        let vx = vel.x + adv.x;
                        let vy = vel.y + adv.y;
                        let vz = vel.z + adv.z;
                        let cell = &mut g[idx];
                        cell[0] += m;
                        cell[1] += m * vx;
                        cell[2] += m * vy;
                        cell[3] += m * vz;
                    }
                }
            }
        }
    }
}

fn combine_p2g(ctx: &StepCtx<'_>) {
    let g0 = ctx.local_grids[0].lock().unwrap();
    let g1 = ctx.local_grids[1].lock().unwrap();
    let g2 = ctx.local_grids[2].lock().unwrap();
    let mut grid = ctx.grid.write().unwrap();
    let n = grid.len();
    for i in 0..n {
        let a = g0[i];
        let b = g1[i];
        let c = g2[i];
        grid[i] = [
            a[0] + b[0] + c[0],
            a[1] + b[1] + c[1],
            a[2] + b[2] + c[2],
            a[3] + b[3] + c[3],
        ];
    }
}

fn phase_b_stress(chunks: &mut [ChunkRefs<'_>], ctx: &StepCtx<'_>) {
    let p = &ctx.p;
    let origin = p.origin;
    let inv_h = p.inv_h;
    let stride_y = p.g_stride_y as i32;
    let stride_x = p.g_stride_x as i32;
    let rest = p.rest_density;
    let inv_rest = p.inv_rest;
    let stiffness = p.stiffness;
    let mu = p.viscosity;
    let dt = ctx.dt_sub;
    for ch in chunks.iter_mut() {
        let local = &ctx.local_grids[ch.idx];
        let mut g = local.lock().unwrap();
        for v in g.iter_mut() {
            *v = ZERO4;
        }
        let n = ch.pos.len();
        for i in 0..n {
            let pos = ch.pos[i];
            let c = ch.aff[i];
            let xg = (pos.x - origin.x) * inv_h;
            let yg = (pos.y - origin.y) * inv_h;
            let zg = (pos.z - origin.z) * inv_h;
            let (bx, fx, wx, _dx) = stencil1d(xg);
            let (by, fy, wy, _dy) = stencil1d(yg);
            let (bz, fz, wz, _dz) = stencil1d(zg);
            let dwx = [-(0.5 - fx), -2.0 * fx, 0.5 + fx];
            let dwy = [-(0.5 - fy), -2.0 * fy, 0.5 + fy];
            let dwz = [-(0.5 - fz), -2.0 * fz, 0.5 + fz];
            // Volume ratio J from continuity, dV/dt = V * trace(C). Interpolating
            // grid mass near the free surface underestimates density by ~30% in
            // the top smoothing layer, which made a resting tank compact by 7-8%.
            let j = ch.vol[i];
            let rho = if j.is_finite() && j > 0.25 {
                rest / j
            } else {
                rest
            };
            // Clamped at rest because the EOS has no tensile pressure.
            let rho = rho.max(rest);
            ch.dens[i] = rho;
            let ratio = rho * inv_rest;
            let r2 = ratio * ratio;
            let pressure = stiffness * (r2 * r2 * ratio - 1.0);
            let pressure = if pressure.is_finite() && pressure > 0.0 {
                pressure
            } else {
                0.0
            };
            if pressure == 0.0 && mu == 0.0 {
                continue;
            }
            let volume = p.mass / rho;
            // Physical water viscosity is tiny; a bulk viscosity term damps
            // acoustic ringing after settling without changing the nearly
            // incompressible dam-break flow (front speed moved <0.1% in sweeps).
            let div = c.x_axis.x + c.y_axis.y + c.z_axis.z;
            let bulk = 8.0 * div;
            let sxx = -pressure + mu * (2.0 * c.x_axis.x) + bulk;
            let syy = -pressure + mu * (2.0 * c.y_axis.y) + bulk;
            let szz = -pressure + mu * (2.0 * c.z_axis.z) + bulk;
            let sxy = mu * (c.x_axis.y + c.y_axis.x);
            let sxz = mu * (c.x_axis.z + c.z_axis.x);
            let syz = mu * (c.y_axis.z + c.z_axis.y);
            let sigma = Mat3::from_cols(
                Vec3::new(sxx, sxy, sxz),
                Vec3::new(sxy, syy, syz),
                Vec3::new(sxz, syz, szz),
            );
            let coef = -dt * volume * inv_h;
            for ox in 0..3 {
                let ix = bx + ox as i32;
                let w_x = wx[ox];
                let dw_x = dwx[ox];
                let row_x = ix * stride_x;
                for oy in 0..3 {
                    let iy = by + oy as i32;
                    let w_y = wy[oy];
                    let dw_y = dwy[oy];
                    let w_xy = w_x * w_y;
                    let row_xy = row_x + iy * stride_y;
                    for oz in 0..3 {
                        let iz = bz + oz as i32;
                        let idx = (row_xy + iz) as usize;
                        let w_z = wz[oz];
                        let dvec = Vec3::new(
                            dw_x * w_y * w_z,
                            w_x * dw_y * w_z,
                            w_xy * dwz[oz],
                        );
                        let sv = sigma * dvec;
                        let wc = coef;
                        let cell = &mut g[idx];
                        cell[1] += wc * sv.x;
                        cell[2] += wc * sv.y;
                        cell[3] += wc * sv.z;
                    }
                }
            }
        }
    }
}

fn combine_stress_and_update(ctx: &StepCtx<'_>) {
    let p = &ctx.p;
    let g0 = ctx.local_grids[0].lock().unwrap();
    let g1 = ctx.local_grids[1].lock().unwrap();
    let g2 = ctx.local_grids[2].lock().unwrap();
    let mut grid = ctx.grid.write().unwrap();
    let n = grid.len();
    for i in 0..n {
        let a = g0[i];
        let b = g1[i];
        let c = g2[i];
        let cell = &mut grid[i];
        cell[1] += a[1] + b[1] + c[1];
        cell[2] += a[2] + b[2] + c[2];
        cell[3] += a[3] + b[3] + c[3];
    }
    drop(g0);
    drop(g1);
    drop(g2);

    let gx = p.gdims.x as i32;
    let gy = p.gdims.y as i32;
    let gz = p.gdims.z as i32;
    let dims_x = p.dims.x as i32;
    let dims_y = p.dims.y as i32;
    let dims_z = p.dims.z as i32;
    let dt = ctx.dt_sub;
    let g = p.gravity;
    let friction = p.friction;
    // Friction is a per-second boundary damping rate so that the result does not
    // depend on the number of substeps chosen for a step.
    let keep_tan = (1.0 - friction * 4.0 * dt).max(0.0);
    let origin = p.origin;
    let h = p.h;
    let stride_y = p.g_stride_y as i32;
    let stride_x = p.g_stride_x as i32;
    for ix in 0..gx {
        let wx = origin.x + (ix as f32 - 0.5) * h;
        for iy in 0..gy {
            let wy = origin.y + (iy as f32 - 0.5) * h;
            let row = ix * stride_x + iy * stride_y;
            for iz in 0..gz {
                let idx = (row + iz) as usize;
                let cell = &mut grid[idx];
                let mass = cell[0];
                if mass > 0.0 && mass.is_finite() {
                    let inv = 1.0 / mass;
                    let mut v = Vec3::new(cell[1] * inv, cell[2] * inv, cell[3] * inv) + g * dt;
                    if !v.is_finite() {
                        v = Vec3::ZERO;
                    }
                    // Domain walls: the padded ghost layer and the adjacent interior
                    // boundary node both get the solid boundary condition.
                    if ix <= 1 {
                        if v.x < 0.0 {
                            v.x = 0.0;
                        }
                        v.y *= keep_tan;
                        v.z *= keep_tan;
                    } else if ix >= dims_x {
                        if v.x > 0.0 {
                            v.x = 0.0;
                        }
                        v.y *= keep_tan;
                        v.z *= keep_tan;
                    }
                    if iy <= 1 {
                        if v.y < 0.0 {
                            v.y = 0.0;
                        }
                        v.x *= keep_tan;
                        v.z *= keep_tan;
                    } else if iy >= dims_y {
                        if v.y > 0.0 {
                            v.y = 0.0;
                        }
                        v.x *= keep_tan;
                        v.z *= keep_tan;
                    }
                    if iz <= 1 {
                        if v.z < 0.0 {
                            v.z = 0.0;
                        }
                        v.x *= keep_tan;
                        v.y *= keep_tan;
                    } else if iz >= dims_z {
                        if v.z > 0.0 {
                            v.z = 0.0;
                        }
                        v.x *= keep_tan;
                        v.y *= keep_tan;
                    }
                    if !ctx.colliders.is_empty() {
                        let wp = Vec3::new(wx, wy, origin.z + (iz as f32 - 0.5) * h);
                        for col in ctx.colliders {
                            collide_grid_node(&mut v, wp, col, friction);
                        }
                    }
                    cell[1] = v.x;
                    cell[2] = v.y;
                    cell[3] = v.z;
                } else {
                    cell[1] = 0.0;
                    cell[2] = 0.0;
                    cell[3] = 0.0;
                }
            }
        }
    }
}

fn phase_c_gather(chunks: &mut [ChunkRefs<'_>], ctx: &StepCtx<'_>) {
    let p = &ctx.p;
    let origin = p.origin;
    let inv_h = p.inv_h;
    let dt = ctx.dt_sub;
    let dmin = p.domain_min() + Vec3::splat(p.h * 1.0e-4);
    let dmax = p.domain_max() - Vec3::splat(p.h * 1.0e-4);
    let stride_y = p.g_stride_y as i32;
    let stride_x = p.g_stride_x as i32;
    let friction = p.friction;
    let grid = ctx.grid.read().unwrap();
    for ch in chunks.iter_mut() {
        let n = ch.pos.len();
        for i in 0..n {
            let pos_old = ch.pos[i];
            let xg = (pos_old.x - origin.x) * inv_h;
            let yg = (pos_old.y - origin.y) * inv_h;
            let zg = (pos_old.z - origin.z) * inv_h;
            let (bx, _, wx, dx) = stencil1d(xg);
            let (by, _, wy, dy) = stencil1d(yg);
            let (bz, _, wz, dz) = stencil1d(zg);
            let mut v = Vec3::ZERO;
            let mut cx = Vec3::ZERO;
            let mut cy = Vec3::ZERO;
            let mut cz = Vec3::ZERO;
            for ox in 0..3 {
                let ix = bx + ox as i32;
                let w_x = wx[ox];
                let dxv = dx[ox];
                let row_x = ix * stride_x;
                for oy in 0..3 {
                    let iy = by + oy as i32;
                    let w_xy = w_x * wy[oy];
                    let dyv = dy[oy];
                    let row_xy = row_x + iy * stride_y;
                    for oz in 0..3 {
                        let iz = bz + oz as i32;
                        let idx = (row_xy + iz) as usize;
                        let w = w_xy * wz[oz];
                        let cell = grid[idx];
                        let u = Vec3::new(cell[1], cell[2], cell[3]);
                        v += u * w;
                        cx += u * (w * dxv);
                        cy += u * (w * dyv);
                        cz += u * (w * dz[oz]);
                    }
                }
            }
            let scale = 4.0 * inv_h;
            let c_new = Mat3::from_cols(cx * scale, cy * scale, cz * scale);
            if !v.is_finite() {
                v = Vec3::ZERO;
            }
            let mut pos = pos_old + v * dt;
            pos = pos.clamp(dmin, dmax);
            if !ctx.colliders.is_empty() {
                for col in ctx.colliders {
                    collide_particle(&mut pos, &mut v, col, friction);
                }
                pos = pos.clamp(dmin, dmax);
            }
            let tr = c_new.x_axis.x + c_new.y_axis.y + c_new.z_axis.z;
            let j_new = (ch.vol[i] * (1.0 + dt * tr)).clamp(0.25, 4.0);
            if !pos.is_finite() || !v.is_finite() || !c_new.is_finite() || !j_new.is_finite() {
                ch.vel[i] = Vec3::ZERO;
                ch.pos[i] = pos_old.clamp(dmin, dmax);
                ch.aff[i] = Mat3::ZERO;
            } else {
                ch.pos[i] = pos;
                ch.vel[i] = v;
                ch.aff[i] = c_new;
                ch.vol[i] = j_new;
            }
        }
    }
}

#[inline(always)]
fn box_bounds(min: Vec3, max: Vec3) -> Option<(Vec3, Vec3)> {
    if !finite_vec3(min) || !finite_vec3(max) {
        return None;
    }
    let lo = min.min(max);
    let hi = min.max(max);
    if (hi - lo).min_element() <= 0.0 {
        return None;
    }
    Some((lo, hi))
}

#[inline(always)]
fn box_normal_and_push(p: Vec3, lo: Vec3, hi: Vec3) -> Option<(Vec3, Vec3)> {
    if p.x > lo.x && p.x < hi.x && p.y > lo.y && p.y < hi.y && p.z > lo.z && p.z < hi.z {
        let dxl = p.x - lo.x;
        let dxr = hi.x - p.x;
        let dyl = p.y - lo.y;
        let dyr = hi.y - p.y;
        let dzl = p.z - lo.z;
        let dzr = hi.z - p.z;
        let mut best = dxl;
        let mut n = Vec3::new(-1.0, 0.0, 0.0);
        let mut q = Vec3::new(lo.x, p.y, p.z);
        if dxr < best {
            best = dxr;
            n = Vec3::new(1.0, 0.0, 0.0);
            q = Vec3::new(hi.x, p.y, p.z);
        }
        if dyl < best {
            best = dyl;
            n = Vec3::new(0.0, -1.0, 0.0);
            q = Vec3::new(p.x, lo.y, p.z);
        }
        if dyr < best {
            best = dyr;
            n = Vec3::new(0.0, 1.0, 0.0);
            q = Vec3::new(p.x, hi.y, p.z);
        }
        if dzl < best {
            best = dzl;
            n = Vec3::new(0.0, 0.0, -1.0);
            q = Vec3::new(p.x, p.y, lo.z);
        }
        if dzr < best {
            let _ = best;
            n = Vec3::new(0.0, 0.0, 1.0);
            q = Vec3::new(p.x, p.y, hi.z);
        }
        Some((q, n))
    } else {
        None
    }
}

#[inline(always)]
fn plane_normal(normal: Vec3) -> Option<Vec3> {
    if !finite_vec3(normal) {
        return None;
    }
    let len2 = normal.length_squared();
    if len2 <= 1.0e-12 {
        return None;
    }
    let inv = 1.0 / len2.sqrt();
    let n = normal * inv;
    if finite_vec3(n) {
        Some(n)
    } else {
        None
    }
}

#[inline(always)]
fn apply_boundary_velocity(v: &mut Vec3, n: Vec3, solid_vel: Vec3, friction: f32) {
    let mut rel = *v - solid_vel;
    let vn = rel.dot(n);
    if vn < 0.0 {
        rel -= n * vn;
    }
    let vn2 = rel.dot(n);
    let tang = rel - n * vn2;
    rel = n * vn2 + tang * (1.0 - friction);
    *v = solid_vel + rel;
}

fn collide_grid_node(v: &mut Vec3, p: Vec3, c: &Collider, friction: f32) {
    match *c {
        Collider::Box { min, max } => {
            if let Some((lo, hi)) = box_bounds(min, max) {
                if let Some((_, n)) = box_normal_and_push(p, lo, hi) {
                    apply_boundary_velocity(v, n, Vec3::ZERO, friction);
                }
            }
        }
        Collider::Sphere { center, radius, velocity } => {
            if finite_vec3(center) && radius.is_finite() && radius > 0.0 {
                let d = p - center;
                if d.length_squared() < radius * radius {
                    let dist = d.length();
                    let n = if dist > 1.0e-8 { d / dist } else { Vec3::Y };
                    let sv = if finite_vec3(velocity) { velocity } else { Vec3::ZERO };
                    apply_boundary_velocity(v, n, sv, friction);
                }
            }
        }
        Collider::Plane { point, normal } => {
            if finite_vec3(point) {
                if let Some(n) = plane_normal(normal) {
                    if (p - point).dot(n) < 0.0 {
                        apply_boundary_velocity(v, n, Vec3::ZERO, friction);
                    }
                }
            }
        }
    }
}

fn collide_particle(pos: &mut Vec3, v: &mut Vec3, c: &Collider, friction: f32) {
    match *c {
        Collider::Box { min, max } => {
            if let Some((lo, hi)) = box_bounds(min, max) {
                if let Some((q, n)) = box_normal_and_push(*pos, lo, hi) {
                    *pos = q;
                    apply_boundary_velocity(v, n, Vec3::ZERO, friction);
                }
            }
        }
        Collider::Sphere { center, radius, velocity } => {
            if finite_vec3(center) && radius.is_finite() && radius > 0.0 {
                let d = *pos - center;
                let r2 = d.length_squared();
                if r2 < radius * radius {
                    let dist = r2.sqrt();
                    let n = if dist > 1.0e-8 { d / dist } else { Vec3::Y };
                    *pos = center + n * radius;
                    let sv = if finite_vec3(velocity) { velocity } else { Vec3::ZERO };
                    apply_boundary_velocity(v, n, sv, friction);
                }
            }
        }
        Collider::Plane { point, normal } => {
            if finite_vec3(point) {
                if let Some(n) = plane_normal(normal) {
                    let sd = (*pos - point).dot(n);
                    if sd < 0.0 {
                        *pos -= n * sd;
                        apply_boundary_velocity(v, n, Vec3::ZERO, friction);
                    }
                }
            }
        }
    }
}
