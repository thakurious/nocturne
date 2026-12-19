# nocturne_anim

AAA runtime skeletal animation and complex combat-motion engine for Nocturne.

Pure Rust, zero `unsafe`, deterministic, no external animation libraries. Shared
contracts come from `nocturne_core`; skeletons, sockets, swing-twist limits and
dual-quaternion skinning math come from `nocturne_rig`.

## Modules

- `src/pose.rs` — `Pose` (local TRS per joint + root-motion delta), shortest-arc
  pose lerp, `BoneMask` (`upper_body`, `subtree`, invert/multiply), and exact
  additive layering (`additive_from_reference` / `apply_additive`) so breathing
  and flinch layers compose without drift.
- `src/clip.rs` — quantized `Clip`s with linear and cubic-Hermite translation /
  rotation / scale tracks (shortest-arc quaternion continuity, including
  360-degree spins), `RootMotionTrack` (XZ displacement, ballistic Y arc, yaw
  and tumble rotation), paired `AnimNotify` windows, explicit `FootLockInterval`
  contact windows, and `Clip::from_imported` for raw glTF-style channels.
- `src/blend.rs` — GDC 2018 quintic `Inertializer` (C2-continuous pose-velocity
  decay, zero limb-length shrinkage), `BlendSpace2D` for directional locomotion,
  and `AnimStateMachine` with inertialized transitions, combo-cancel queuing,
  active hit-stop with micro-vibration and camera trauma.
- `src/ik.rs` — analytic two-bone IK (pole vector, anatomical hinge, soft
  stretch guard), two-handed greatsword off-hand hilt lock, zero-foot-skate
  locking (`apply_foot_locking` with `FootLockState`), multi-bone chain IK
  (`solve_fabrik` with per-joint angular cones), clavicle auto-elevation,
  50% axial twist distribution onto twist bones, capsule-repelling
  `SpringBoneChain`, and twist-preserving arm orientation gauge.
- `src/combat.rs` — `SweptWeaponTracker`: sub-stepped swept blade hit segments
  between frames and a Catmull-Rom `BladeTrailMesh` ribbon (positions, colors,
  UVs, indices) compatible with `nocturne_render::TrailRibbon`.
- `src/retarget.rs` — proportional skeleton-to-skeleton `retarget_clip`
  matching joints by `JointRole`, scaling root motion by pelvis-height ratio
  and preserving foot-lock windows.
- `src/skill_compiler.rs` — high-level `SkillBlueprint` (phases/easing,
  centre-of-mass keyframes, lagged spine coil yaw, 3D effector arcs, foot-lock
  schedule, notifies, two-handed grip flag) and `SkillCompiler`.
- `src/warrior_skills.rs` — built-in armored warrior library (58-bone template):
  `guard_idle`, `strafe_left`, `strafe_right`, `walk_forward`,
  `sprint_forward`, `combo_1_diagonal_cleave`, `combo_2_rising_backhand`,
  `combo_3_lions_claw_flip`, `dodge_roll_forward`, `dodge_roll_side`,
  `parry_deflect`, `riposte_lunge_thrust`, `hit_stagger_heavy`.
- `src/wyvern_skills.rs` — built-in Abyssal Stag-Wyvern library (74-bone
  winged-quadruped template): `prowl_idle`, `stalk_circle`,
  `rear_double_claw_combo`, `whip_tail_spin_270`, `wing_leaping_pounce`,
  `poise_break_stagger`.
- `src/runtime.rs` — `CharacterAnimator` full per-frame pipeline (clip sampling
  + inertialization + root motion integration + foot locking + clavicle/twist
  post-pass + FABRIK neck/tail lock-on + two-handed hilt IK + spring chains),
  and single-FK `skin_palette` DQS bone-palette generation.
- `src/graph.rs` — composable layered `AnimGraph`: single-clip / 2D blend-space /
  external Motion Matching base locomotion, masked `AnimLayer` fades, exact
  `AdditiveLayer` deltas, quintic `Inertializer` transitions, and always-run
  post-graph hooks/flags for pose warping, motion warping, full-body IK and
  two-handed weapon IK.
- `src/motion_matching.rs` — critically damped `TrajectoryPredictor`
  (`+0.2/0.4/0.6 s`), normalized `MotionFeature` + `FeatureWeights`, flat
  searchable `MotionDatabase` (auto foot tagging, trajectories, foot velocities,
  contacts, tag filters, continuation hysteresis) and runtime `MotionMatcher`.
