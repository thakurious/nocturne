# nocturne_fluid

CPU reference liquid solver for Nocturne: a weakly compressible MLS-MPM particle simulation in pure Rust
with no third-party dependencies. It is a simulation/reference crate used to validate fluid behaviour and
later drive GPU fluid work; it does not depend on the renderer or any game crate. Specification and status
notes live in `docs/WAVE4.md` and `docs/wave4/W2-fluid.md`.

## Modules

- `src/lib.rs`: complete solver and public API: `FluidConfig`, `FluidWorld`, `Collider`, `FluidStats` and
  `FluidError`. Particles store positions, velocities, affine matrices and volume ratio; each step scatters
  mass/momentum into a padded cell-centred grid, evaluates pressure/stress and gathers back to particles with
  box, sphere and plane collision handling. Grid accumulation uses a fixed three-chunk decomposition with a
  fixed combine order, so results are bitwise identical regardless of worker thread count.

## Entry points

| Name | Signature | When to use |
|---|---|---|
| `FluidConfig` | `pub struct FluidConfig` | Configure grid origin/cell/dims, gravity, rest density, stiffness, viscosity, friction, particles per cell, seed and worker thread cap. |
| `FluidWorld::new` | `pub fn new(cfg: FluidConfig) -> Result<Self, FluidError>` | Allocate a deterministic liquid world; validates dimensions and finite physical parameters. |
| `FluidWorld::spawn_box` | `pub fn spawn_box(&mut self, min: Vec3, max: Vec3, velocity: Vec3) -> u32` | Add particles on a regular lattice inside an axis-aligned box and return the count added. |
| `FluidWorld::add_collider` | `pub fn add_collider(&mut self, c: Collider) -> usize` | Add a solid `Box`, moving `Sphere` or half-space `Plane` obstacle and return its index. |
| `FluidWorld::step` | `pub fn step(&mut self, dt: f32)` | Advance the simulation by one tick with CFL substeps. |
| `FluidWorld::positions` | `pub fn positions(&self) -> &[Vec3]` | Read current particle positions. |
| `FluidWorld::densities` | `pub fn densities(&self) -> &[f32]` | Read effective particle densities in kg/m^3 from the last substep. |
| `FluidWorld::density_grid` | `pub fn density_grid(&self) -> (&[f32], UVec3)` | Read the cell mass/volume density field and grid dimensions for surface extraction. |
| `FluidWorld::stats` | `pub fn stats(&self) -> FluidStats` | Snapshot particle count, mass, kinetic/potential energy, speed range, density range and step timing. |
| `FluidWorld::state_hash` | `pub fn state_hash(&self) -> u64` | Deterministic hash of all particle positions/velocities for regression and determinism checks. |
| `Collider` | `pub enum Collider` | Solid obstacle vocabulary: `Box { min, max }`, `Sphere { center, radius, velocity }`, `Plane { point, normal }`. |
| `FluidStats` | `pub struct FluidStats` | Solver statistics snapshot returned by `FluidWorld::stats`. |
| `FluidError` | `pub enum FluidError` | Structured configuration/allocation error; library code never panics on bad input. |

## Tests and examples

- `nice -n 10 cargo test --release -p nocturne_fluid` — 9 acceptance tests in `crates/nocturne_fluid/tests/acceptance.rs`
  cover constant mass, free fall, rest stability, dam-break front speed, no energy gain, box containment,
  thread-count determinism, a moving-sphere robustness case and bad-input validation.
- `nice -n 10 cargo run --release -p nocturne_fluid --example dam_break` (also `pour`, `bench`) renders CPU
  simulation captures or benchmark tables without a GPU; see `crates/nocturne_fluid/examples/`.

## Feature limits

- CPU reference solver only; no GPU fluid renderer or game integration yet.
- Regular cell grid limited to 256 cells per axis, with at most three parallel worker chunks.
- Colliders are boxes, spheres and planes; there is no arbitrary triangle-mesh collision.
- No surface extraction mesh, foaming/spray model, or multi-phase fluid coupling.
