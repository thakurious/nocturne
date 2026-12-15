# W2: simulated fluid (CPU reference solver)

Read `docs/WAVE4.md` first. `R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d`.

## Goal

A new crate `crates/kiln_fluid`: a liquid made of particles that pours, splashes, fills containers and comes to
rest. This task builds the CPU solver, its tests and its measurements. It is the reference that a GPU version
will be checked against later, so correctness and determinism matter more than speed. Drawing the fluid in the
game renderer is a later task: do not touch `kiln_render`.

## Read before writing code

1. `/data/blueprintbin/library/guides/add-water/particle-fluid-simulation/README.md` and
   `particle-fluid-simulation--matsuoka-601-webgpu-ocean.md` beside it (MLS-MPM). The second guide in that folder
   (SPH) is background only.
2. `crates/kiln_core/src/lib.rs` (`Rng`, `SIM_DT`) and `crates/kiln_physics/src/lib.rs` (how an existing
   simulation crate in this workspace is laid out and tested).

## Shared files you may add lines to

None. The crate skeleton (`crates/kiln_fluid/Cargo.toml`, `src/lib.rs`) already exists and is already listed in
`R/Cargo.toml`. Do not edit `R/Cargo.toml`.

Dependencies in `crates/kiln_fluid/Cargo.toml` are already set: `glam`, `bytemuck`, `kiln_core`, and `png` as a
dev-dependency for the example images. Add no others. Threads: `std::thread::scope` only, with the
thread count read from the environment variable `KILN_MAX_THREADS` (default 3, minimum 1).

## Method (decided; do not substitute another)

MLS-MPM (moving least squares material point method) for a weakly compressible liquid, as in the guide:

- Particles carry position, velocity, the affine velocity matrix `C` (3x3) and mass. A uniform grid of cells of
  side `h` carries mass and momentum for one step.
- Each step: (1) clear the grid; (2) particle-to-grid: scatter mass and momentum with quadratic B-spline weights
  over the 3x3x3 neighbouring nodes; (3) compute each particle's density from the grid, pressure from the Tait
  equation of state `p = stiffness * ((density / rest_density)^gamma - 1)` with `gamma = 5` and negative pressure
  clamped to zero, add the viscosity term from `C`, and scatter the resulting stress to the grid as momentum;
  (4) grid update: divide momentum by mass, add gravity, apply boundary conditions (walls of the domain and
  colliders: remove the velocity component pointing into a solid, multiply the tangential part by
  `1 - friction`); (5) grid-to-particle: gather velocity and `C`, move particles, clamp them into the domain.
- The guide uses fixed-point integers and atomic adds because it runs on a GPU. On the CPU use `f32` and make the
  scatter deterministic: either scatter on one thread, or give each thread a spatial slab of the grid with a
  two-colour scheme so no two threads write the same node. The result must not depend on the thread count
  (acceptance criterion 7).
- Time step: the caller calls `step(dt)` with `dt = 1/60`; the solver splits it into substeps so that no particle
  moves more than 0.4 cells in a substep and the sound-speed limit `sqrt(stiffness * gamma / rest_density) * dt_sub
  <= 0.4 * h` holds. The substep count is a pure function of the configuration and the current maximum speed.

## Public interface (names are fixed; add fields and methods as needed)

```rust
pub struct FluidConfig {
    pub origin: Vec3,          // world position of the grid's minimum corner
    pub cell: f32,             // h, metres (default 0.05)
    pub dims: UVec3,           // grid cells per axis
    pub gravity: Vec3,         // default (0, -9.81, 0)
    pub rest_density: f32,     // kg/m^3, default 1000
    pub stiffness: f32,        // Pa; default chosen so density stays within 3 percent of rest in the tests
    pub viscosity: f32,        // Pa*s, default 0.001 (water)
    pub friction: f32,         // 0..1 at solid boundaries, default 0.05
    pub particles_per_cell: u32, // 8 (2 per axis)
    pub seed: u64,
}
pub enum Collider {
    Box { min: Vec3, max: Vec3 },                  // solid box, fluid stays outside
    Sphere { center: Vec3, radius: f32, velocity: Vec3 },
    Plane { point: Vec3, normal: Vec3 },           // fluid stays on the normal's side
}
pub struct FluidStats { pub particles: u32, pub total_mass: f32, pub kinetic_energy: f32, pub potential_energy: f32,
                        pub max_speed: f32, pub min_density: f32, pub max_density: f32, pub substeps: u32, pub step_ms: f32 }
pub struct FluidWorld { /* ... */ }
impl FluidWorld {
    pub fn new(cfg: FluidConfig) -> Result<Self, FluidError>;
    pub fn spawn_box(&mut self, min: Vec3, max: Vec3, velocity: Vec3) -> u32;   // returns how many particles were added
    pub fn add_collider(&mut self, c: Collider) -> usize;
    pub fn set_collider(&mut self, index: usize, c: Collider);                  // moving colliders
    pub fn remove_in_box(&mut self, min: Vec3, max: Vec3) -> u32;
    pub fn step(&mut self, dt: f32);
    pub fn positions(&self) -> &[Vec3];
    pub fn velocities(&self) -> &[Vec3];
    pub fn density_grid(&self) -> (&[f32], UVec3);  // mass per cell / cell volume, for surface extraction later
    pub fn stats(&self) -> FluidStats;
    pub fn state_hash(&self) -> u64;                // hash of all particle positions and velocities (bit patterns)
}
```

