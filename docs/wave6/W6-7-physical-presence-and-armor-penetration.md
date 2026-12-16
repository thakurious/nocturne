# W6-7: Physical Presence & Per-Part Armor Penetration

- **Workspace:** `/data/nocturne`
- **Owned files (STRICT — touch NOTHING outside this set):**
  - `crates/nocturne_gameplay/src/**` (add `presence.rs`, `armor.rs`; wire exports in `src/lib.rs`)
  - `crates/nocturne_gameplay/tests/armor_presence.rs` (new)
  - `crates/nocturne_gameplay/examples/armor_showcase.rs` (new)
  - `crates/nocturne_gameplay/README.md` (update)
- **DO NOT touch:** `Cargo.toml` (`nocturne_physics` dep & `nocturne_procgen`/`png` dev-deps are already wired), `Cargo.lock`, `docs/**`, `tools/**`, or any other crate.
- **Rules:** `0` compiler warnings, `0` `unsafe`, `0` wgpu validation errors, deterministic, `nice -n 10` on all commands, wrap EVERY GPU run with `flock /data/nocturne/target/gpu.lock nice -n 10 ...`.

---

## 1. Objective & AAA Quality Bar

Deliver two foundational AAA combat & first/third-person feel systems inside `nocturne_gameplay` that work identically across tactical shooters (*Project IGI* / *Escape from Tarkov*), medieval melee (*Elden Ring* / *Kingdom Come*), and armored vehicle/mech combat:
1. **Physical Presence (`src/presence.rs`):** Players feel physically grounded in the world — weapons never clip through walls or doorways (`WeaponObstructionSolver` smoothly retracts & cants held weapons/shields using Rapier sphere/capsule sweeps), smooth physical peeking/leaning with head clearance probing (`LeanController`), damped locomotion weight/inertia + landing compression + breathing sway (`BodyPresenceRig`), and dual-foot terrain slope / step-up IK (`FootIkSolver`).
2. **Per-Part Compound Hitboxes & Ballistic/Melee Armor Penetration (`src/armor.rs`):** Articulated data-driven multi-zone hitboxes (`HitboxRig`) with layered `ArmorPlate` materials (`RolledSteel`, `HardenedPlate`, `Chainmail`, `CeramicComposite`, `Kevlar`, `Timber`, `Flesh`, `Chitin`), true **obliquity effective thickness (`t_eff = t / cos(theta)`)**, **ricochet deflection** at shallow glancing angles (`theta > ricochet_angle`), **multi-layer pass-through with velocity/energy attenuation**, **armor durability degradation & cracking**, and rich hit telemetry (`ImpactOutcome`, `ImpactReport`) driving sparks, dents, audio, and per-part damage!

---

## 2. Architecture & Required Modules

### 2.1 `src/presence.rs` — Grounded Physical Presence & Weapon Obstruction
- `WeaponObstructionConfig` & `WeaponObstructionSolver`:
  - Probes forward from shoulder/pivot along weapon barrel length (`barrel_length_m`, `clearance_radius_m`) using `nocturne_physics::PhysicsWorld::raycast` (and multi-offset cone rays / sphere clearance) against static world geometry.
  - Smoothly computes `pullback_m: f32` (retracting weapon backward), `cant_pitch_rad: f32` and `cant_yaw_rad: f32` (tilting barrel up/aside when pressed tight against a wall or doorframe), and `obstructed: bool` (suppressing fire or forcing hip/compressed posture), smoothed with `crate::spring::Spring` so there is zero jitter!
- `LeanConfig` & `LeanController`:
  - Supports left/right tactical peek (`target_lean: -1.0..1.0`), probes laterally from chest/head against `PhysicsWorld` so the camera & head **never clip into walls**, returning `offset: Vec3`, `roll_rad: f32`, and clamped `effective_lean: f32`.
- `BodyPresenceConfig` & `BodyPresenceRig`:
  - Critically damped spring-driven physical inertia: turning lag sway (`turn_sway: Vec2`), strafe roll, stride-phase figure-8 bob, landing impact compression (`on_land(impact_speed_mps)`), recoil impulse kick + recovery (`add_recoil(kick_back, pitch_rad, yaw_rad)`), and subtle breathing cycle.
  - Outputs composed `PresencePose { eye_offset: Vec3, eye_rot: Quat, weapon_offset: Vec3, weapon_rot: Quat, weapon_obstructed: bool }`.
- `FootIkSolver`:
  - Dual-foot vertical raycasts against `PhysicsWorld` from left/right hip anchors; computes grounded foot target positions (`left_foot_y`, `right_foot_y`), ground surface normals (for ankle pitch/roll alignment), and pelvis drop offset (`pelvis_drop_y <= 0.0`) so characters stand solidly on stairs, rocks, and slopes without floating feet!

