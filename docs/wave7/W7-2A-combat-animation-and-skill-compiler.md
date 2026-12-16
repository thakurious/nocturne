# W7-2A: AAA Combat Animation Engine, IK Suite, Inertialization & Biomechanical Skill Compiler (`nocturne_anim`)

- **Workspace:** `/data/nocturne`
- **Owned files (STRICT — touch NOTHING outside this set):**
  - `crates/nocturne_anim/src/**`
  - `crates/nocturne_anim/tests/**`
  - `crates/nocturne_anim/README.md`
- **DO NOT touch:** `Cargo.toml`, `Cargo.lock`, `docs/**`, `tools/**`, or any other crate (`crates/nocturne_anim/Cargo.toml` already lists `nocturne_core`, `nocturne_rig`, `nocturne_physics`, `glam` as dependencies).
- **Rules:** `0` compiler warnings, `0` `unsafe`, deterministic, pure Rust, `nice -n 10` on all commands.

---

## 1. Objective & AAA Quality Bar

Build `crates/nocturne_anim` — Nocturne's production **AAA runtime skeletal animation & complex combat motion engine** designed specifically so that **both humanoid warriors AND complex multi-limbed boss creatures** move with genuine *Elden Ring* / FromSoftware weight, anticipation, kinetic-chain fluidity, zero foot sliding, zero weapon-grip drift, and buttery C2-continuous transitions.

---

## 2. Architecture & Required Modules

### 2.1 `src/pose.rs` & `src/clip.rs` — Pose, Quantized Clips, Root Motion & AnimNotify
- `Pose`: `locals: Vec<Transform>` (matching `Skeleton::joints.len()`), `root_delta: Transform` (frame root-motion displacement & yaw delta), `flags`.
  - Helpers: `Pose::bind_pose(skel)`, `lerp(a, b, t)`, `blend_masked(base, overlay, mask, weight)`, `apply_additive(base, additive_delta, weight)` (exact delta against reference pose so breathing/flinch additives compose cleanly!).
- `AnimNotifyKind`:
  - `HitboxActive { id: u16, socket_start: String, socket_end: String, active: bool }`,
  - `IFrameWindow { active: bool }`,
  - `ParryWindow { active: bool }`,
  - `ComboCancelWindow { active: bool }`,
  - `FootPlant { foot: FootSide, intensity: f32 }`,
  - `BladeTrail { active: bool, intensity: f32, color: [f32; 3] }`,
  - `AudioCue { tag: String, intensity: f32 }`,
  - `CameraShake { trauma: f32 }`,
  - `HitStop { duration_s: f32 }`,
  - `DustBurst { socket: String, intensity: f32 }`.
- `AnimNotifyEvent`: `time_s: f32`, `kind: AnimNotifyKind`.
- `RootMotionTrack`: sampled pelvis/root XZ displacement + Y ballistic arc + yaw rotation; `sample_delta(t0, t1, looping) -> Transform`.
- `Clip`:
  - `name: String`, `duration_s: f32`, `looping: bool`,
  - `tracks: Vec<JointTrack>` (translation + quaternion rotation + scale keyframes with `Linear` and `CubicHermite` sampling, enforcing shortest-arc quaternion sign continuity so spins NEVER flip `360°` the wrong way!),
  - `root_motion: RootMotionTrack`,
  - `notifies: Vec<AnimNotifyEvent>`,
  - `foot_locks: Vec<FootLockInterval>` (explicit `[t_start, t_end]` ground-contact windows per foot/paw so the IK solver pins weight-bearing feet solidly with **0.0 cm foot skate**!).
  - `Clip::sample(&self, skeleton: &Skeleton, t: f32, prev_t: f32) -> (Pose, Vec<AnimNotifyEvent>)`.
  - Conversion helper `Clip::from_imported(...)` (maps `nocturne_asset` glTF clips cleanly when used by downstream code, or generic raw track constructor).

