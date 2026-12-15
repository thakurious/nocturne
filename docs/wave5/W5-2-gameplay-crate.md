# W5-2: Extract `nocturne_gameplay` crate + generic 3D camera rigs

Read `AGENTS.md` and `docs/WAVE5.md` first.
Workspace root `R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d` (you are running in an isolated git worktree of this repo).

## Goal

Extract the reusable gameplay feel, interpolation, free camera, and static geometry probing primitives out of `games/kestrel/crates/kestrel` into a new reusable engine crate `engine/crates/nocturne_gameplay/`, and add generic 3D camera rigs (`SpringArmCamera` for third-person / RPG / driving games, `OrbitCamera` for inspection/strategy, and `CameraShake` for trauma-based camera shake & impulse kick).

Rewire `games/kestrel/crates/kestrel` to use `nocturne_gameplay` while keeping all 96 existing `kestrel` tests passing unchanged.

## Read before writing code

- `games/kestrel/crates/kestrel/src/spring.rs`
- `games/kestrel/crates/kestrel/src/interp.rs`
- `games/kestrel/crates/kestrel/src/freecam.rs`
- `games/kestrel/crates/kestrel/src/probe.rs`
- `games/kestrel/crates/kestrel/src/camera_fx.rs` (for reference on style and conventions; do NOT break `camera_fx.rs`)
- Blueprint Bin guides (read-only reference):
  - `/data/blueprintbin/library/guides/camera/third-person-camera/`
  - `/data/blueprintbin/library/guides/camera/camera-shake/`
  - `/data/blueprintbin/library/guides/camera/free-camera-override/`

## Files you own

- NEW crate: `engine/crates/nocturne_gameplay/Cargo.toml`, `engine/crates/nocturne_gameplay/README.md`, `engine/crates/nocturne_gameplay/src/{lib,spring,interp,freecam,probe,camera_rig}.rs`
- MODIFY: `Cargo.toml` (add `"engine/crates/nocturne_gameplay"` to `[workspace].members` and `nocturne_gameplay = { path = "engine/crates/nocturne_gameplay" }` to `[workspace.dependencies]`)
- MODIFY: `games/kestrel/crates/kestrel/Cargo.toml` (add `nocturne_gameplay = { workspace = true }`)
- MODIFY: `games/kestrel/crates/kestrel/src/spring.rs`, `freecam.rs`, `interp.rs`, `probe.rs` (delegate/re-export from `nocturne_gameplay`, keeping only the Kestrel-specific `PlayerView` / `LevelDesc` glue functions in `kestrel`)
- Do NOT edit `kestrel_present`, `kestrel_sim`, `nocturne_render`, `nocturne_procgen`, or any other crate.

## What to build