### 2.2 `src/armor.rs` — Per-Part Compound Hitboxes & Obliquity Armor Penetration
Completely generic & data-driven (works for armored knights, tactical soldiers, vehicles, or spacecraft hulls!):
- `ArmorMaterial`:
  - `name: &'static str`, `hardness_bh: f32` (Brinell/relative hardness), `density_kg_m3: f32`, `rha_multiplier: f32` (equivalence vs Rolled Homogeneous Armor), `base_ricochet_deg: f32` (onset angle from surface normal), `full_ricochet_deg: f32`, `spall_factor: f32`, `brittleness: f32` (ceramic cracks/degrades faster per hit than ductile steel!).
  - Built-in presets: `RolledSteel`, `HardenedPlate`, `Chainmail`, `CeramicComposite`, `Kevlar`, `Timber`, `Flesh`, `Chitin`.
- `ArmorLayer`:
  - `material: ArmorMaterial`, `thickness_mm: f32`, `integrity: f32` (`1.0` pristine .. `0.0` shattered/compromised).
  - Effective RHA resistance scales with `thickness_mm * material.rha_multiplier * (0.35 + 0.65 * integrity) / cos(obliquity_rad)` (clamped safely near grazing angles).
- `HitZoneShape`: `Box { half_extents: Vec3 }`, `Capsule { half_height: f32, radius: f32 }`, `Sphere { radius: f32 }`.
- `HitZone`:
  - `id: u32`, `name: &'static str`, `part_tag: u16` (game-defined enum/tag, e.g. Head/Helmet/Chest/Limb/Turret/Hull), `damage_multiplier: f32`, `local_pos: Vec3`, `local_rot: Quat`, `shape: HitZoneShape`, `layers: Vec<ArmorLayer>` (outermost → innermost, e.g. `[HardenedPlate(4mm), Chainmail(3mm), Flesh(120mm)]` or `[CeramicComposite(18mm), Kevlar(12mm)]`).
- `HitboxRig`:
  - Holds `zones: Vec<HitZone>` with live per-zone bone/world transforms (`set_zone_transform(id, pos, rot)` or `update_from_root(root_pos, root_rot)`).
  - Built-in ergonomic factory presets: `HitboxRig::armored_knight()`, `HitboxRig::tactical_operator()`, `HitboxRig::armored_vehicle_hull()` (great for testing & immediate out-of-box use!).
- `ProjectileSpec`:
  - `name`, `mass_grams: f32`, `caliber_mm: f32`, `velocity_mps: f32`, `penetration_rha_mm: f32` (reference penetration at 0° normal incidence at muzzle velocity), `damage: f32`, `damage_kind: DamageKind::{BallisticAp, BallisticFmj, BallisticHollowPoint, MeleeSlash, MeleeThrust, MeleeBlunt}`, `ricochet_resistance: f32` (AP caps bite at steeper angles than round-nose FMJ or slashing blades!).
- `resolve_impact(&mut self, origin: Vec3, dir: Vec3, max_dist: f32, proj: &ProjectileSpec, seed: u64) -> Option<ImpactReport>`:
  - Exact analytical ray intersection against every oriented `HitZoneShape` (`Box`, `Sphere`, `Capsule`) in world space; supports **multi-zone pass-through** (e.g. penetrates arm → continues with reduced velocity into chest armor!).
  - At each hit:
    - Computes exact incidence angle `obliquity_rad = acos(clamp(|dot(-dir, normal)|, 0.0, 1.0))` and effective thickness `t_eff = t / cos(obliquity_rad)`.
    - Evaluates deterministic ricochet check when `obliquity_deg > effective_ricochet_onset`: if ricocheted, returns `ImpactOutcome::Ricochet { deflected_dir, residual_velocity_mps, spark_intensity }` with mirror-deflected exit vector + minor grazing abrasion (`integrity` loss)!
    - Otherwise steps through `zone.layers` in order: calculates energy/penetration consumed per layer, degrades layer `integrity` based on hit energy & `material.brittleness`, tracks `spall_damage` (blunt/backface trauma even when stopped!), and classifies into `ImpactOutcome::{Ricochet, Stopped, PartialPenetration, FullPenetration}`.
    - Returns full `ImpactReport`: `zone_id`, `zone_name`, `hit_point`, `hit_normal`, `obliquity_deg`, `effective_thickness_mm`, `outcome`, `health_damage`, `armor_damage`, `exit_point`, `exit_dir`, `residual_velocity_mps`, `spark_intensity`, `layer_results`.

---

## 3. Acceptance Criteria

