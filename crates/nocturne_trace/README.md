# nocturne_trace

CPU ray tracing against triangle meshes and DDGI light probes for Nocturne. Pure Rust with no third-party
dependencies beyond `glam` and `nocturne_core`. This crate provides exact visibility for work that does not
need to run every frame: light-probe baking and relighting, reference path tracing to validate the real-time
lighting, and later sound occlusion.

## Modules

- `src/bvh.rs`: deterministic binned-SAH bounding-volume hierarchy (`MeshBvh`, `MeshHit`), built once per mesh
  in mesh-local space. Rays use `origin + t * dir`; `dir` need not be unit length and `t` shares the same units
  in world and mesh space. Triangles are double-sided.
- `src/scene.rs`: `Scene` over mesh `Instance`s (`mesh`, `world_from_local`, `tag`) with its own top-level BVH;
  `Hit` reports distance, instance/tag, triangle, barycentrics, world/geometric normal and back-face flag.
  `intersect` returns the closest hit and `occluded` performs any-hit visibility queries.
- `src/probes.rs`: probe grid tracing and re-lighting. `ProbeGrid`, `TraceSettings`, `ProbeData`, `ProbeInfo`
  and `ProbeTexel` store 64 well-spread directions per probe with 16 fixed rotations, octahedral distance maps
  and validity flags. `trace_probes` bakes the probe visibility/albedo record; `probe_face_clearances` derives
  DDGI thin-wall visibility bounds; `lamp_radiance`, `relight`, `ProbeSun` and `ProbeIrradiance` re-light the
  probes for current sun/sky and local lamps, including iterative bounce convergence.
- `src/lib.rs`: public re-exports of `MeshBvh`, `MeshHit`, `Hit`, `Instance`, `Scene` and `probes`.

## Entry points

| Name | Signature | When to use |
|---|---|---|
| `MeshBvh::build` | `pub fn build(positions: &[[f32; 3]], indices: &[u32]) -> Self` | Build a deterministic per-mesh BVH from triangle vertex/index slices. |
| `MeshBvh::intersect` | `pub fn intersect(&self, o: Vec3, d: Vec3, tmin: f32, tmax: f32) -> Option<(MeshHit, Vec3)>` | Closest triangle hit in mesh-local space plus local normal. |
| `MeshBvh::occluded` | `pub fn occluded(&self, o: Vec3, d: Vec3, tmin: f32, tmax: f32) -> bool` | Any-hit shadow/visibility test against a mesh. |
| `Scene::build` | `pub fn build(meshes: Vec<MeshBvh>, instances: &[Instance]) -> Self` | Assemble mesh instances (skipping empty/invalid ones) into a world-space tracing scene. |
| `Scene::intersect` | `pub fn intersect(&self, o: Vec3, d: Vec3, tmin: f32, tmax: f32) -> Option<Hit>` | Closest world-space hit across all valid instances. |
| `Scene::occluded` | `pub fn occluded(&self, o: Vec3, d: Vec3, tmin: f32, tmax: f32) -> bool` | Any-hit world-space ray query. |
| `Instance` | `pub struct Instance` | Placed mesh reference (`mesh` index, `world_from_local: Mat4`, caller `tag`). |
| `Hit` | `pub struct Hit` | Closest-hit result: `t`, `instance`, `tag`, `tri`, `u`, `v`, `normal`, `back_face`. |
| `MeshHit` | `pub struct MeshHit` | Mesh-local closest-hit result returned by `MeshBvh::intersect`. |
| `ProbeGrid` | `pub struct ProbeGrid` | Regular probe lattice (`origin`, `spacing`, `dims`) with index/coordinate/position helpers. |
| `TraceSettings` | `pub struct TraceSettings` | Probe trace configuration: `max_distance`, `back_face_limit`, `min_clearance`, `threads`. |
| `trace_probes` | `pub fn trace_probes(scene: &Scene, grid: ProbeGrid, settings: &TraceSettings, albedo: &(dyn Fn(&Hit) -> [f32; 3] + Sync)) -> ProbeData` | Trace every probe and store packed visibility/albedo texels plus octahedral depth moments. |
| `ProbeData` | `pub struct ProbeData` | Baked probe result: `grid`, `probes`, `texels`, `depth_moments`, `depth_clamp`. |
| `probe_face_clearances` | `pub fn probe_face_clearances(data: &ProbeData) -> Vec<[f32; 6]>` | Compute per-probe six-direction DDGI thin-wall clearances (invalid probes return zeros). |
| `lamp_radiance` | `pub fn lamp_radiance(scene: &Scene, data: &ProbeData, lamps: &[ProbeLamp], threads: usize) -> Vec<Vec3>` | Work out steady local-lamp radiance for each probe direction once per trace. |
| `relight` | `pub fn relight(scene: &Scene, data: &ProbeData, sun: &ProbeSun, lamps: &[Vec3], previous: Option<&ProbeIrradiance>, threads: usize) -> ProbeIrradiance` | Re-light baked probes for current sun/sky/lamps, optionally using previous bounce irradiance. |

## Tests and examples

- `nice -n 10 cargo test --release -p nocturne_trace` — `tests/trace.rs` checks mesh/scene traversal against
  brute force, axis-aligned rays, range limits, bad input, instance transforms/normals, determinism and
  coincident triangles; `tests/probes.rs` checks the 64-direction set, octahedral round trips, open sky and
  sealed-room visibility, wall-clearance stepping, thread-count independence, bounce light (`pi * radiance`),
  room blackness/opening light entry and lamp occlusion.
- `nice -n 10 cargo run --release -p nocturne_trace --example trace_bench` — prints one JSON line with rays/second on
  a 200k-triangle mesh and a 2,000-instance scene (`examples/bench.rs`, aliased to avoid a Cargo example output-name
  collision with `nocturne_fluid`).
- `nice -n 10 cargo run --release -p nocturne_trace --example level_probes` — measures probe tracing on a
  generic procedural terrain/box scene (scene build, rays/second, valid-probe share).

## Feature limits

- CPU only, static geometry only; animated/skinned meshes require rebuilding or approximating the proxy.
- Rays intersect double-sided triangles; there are no instances of instance clusters beyond one top-level BVH.
- No path-tracer convergence loop or spectral transport; `relight` supports iterative bounce reuse but is a
  diffuse DDGI irradiance model with analytic sun/sky/lamp evaluation.
- Probe directions are fixed (64 directions with 16 rotations); there is no adaptive probe placement.
