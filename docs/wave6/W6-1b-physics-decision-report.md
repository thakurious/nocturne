# W6-1b Physics Decision Report — Own `nocturne_physics` vs `rapier3d`

**Date:** 16 Dec 2026  
**Spike harness:** `/data/nocturne-scratch/w6-1b-physics-spike/` (standalone crate, own `target-*` dirs; raw run outputs saved in `results/`)  
**Engines measured:** `nocturne_physics` (from-scratch engine in `/data/nocturne/crates/nocturne_physics`, 4,150 source LOC) vs `rapier3d` **0.36.1** (Apache-2.0; latest stable on crates.io, pulls `parry3d 0.31.1`, `nalgebra 0.35.0`, `glamx 0.3.1`)  
**Build configs:** `nocturne-only`, `rapier default`, `rapier enhanced-determinism`, `rapier parallel`  
**Host:** 8 vCPU / 30 GB RAM, Linux x86_64, rustc 1.98.1, pure CPU, fixed `dt = 1/60 s` (`nocturne_core::SIM_DT`). All timings are medians of 5 warm `--release` runs (runs 2–6) in the same binary; run-to-run variance on this shared host is roughly ±10–15 %.

---

## 1. Executive Recommendation

**Verdict: Option B — Adopt `rapier3d` 0.36.1 as the hidden backend behind `nocturne_physics`'s existing public API.**

The deciding factors are capability gaps, not micro-timing:

1. **Joints (S4) are a hard Wave 6 blocker.** `nocturne_physics` has **zero** joint/constraint code (`0` LOC): no spherical, revolute, limit, motor, spring, ragdoll or multibody solver. Rapier ran the full S4 rig (40 spherical joints, 10 limited revolute doors, 5 spring-dampers) in **0.049 ms/tick** with **0.006 mm** max door-hinge anchor drift, **1.48 mm** max pendulum-chain anchor drift, and **0.03 %** max pendulum energy drift, with limits respected (`[-1.502, -0.010]` rad vs `[-1.5, 0.0]` allowed). Building a warm-started 6-DOF joint solver + limits/motors/springs/ragdolls from scratch is a large, high-risk project by itself (rough estimate: ~1,200–2,000 LOC plus extensive stability tuning).
2. **Fractured debris (S3) requires real convex hulls.** Rapier built and simulated **150/150 true 12-vertex convex hulls** on a 65×65 heightfield at **0.28 ms/tick average** (well inside the 16.7 ms budget). `nocturne_physics` has only Box/Sphere/Capsule: the spike could only run a bounding-box proxy, and its `geom.rs`/`narrow.rs` contain closed-form primitive routines only — **no GJK/EPA support-mapping pipeline exists yet**. Adding GJK/EPA + generic convex manifold clipping + hull generation/inertia + compound/trimesh colliders is another ~1,400–2,300 LOC of greenfield, edge-case-heavy collision code.
3. **Rapier is faster where our engine is weakest.** On the 100-crate stack (S1) rapier is **3.8× faster in the active phase** (0.067 vs 0.253 ms), settles **2× sooner** (sleep tick 35 vs 68), and shows **0.0000 m** penetration vs our 0.0088 m. On S5 (4-wheel raycast vehicle + 200 LOS rays/tick + 200 static colliders) rapier's scene queries make the full tick **1.6× faster** (0.188 vs 0.303 ms) with near-identical vehicle trajectory (final X 7.817 m vs 7.811 m).
4. **Rapier gives production CCD, compound/trimesh shapes, joint motors/limits/multibody, and optional multithreading/parallel feature** — all things Wave 6 (destruction, vehicles, settlements, armor) needs immediately.
5. **Determinism is at least as good.** Both engines passed bit-exact same-process and cross-process SHA-256/FNV-1a checks on S1 and S5. Rapier's `enhanced-determinism` feature adds the stronger library guarantee (forced `libm`, cross-platform promise) for only ~10–15 % step cost.