- **A1 (Unit & Integration Tests — `tests/armor_presence.rs`):**
  1. `obliquity_increases_effective_thickness_and_triggers_glancing_ricochet`: fires identical AP round at a steel chest plate at `0°`, `45°`, and `75°` obliquity; verifies `0°` penetrates cleanly (`FullPenetration`), `45°` increases `effective_thickness_mm` by `sqrt(2)` (`~1.414×`), and `75°` triggers `Ricochet` with reflected `deflected_dir` pointing away from the surface (`dot(deflected_dir, normal) > 0`).
  2. `ap_vs_fmj_vs_slash_against_layered_armor`: verifies `BallisticAp` penetrates ceramic+kevlar vest while `BallisticHollowPoint` is `Stopped` with reduced blunt trauma, and `MeleeSlash` glances off `HardenedPlate` while `MeleeThrust` / `MeleeBlunt` delivers higher armor/blunt transfer.
  3. `repeated_hits_degrade_ceramic_plate_until_penetration`: fires repeated identical shots at a `CeramicComposite` chest plate that stops shot #1; verifies `integrity` drops each hit until a subsequent shot achieves `FullPenetration`!
  4. `weapon_obstruction_retracts_and_cants_before_wall_clip`: moves a player rig with `0.85 m` rifle toward a static Rapier wall; verifies `pullback_m` increases smoothly, `weapon_obstructed` triggers before barrel penetrates the wall, and `LeanController` clamps peek cleanly against an adjacent pillar!
  5. `foot_ik_grounds_both_feet_on_stair_step`: places character straddling a `0.30 m` step in `PhysicsWorld`; verifies left & right foot heights match their respective step surfaces within `5 mm` and `pelvis_drop_y` drops cleanly.
  6. `hitbox_raycast_perf_budget`: resolves 1,000 articulated 10-zone `HitboxRig` ballistic impacts in **`< 2.0 ms`** total in `--release` (`< 2 µs` per impact).
- **A2 (AAA Visual Showcase — `examples/armor_showcase.rs`):**
  - Uses `nocturne_render` + `nocturne_procgen::texgen::materials` (`forged_iron`, `brushed_steel`, `cobblestones`, `red_clay_brick`, `timber_planks`) + `nocturne_physics` to render an outdoor stone-and-brick proving range at `1280×800` (TAA off or cleanly converged, **0 wgpu validation errors**):
    - An articulated armored figure (`HitboxRig::armored_knight()` built with sculpted beveled metallic helmet, curved angled steel cuirass breastplate, pauldrons, gauntlets, greaves, wooden shield on stand) plus a live ballistic volley of 12 projectiles hitting head/chest/pauldrons/shield at varying angles!
    - Renders crisp glowing physical tracer beams + deflected orange-gold **ricochet bounce arcs & spark bursts** on glancing hits vs bright cyan/crimson **penetration exit rays & armor dent/integrity glow** on perpendicular hits!
    - Also renders a wall-clearance demonstration bay showing two side-by-side held rifles: unobstructed aim in the open vs `WeaponObstructionSolver` physically pulled back & canted upward near a brick wall corner (zero wall clipping!).
  - Writes to `/data/nocturne-scratch/w6-7/`:
    1. `armor_penetration_overview.png` (`1280×800`) — 3/4 view of armored figure + angled steel test plate with simultaneous perpendicular penetrations (pass-through exit tracers) and shallow-angle deflected ricochet arcs + metallic spark bursts!
    2. `armor_degradation_closeup.png` (`1280×800`) — close-up of repeated impacts cracking a ceramic/steel breastplate from pristine → damaged → penetrated, showing impact craters/sparks and distinct per-part hit zones.
    3. `physical_presence_wall_pullback.png` (`1280×800`) — side/3-quarter view of the brick wall corner showing weapon obstruction pullback + canting + physical lean clearance + grounded stair-step Foot IK!
    4. `armor_demo.mp4` (`960×600`, 120 frames, 30 fps, `4.0 s`, H.264 `yuv420p`) — slow-motion orbital camera watching projectiles strike the armored figure & angled plate sequentially, bursting into sparks on glancing ricochets and punching clean exit tracers through degraded plates!
- **A3 (Hygiene & Gates):**
  - `nice -n 10 cargo test --release -p nocturne_gameplay` — ALL existing + new tests pass, **0 warnings**, **0 `unsafe`**.
  - `nice -n 10 cargo check --release --manifest-path /data/kestrel-range/Cargo.toml` passes with zero edits to Kestrel.
  - `nice -n 10 python3 -I tools/check_docs.py` and `nice -n 10 python3 -I tools/check_arch.py` exit `0`.
  - GPU showcase runs under `flock /data/nocturne/target/gpu.lock` and reports **0 wgpu validation errors**.
