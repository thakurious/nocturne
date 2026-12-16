# W6-1c: Adopt `rapier3d 0.36.1` Behind `nocturne_physics` (Zero Breaking Changes)

Workspace: `/data/nocturne` (standalone MIT engine repo).
External compatibility target (read-only verification!): `/data/kestrel-range` (must compile cleanly with ZERO source edits!).
Decision report & reference prototype: `/data/nocturne/docs/wave6/W6-1b-physics-decision-report.md` and `/data/nocturne-scratch/w6-1b-physics-spike/`.

## Goal

Replace the internal solver/narrowphase/broadphase of `crates/nocturne_physics` with `rapier3d = "0.36.1"` (Apache-2.0, kept strictly private behind `nocturne_physics`'s clean public API) while:
1. Preserving **100% source & behavioral compatibility** with all existing `nocturne_physics` public types, signatures, tests, `nocturne_samples`, and `/data/kestrel-range`.
2. Adding the Wave 6 capabilities needed for **W6-2 (Fracture)**, **W6-3 (Vehicles)**, **W6-5 (Settlements/Interiors)**, and **W6-7 (Armor/Ragdolls)**:
   - `Copy`-preserving handle variants on `Shape`: `ConvexHull(HullHandle)`, `TriMesh(TriMeshHandle)`, `Compound(CompoundHandle)`.
   - Static arbitrary-shape placement: `add_static_shape(...)`.
   - Warm-started articulated joints (`JointHandle`, `JointDesc::{Spherical, Revolute, Prismatic, Spring}`, `JointMotor`).
3. Tuning Rapier's sleep/activation and contact parameters so the S2 300-body pile + 1,000-sleeper/50-awake field settles cleanly and quickly with bounded penetration.
4. Enabling deterministic stepping (`enhanced-determinism` default feature) with cross-run `state_hash` verification.

## Hard Rules & File Ownership

**Owned files ONLY:**
- `crates/nocturne_physics/Cargo.toml`
- `crates/nocturne_physics/src/**`
- `crates/nocturne_physics/examples/**` (if updates needed for new shapes/joints)
- `crates/nocturne_physics/README.md`
- `THIRD_PARTY_NOTICES.md` (append `rapier3d` / `parry3d` / `nalgebra` / `simba` Apache-2.0 attributions)
- `Cargo.lock` (auto-updated by Cargo)

**Do NOT touch** any other crate under `crates/`, `tools/`, `samples/`, or `/data/kestrel-range/**`.
- Do NOT run `git commit`, `git reset`, `git checkout`, `git stash`, or `cargo clean`.
- Prefix every `cargo` / `python3` command with `nice -n 10`.
- Pure CPU crate — zero GPU lock needed.
- Never leak `rapier3d`, `parry3d`, or `nalgebra` types into any `pub` item of `nocturne_physics`.
- Library code must NEVER panic on bad/degenerate inputs (e.g., coplanar hull points, empty trimesh, invalid handles → return `None` / clamp cleanly).

---

## Detailed Design

### 1. Dependencies & Features (`crates/nocturne_physics/Cargo.toml`)
- Add `rapier3d = { version = "0.36.1", default-features = false, features = ["dim3", "f32", "simd-stable"] }` (check exact feature names from `/data/nocturne-scratch/w6-1b-physics-spike/Cargo.toml`!).
- Expose clean crate features:
  - `default = ["deterministic"]`
  - `deterministic = ["rapier3d/enhanced-determinism"]`
  - `parallel = ["rapier3d/parallel"]`

### 2. Zero-Breaking-Change Public API Extensions
Keep EVERY existing public export in `crates/nocturne_physics/src/lib.rs` intact (`Body`, `BodyDesc`, `BodyHandle`, `StaticHandle`, `LAYER_DEFAULT`, `CharacterController`, `CharacterState`, `Shape`, `SolverConfig`, `ColliderRef`, `ContactEvent`, `ContactEventConfig`, `PhysicsStats`, `PhysicsWorld`, `QueryFilter`, `RayHit`, `Penetration`, `testkit`).

**Additive shape handles (`shape.rs`, `Shape` stays `Copy`!):**
```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HullHandle(pub u32, pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TriMeshHandle(pub u32, pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CompoundHandle(pub u32, pub u32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Box { half: Vec3 },
    Sphere { radius: f32 },
    Capsule { radius: f32, half_height: f32 },
    ConvexHull(HullHandle),
    TriMesh(TriMeshHandle),
    Compound(CompoundHandle),
}
```
Note: check `Shape::volume()`, `Shape::inertia()`, `Shape::bounding_radius()` — keep working cleanly for `Box`/`Sphere`/`Capsule` and provide conservative/safe fallbacks for handle variants (or query world-owned mass properties inside `add_body`).

**Additive `PhysicsWorld` shape & static builders:**
- `pub fn add_convex_hull(&mut self, points: &[Vec3]) -> Option<HullHandle>` (builds `SharedShape::convex_hull`, stores in generational table; returns `None` if degenerate).
- `pub fn add_trimesh(&mut self, verts: &[Vec3], tris: &[[u32; 3]]) -> Option<TriMeshHandle>` (returns `None` on empty/out-of-bounds indices).
- `pub fn add_compound(&mut self, parts: &[(Vec3, Quat, Shape)]) -> Option<CompoundHandle>` (returns `None` if empty or invalid child handle).
- `pub fn add_static_shape(&mut self, shape: Shape, pos: Vec3, rot: Quat, surface: SurfaceKind, user: u64) -> StaticHandle` (keeps existing `add_static(&mut self, obb: Obb, surface: SurfaceKind, user: u64) -> StaticHandle` unchanged!).

**Additive joint API (`joint.rs`, re-exported from `lib.rs`):**
```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct JointHandle(pub u32, pub u32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JointMotor {
    pub target_pos: Option<f32>,
    pub target_vel: f32,
    pub stiffness: f32,
    pub damping: f32,
    pub max_force: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JointDesc {
    Spherical { body_a: BodyHandle, body_b: BodyHandle, anchor_a: Vec3, anchor_b: Vec3 },
    Revolute {
        body_a: BodyHandle,
        body_b: BodyHandle,
        anchor_a: Vec3,
        anchor_b: Vec3,
        axis: Vec3,
        limits: Option<(f32, f32)>,
        motor: Option<JointMotor>,
    },
    Prismatic {
        body_a: BodyHandle,
        body_b: BodyHandle,
        anchor_a: Vec3,
        anchor_b: Vec3,
        axis: Vec3,
        limits: Option<(f32, f32)>,
        motor: Option<JointMotor>,
    },
    Spring {
        body_a: BodyHandle,
        body_b: BodyHandle,
        anchor_a: Vec3,
        anchor_b: Vec3,
        rest_length: f32,
        stiffness: f32,
        damping: f32,
    },
}
```
Methods on `PhysicsWorld`:
- `pub fn add_joint(&mut self, desc: JointDesc) -> Option<JointHandle>`
- `pub fn remove_joint(&mut self, h: JointHandle) -> bool`
- `pub fn joint_anchor_error(&self, h: JointHandle) -> Option<f32>` (world distance between the two local anchors, useful for diagnostics/tests!)

### 3. Faithful Mapping & Parity Details
Inspect all existing tests in `crates/nocturne_physics/src/` carefully BEFORE swapping internals:
- **Generational handles (`BodyHandle`, `StaticHandle`, `JointHandle`)**: maintain generation counters so removed handles never alias newly created bodies, and preserve exact `user: u64`, `SurfaceKind`, `layer`/`mask` (`InteractionGroups`), `Body` snapshot mirror (`pos`, `rot`, `lin_vel`, `ang_vel`, `sleeping`, `mass`, `inv_mass`, `shape`, `user`, `surface`, etc.).
- **Note on `body_mut`:** Existing callers (including tests and games) may mutate `pos`, `rot`, `lin_vel`, `ang_vel`, `sleeping` via `body_mut(h)`. Sync any `Body` mirror mutations cleanly into Rapier's `RigidBodySet` at the start of `step()` / queries (or track dirty flags) AND sync Rapier's updated transforms/velocities/sleep flags back into the `Body` mirror after `step()`! Verify `body(h)` immediately reflects mutations before `step()` too!
- **Heightfield (`set_heightfield`):** Use the exact validated column-major `Array2` + half-extent scaling + `HeightField` transform proven in `/data/nocturne-scratch/w6-1b-physics-spike/` so terrain heights and raycasts match `Heightfield::height_at(x, z)`!
- **Queries (`raycast`, `sphere_cast`, `capsule_cast`, `overlap_sphere`, `capsule_contacts`):** Map cleanly onto Rapier's `QueryPipeline` / `BroadPhase` + `ColliderSet` respecting `QueryFilter` (`mask`, `include_static`, `include_dynamic`, `include_terrain`, `ignore_body`) and returning exact `ColliderRef::{Static, Dynamic, Terrain}` + `SurfaceKind` + `user`!
- **Contact events (`ContactEvent`, `ContactEventConfig`):** Wire Rapier's `ChannelEventCollector` / narrow-phase contact pair iteration so `take_events()` / `events()` emits identical `ContactEvent`s with impact speed, world point, normal, surfaces, and `ColliderRef`s!
- **Character controller (`CharacterController::move_and_slide`, `can_stand`):** Keep our battle-tested `character.rs` algorithm running on top of `PhysicsWorld`'s `capsule_cast` / `capsule_contacts` / `raycast` / `apply_impulse` so Kestrel's player feel, autostep, slope clamping, ground snapping, and dynamic crate pushing stay 100% faithful!
- **S2 sleep & penetration tuning:** Tune Rapier `RigidBodyActivation` (`normalized_linear_threshold`, `angular_threshold`, `time_until_sleep`) and `IntegrationParameters` (`num_solver_iterations`, `normalized_max_corrective_velocity`, `contact_natural_frequency` / `contact_damping_ratio`) so both the 300-body pile and the 1,000-sleeper/50-awake field settle cleanly without excessive jitter or penetration!
- **Clean up obsolete internal solver code:** Remove dead internal narrowphase/solver/tree/geom files that are fully superseded by Rapier (keep zero dead-code warnings!).

### 4. New Tests + Existing Parity Suite
- Ensure **all existing `nocturne_physics` tests** pass (`stacking`, `dynamics`, `events/sleep`, `pile`, `queries`, `character`, `robustness`).
- Add comprehensive tests for:
  1. `convex_hull_on_heightfield`: 64 irregular convex hulls settle on rolling heightfield with `< 1 cm` final penetration and finite poses.
  2. `trimesh_and_compound_colliders`: dynamic sphere/box collides accurately with static trimesh ramp + compound L-shape collider; degenerate hull/trimesh returns `None` without panicking.
  3. `joints_spherical_revolute_prismatic_spring`: verifies pendulum chain anchor error `< 3 mm`, revolute door limits respected, prismatic rail axis travel, and spring oscillation/settling.
  4. `s2_pile_and_sleeping_field_tuned`: verifies 300-body pile & 1000/50 field stay bounded in penetration and converge toward sleep cleanly.
  5. `deterministic_state_hash`: two fresh worlds produce identical `testkit::state_hash` across dynamic stacks + hulls + joints.

---

## Acceptance Criteria

- **A1 (`nocturne_physics` tests & bench):**
  `nice -n 10 cargo test --release -p nocturne_physics` → 0 warnings, 0 failed (all existing + new tests pass).
  `nice -n 10 cargo run --release -p nocturne_physics --example physics_bench` → prints clean JSON metrics with healthy active/resting ms & low penetration.
- **A2 (Downstream zero-edit compatibility):**
  `nice -n 10 cargo test --release -p nocturne_samples --lib --tests` (CPU-only tests, or `cargo check --release --workspace`) → 0 warnings, 0 errors.
  `nice -n 10 cargo check --release --manifest-path /data/kestrel-range/Cargo.toml` → exits 0 with ZERO edits to `/data/kestrel-range`!
- **A3 (Docs & architecture gates):**
  `nice -n 10 python3 -I tools/check_docs.py && nice -n 10 python3 -I tools/check_arch.py` → both exit 0.

Return a concise summary covering: modified/removed/added files, A1 test counts + `physics_bench` numbers, A2 Kestrel + workspace check status, and A3 gate outputs.