**Honest counterpoints / integration risks:**
- **Compile & binary footprint is the real price.** Clean release build rises from **6.9 s → 34.6 s**; the spike binary grows **5.45 MB → 24.96 MB** (+19.5 MB, 4.6×); third-party dependencies go **7 → 47** (default), 50 (enhanced), 52 (parallel). This is acceptable for a desktop engine but should be confined behind `nocturne_physics` (games never import `rapier3d` directly).
- **S2 pile behaviour needs tuning.** Our island sleeper put the 300-body pile to sleep in 454 extra ticks (0 awake), while stock Rapier 0.36.1 still had 199 awake after 900 extra ticks and its 1,000-sleeper/50-awake field ended with 39 awake and a 0.142 m transient impact penetration (vs 0.0035 m for ours). Rapier was also ~16 % slower on the active pile (0.627 vs 0.526 ms) and ~68 % slower on the sleeping field (0.103 vs 0.061 ms). These are tunable configuration issues (sleep thresholds, contact softness/recycling, CCD) and must be regression-tested, not ignored.
- **S3 box-proxy timing is not apples-to-apples** in our favour: our 0.11 ms/tick is a cheating box proxy; Rapier's 0.28 ms/tick is real hulls. Both are far below frame budget.
- **License/process:** Rapier/parry/nalgebra are Apache-2.0 (compatible with this MIT engine, requires `THIRD_PARTY_NOTICES` attribution); repo policy says third-party crates may be adopted behind an engine interface when listed in `docs/ROADMAP.md` (as was done for `meshopt`). Add the dependency + notice during implementation.

---

## 2. Head-to-Head Benchmark Table

All scenarios fixed `dt = 1/60`, 300 ticks, identical initial layouts, identical RNG seeds, identical forced raycast-vehicle control model (`common::vehicle_wheel_impulses`). Medians of warm runs; n/a = capability absent. **Bold** = headline.

### S1 — 100-Crate Stack (10 stacks × 10 boxes, 1 m, density 500, friction 0.6, 300 ticks)

| Metric | Nocturne own | Rapier default | Rapier enhanced-det |
|---|---:|---:|---:|
| Active step avg / p95 (ms) | **0.2527** / 0.2978 | **0.0669** / 0.0618\* | 0.0796 / 0.0913 |
| Resting step avg / p95 (ms) | 0.0009 / 0.0001 | 0.0008 / 0.0009 | 0.0008 / 0.0009 |
| All-step avg (ms) | 0.0572 | **0.0083** | 0.0098 |
| Max penetration over run / final (m) | 0.0089 / 0.008788 | **0.0000 / 0.0000** | 0.0000 / 0.0000 |
| Stacks upright after 300 ticks | 10 / 10 | 10 / 10 | 10 / 10 |
| Sleep convergence tick | 68 | **35** | 35 |
| Final awake bodies | 0 | 0 | 0 |

\* Only 34 active ticks; the average includes startup/outlier cost.

### S2 — 300-Body Pile + 1,000 Sleeping / 50 Awake Field (300 ticks)

| Metric | Nocturne own | Rapier default | Rapier enhanced-det |
|---|---:|---:|---:|
| Pile active avg / p95 (ms) | **0.5255** / 0.8184 | 0.6265 / 0.9937 | 0.6720 / 1.1066 |
| Pile resting ticks inside 300 | 0 | 0 | 0 |
| Post-300 settle tail (up to 900 ticks): ticks / resting avg / final awake | **454 / 0.0005 ms / 0** | 900 / n/a / **199** | 900 / n/a / 156 |
| Pile max / final penetration (m) | 0.3119\* / **0.004663** | 0.3119\* / 0.008634 | 0.3119\* / 0.005187 |
| Sleeping field step avg / p95 (ms) | **0.0608** / 0.2028 | 0.1025 / 0.2433 | 0.1102 / 0.2290 |
| Field awake at end (of 50) | **0** | 39 | 36 |
| Field max penetration (m) | **0.0035** | 0.1424 | 0.1424 |

\* Identical 0.3119 m transient is the shared initial random spawn overlap on tick 1; final values are the meaningful steady-state numbers.

### S3 — 150 Convex Shards on Rolling 65×65 Heightfield (W6-2 readiness, 300 ticks)

