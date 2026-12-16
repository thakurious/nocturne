# nocturne_gameplay

Reusable gameplay feel primitives for any 3D game built on the Nocturne engine: closed-form damped springs,
angle/rotation/pose interpolation, a fly camera for inspection overrides, static geometry ray probing, generic
3D camera rigs (third-person spring arm, orbit camera, deterministic trauma shake), grounded physical presence
(weapon obstruction, tactical lean, body inertia, foot IK) and per-part compound hitboxes with obliquity- and
durability-aware armor penetration.

Depends on `glam`, `nocturne_core`, `nocturne_physics` and `nocturne_render` — no game crates, procgen
(at runtime), `wgpu` or `winit`.

## Modules

- `crates/nocturne_gameplay/src/spring.rs`: `step`, `omega_from_halflife`, `Spring`, `Spring3`, `smootherstep` — exact closed-form damped springs for frame-rate-independent motion.
- `crates/nocturne_gameplay/src/interp.rs`: `wrap_pi`, `lerp_angle`, `rot_lerp`, `lerp_pose`, `pose_matrix`, `late_look`, `camera_rot` — generic render interpolation and camera rotation convention.
- `crates/nocturne_gameplay/src/freecam.rs`: `FreeCam`, `FlyInput` — fly camera overriding the main view while the sim keeps running.
- `crates/nocturne_gameplay/src/probe.rs`: `StaticProbe`, `ray_obb`, `wall_penetration` — ray vs OBB slab test, optional heightfield terrain, and five-ray weapon penetration.
- `crates/nocturne_gameplay/src/camera_rig.rs`: `SpringArmCamera`, `OrbitCamera`, `CameraShake`, `SPRING_ARM_CLEARANCE` — chase, inspection and shake rigs.
- `crates/nocturne_gameplay/src/presence.rs`: `WeaponObstructionConfig`, `WeaponObstructionSolver`, `WeaponObstructionState`, `LeanConfig`, `LeanController`, `BodyPresenceConfig`, `BodyPresenceRig`, `PresencePose`, `FootIkConfig`, `FootIkSolver`, `FootIkPose` — grounded physical presence against a Rapier-backed `PhysicsWorld`.
- `crates/nocturne_gameplay/src/armor.rs`: `ArmorMaterial`, `ArmorLayer`, `HitZoneShape`, `HitZone`, `HitboxRig`, `ProjectileSpec`, `DamageKind`, `ImpactOutcome`, `LayerResult`, `ImpactReport` — data-driven compound hitboxes, obliquity effective thickness, glancing ricochet, layered pass-through, durability degradation and hit telemetry.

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

## Wave 6 types and functions