### 2.2 `src/blend.rs` — Inertialization (GDC 2018 / UE5), State Machine & 2D Blend Spaces
- **`Inertializer` (C2-Continuous Quintic Pose-Velocity Blending):**
  - Tracks current & previous frame `Pose` (`dt`) to estimate exact per-joint linear velocity `v0` and angular velocity `w0`.
  - On `trigger_transition(prev_pose, prev_prev_pose, new_pose, dt, blend_duration_s)`: computes exact position & quaternion offset `(x0, q0)` and velocity `(v0, w0)` between outgoing and incoming pose.
  - On `apply(target_pose, dt)`: decays `(x0, q0)` analytically using **Bolzano / GDC 2018 quintic inertialization polynomial** (`x(t) = A*t^5 + B*t^4 + C*t^3 + 0.5*a0*t^2 + v0*t + x0` clamped smoothly to `0` at `t1`) — guarantees **zero velocity discontinuity**, **zero limb-length shrinkage**, and crisp instant interrupts from ANY frame of ANY attack into dodge/parry/stagger!
- **`BlendSpace2D`:** Smooth barycentric / inverse-distance blending of directional locomotion clips (e.g. Idle + Walk/Strafe F/B/L/R + Sprint) by `(strafe_x, forward_z)`.
- **`BoneMask`:** Per-joint blend weight `[0.0..1.0]` with ergonomic builders (`BoneMask::upper_body(skel)`, `BoneMask::full(skel)`, `BoneMask::subtree(skel, root_joint)`).
- **`AnimStateMachine`:** Named states (`Idle`, `Locomotion`, `Skill(name)`, `Dodge`, `Parry`, `Stagger`, `Riposte`), smooth Inertialization transitions, combo-cancel queuing during `ComboCancelWindow`, and active **Hit-Stop timer** (freezes animation time for `40–65 ms` on heavy sword impact while keeping subtle micro-vibration & camera trauma!).

### 2.3 `src/ik.rs` — Analytic 2-Bone IK, Two-Handed Weapon Hilt Lock, FABRIK, Clavicle/Twist & Spring Chains
- **`solve_two_bone_ik` (Analytic Law-of-Cosines Two-Bone IK with Pole Vector & Soft Stretch Guard):**
  - Given `(root_joint, mid_joint, tip_joint)`, world `target_pos`, and `pole_hint`: solves exact upper & lower bone rotations with `0.0005 m` precision, clamping knee/elbow angle inside anatomical limits (zero hyperextension snap!).
- **`apply_two_handed_weapon_ik` (CRITICAL FOR WARRIOR GREATSWORD):**
  - Given the weapon's world transform (mounted on `hand_r_grip` socket) and the greatsword's `hilt_secondary` local offset: runs `solve_two_bone_ik` on the warrior's left arm (`upper_arm_l -> forearm_l -> hand_l`) and aligns left palm orientation so the off-hand stays **physically locked onto the greatsword hilt (`< 0.5 mm` error)** across EVERY combo, spin, overhead flip, and guard pose!
- **`apply_foot_locking` (ZERO FOOT SKATE):**
  - Tracks world-space pin positions during each `FootLockInterval`, queries `ground_height_fn(x, z)` (or `PhysicsWorld` raycast), applies pelvis drop so neither leg overstretches, solves `solve_two_bone_ik` for every planted foot/paw (supports BOTH 2-legged humanoids AND 4-legged digitigrade creatures!), and blends cleanly in/out over `0.06 s` at lift-off/touchdown!
- **`solve_fabrik` (Multi-Bone FABRIK Chain IK with Per-Joint Angular Cone Constraints):**
  - Drives creature sinuous 3-bone neck + head tracking the warrior, creature tail targeting, and warrior upper-spine lock-on aim!