| Metric | Nocturne own (Box proxy) | Rapier default (true hulls) | Rapier enhanced-det |
|---|---:|---:|---:|
| Shape support | `Shape::Box` proxy only | 150/150 `SharedShape::convex_hull` | same |
| Active avg / p95 (ms) | 0.2057 / 0.3515 | 0.4021 / 0.6965 | 0.4855 / 0.8257 |
| Resting avg (ms) | 0.0025 | 0.0 | 0.0 |
| All-step avg (ms) | 0.1143 | 0.2818 | 0.3315 |
| Max transient / final penetration (m) | 0.4146 / 0.003176 | 0.1030 / 0.003840 | 0.1030 / 0.004205 |
| Sleep convergence tick | **236** | none in 300 (17 awake, 133 asleep) | none in 300 (12 awake, 138 asleep) |
| All poses finite | true | true | true |

**Engineering estimate to match with own physics:** convex hull creation (volume/inertia) + support mapping/GJK distance + EPA penetration + SAT/edge clipping manifold + rolling/terrain contact + sleeping integration ≈ **900–1,400 LOC**, high edge-case risk; tri-mesh/compound adds ≈ **500–900 LOC**, medium-high risk.

### S4 — Articulated Joints (W6-5 / W6-7 readiness, 300 ticks)

| Metric | Nocturne own | Rapier default (`ImpulseJointSet`) | Rapier enhanced-det |
|---|---:|---:|---:|
| Spherical joints (10 chains × 4 links = 40) | **unsupported** | 40 working | 40 working |
| Revolute doors with limits (10) | **unsupported** | 10 working, limits honoured | 10 working |
| Spring-damped suspensions (5) | **unsupported** | 5 working | 5 working |
| Step avg / p95 (ms) | n/a | **0.0491 / 0.0716** | 0.0622 / 0.0823 |
| Max spherical anchor drift (mm) | n/a | 1.4767 | 1.4766 |
| Max revolute anchor drift (mm) | n/a | **0.0059** | 0.0059 |
| Pendulum energy drift final / max (%) | n/a | 0.0210 / 0.0299 | 0.0210 / 0.0299 |
| Door angle range vs limit [-1.5, 0] rad | n/a | [-1.502, -0.010] | [-1.502, -0.010] |
| Spring final / max length (rest 1.5 m) | n/a | 1.5793 / 1.7955 | 1.5793 / 1.7955 |
| NaN / non-finite steps | n/a | 0 | 0 |

**Engineering estimate for own physics:** warm-started 6-DOF constraint solver + spherical/revolute/prismatic/spring builders, limits, motors, multibody/ragdoll + sleeping interaction ≈ **1,200–2,000 LOC**, high risk and weeks of tuning. Currently **0 LOC** of joint code exists.

### S5 — Raycast Vehicle + Terrain Queries (4 wheel rays + 200 LOS rays/tick + 200 static colliders, 300 ticks)

| Metric | Nocturne own | Rapier default | Rapier enhanced-det |
|---|---:|---:|---:|
| Total tick avg / p95 (ms) | 0.3034 / 0.3499 | **0.1880 / 0.2229** | 0.2022 / 0.2536 |
| Step only avg (ms) | **0.0011** | 0.0055 | 0.0070 |
| Raycasts avg / p95 (ms) | 0.3021 / — | **0.1822** / — | 0.1949 / — |
| LOS ray hits (of 60,000) | 58,036 | 58,034 | 58,034 |
| Chassis final position (m) | (7.811, 2.217, -1.831) | (7.817, 2.221, -1.812) | same as default |
| Chassis end / min clearance (m) | 0.539 / 0.465 | 0.540 / 0.459 | 0.540 / 0.459 |
| Max speed / max angvel | 8.160 m/s / 1.016 | 8.159 m/s / 1.132 | same |
| NaN steps / stable flag | 0 / true | 0 / true | 0 / true |

The 2/60,000 LOS hit difference is from heightfield triangulation diagonal differences between Nocturne's grid and Parry's `HeightField`, not instability; the vehicle converges to within 6 mm after 300 ticks.

### Determinism (S1 and S5, two identical runs from fresh initial state)

