# nocturne_core

Shared contract types and small pure utilities for every Nocturne crate and every game crate: transforms, boxes,
rays, heightfields, CPU mesh/texture data, deterministic RNG, fixed-step accumulator and CPU profiler. No GPU, no
audio, no OS calls, no game logic.

## Modules

- `src/geom.rs`: `Transform`, `Aabb`, `Obb`, `Ray` and the regular-grid `Heightfield` shared by procgen, physics, AI and render.
- `src/mesh.rs`: CPU-side `MeshData` (CCW triangles, tangents, UVs, vertex colours) and `TextureData` (RGBA8) with channel conventions.
- `src/rng.rs`: deterministic PCG32 `Rng` plus `splitmix64` and `hash01` stateless hashing.
- `src/time.rs`: `FixedStep` fixed-timestep accumulator (`new`, `manual`, `advance`) returning ticks and interpolation alpha.
- `src/profiler.rs`: scoped CPU timers (`scope`, `begin_frame`, `end_frame`, `stats`) with a 240-frame history.
- `src/lib.rs`: re-exports of all of the above, `SurfaceKind`, `SIM_HZ`, `SIM_DT`, `UP` and the `glam` types.

## Entry points

| Name | Signature | When to use |
|---|---|---|
| `Transform` | `pub struct Transform { pub pos: Vec3, pub rot: Quat, pub scale: Vec3 }` | Pose with non-uniform scale; `matrix()` is T*R*S; `lerp()` interpolates between sim ticks. |
| `Aabb` | `pub struct Aabb { pub min: Vec3, pub max: Vec3 }` | Bounds for culling, broadphase and mesh measurement. |
| `Obb` | `pub struct Obb { pub center: Vec3, pub half: Vec3, pub rot: Quat }` | Static colliders, nav obstacles and audio occlusion boxes. |
| `Ray` | `pub struct Ray { pub origin: Vec3, pub dir: Vec3 }` | World-space ray; `Ray::new` normalises the direction. |
| `Heightfield` | `pub struct Heightfield { pub nx: usize, pub nz: usize, pub cell: f32, pub origin: Vec3, pub heights: Vec<f32> }` | Terrain shared by physics collision, nav build and procgen. |
| `Heightfield::height_at` | `pub fn height_at(&self, x: f32, z: f32) -> f32` | Bilinear ground height at a world XZ position. |
| `MeshData` | `pub struct MeshData { pub positions: Vec<[f32; 3]>, pub normals: Vec<[f32; 3]>, pub tangents: Vec<[f32; 4]>, pub uvs: Vec<[f32; 2]>, pub colors: Vec<[f32; 4]>, pub indices: Vec<u32> }` | CPU mesh produced by procgen/asset import and uploaded with `Renderer::upload_mesh`. |
| `TextureData` | `pub struct TextureData { pub width: u32, pub height: u32, pub kind: TextureKind, pub pixels: Vec<u8> }` | Albedo (sRGB), normal and ORM textures for materials. |
| `Rng` | `pub struct Rng` | Deterministic random stream; every random system takes a seed. |
| `SurfaceKind` | `pub enum SurfaceKind` | Material class for friction/restitution, footsteps, impacts and decals. |
| `FixedStep` | `pub struct FixedStep` | Frame-delta accumulator that emits fixed 60 Hz ticks for the simulation. |
| `SIM_DT` | `pub const SIM_DT: f32 = 1.0 / SIM_HZ` | Timestep passed to every `PhysicsWorld::step`, sim tick and AI tick. |

## Tests

- `nice -n 10 cargo test --release -p nocturne_core`
- Measured: 14 passed, 0 failed, 1 ignored (a doc test), about 0.1 s wall time.

## Feature limits

- `Heightfield` is a regular rectangular grid with uniform cell size; no quadtree or arbitrary terrain mesh.
- `Rng` is PCG32 only; there is no crypto-grade random source.
- `Transform::lerp` lerps position/scale and slerps rotation; it does not handle non-uniform scale in the matrix inverse.
- `FixedStep` never reads a wall clock; callers supply frame deltas or use manual mode.
- `profiler` is thread-local single-threaded recording with at most 64 distinct scope names per thread.
- No serialization traits are derived; game save/load lives in `kestrel_sim`.