Invalid configurations (zero cell size, a grid larger than 256^3 cells, non-finite numbers) return `Err`, never panic.
Particles are stored as separate arrays (positions, velocities, ...), not as an array of structs.

## Acceptance criteria (tests in `crates/kiln_fluid/tests/`, run with `nice -n 10 cargo test --release -p kiln_fluid`)

Standard test tank unless stated: 1.0 x 1.0 x 0.5 m domain, `cell` 0.025.

1. **Mass.** Total mass and particle count are exactly constant over 600 steps of a dam break.
2. **Free fall.** A 0.2 m cube of fluid with no walls nearby (large domain), 0.25 s: the centre of mass has fallen
   `0.5 * g * t^2` within 2 percent, and horizontal momentum stays below 1e-4 of `mass * g * t`.
3. **Rest.** A tank filled to 0.25 m, simulated for 5 s: afterwards `max_speed` < 0.05 m/s, the highest particle is
   within 4 percent of 0.25 m plus half a cell, and densities are within 5 percent of `rest_density` for 99
   percent of particles.
4. **Dam break.** A column 0.25 m wide (x from 0 to 0.25 m) and 0.4 m high, spanning the tank's depth, is released.
   The front is the largest x of any particle within 2 cells of the floor. Its mean speed between the moment it
   passes x = 0.35 m and the moment it passes x = 0.75 m must lie between `1.3 * sqrt(g * H)` and
   `2.1 * sqrt(g * H)` with `H = 0.4` m (that is, between 2.57 and 4.16 m/s).
5. **No energy gain.** In the closed tank, `kinetic_energy + potential_energy` never rises above its starting
   value by more than 1 percent at any step of the dam break (600 steps).
6. **Containment.** In a 600-step dam break with a `Box` and a `Sphere` collider in the flow, no particle is ever
   outside the domain, and no particle is more than half a cell inside a collider.
7. **Determinism.** `state_hash()` after 300 steps of the dam break is identical across two runs, and identical
   with `KILN_MAX_THREADS=1` and `KILN_MAX_THREADS=3` (set the thread count through a `FluidConfig` field or a
   constructor argument in the test, not by changing the process environment).
8. **Robustness.** No NaN or infinite value appears in positions or velocities in any test; a sphere collider
   moved through the fluid at 5 m/s does not make the solver blow up (`max_speed` stays below 25 m/s).
9. **Bad input.** Every invalid configuration listed above returns `Err`.

## Examples (in `crates/kiln_fluid/examples/`)

- `dam_break.rs`: runs the dam break with about 30,000 particles for 4 s and writes one PNG every 0.25 s to
  `R/captures/w4-W2/dam_break_<nn>.png` (800 x 400, side view, orthographic; each particle a small disc whose grey
  value is its speed; colliders outlined), plus `stats.json` with `FluidStats` per image.
- `pour.rs`: a stream of fluid poured from a moving source into a box-shaped container standing in the tank,
  6 s, images to `R/captures/w4-W2/pour_<nn>.png`. To add particles over time call `spawn_box` each step with a
  small box at the source.
- `bench.rs`: prints one JSON line per particle count (5,000, 20,000, 50,000, 100,000) with the mean and worst
  milliseconds per `step(1/60)` over 2 seconds of a dam break, and the substep count. Run it once, alone.

## Measurements to report

The `bench` output; the thread count used; the largest particle count that keeps `step(1/60)` under 4 ms on this
machine (the simulation's share of a 60 Hz frame). It is acceptable if that number is small: report it honestly.
It decides whether the GPU version is worth building.

## Out of scope

GPU compute, rendering in `kiln_render`, coupling with `kiln_physics` rigid bodies, foam and spray particles,
surface meshing. Do not start them.