- **`apply_clavicle_and_twist_postpass`:**
  - Automatically elevates `ClavicleL/R` smoothly (`up to 28°`) whenever `UpperArmL/R` raises above `65°` (eliminating armpit fold!).
  - Distributes forearm & upper-arm axial twist (`50%`) onto `ForearmTwistL/R` and `UpperArmTwistL/R` (and thigh twist onto `ThighTwistL/R`) so limbs twist organically like real anatomy!
- **`SpringBoneChain`:**
  - Verlet / critically damped angular spring solver with gravity, wind/acceleration inertia, cone angle limits, and optional capsule body-collision repulsion — drives the warrior's helmet plume and the creature's barbed tail tip / jaw recoil / wing trailing feathers!

### 2.4 `src/combat.rs` — Swept Blade-Arc Hitboxes, Trail Ribbon Builder & Mocap Retargeter
- **`SweptWeaponTracker`:** Records `(blade_base, blade_tip)` socket world positions each tick during `HitboxActive` windows, builds `N` sub-stepped swept segments between `prev` and `curr` frames (eliminating fast-swing tunneling!), and builds a smooth Catmull-Rom **`BladeTrailMesh`** (`positions, colors, uvs, indices` — ready to pass directly into `nocturne_render::TrailRibbon`!) with width taper and exponential alpha decay!
- **`retarget_clip` (`src/retarget.rs`):** Proportional skeleton-to-skeleton clip retargeter matching joints by `JointRole`, scaling root translation by pelvis height ratio, and preserving foot ground contact!

### 2.5 `src/skill_compiler.rs` — Whole-Body Biomechanical Skill Compiler & Flagship Boss-Fight Move Sets
The core authoring layer that compiles high-level **`SkillBlueprint`** descriptions into **rich, athletic, fluid, weighted `Clip`s** with full root motion, foot-lock intervals, kinetic-chain phase lag, CoM momentum, and frame-accurate `AnimNotify`s!

- **`SkillBlueprint`:**
  - `name`, `phases: Vec<SkillPhase>` (Anticipation / Windup, Active Strike, FollowThrough, Recovery — each with duration & easing curve: `EaseInCubic`, `ExplosiveQuintic`, `HeavyOvershoot`, `Linear`, `Smoothstep`),
  - `com_keyframes`: pelvis height, forward/lateral root displacement, ballistic jump arc, torso lean/pitch/roll,
  - `spine_coil_yaw_curve`: counter-rotation during windup → explosive kinetic-chain uncoil (`pelvis -> spine_01 (+25 ms) -> spine_02 (+45 ms) -> chest (+65 ms) -> shoulder (+85 ms)`!),
  - `effector_arcs`: 3D Bezier/Catmull-Rom trajectories for sword tip/hand (or creature claws, wing flare, tail whip, jaw bite!), solved into exact joint rotations via our IK + swing-twist limiters!
  - `foot_locks`, `notifies`, `two_handed_grip: bool`.
- **Built-In Flagship *Elden Ring* Warrior Skill Library (`warrior_skills::build_all(&Skeleton)`):**
  1. `guard_idle` (weighted breathing combat stance, two-handed diagonal greatsword guard)
  2. `strafe_left` / `strafe_right` / `walk_forward` / `sprint_forward` (grounded locomotion with zero foot slide)
  3. `combo_1_diagonal_cleave` (deep right hip coil → sweeping 140° heavy right-to-left diagonal cleave → heavy follow-through)
  4. `combo_2_rising_backhand` (seamless continuation from low left → explosive rising diagonal backhand sweep)
  5. `combo_3_lions_claw_flip` (coiled crouch → **airborne 360° forward somersault greatsword flip** → devastating vertical ground slam with shockwave dust & hit-stop!)
  6. `dodge_roll_forward` & `dodge_roll_side` (explosive athletic shoulder-tuck combat roll with `IFrameWindow`, springing cleanly back into guard!)
  7. `parry_deflect` (plants rear foot, swings broad greatsword across chest to deflect incoming strike with `ParryWindow`!)
  8. `riposte_lunge_thrust` (deep coiled lunge driving full-extension two-handed piercing thrust!)
  9. `hit_stagger_heavy` (knockback step + torso recoil recovery)