| Engine / build | S1 same-process pair | S5 same-process pair | Cross-process (binary run twice) | S1 FNV-1a / SHA-256 | S5 FNV-1a / SHA-256 |
|---|---|---|---|---|---|
| Nocturne own | PASS | PASS | PASS | `8f52f41b358c82d3` / `b5930f39…89cc5` | `d1dc88b312da7e71` / `7a0d02dc…4e210` |
| Rapier default | PASS | PASS | PASS | `ab7584113d5141a6` / `5dbbf8fd…ed28` | `46d56bd216dadfb5` / `53bd772c…aaf35` |
| Rapier enhanced-det | PASS | PASS | PASS | `2a02b98ee3cb458f` / `edec046c…c7bb5` | `e3cb5e099fdc7ae2` / `55faac28…cf08e` |
| Rapier parallel | PASS | PASS | PASS | `ab7584113d5141a6` (same as default) | `46d56bd216dadfb5` (same as default) |

Full SHA-256 hashes and S5 LOS distance sums are in `results/*.out` and `results/hash_*`. Note: enhanced-determinism produces a **different value** from default by design (`simba/libm_force` pins transcendental math), but is internally bit-exact across runs and is the configuration that carries Rapier's cross-platform determinism promise. Nocturne has only been proven bit-exact same-binary/same-machine here.

### Multithreading (`parallel` feature, 8 vCPU host)

| Metric (Rapier) | Default | Parallel |
|---|---:|---:|
| S1 stack all-step avg (ms) | 0.0083 | 0.0204 |
| S2 sleeping field avg (ms) | 0.1025 | 0.3729 |
| S3 shard all-step avg (ms) | 0.2818 | 0.3852 |
| S4 joints step avg (ms) | 0.0491 | 0.0766 |
| S5 total tick avg (ms) | 0.1880 | 0.1788 |

For these small-to-medium scenes (≤~1,300 bodies), Rayon scheduling overhead makes `parallel` **slower**; keep it off by default and expose it only as an optional feature for large worlds.

---

## 3. Feature & Engineering Effort Matrix

| Capability | Nocturne own today | Own extension effort (estimate) | Rapier 0.36.1 today | Notes |
|---|---|---|---|---|
| Box / Sphere / Capsule | ✅ | — | ✅ | Parity verified S1/S2/S5 |
| Heightfield terrain | ✅ | — | ✅ | 2/60,000 ray-hit split difference |
| Convex hull (debris, S3) | ❌ | **~900–1,400 LOC**, high risk (GJK/EPA + generic manifold + hull mass props) | ✅ `SharedShape::convex_hull` (150/150 worked) | Hard W6-2 requirement |
| TriMesh collider | ❌ | ~500–900 LOC (with compound), medium-high risk | ✅ `SharedShape::trimesh` / Parry | Needed for terrain props/destruction |
| Compound colliders | ❌ | included above; manifold merging/solver stability tricky | ✅ `SharedShape::compound` | Character/props/vehicles |
| Spherical / Revolute / Prismatic joints | ❌ | **~1,200–2,000 LOC** with limits, motors, springs, ragdolls | ✅ `ImpulseJointSet` + `MultibodyJointSet` | Hard W6-5/W6-7 requirement |
| Joint limits / motors / springs | ❌ | included above | ✅ (verified door limits + spring-damper) | S4 measured |
| CCD | Primitive sweep only (static+terrain) | Extend to convex/compound | ✅ full CCD solver (`max_ccd_substeps`, per-body `ccd_enabled`) | Rapier richer; ours adequate for simple spheres |
| Multithreading | ❌ single-threaded | ~400–800 LOC + determinism hazards | ✅ optional `parallel` (Rayon) | Slower on small scenes, useful at scale |
| Cross-platform determinism | Same-binary only | Requires pinned math/order audit | ✅ default same-binary; `enhanced-determinism` pins `libm` for cross-platform | +3 deps, ~10–15 % cost |
| Compile time (clean release here) | **6.93 s** | grows with new modules | **34.64 s** default / 31.51 s enhanced / 43.08 s parallel | Hidden behind crate boundary |
| Third-party crates (incl. proc-macro) | **7** | stays ~7 | **47** default / 50 enhanced / 52 parallel | Rapier, Parry, nalgebra, simba, wide, rstar, … |
| Spike binary size | **5.45 MB** | grows moderately | **24.96 MB** (+19.5 MB) | Release with line tables; `librapier3d` 36.8 MB rlib, `libparry3d` 24.6 MB rlib |
| License | MIT | MIT | rapier3d / parry3d / nalgebra / simba **Apache-2.0**; glamx/ena/rstar MIT OR Apache-2.0; wide Zlib/Apache/MIT | Compatible with MIT; update THIRD_PARTY_NOTICES |

