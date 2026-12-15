# nocturne_physics

From-scratch 3D rigid-body physics on the CPU: dynamic boxes/spheres/capsules, static OBB colliders, heightfield
collision, persistent contact manifolds, a soft-step solver with warm starting, sleeping islands, broadphase
dynamic AABB tree, ray/sphere/capsule queries, contact events and a kinematic capsule character controller.

## Modules

- `src/body.rs`: `BodyHandle`/`StaticHandle`, `BodyDesc`, `Body` state and mass properties.
- `src/shape.rs`: `Shape` (`Box`, `Sphere`, `Capsule`), volume, inertia and bounds math.
- `src/world.rs`: `PhysicsWorld` storage, broadphase, manifolds, islands/sleep, `step`, impulses, contact events.
- `src/solver.rs`: soft-step sequential impulse solver with warm starting and restitution.
- `src/narrow.rs`: primitive-pair contact generation (sphere/capsule/box, heightfield).
- `src/query.rs`: `raycast`, `sphere_cast`, `capsule_cast`, `overlap_sphere`, `capsule_contacts`.
- `src/geom.rs`: internal GJK/EPA and shape-cast helpers.
- `src/terrain.rs`: heightfield collision and ray casts.
- `src/tree.rs`: dynamic AABB tree broadphase.
- `src/character.rs`: `CharacterController` and `CharacterState` (`move_and_slide`, `can_stand`).
- `src/math.rs`: small vector helpers.
- `src/testkit.rs`: `arena_world`, `spawn_pile`, `sleeping_field`, `state_hash` for benchmarks and tests.
- `src/lib.rs`: public re-exports.

## Entry points

| Name | Signature | When to use |
|---|---|---|
| `PhysicsWorld::new` | `pub fn new(gravity: Vec3) -> Self` | Create an empty world; use `Vec3::new(0.0, -9.81, 0.0)`. |
| `PhysicsWorld::add_static` | `pub fn add_static(&mut self, obb: Obb, surface: SurfaceKind, user: u64) -> StaticHandle` | Add a fixed box collider (floor, wall, crate). |
| `PhysicsWorld::set_heightfield` | `pub fn set_heightfield(&mut self, hf: Heightfield, surface: SurfaceKind)` | Install terrain collision from a `Heightfield`. |
| `PhysicsWorld::add_body` | `pub fn add_body(&mut self, desc: BodyDesc) -> BodyHandle` | Spawn a dynamic rigid body; keep the handle for later lookups. |
| `PhysicsWorld::step` | `pub fn step(&mut self, dt: f32)` | Advance the simulation by one fixed tick (`nocturne_core::SIM_DT`). |
| `PhysicsWorld::body` | `pub fn body(&self, h: BodyHandle) -> Option<&Body>` | Read pose, velocity, mass, sleep state; `body_mut` exists for writes. |
| `PhysicsWorld::apply_impulse` | `pub fn apply_impulse(&mut self, h: BodyHandle, impulse: Vec3, world_point: Option<Vec3>)` | Push or hit a body; wakes it and applies torque when a point is given. |
| `PhysicsWorld::raycast` | `pub fn raycast(&self, ray: Ray, max_t: f32, filter: QueryFilter) -> Option<RayHit>` | Hitscan, line of sight and ground probes. |
| `BodyDesc` | `pub struct BodyDesc` | Body setup: shape, pose, velocities, density/mass, friction, restitution, `user`, CCD, layer/mask. |
| `BodyDesc::with_surface` | `pub fn with_surface(mut self, s: SurfaceKind) -> Self` | Copy friction/restitution defaults from a `SurfaceKind`. |
| `Shape` | `pub enum Shape` | Collision shape: `Box { half: Vec3 }`, `Sphere { radius: f32 }`, `Capsule { radius: f32, half_height: f32 }`. |
| `CharacterController::move_and_slide` | `pub fn move_and_slide(&self, world: &mut PhysicsWorld, state: &mut CharacterState, desired_delta: Vec3, dt: f32)` | Move a kinematic player capsule with sliding, autostep, ground snapping and body pushing. |

## Tests and benchmark

- `nice -n 10 cargo test --release -p nocturne_physics` — measured 30 passed, 0 failed, about 0.6 s wall time.
- `nice -n 10 cargo run --release -p nocturne_physics --example physics_bench` — prints one JSON line with per-step timings.
  Measured on this machine: 300-body pile active phase avg 0.6137 ms (p95 0.9825, worst 1.1768), resting phase
  avg 0.0005 ms, all steps avg 0.2993 ms, max penetration 0.0047 m; 1000 sleeping boxes + 50 awake spheres avg 0.1284 ms.

## Feature limits

- Shapes are limited to boxes, spheres and capsules; there are no convex hulls, triangle meshes, compound shapes or joints.
- No soft bodies, cloth, fracture or vehicle constraints.
- The character controller is kinematic (not a rigid body); dynamic bodies cannot push it, it only pushes them.
- Single-threaded solver; determinism is same-machine, same-binary, same order of body creation.
- Sleeping bodies require `wake`/`apply_impulse` or a touching contact to wake; `body_mut` writes do not wake automatically.
- No mesh colliders; use `set_heightfield` for terrain and `Obb` statics for buildings.