| Name | Signature | When to use |
|---|---|---|
| `WeaponObstructionConfig` | `pub struct WeaponObstructionConfig` | Barrel length, clearance radius, cone rays, pullback/cant limits and spring tuning. |
| `WeaponObstructionSolver` | `pub struct WeaponObstructionSolver` | `new`/`update` probes a `PhysicsWorld` and exposes smoothed `pullback_m`, `cant_pitch_rad`, `cant_yaw_rad`, `obstructed` and `hit_distance_m`. |
| `WeaponObstructionState` | `pub struct WeaponObstructionState` | Copyable snapshot returned by `WeaponObstructionSolver::update`. |
| `LeanConfig` | `pub struct LeanConfig` | Max lateral offset/roll, chest/head probe heights, clearance radius and spring tuning. |
| `LeanController` | `pub struct LeanController` | `set_target` / `update` clamp left-right tactical lean against lateral walls and expose `effective_lean`, `offset` and `roll_rad`. |
| `BodyPresenceConfig` | `pub struct BodyPresenceConfig` | Stride bob, turn sway, strafe roll, landing dip, recoil, breathing and spring tuning. |
| `BodyPresenceRig` | `pub struct BodyPresenceRig` | `update`, `on_land`, `add_recoil`, `set_weapon_obstructed` and `pose` drive inertia, landing compression, recoil recovery and breathing. |
| `PresencePose` | `pub struct PresencePose` | Composed `eye_offset`, `eye_rot`, `weapon_offset`, `weapon_rot` and `weapon_obstructed`. |
| `FootIkConfig` | `pub struct FootIkConfig` | Stance half-width, leg length, probe lengths, pelvis drop limit and ankle alignment. |
| `FootIkSolver` | `pub struct FootIkSolver` | Dual vertical foot raycasts from hip anchors returning grounded foot heights, normals, ankle angles and non-positive `pelvis_drop_y`. |
| `FootIkPose` | `pub struct FootIkPose` | Copyable result returned by `FootIkSolver::update` and `pose`. |
| `ArmorMaterial` | `pub struct ArmorMaterial` | Hardness, density, RHA multiplier, ricochet onset/range, spall and brittleness, with eight built-in presets. |
| `ArmorLayer` | `pub struct ArmorLayer` | One armor layer (`material`, `thickness_mm`, live `integrity` `1..0`); construct with `new`. |
| `HitZoneShape` | `pub enum HitZoneShape` | Analytical `Box`, `Sphere` and `Capsule` hit shapes. |
| `HitZone` | `pub struct HitZone` | Id, name, part tag, damage multiplier, local transform, shape and ordered armor layers. |
| `HitboxRig` | `pub struct HitboxRig` | Data-driven compound hitbox rig with live world transforms, `resolve_impact` and `armored_knight`, `tactical_operator`, `armored_vehicle_hull` presets. |
| `ProjectileSpec` | `pub struct ProjectileSpec` | Mass, caliber, velocity, reference RHA penetration, damage, `DamageKind` and ricochet resistance. |
| `DamageKind` | `pub enum DamageKind` | Ballistic AP/FMJ/hollow-point and melee slash/thrust/blunt behaviour. |
| `ImpactOutcome` | `pub enum ImpactOutcome` | `Ricochet { deflected_dir, residual_velocity_mps, spark_intensity }`, `Stopped`, `PartialPenetration` or `FullPenetration`. |
| `LayerResult` | `pub struct LayerResult` | Per-layer effective thickness, RHA resistance, penetration flag, residual integrity and velocity. |
| `ImpactReport` | `pub struct ImpactReport` | Full hit telemetry: zone, point/normal, obliquity, effective thickness, outcome, health/armor damage, exit point/dir, residual velocity, spark intensity and layer results. |

## Tests

- `nice -n 10 cargo test --release -p nocturne_gameplay` — 25 existing unit tests plus 6 Wave 6 integration tests
  (`tests/armor_presence.rs`: obliquity/ricochet, AP vs hollow-point vs melee, ceramic degradation until penetration,
  weapon obstruction + lean clamp, dual-foot stair IK and the 1000-impact hitbox benchmark budget).
- `flock /data/nocturne/target/gpu.lock nice -n 10 cargo run --release -p nocturne_gameplay --example armor_showcase`
  — renders the W6-7 proving-range showcase (three 1280x800 PNGs and a 120-frame 960x600 H.264 video) into
  `/data/nocturne-scratch/w6-7/`.

## Feature limits

- `StaticProbe` tests world-space oriented boxes and an optional terrain heightfield sampled in 8 cm steps; it has no
  dynamic bodies, triangles or sphere sweeps (the five-ray ring approximates the weapon sphere).
- `SpringArmCamera` probes a single centre ray with 0.20 m clearance, not a camera volume; tight corners can clip.
- `CameraShake` is local to one camera (no propagating spatial impulses) and is deterministic from `seed` + `update(dt)`.
- `OrbitCamera` has no damping built in; ease `yaw`/`pitch`/`distance` yourself or drive it with `Spring`.
- `WeaponObstructionSolver` and `LeanController` query static geometry only (`QueryFilter::statics_only`); dynamic
  bodies do not obstruct held weapons or peeking heads. The obstruction solver uses a hard pullback safety floor so
  the muzzle cannot enter a wall, plus critically damped spring smoothing for recovery and cant.
- `FootIkSolver` grounds feet with straight vertical raycasts and solves the pelvis drop analytically; knee bending
  and leg mesh IK are left to the game (the showcase demonstrates a two-bone leg solve driven by the solver output).
  Ankle alignment is clamped to `FootIkConfig::max_ankle_angle_rad`.
- `HitboxRig` supports multi-zone pass-through and ricochets deterministically from `(origin, dir, spec, seed)`; the
  primary report fields describe the first zone contacted while `health_damage`/`armor_damage`/`zones_hit` aggregate
  the whole path. Armor degradation is persistent per layer; there is no separate fracture/shard spawner.