All "LOC/effort" figures above are **engineering estimates** (based on inspecting the existing 4,150-LOC codebase: `world.rs` 996, `solver.rs` 509, `narrow.rs` 501, `geom.rs` 417, `query.rs` 355, `terrain.rs` 277, `tree.rs` 322, `character.rs` 328, `shape.rs` 102, `body.rs` 168), not measured implementation time.

---

## 4. Proposed Migration / Implementation Plan (Option B: Rapier behind `nocturne_physics`)

**Compatibility contract:** `/data/kestrel-range` and `nocturne_samples` already use only `PhysicsWorld`, `BodyDesc`, `BodyHandle`, `StaticHandle`, `Shape::{Box,Sphere,Capsule}`, `CharacterController`, `CharacterState`, `ColliderRef`, `QueryFilter`, `RayHit`, `ContactEvent`, `SurfaceKind`, `Obb`, `Heightfield`, `Ray`, `nocturne_core::SIM_DT`. Keep **every existing signature and enum variant**; make all additions additive. Crucially, `Shape` currently derives `Copy` and Kestrel matches it by value — keep it `Copy` by adding **handle variants** into world-owned shape tables rather than embedding `Vec`s:

```rust
// Additive, Copy-preserving shape handles (world owns the actual vertices/tris/parts)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HullHandle(pub u32, pub u32);
pub struct TriMeshHandle(pub u32, pub u32);
pub struct CompoundHandle(pub u32, pub u32);

pub enum Shape {
    Box { half: Vec3 },
    Sphere { radius: f32 },
    Capsule { radius: f32, half_height: f32 },
    ConvexHull(HullHandle),   // new
    TriMesh(TriMeshHandle),   // new
    Compound(CompoundHandle), // new
}

impl PhysicsWorld {
    pub fn add_convex_hull(&mut self, points: &[Vec3]) -> HullHandle;
    pub fn add_trimesh(&mut self, verts: &[Vec3], tris: &[[u32; 3]]) -> TriMeshHandle;
    pub fn add_compound(&mut self, parts: &[(Vec3, Quat, Shape)]) -> CompoundHandle;
}

// Additive joints (matches existing generational handle style)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct JointHandle(pub u32, pub u32);
pub enum JointDesc {
    Spherical { body_a: BodyHandle, body_b: BodyHandle, anchor_a: Vec3, anchor_b: Vec3 },
    Revolute { body_a: BodyHandle, body_b: BodyHandle, anchor_a: Vec3, anchor_b: Vec3,
               axis: Vec3, limits: Option<(f32, f32)>, motor: Option<JointMotor> },
    Spring { body_a: BodyHandle, body_b: BodyHandle, anchor_a: Vec3, anchor_b: Vec3,
             rest_length: f32, stiffness: f32, damping: f32 },
}
pub struct JointMotor { pub target_vel: f32, pub target_pos: Option<f32>, pub stiffness: f32, pub damping: f32, pub max_force: f32 }
impl PhysicsWorld {
    pub fn add_joint(&mut self, desc: JointDesc) -> JointHandle;
    pub fn remove_joint(&mut self, h: JointHandle);
    pub fn joint(&self, h: JointHandle) -> Option<&JointState>; // anchor drift/angle helpers
}
```

**Implementation phases:**

