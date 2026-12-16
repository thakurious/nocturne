# W6-2: `nocturne_fracture` — Deterministic 3D Voronoi Mesh Fracture & Convex-Shard Destruction

Workspace: `/data/nocturne` (standalone MIT engine repo).
Depends on (read-only): `nocturne_core`, `nocturne_physics` (Rapier 0.36.1 backend with `add_convex_hull`!).

## Goal

Build a clean, generic, deterministic 3D volumetric mesh fracture engine `crates/nocturne_fracture` that splits ANY closed convex or box/pillar/wall/crate `MeshData` into watertight manifold 3D convex shard meshes with interior fracture-face UVs, computes exact shard volume/centroid/mass, and spawns them as live `nocturne_physics::Shape::ConvexHull` rigid bodies with realistic outward blast/impact impulses!

## Hard Rules & File Ownership

**Owned files ONLY (strictly disjoint from W6-1d, W6-3, W6-4):**
- `crates/nocturne_fracture/**` (already registered in root `Cargo.toml`!)

**Do NOT touch** root `Cargo.toml`, `Cargo.lock`, `crates/nocturne_physics/**`, `crates/nocturne_render/**`, `crates/nocturne_cloth/**`, `crates/nocturne_vehicle/**`, `tools/**`, `THIRD_PARTY_NOTICES.md`, `docs/ROADMAP.md`, or `docs/WAVE6.md`.
- Do NOT run `git commit`, `git reset`, `git checkout`, `git stash`, or `cargo clean`.
- Prefix every `cargo` / `python3` / `ffmpeg` command with `nice -n 10`.
- Wrap EVERY GPU command (`examples/fracture_showcase`) with `flock /data/nocturne/target/gpu.lock nice -n 10 ...`.
- Zero compiler warnings, zero `unsafe`, deterministic from `seed: u32`, never panics on degenerate meshes or tiny shard counts.

---

## Detailed Design

### 1. Core Fracture Pipeline (`crates/nocturne_fracture/src/`)
- **`voronoi.rs`** — Deterministic 3D Voronoi cell clipper via Sutherland-Hodgman half-space plane clipping:
  - Given an input closed convex polyhedron (extracted from `MeshData` or bounding box/prism) and `N` seed points in local space, builds each shard's exact 3D Voronoi cell by clipping the polyhedron against the bisector planes of its nearest neighbor seeds!
  - Preserves original exterior faces (`exterior_mesh` / original UVs) and tags every newly cut bisector polygon as an **interior fracture face** (`interior_mesh`) with clean planar-projected UVs (`triplanar` / face-tangent UV projection scaled in metres so interior stone/wood/concrete fracture textures map cleanly with zero stretching!).
  - Supports **4 fracture site distribution patterns (`FracturePattern`):**
    - `Uniform` (evenly scattered jittered 3D Voronoi seeds)
    - `ImpactClustered { local_point: Vec3, concentration: f32 }` (dense tiny splinters near the impact crater, larger structural chunks farther away — realistic bullet/cannon/hammer shatter!)
    - `WoodSplinters { grain_axis: Vec3, anisotropy: f32 }` (anisotropically stretched Voronoi metric producing long jagged wooden splinters!)
    - `StoneMasonry { courses: u32 }` (biased horizontal bedding planes producing realistic masonry rubble chunks!)
- **`shard.rs`** — Shard geometry & mass properties:
  - Re-centers each shard mesh around its true signed-tetrahedron center of mass (`local_centroid`), computes exact positive `volume`, `mass = volume * density`, watertight triangulated exterior + interior `MeshData` (with sharp creased normals along fracture edges so shards catch crisp highlights!), and deduplicated convex hull vertex point cloud (`hull_points: Vec<Vec3>`).
  - Returns `FractureResult { shards: Vec<FractureShard>, total_volume: f32, source_volume: f32 }` with volume conservation check (`|sum(shard.volume) - source_volume| / source_volume < 2%`!).
