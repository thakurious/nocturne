# nocturne_gameplay

Reusable gameplay feel primitives for any 3D game built on the Nocturne engine: closed-form damped springs,
angle/rotation/pose interpolation, a fly camera for inspection overrides, static geometry ray probing, generic
3D camera rigs (third-person spring arm, orbit camera, deterministic trauma shake), grounded physical presence
(weapon obstruction, tactical lean, body inertia, foot IK), per-part compound hitboxes with obliquity- and
durability-aware armor penetration, a data-driven action-RPG combat timeline/input-buffer/state machine and a
free-orbit / lock-on boss camera rig.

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
- `crates/nocturne_gameplay/src/combat.rs`: `CombatActionId`, `CombatInput`, `ActionPhase`, `CancelKind`, `CancelWindow`, `CombatActionDef`, `InputBuffer`, `BufferedInput`, `ActiveAction`, `CombatantStats`, `IncomingHit`, `HitResolution`, `CombatStepReport`, `CombatantState` — engine-generic action timeline, 200 ms FIFO input buffer that ages through hitstop, cancel windows (dodge/combo-chain/parry/move), stamina/poise/stagger/riposte state and strict-priority hit resolution (i-frames > parry > guard/guard-break > hit/stance-break).
- `crates/nocturne_gameplay/src/souls_camera.rs`: `SoulsCameraConfig`, `LockOnTarget`, `SoulsCameraRig` — third-person free-orbit / lock-on boss camera with weighted player-shoulder/boss-chest look-at, dynamic pullback scaling for giant creatures, critically-damped follow and look-at smoothing, `StaticProbe` wall clearance, directional impact micro-punch, deterministic trauma shake and FOV breathe.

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

## Milestone 1C types and functions