- `src/quadruped_gait.rs` — engine-generic procedural quadruped/multi-legged
  `QuadrupedGaitSolver` and contact-locked FBIK: `GaitKind` (`Idle`, `Stalk`,
  `Walk`, `Trot`, `Gallop`, `PivotInPlace`) with configurable `GaitParams`
  (phase offsets, duty factor, step height, speed-scaled stride frequency,
  pivot yaw scaling), `LimbSpec` leg bindings, world-space stance paw locking
  (sub-2 mm slip), velocity + angular-velocity landing prediction with bell
  clearance arcs, force-driven swing triggers (max stride radius / yaw pivot),
  pelvis height + slope plane pitch/roll coupling, spine/neck S-curve turn
  bend, phase-lagged tail counterbalance and optional winged-creature wing lag.
- `src/warping.rs` — `StrideWarper` (speed-matched stride IK), `OrientationWarper`
  (lock-on strafe upper/lower counter-rotation within spine limits),
  `SlopeWarper` (terrain tilt + leg compression) and `MotionWarper` (target-
  aligned root-motion warping with strict yaw lock after `lock_rot_s`).

## Runtime pipeline

1. `Clip::sample` evaluates local joint TRS with shortest-arc interpolation and
   clamps sampled rotations to the skeleton's anatomical swing-twist limits,
   emitting frame-accurate notifies.
2. `Inertializer` decays any transition offset and velocity with the quintic
   polynomial (translation offsets only on root joints so bone lengths never
   shrink).
3. `apply_foot_locking` pins each planted foot/paw during its
   `FootLockInterval` (smooth 0.06 s pre/post ramps), queries ground height at
   the pinned XZ, drops the pelvis if a locked leg would overstretch, and solves
   two-bone IK for both humanoid feet and quadruped digitigrade paws.
4. `apply_clavicle_and_twist_postpass` elevates clavicles up to 28 degrees when
   the upper arm rises above 65 degrees and distributes 50% axial twist onto
   forearm/upper-arm/thigh twist bones.
5. `apply_two_handed_weapon_ik` reads the weapon transform from `hand_r_grip`,
   targets the greatsword's `hilt_secondary` local offset with the left arm,
   and gauge-distributes shoulder/elbow/wrist twist so the off-hand lock stays
   well below 1 mm while every joint stays inside its swing-twist limit.
6. `SpringBoneChain` layers damped secondary motion on plumes, capes, braids,
   wing ribs, manes and tail fins.
7. `skin_palette` produces the GPU-ready `DualQuat` palette from one FK pass.

## Conventions

- Right-handed, `+Y` up, `-Z` forward, metres, seconds.
- Twist axis per joint matches the rig template limits: spine/neck/legs along
  local Y, arms along local X, shins/feet/toes along local Z, jaw along X,
  tails along Z, wings along X.
- Every built-in clip authors non-zero root motion where expected (lunges,
  rolls, leap-slam flip, whip-tail 270-degree spin, 6 m wing pounce, knockback
  stagger) and paired `AnimNotify` open/close windows for hitboxes, i-frames,
  parry, combo-cancel and blade/claw trails.

## Verification

The acceptance suite lives in `crates/nocturne_anim/tests/anim_combat_tests.rs`
and covers inertialization smoothness, sub-millimetre two-handed hilt lock,
zero-skate foot locking on both skeletons, joint-limit and deformation QA for
all compiled skills, swept blade tracker/ribbon validity, and the two-hero
runtime performance budget. Unit tests live in `crates/nocturne_anim/src/unit_tests.rs`,
and the 5-second wyvern gait gym test lives in `src/quadruped_gait.rs`
(`wyvern_five_second_manoeuvre_locks_every_stance_paw_under_2mm`) plus the
motion-matching trajectory predictor step-response test. The Wave 7 Pillar 1
headless gym lives in `crates/nocturne_anim/tests/wave7_locomotion_gym.rs` and
covers (1) biped flat + 18° slope + 0.22 m stair + 180° pivot locomotion through
`AnimGraph` + `MotionMatching` + stride/orientation/slope `PoseWarping` +
foot-locking (`< 2 mm/step` stance slip) plus target-aligned `MotionWarping`
arrival; (2) `QuadrupedGaitSolver` four-paw tracking across ±0.35 m sinusoidal
hills with smooth pelvis pitch/roll adaptation; and (3) an articulated
`ActiveRagdollChain` PD-motor lateral-hit flinch and damped recovery. 22 lib
unit tests + 6 acceptance tests + 3 Wave 7 gym tests pass.

```text
nice -n 10 cargo test --release -p nocturne_anim --lib --test anim_combat_tests
```