1. **Create `engine/crates/nocturne_gameplay`**:
   - Dependencies: `glam = { workspace = true }`, `nocturne_core = { workspace = true }`, `nocturne_render = { workspace = true }`. NO dependency on `kestrel*`, `nocturne_procgen`, `wgpu`, or `winit`.
   - `spring.rs`: Move closed-form damped springs (`step`, `omega_from_halflife`, `Spring`, `Spring3`, `smootherstep`) and their unit tests from `kestrel/src/spring.rs`.
   - `interp.rs`: Move the generic angle/rotation/pose helpers (`wrap_pi`, `lerp_angle`, `rot_lerp`, `lerp_pose`, `pose_matrix`, `camera_rot`, `late_look` if generic — check `kestrel/src/interp.rs` and keep `PlayerView`-specific helpers in `kestrel/src/interp.rs`!). Move generic interp unit tests into `nocturne_gameplay`.
   - `freecam.rs`: Move `FreeCam` and `FlyInput` + tests from `kestrel/src/freecam.rs`.
   - `probe.rs`: Move `ray_obb` and `StaticProbe` from `kestrel/src/probe.rs`, changing constructor to `StaticProbe::from_geometry(obbs: Vec<Obb>, heightfield: Option<Heightfield>) -> Self` (also `StaticProbe::empty()`) so it works with or without a heightfield and has zero dependency on `LevelDesc`! Keep `distance(&self, o: Vec3, d: Vec3, max: f32) -> Option<f32>` and any sphere/multi-ray probe method already in `kestrel/src/probe.rs` (check the full file first!).
   - `camera_rig.rs` (NEW — reusable 3D camera rigs for RPG, third-person, driving, inspection):
     - `SpringArmCamera`:
       - Fields: `pivot: Vec3`, `yaw: f32`, `pitch: f32`, `target_distance: f32`, `min_distance: f32`, `max_distance: f32`, `pitch_limits: (f32, f32)`, `shoulder_offset: Vec3`, `fov_deg: f32`, `follow_halflife: f32`, `arm_pull_in_halflife: f32`, `arm_relax_halflife: f32`, internal smoothed pivot (`Spring3`) and current distance (`Spring`).
       - `update(&mut self, target_pivot: Vec3, look_delta: Vec2, zoom_delta: f32, probe: Option<&StaticProbe>, dt: f32)`: clamps pitch, wraps yaw, smoothly tracks `target_pivot`, casts a probe ray from pivot toward desired camera position and pulls the arm in quickly on obstruction (with small wall clearance e.g. `0.20 m`) and relaxes out smoothly when clear!
       - `camera(&self) -> Camera`: returns a valid right-handed `nocturne_render::Camera` looking at the smoothed pivot + shoulder offset.
     - `OrbitCamera`:
       - Fields: `target: Vec3`, `yaw: f32`, `pitch: f32`, `distance: f32`, `min_distance: f32`, `max_distance: f32`, `fov_deg: f32`.
       - `orbit(&mut self, dyaw: f32, dpitch: f32)`, `pan(&mut self, right: f32, up: f32)`, `zoom(&mut self, factor: f32)`, `camera(&self) -> Camera`.
     - `CameraShake`:
       - Deterministic trauma-based camera shake (`trauma: f32` in `[0, 1]`, decay rate, max rotational angles + max translational offset, deterministic smooth trigonometric / value-noise oscillation seeded by `seed: u64` — NO wall-clock or random nondeterminism!) plus damped rotational/positional kick (`Spring3`).
       - `add_trauma(&mut self, amount: f32)`, `add_kick(&mut self, pos_impulse: Vec3, rot_impulse: Vec3)`, `update(&mut self, dt: f32)`, `apply(&self, base: Camera) -> Camera`.
   - `lib.rs`: export all modules and clean top-level re-exports.
   - `README.md`: short crate README with a checked "Public types and functions" table so `tools/check_docs.py` verifies it.

2. **Rewire `games/kestrel/crates/kestrel`**:
   - `spring.rs`: `pub use nocturne_gameplay::spring::*;`
   - `freecam.rs`: `pub use nocturne_gameplay::freecam::*;`
   - `interp.rs`: `pub use nocturne_gameplay::interp::{wrap_pi, lerp_angle, rot_lerp, lerp_pose, pose_matrix, camera_rot, ...};` plus Kestrel's `PlayerView`-specific functions (`eye`, `view_angles`, etc.).
   - `probe.rs`: thin adapter wrapping `nocturne_gameplay::probe::{StaticProbe, ray_obb}` with a helper `from_level(level: &nocturne_procgen::LevelDesc) -> StaticProbe` (or `pub use` + helper) so `kestrel` call sites stay clean and minimal.

## Acceptance criteria (all must pass)

A1. `nice -n 10 cargo test --release -p nocturne_gameplay` passes with at least 15 unit tests covering:
    - All moved `spring`, `interp`, `freecam`, `probe` tests.
    - `SpringArmCamera`: pitch clamp respected, yaw wraps cleanly, unobstructed arm stays at `target_distance`, placing an `Obb` wall between pivot and desired camera pulls the camera in front of the wall (`dist_from_pivot < wall_dist`), removing the wall relaxes smoothly back toward `target_distance`.
    - `OrbitCamera`: camera always faces `target` (`forward.dot((target - pos).normalize()) > 0.999`), zoom clamps to `[min_distance, max_distance]`, pan moves parallel to camera right/up.
    - `CameraShake`: deterministic (two identical instances with same seed and inputs produce bit-identical `Camera` pos & rot), zero trauma produces zero offset, added trauma decays to 0 over time and never produces NaN.
A2. `nice -n 10 cargo test --release -p kestrel` passes with 0 failures (all existing tests pass).
A3. `nice -n 10 cargo run --release -p kestrel -- --headless-sim --ticks 600 --bot` exits 0 with `"failures":[]`.
A4. `nice -n 10 python3 -I tools/check_docs.py` exits 0 (`check_docs: ok`).
A5. Verify `nocturne_gameplay/Cargo.toml` has ZERO `kestrel*`, `nocturne_procgen`, `wgpu`, or `winit` dependencies.

## Finishing

Commit your work cleanly on your worktree branch with a clear commit message (never push or reset). Report:
1. Commit hash and branch name.
2. Exact files created/modified.
3. Exact test counts and command outputs for A1–A5.
