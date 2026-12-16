# nocturne_physics

CPU rigid-body physics behind a clean, stable, backend-agnostic Rust API. The private backend is
`rapier3d` 0.36.1 (`enhanced-determinism` enabled by default); no Rapier, Parry or nalgebra types appear
in any public item of this crate. The kinematic capsule character controller remains our own and runs on
the world's scene queries.

## Features

- Rigid bodies: boxes, spheres, capsules, convex hulls, triangle meshes and compound shapes.
- Dynamics: contact solving, friction/restitution, CCD, sleeping islands and deterministic stepping.
- Statics: OBB colliders, arbitrary-shape static colliders and heightfield terrain.
- Articulated joints: spherical, revolute (limits + motors), prismatic (limits + motors) and spring-damper.
- Queries: rays, sphere/capsule casts, sphere overlap, capsule contacts and impulse/radial explosions.
- Contact events with impact speed, normal impulse, surface kinds and stable `ColliderRef`s.
- Kinematic character controller (`move_and_slide`, `can_stand`) with autostep, slope limits, ground
  snapping and dynamic-body pushing.

Cargo features: `default = ["deterministic"]`; `deterministic` enables
`rapier3d/enhanced-determinism`; `parallel` enables `rapier3d/parallel` (off by default — slower on
typical scene sizes, useful for very large worlds).

## Modules

- `src/body.rs`: `BodyHandle`/`StaticHandle`, `BodyDesc`, `Body` state and cached bounds/mass properties.
- `src/shape.rs`: `Shape` primitives and `Copy` handle shapes (`HullHandle`, `TriMeshHandle`, `CompoundHandle`).
- `src/joint.rs`: `JointHandle`, `JointDesc`, `JointMotor`.
- `src/world.rs`: `PhysicsWorld` storage, private Rapier pipeline, stepping, impulses, contact events, joints.
- `src/query.rs`: `raycast`, `sphere_cast`, `capsule_cast`, `overlap_sphere`, `capsule_contacts`.
- `src/geom.rs`: closest-point / segment distance helpers used by queries and the character controller.
- `src/terrain.rs`: deterministic heightfield triangle grid for terrain raycasts, casts and contacts.
- `src/character.rs`: `CharacterController` and `CharacterState` (`move_and_slide`, `can_stand`).
- `src/math.rs`: small vector helpers.
- `src/testkit.rs`: `arena_world`, `spawn_pile`, `sleeping_field`, `state_hash` for benchmarks and tests.
- `src/lib.rs`: public re-exports.

## Entry points

| Name | Signature | When to use |
|---|---|---|
| `PhysicsWorld::new` | `pub fn new(gravity: Vec3) -> Self` | Create an empty world; use `Vec3::new(0.0, -9.81, 0.0)`. |
| `PhysicsWorld::add_static` | `pub fn add_static(&mut self, obb: Obb, surface: SurfaceKind, user: u64) -> StaticHandle` | Add a fixed box collider (floor, wall, crate). |
| `PhysicsWorld::add_static_shape` | `pub fn add_static_shape(&mut self, shape: Shape, pos: Vec3, rot: Quat, surface: SurfaceKind, user: u64) -> StaticHandle` | Add a fixed collider of any supported shape. |
| `PhysicsWorld::set_heightfield` | `pub fn set_heightfield(&mut self, hf: Heightfield, surface: SurfaceKind)` | Install terrain collision from a `Heightfield`. |
| `PhysicsWorld::add_body` | `pub fn add_body(&mut self, desc: BodyDesc) -> BodyHandle` | Spawn a dynamic (or fixed) rigid body; keep the handle for later lookups. |
| `PhysicsWorld::step` | `pub fn step(&mut self, dt: f32)` | Advance the simulation by one fixed tick (`nocturne_core::SIM_DT`). |
| `PhysicsWorld::body` | `pub fn body(&self, h: BodyHandle) -> Option<&Body>` | Read pose, velocity, mass, sleep state; `body_mut` exists for writes. |
| `PhysicsWorld::apply_impulse` | `pub fn apply_impulse(&mut self, h: BodyHandle, impulse: Vec3, world_point: Option<Vec3>)` | Push or hit a body; wakes it and applies torque when a point is given. |
| `PhysicsWorld::raycast` | `pub fn raycast(&self, ray: Ray, max_t: f32, filter: QueryFilter) -> Option<RayHit>` | Hitscan, line of sight and ground probes. |
| `BodyDesc` | `pub struct BodyDesc` | Body setup: shape, pose, velocities, density/mass, friction, restitution, `user`, CCD, layer/mask. |
| `BodyDesc::with_surface` | `pub fn with_surface(mut self, s: SurfaceKind) -> Self` | Copy friction/restitution defaults from a `SurfaceKind`. |
| `Shape` | `pub enum Shape` | Collision shape: `Box`, `Sphere`, `Capsule`, plus `Shape::ConvexHull(handle)`, `Shape::TriMesh(handle)`, `Shape::Compound(handle)`. |
| `CharacterController::move_and_slide` | `pub fn move_and_slide(&self, world: &mut PhysicsWorld, state: &mut CharacterState, desired_delta: Vec3, dt: f32)` | Move a kinematic player capsule with sliding, autostep, ground snapping and body pushing. |