| Name | Signature | When to use |
|---|---|---|
| `CombatActionId` | `pub struct CombatActionId(pub u32)` | Stable action identifier; conventional ids `LIGHT_ATTACK`, `HEAVY_ATTACK`, `DODGE`, `PARRY` and `skill(index)`. |
| `CombatInput` | `pub enum CombatInput` | `LightAttack`, `HeavyAttack`, `Dodge { dir_local }`, `GuardHold`, `Parry`, `Skill(u32)` buffered press events. |
| `ActionPhase` | `pub enum ActionPhase` | `Windup`, `Active`, `Recovery`, `Finished` timeline phase. |
| `CancelKind` | `pub enum CancelKind` | `Dodge`, `ComboChain(CombatActionId)`, `Parry`, `Move` cancel types. |
| `CancelWindow` | `pub struct CancelWindow` | Kind plus inclusive `start_s..end_s` legal cancel window. |
| `CombatActionDef` | `pub struct CombatActionDef` | Pure data for player or boss actions: timings, active/iframe/parry windows, stamina/damage/poise/hitstop/trauma, reach, warp window, cancel windows and `tracking_lock_s` heading lock. |
| `BufferedInput` | `pub struct BufferedInput` | Timestamped input entry stored by `InputBuffer`. |
| `InputBuffer` | `pub struct InputBuffer` | Fixed-horizon (default 0.20 s) FIFO queue; `push`, `advance`, `prune`, `consume_matching`, `peek_matching`. |
| `ActiveAction` | `pub struct ActiveAction` | Running action id, `time_s` and `already_hit_targets` (prevents double hits). |
| `CombatantStats` | `pub struct CombatantStats` | Blueprint for HP, stamina, poise, guard cone/chip, stagger, riposte and evade-cue tuning. |
| `IncomingHit` | `pub struct IncomingHit` | Incoming blow payload: attacker id, damage, poise/stamina damage, hitstop, trauma and world `attack_dir`. |
| `HitResolution` | `pub enum HitResolution` | Priority-ordered result: `Evaded`, `Parried`, `Blocked`, `GuardBroken`, `Hit`, `StanceBroken`. |
| `CombatStepReport` | `pub struct CombatStepReport` | Per-tick phase, active windows, warp progress, allowed turn rate, regen pauses, fired input and cancel kind. |
| `CombatantState` | `pub struct CombatantState` | Live HP/stamina/poise/stagger/riposte/guard/hitstop/action state with `step`, `resolve_incoming_hit`, `register_hit_target`, `turn_toward` and `set_guard`. |
| `INPUT_BUFFER_HORIZON_S` | `pub const INPUT_BUFFER_HORIZON_S: f32` | Default 200 ms input-buffer horizon. |
| `LIGHT_HITSTOP_S` | `pub const LIGHT_HITSTOP_S: f32` | Calibrated 55 ms light-hit hitstop. |
| `HEAVY_HITSTOP_S` | `pub const HEAVY_HITSTOP_S: f32` | Calibrated 95 ms heavy-hit hitstop. |
| `PARRY_HITSTOP_S` | `pub const PARRY_HITSTOP_S: f32` | Calibrated 130 ms parry hitstop. |
| `STANCE_BREAK_HITSTOP_S` | `pub const STANCE_BREAK_HITSTOP_S: f32` | Calibrated 130 ms stance-break hitstop. |
| `PARRY_POISE_DAMAGE` | `pub const PARRY_POISE_DAMAGE: f32` | Poise damage a parry deals to the attacker. |
| `PARRY_INTERRUPT_STAGGER_S` | `pub const PARRY_INTERRUPT_STAGGER_S: f32` | Short stagger for a parried attacker whose poise survives. |
| `DEFENDER_HITSTOP_SCALE` | `pub const DEFENDER_HITSTOP_SCALE: f32` | Asymmetric defender share of incoming hitstop. |
| `BLOCK_HITSTOP_SCALE` | `pub const BLOCK_HITSTOP_SCALE: f32` | Guarded-hit hitstop scale. |
| `SoulsCameraConfig` | `pub struct SoulsCameraConfig` | FOV, distances, weighted look-at, dynamic pullback, smoothing halflives, wall clearance, punch, shake seed and FOV-breathe tuning. |
| `LockOnTarget` | `pub struct LockOnTarget` | Target `position`, standing `height_m` and horizontal `radius_m` (with `humanoid` and `giant_boss` presets). |
| `SoulsCameraRig` | `pub struct SoulsCameraRig` | Free-orbit/lock-on camera: `update`, `update_free`, `update_lock_on`, `trigger_punch`, `add_trauma`, `trigger_fov_breathe`, `trigger_fov_breathe_weight`, `camera`. |
| `FOV_BREATHE_MIN_DEG` | `pub const FOV_BREATHE_MIN_DEG: f32` | Minimum 3-degree FOV breathe on heavy events. |
| `FOV_BREATHE_MAX_DEG` | `pub const FOV_BREATHE_MAX_DEG: f32` | Maximum 6-degree FOV breathe on heavy events. |

## Tests

- `nice -n 10 cargo test --release -p nocturne_gameplay` — unit tests in each module plus integration tests in
  `crates/nocturne_gameplay/tests/armor_presence.rs` (Wave 6 armor/presence acceptance) and
  `crates/nocturne_gameplay/tests/combat_souls.rs` (Milestone 1C combat priority/cancel soak and Souls camera framing
  for a 1.85 m warrior vs a 4 m tall / 8.4 m wingspan giant boss, wall clearance, punch and FOV breathe).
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
- `CombatantState` owns the action timeline and defensive windows; callers must call `step` at least once after
  any state change before resolving a hit so the cached i-frame/parry flags are current. Inputs map to conventional
  action ids when idle; `CancelKind::ComboChain` windows allow the earliest buffered attack (or matching `Skill`) to
  chain into the window's target id. Melee reach and motion-warp windows are exposed as data for the animation/root
  layer (`warp_start_s`/`warp_end_s`, `attack_reach_m`) rather than driving transforms directly.
- `SoulsCameraRig` probes a single ray from the player pivot along the arm direction (not a camera sphere) and hard-caps
  the resolved distance in front of walls; impact micro-punch is applied after clearance and stays small (< 0.1 m).
  Lock-on ignores `look_delta` so framing always tracks the target; free orbit applies a spring-smoothed arm length.