- **Built-In Flagship Abyssal Stag-Wyvern Boss Skill Library (`wyvern_skills::build_all(&Skeleton)`):**
  1. `prowl_idle` & `stalk_circle` (low-slung predatory 4-legged prowl with sinuous swaying neck, breathing ribcage, counter-balancing tail!)
  2. `rear_double_claw_combo` (rears back onto hind haunches, flares wings dramatically for telegraph, slams right scythe-claw down → pivots immediately into left cross-rend!)
  3. `whip_tail_spin_270` (coils torso and unleashes a high-speed 270° sweeping barbed-tail whip with progressive wave lag down `tail_01..08`!)
  4. `wing_leaping_pounce` (crouches deep, beats wings powerfully, launches 6 m forward in a ballistic airborne arc with outstretched talons → crashes into heavy 4-leg landing shockwave!)
  5. `poise_break_stagger` (violent recoil backward when parried/riposted, snapping jaw upward, folding wings defensively before recovering!)

---

## 3. Acceptance Criteria

- **A1 (Unit & Integration Tests — `tests/anim_combat_tests.rs`):**
  1. `inertialization_transition_is_c2_smooth_without_pop`: interrupts `combo_1_diagonal_cleave` mid-swing (`t = 0.35 s`) straight into `dodge_roll_forward`; samples at 60 Hz across the transition and verifies maximum per-frame joint angular step stays smooth (`< 0.35 rad/frame`, zero single-frame pop!) and converges cleanly to target pose.
  2. `two_handed_greatsword_offhand_ik_locks_within_1mm`: steps all 3 warrior combo skills + `guard_idle` + `parry_deflect` across 180 frames on `Skeleton::humanoid_warrior()`; verifies left hand (`HandL`) stays within **`< 1.0 mm`** (`0.001 m`) of the greatsword's `hilt_secondary` socket on every locked frame!
  3. `foot_locking_eliminates_foot_skate_on_humanoid_and_wyvern`: steps warrior locomotion/cleave AND wyvern prowl/claw-combo with `apply_foot_locking`; verifies planted foot horizontal drift during locked windows is **`< 5 mm`** (`0.005 m`) and vertical ground error is **`< 2 mm`**!
  4. `all_warrior_and_wyvern_skills_respect_joint_limits_and_pass_deformation_qa`: evaluates EVERY compiled warrior skill (10 clips) and EVERY compiled wyvern skill (5 clips) on `nocturne_rig::Skeleton` templates; verifies `0` NaN/Inf transforms, `0` hyperextended elbows/knees, valid `AnimNotify` windows (`HitboxActive`, `IFrameWindow`, `ParryWindow`, `BladeTrail`), and non-zero root motion on lunges/rolls/pounces!
  5. `swept_blade_tracker_and_ribbon_produce_valid_mesh`: steps `combo_1_diagonal_cleave` and verifies `SweptWeaponTracker` generates continuous swept hit segments and a consistent non-empty `BladeTrailMesh`.
  6. `runtime_perf_budget_2_heroes_full_ik_and_springs`: steps full animation evaluation (clip sampling + inertialization + 2-bone foot & weapon IK + FABRIK + clavicle/twist + spring chains + DQS bone palette generation) for **both** the 58-bone Warrior AND the 74-bone Wyvern in **`< 0.5 ms` per frame total** in `--release`!
- **A2 (Hygiene & Gates):**
  - `nice -n 10 cargo test --release -p nocturne_anim --lib --test anim_combat_tests` — all tests pass, **0 warnings**, **0 `unsafe`**.
  - `nice -n 10 python3 -I tools/check_docs.py` and `nice -n 10 python3 -I tools/check_arch.py` exit `0`.