## Wave 6 types and functions

| Name | Signature | When to use |
|---|---|---|
| `PhysicsWorld::add_convex_hull` | `pub fn add_convex_hull(&mut self, points: &[Vec3]) -> Option<HullHandle>` | Build a world-owned convex hull collider shape; returns `None` if degenerate. |
| `PhysicsWorld::add_trimesh` | `pub fn add_trimesh(&mut self, verts: &[Vec3], tris: &[[u32; 3]]) -> Option<TriMeshHandle>` | Build a triangle-mesh shape; returns `None` on empty/out-of-bounds/degenerate input. |
| `PhysicsWorld::add_compound` | `pub fn add_compound(&mut self, parts: &[(Vec3, Quat, Shape)]) -> Option<CompoundHandle>` | Combine child shapes with local offsets; returns `None` on empty/invalid parts. |
| `PhysicsWorld::add_joint` | `pub fn add_joint(&mut self, desc: JointDesc) -> Option<JointHandle>` | Create a spherical, revolute, prismatic or spring joint between two bodies. |
| `PhysicsWorld::remove_joint` | `pub fn remove_joint(&mut self, h: JointHandle) -> bool` | Remove a joint; stale handles return `false`. |
| `PhysicsWorld::joint_anchor_error` | `pub fn joint_anchor_error(&self, h: JointHandle) -> Option<f32>` | World-space distance between the two local anchors (diagnostics/tests). |
| `HullHandle` | `pub struct HullHandle(pub u32, pub u32)` | Generational handle to a convex hull shape. |
| `TriMeshHandle` | `pub struct TriMeshHandle(pub u32, pub u32)` | Generational handle to a triangle mesh shape. |
| `CompoundHandle` | `pub struct CompoundHandle(pub u32, pub u32)` | Generational handle to a compound shape. |
| `Shape::ConvexHull` | `pub fn ConvexHull(h: HullHandle) -> Shape` | Copy shape value referring to a hull in the world's shape table. |
| `Shape::TriMesh` | `pub fn TriMesh(h: TriMeshHandle) -> Shape` | Copy shape value referring to a triangle mesh. |
| `Shape::Compound` | `pub fn Compound(h: CompoundHandle) -> Shape` | Copy shape value referring to a compound shape. |
| `JointHandle` | `pub struct JointHandle(pub u32, pub u32)` | Generational handle to a joint. |
| `JointDesc` | `pub enum JointDesc` | Spherical, revolute (limits/motor), prismatic (limits/motor) and spring joint setup. |
| `JointMotor` | `pub struct JointMotor` | Target position/velocity, stiffness, damping and force limit for revolute/prismatic motors. |

## Tests and benchmark

- `nice -n 10 cargo test --release -p nocturne_physics` — 35 passed, 0 failed (30 original parity tests +
  5 Wave 6 tests for hulls, trimesh/compounds, joints, tuned S2 scenes and deterministic `state_hash`).
- `nice -n 10 cargo run --release -p nocturne_physics --example physics_bench` — prints one JSON line with
  per-step timings. Representative `--release` run on this machine: 300-body pile active avg ~1.5 ms
  (p95 ~3.9 ms), resting avg ~0.015 ms, final awake 0/300, max penetration ~0.006 m; 1000 sleeping +
  50 awake field first-3s avg ~0.4 ms.

## Feature limits

- The character controller is kinematic (not a rigid body); dynamic bodies cannot push it, it only
  pushes them.
- Determinism: `deterministic` (enhanced-determinism) is on by default; same-binary/same-order runs are
  bit-exact. `parallel` is opt-in and intended for very large worlds.
- Sleeping bodies wake via `wake`/`apply_impulse`, contacts with awake bodies, or `body_mut` writes.
- No soft bodies, cloth or built-in vehicle constraints yet; use joints for suspensions/hinges/sliders.
- The `Shape` enum keeps its original three variants for downstream exhaustive-match compatibility;
  hull/trimesh/compound values are constructed with `Shape::ConvexHull(..)`, `Shape::TriMesh(..)` and
  `Shape::Compound(..)` and compare by value. `Shape::volume()/inertia_diag()/aabb()/bound_radius()`
  return conservative fallbacks for handle shapes; exact mass properties are resolved inside
  `PhysicsWorld::add_body`.