- **`destructible.rs`** — 1-line `nocturne_physics` integration (`spawn_fracture_shards`):
  - Takes `&mut PhysicsWorld`, `&FractureResult`, parent world `Transform`, parent linear/angular velocity, optional `ImpactImpulse { world_point, direction, strength, radial_spread }`, `SurfaceKind`, `density`, and `user_base: u64`.
  - Registers each shard's `hull_points` via `world.add_convex_hull(...)`, spawns each dynamic rigid body at `parent_transform * shard.local_centroid` with `Shape::ConvexHull(hull)`, applies realistic radial + directional + random-spin shatter impulses, and returns `Vec<SpawnedShard>` (`BodyHandle`, `HullHandle`, shard index, mass) ready for rendering!

### 2. Automated Verification Tests (`crates/nocturne_fracture/tests/fracture_tests.rs`)
1. `volume_conservation_and_watertight_shards`: fractures a `1×2×1 m` stone pillar into 16, 24, and 32 shards across all 4 `FracturePattern`s → verifies exact shard count, zero NaNs/degenerate tris, positive volume on every shard, total shard volume within `2%` of source volume, and determinism across repeated runs with identical seed.
2. `impact_clustered_produces_smaller_shards_near_impact`: verifies mean shard volume near `local_point` is significantly smaller (`< 0.6×`) than mean shard volume far from `local_point`.
3. `wood_splinters_elongated_along_grain`: verifies average shard aspect ratio along `grain_axis` is `> 2.0×` cross-grain width.
4. `physics_convex_hull_shatter_simulation`: fractures a stone pillar + brick wall into 28 shards, spawns them via `spawn_fracture_shards` into `nocturne_physics::PhysicsWorld` with a rolling ground + impact impulse, simulates 180 ticks (`3.0 s`) → 0 NaNs, shards disperse realistically, bounce, tumble, and settle stably on the floor (`final_penetration < 1 cm`, shards settle near rest)!

### 3. Live Visual Destruction Showcase (`crates/nocturne_fracture/examples/fracture_showcase.rs`)
Render a crisp courtyard destruction demo in Nocturne's `Renderer` using `nocturne_procgen::texgen::materials::{dry_stone_wall, flemish_brick, timber_planks, granite_rock, cobblestones}`:
- A tall stone pillar and a wooden crate standing on a cobblestone courtyard; at `t = 0.25 s` an energetic side impact hits the stone pillar (`ImpactClustered`, 28 shards — exterior `dry_stone_wall`, fractured interior `granite_rock`!) and at `t = 0.9 s` hits the wooden crate (`WoodSplinters`, 20 shards — `timber_planks`)!
- Output to `/data/nocturne-scratch/w6-2/`:
  - 4 keyframe PNGs at `1280×800` High: `intact.png`, `pillar_shatter.png`, `crate_splinter.png`, `rubble_settled.png`
  - **`fracture_demo.mp4`** (`960×600`, 120 frames = 4.0 s @ 30 fps, H.264 `yuv420p` via `nice -n 10 ffmpeg`) showing the pillar shattering into tumbling convex rubble and the crate splintering live!
  - Report fracture generation CPU time (target `< 15 ms` for 28 shards in `--release`!).

### 4. Update `crates/nocturne_fracture/README.md`
Document all modules, public entry points, patterns, and test commands so `tools/check_docs.py` and `tools/check_arch.py` exit 0.

## Acceptance Criteria

- **A1:** `nice -n 10 cargo test --release -p nocturne_fracture` → 0 warnings, 0 failed (all 4+ tests pass); report 28-shard fracture generation ms (`< 15 ms`).
- **A2:** `flock /data/nocturne/target/gpu.lock nice -n 10 cargo run --release -p nocturne_fracture --example fracture_showcase` → 0 wgpu validation errors; writes all 4 PNGs + `fracture_demo.mp4` into `/data/nocturne-scratch/w6-2/`.
- **A3:** `nice -n 10 python3 -I tools/check_docs.py && nice -n 10 python3 -I tools/check_arch.py` → both exit 0.

Return a concise summary with files, test counts, volume conservation %, fracture gen ms, capture/video paths, and gate outputs.
