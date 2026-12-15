# nocturne_gameplay

Reusable gameplay feel primitives for any 3D game built on the Nocturne engine: closed-form damped springs,
angle/rotation/pose interpolation, a fly camera for inspection overrides, static geometry ray probing, and generic
3D camera rigs (third-person spring arm, orbit camera, deterministic trauma shake).

Depends only on `glam`, `nocturne_core` and `nocturne_render` — no game crates, procgen, `wgpu` or `winit`.

## Modules

- `engine/crates/nocturne_gameplay/src/spring.rs`: `step`, `omega_from_halflife`, `Spring`, `Spring3`, `smootherstep` — exact closed-form damped springs for frame-rate-independent motion.
- `engine/crates/nocturne_gameplay/src/interp.rs`: `wrap_pi`, `lerp_angle`, `rot_lerp`, `lerp_pose`, `pose_matrix`, `late_look`, `camera_rot` — generic render interpolation and camera rotation convention.
- `engine/crates/nocturne_gameplay/src/freecam.rs`: `FreeCam`, `FlyInput` — fly camera overriding the main view while the sim keeps running.
- `engine/crates/nocturne_gameplay/src/probe.rs`: `StaticProbe`, `ray_obb`, `wall_penetration` — ray vs OBB slab test, optional heightfield terrain, and five-ray weapon penetration.
- `engine/crates/nocturne_gameplay/src/camera_rig.rs`: `SpringArmCamera`, `OrbitCamera`, `CameraShake`, `SPRING_ARM_CLEARANCE` — chase, inspection and shake rigs.

## Public types and functions

| Name | Signature | When to use |
|---|---|---|
| `step` | `pub fn step(x: f32, v: f32, goal: f32, omega: f32, zeta: f32, dt: f32) -> (f32, f32)` | Exact damped spring step for a constant goal over `dt`. |
| `omega_from_halflife` | `pub fn omega_from_halflife(h: f32) -> f32` | Convert a critical-damping halflife to angular frequency. |
| `Spring` | `pub struct Spring` | Scalar spring with `update`, `update_h` and `kick`. |
| `Spring3` | `pub struct Spring3` | Three-component spring for position offsets, pivots and camera kicks. |
| `smootherstep` | `pub fn smootherstep(t: f32) -> f32` | Ease factor for keyed poses (clamped to [0, 1]). |
| `wrap_pi` | `pub fn wrap_pi(a: f32) -> f32` | Wrap an angle to (-pi, pi]. |
| `lerp_angle` | `pub fn lerp_angle(a: f32, b: f32, t: f32) -> f32` | Interpolate angles along the short way round. |
| `rot_lerp` | `pub fn rot_lerp(a: Quat, b: Quat, t: f32) -> Quat` | Slerp inside [0, 1], normalised lerp when extrapolating. |
| `lerp_pose` | `pub fn lerp_pose(p0: Vec3, p1: Vec3, r0: Quat, r1: Quat, t: f32) -> (Vec3, Quat)` | Interpolate a position and rotation pair. |
| `pose_matrix` | `pub fn pose_matrix(pos: Vec3, rot: Quat, scale: f32) -> Mat4` | Build a scale-rotation-translation matrix. |
| `late_look` | `pub fn late_look(last_tick_look: Vec2, pending: Vec2, alpha: f32) -> Vec2` | Owed mouse-look correction so the view does not lag the hand. |
| `camera_rot` | `pub fn camera_rot(yaw: f32, pitch: f32, roll: f32) -> Quat` | Camera rotation convention (looks down -Z, +Y up). |
| `FreeCam` | `pub struct FreeCam` | Fly camera built from a `Camera`; `update` moves it with `FlyInput`. |
| `FlyInput` | `pub struct FlyInput` | Axes, fast modifier and look delta for `FreeCam`. |
| `StaticProbe` | `pub struct StaticProbe` | Static OBB/heightfield ray probe; `empty`, `from_geometry`, `distance`, `penetration`. |
| `ray_obb` | `pub fn ray_obb(o: Vec3, d: Vec3, b: &Obb, max: f32) -> Option<f32>` | Ray versus oriented box slab test, returning entry distance. |
| `wall_penetration` | `pub fn wall_penetration(hit_distance: f32, length: f32) -> f32` | Weapon-wall penetration 0..1 with a 2 cm dead band. |
| `SPRING_ARM_CLEARANCE` | `pub const SPRING_ARM_CLEARANCE: f32` | Clearance in metres kept between a blocked spring arm and the wall. |
| `SpringArmCamera` | `pub struct SpringArmCamera` | Third-person/RPG/driving chase rig; `update` follows a pivot, probes walls, `camera` returns the view. |
| `OrbitCamera` | `pub struct OrbitCamera` | Inspection/strategy orbit rig with `orbit`, `pan`, `zoom` and `camera`. |
| `CameraShake` | `pub struct CameraShake` | Deterministic seeded trauma shake plus damped kick springs; `add_trauma`, `add_kick`, `update`, `apply`. |

## Tests

- `nice -n 10 cargo test --release -p nocturne_gameplay` — springs, interp, freecam, probe and camera-rig tests
  (spring arm obstruction/relaxation, orbit facing/pan/zoom clamps, deterministic trauma decay and zero-trauma identity).

## Feature limits

- `StaticProbe` tests world-space oriented boxes and an optional terrain heightfield sampled in 8 cm steps; it has no
  dynamic bodies, triangles or sphere sweeps (the five-ray ring approximates the weapon sphere).
- `SpringArmCamera` probes a single centre ray with 0.20 m clearance, not a camera volume; tight corners can clip.
- `CameraShake` is local to one camera (no propagating spatial impulses) and is deterministic from `seed` + `update(dt)`.
- `OrbitCamera` has no damping built in; ease `yaw`/`pitch`/`distance` yourself or drive it with `Spring`.