1. **Wrap, don't fork.** Replace the internals of `PhysicsWorld` with Rapier `PhysicsPipeline`/`RigidBodySet`/`ColliderSet`/`NarrowPhase`/`ImpulseJointSet`, keeping the same generational `BodyHandle`/`StaticHandle` tables (map handle → `RigidBodyHandle`/`ColliderHandle`). Map:
   - `Shape::{Box,Sphere,Capsule}` → `SharedShape::{cuboid,ball,capsule_y}`; `Heightfield` → `SharedShape::heightfield` (remember parry's column-major `Array2` and half-extent scaling; validated in this spike).
   - `SurfaceKind` → per-collider friction/restitution; `friction` combine note below.
   - `Obb` statics → fixed bodies/colliders (`ColliderRef::Static` mapping built from collider parent handle).
   - `step(dt)` → set `integration_parameters.dt`, `world.step()`; `stats()`/`max_penetration()` derived from Rapier narrow-phase/RigidBody sets; `testkit::state_hash` preserved.
   - Queries (`raycast`, casts, overlaps, `capsule_contacts`) → `QueryPipeline`/`cast_ray_and_get_normal`/shape casts, keeping `RayHit`/`Penetration`/`QueryFilter` types.
   - `CharacterController` → either keep the existing kinematic algorithm on Rapier shape-cast queries, or switch to Rapier's kinematic controller; public fields/`CharacterState` unchanged.
2. **Additive shapes & joints** per API sketch above; `add_joint` with limits/motors/springs maps to `ImpulseJointSet` (optionally expose `multibody` flag later). `BodyDesc` remains unchanged; body `fixed` maps to `RigidBodyBuilder::fixed`.
3. **Parity gate:** all 30 existing `nocturne_physics` tests (stacking, dynamics, events/sleep, pile, queries, character, robustness) plus `physics_bench` must pass with thresholds updated only where Rapier's solver differs; add S1–S5 as permanent regression benchmarks. Resolve the two observed behavioural deltas explicitly:
   - **Friction combine rule:** Nocturne uses geometric mean `sqrt(f_a·f_b)`; Rapier offers Average/Min/Multiply/Max. Choose Average for parity with Rapier defaults or document the change; add a regression test on crate friction/slide distances.
   - **S2 sleep convergence / transient penetration:** tune Rapier activation thresholds (`normalized_linear_threshold`, `time_until_sleep`), solver iterations, contact softness/recycling and CCD for the sleeping-field drop; document any intentional differences.
4. **Determinism:** enable `rapier3d/enhanced-determinism` by default behind a `deterministic` feature (measured cost ~10–15 %; still well under 1 ms/tick on all scenes). Keep the default-rapier build as an opt-out feature for max throughput if needed. Keep `state_hash` and add cross-process hash checks to CI.
5. **Verify downstream zero-change compatibility:** compile and run `/data/kestrel-range` and `nocturne_samples` without source edits; confirm `Shape` remains `Copy`, `PhysicsWorld::new/add_static/set_heightfield/add_body/step/raycast/apply_impulse/...` signatures unchanged, and `CharacterController::move_and_slide` behaviour matches existing tests.
6. **Hygiene/policy:** add `rapier3d` (pinned 0.36.x), update `docs/ROADMAP.md`/`docs/WAVE6.md` adoption record and `THIRD_PARTY_NOTICES.md` with Apache-2.0/MIT attributions; keep `rapier3d` as a private dependency of `nocturne_physics` (re-export only Nocturne types, never `rapier3d` types).

**Rollback option:** leave the current from-scratch solver modules behind a non-default `own-solver` cargo feature during phase 1–2 so behavioural diffs can be A/B tested and reverted per scene without touching public API; remove once parity + Kestrel soak pass.

---

## Reproduction

```bash
# nocturne-only
nice -n 10 cargo run --release --manifest-path /data/nocturne-scratch/w6-1b-physics-spike/Cargo.toml

# rapier default / enhanced-determinism / parallel
nice -n 10 cargo run --release --manifest-path /data/nocturne-scratch/w6-1b-physics-spike/Cargo.toml --features rapier
nice -n 10 cargo run --release --manifest-path /data/nocturne-scratch/w6-1b-physics-spike/Cargo.toml --features enhanced
nice -n 10 cargo run --release --manifest-path /data/nocturne-scratch/w6-1b-physics-spike/Cargo.toml --features parallel

# determinism external check (run twice, diff)
<binary> --hash-only
```

Raw outputs, timing repeats and hash checks are preserved in `/data/nocturne-scratch/w6-1b-physics-spike/results/`. Zero files under `/data/nocturne/crates/**`, `/data/nocturne/tools/**`, `/data/nocturne/Cargo.toml`, `docs/ROADMAP.md` or `docs/WAVE6.md` were modified; no git commit/reset/checkout/stash was run.
