# W5-3: `nocturne_terrain` — 5×5 km multi-biome tiled terrain, `f64` world precision, quadtree LOD meshing, and background streaming

Read `AGENTS.md`, `docs/WAVE5.md`, and `docs/ROADMAP.md` sections 5, 10, and 11 first.
Workspace root `R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d` (shared workspace; strictly disjoint file ownership with sibling agents W5-1 and W5-2).

## Goal

Build the new CPU engine crate `engine/crates/nocturne_terrain/` that powers Nocturne's 5 × 5 km open-world test map (and any future open-world RPG, shooter, or driving game):
1. **Camera-relative `f64` world coordinates** (`WorldPos`) so geometry rendered anywhere in a 5 km (or 500 km) world stays within float32 precision with zero jitter.
2. **Multi-biome 5 × 5 km procedural terrain field** (`WorldTerrain`) matching `docs/ROADMAP.md` section 11:
   - Mountains (north-west): steep ridges, cliffs, snow line, switchback mountain road.
   - Forest (north & centre foothills): rolling wooded hills.
   - River & lake (flowing from NW mountains SE across the map to the south coast): carved riverbed channel + lake basin with smooth banks.
   - Coast (south edge): sloping beach down below sea level (`y = 0.0`).
   - Desert with oasis (east): wind-sculpted dunes, flat oasis depression, plus a flat pad reserved for the Kestrel Range compound.
   - Grassland (south-west): gentle rolling meadows.
   - Proving ground (centre-south, 1000 × 500 m): dead-flat paved test pad & airstrip for physics/vehicle/lighting tests.
   - Road network: an ~8 km paved loop with a 1.5 km straight through the proving ground, plus a mountain switchback spur and dirt tracks — carved smoothly into terrain height and flagged in a road/surface mask so ground materials & future vehicles can query road distance and alignment.
3. **Tiled heightfield & biome splat evaluation** (`TileCoord { tx, tz }`, tile size `128.0 m`, 40 × 40 tiles = `5120 × 5120 m`): deterministic from `(seed, x, z)`, exact bit-for-bit continuity across tile boundaries!
4. **Quadtree / ring LOD tile mesher** (`lod: u8` in `0..=4`): builds renderer-ready `nocturne_core::MeshData` in **tile-local coordinates** (so rendering with a camera-relative offset `(tile_origin - camera_origin) as Vec3` keeps vertex floats tiny!) with **crack-free edge skirts** (or exact edge stitching) so adjacent tiles at different LOD levels never show gaps, plus vertex-baked biome/material blend weights or vertex colours, and per-tile `Aabb` & `Heightfield` slice for physics/collision!
5. **Budgeted background streaming scheduler** (`TerrainStreamer`): selects desired tiles and LODs in rings around a moving `WorldPos` camera, generates missing tiles asynchronously on bounded worker threads (respecting `NOCTURNE_MAX_THREADS`, default ≤ 3 threads, NO `rayon` needed — use `std::thread` + `std::sync::mpsc` so zero new dependencies are added!), drains completed tiles with a strict per-frame upload budget (`max_uploads_per_frame`), and evicts far tiles beyond the unload radius via LRU.

## Read before writing code

- `engine/crates/nocturne_core/src/lib.rs`, `mesh.rs`, `geom.rs` (`MeshData`, `Heightfield`, `Aabb`, `SurfaceKind`)
- `engine/crates/nocturne_procgen/src/noise.rs` (`worker_threads`, `fbm2`, `ridged2`, `billow2`, `worley2`, `warp2`)
- `engine/crates/nocturne_procgen/src/terrain.rs` (existing single-patch terrain generator for reference on conventions)
- Blueprint Bin guides (read-only reference):
  - `/data/blueprintbin/library/guides/big-terrain/terrain-lod/`
  - `/data/blueprintbin/library/guides/big-terrain/planet-terrain/`
  - `/data/blueprintbin/library/guides/big-terrain/terrain-generation-erosion/`

## Files you own

- `engine/crates/nocturne_terrain/README.md` and `engine/crates/nocturne_terrain/src/{lib,coords,biomes,roads,field,mesh,stream}.rs` (`engine/crates/nocturne_terrain/Cargo.toml` and root `Cargo.toml` are ALREADY wired — do NOT edit root `Cargo.toml`!)
- Do NOT edit `nocturne_core`, `nocturne_procgen`, `nocturne_render`, `nocturne_ui`, `nocturne_gameplay`, `kestrel*`, or any other existing crate. Do NOT run any `git commit`, `git reset`, `git checkout`, or `git stash` commands (the orchestrator commits after review).

## What to build (exact design contract)

1. **`Cargo.toml`**:
   - Dependencies: `glam = { workspace = true }`, `nocturne_core = { workspace = true }`, `nocturne_procgen = { workspace = true }`. NO new third-party crates. NO `wgpu`/`winit`. NO `kestrel*`.
   - Right-handed, +Y up, -Z north (`z < 0` is north, `z > 0` is south, `x < 0` is west, `x > 0` is east — matching `docs/ARCHITECTURE.md` §3 and `nocturne_procgen::level`).

2. **`coords.rs` (Camera-relative precision)**:
   - `WorldPos { pub x: f64, pub y: f64, pub z: f64 }` (Copy, Clone, Debug, Default, PartialEq).
   - `WorldPos::new(x, y, z)`, `from_vec3(v: Vec3)`, `relative_to(self, origin: WorldPos) -> Vec3` (`Vec3::new((self.x - origin.x) as f32, (self.y - origin.y) as f32, (self.z - origin.z) as f32)`), `distance_xz(self, other: WorldPos) -> f64`, `tile_coord(self, tile_size: f64) -> TileCoord`.
   - `TileCoord { pub tx: i32, pub tz: i32 }` (Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord) with `world_origin(self, tile_size: f64) -> WorldPos` (the SW/min-XZ corner `(tx * tile_size, 0.0, tz * tile_size)`), `world_center(self, tile_size: f64) -> WorldPos`.
   - `OriginShifter`: tracks a floating render origin `origin: WorldPos` that snaps to multiples of `snap_step` (e.g. `256.0 m`) whenever the camera moves more than `threshold` (e.g. `512.0 m`) from `origin`, returning `bool` when shifted so callers know to refresh camera-relative transforms.

3. **`biomes.rs` (5 × 5 km test ground layout, `ROADMAP.md` §11)**:
   - Map span: `[-2560.0, +2560.0]` on X and Z (5120 m × 5120 m, centred at `(0, 0)`).
   - `BiomeKind` enum: `Mountains`, `Forest`, `Desert`, `Grassland`, `Coast`, `RiverBed`, `ProvingGround`, `Oasis`.
   - `BiomeSample`:
     - `dominant: BiomeKind`
     - `surface: SurfaceKind` (mapped cleanly from dominant biome / slope / road / snowline)
     - `weights: [f32; 8]` (smooth blended weights per `BiomeKind`, non-negative, summing to `1.0 ± 1e-4` everywhere!)
     - `road_blend: f32` (`0.0..=1.0`, `1.0` on paved road surface)
     - `dirt_track_blend: f32` (`0.0..=1.0`)
     - `water_depth: f32` (`> 0.0` where below river/lake/sea/oasis water surface)
     - `water_surface_y: Option<f32>`
     - `moisture: f32` (`0.0..=1.0`)
     - `snow: f32` (`0.0..=1.0`, rises above mountain snowline ~180 m on non-cliff slopes)
   - Spatial layout (smooth C1 falloff transitions, ~150–250 m blend zones, every major section ≥ 1 km²):
     - **Mountains** (NW: `x < -300, z < -300`): elevation rising up to ~260–320 m with ridged noise & cliff strata.
     - **Forest** (N & centre foothills: `x in [-600, 900], z in [-2200, 200]`): elevation ~25–95 m, gentle rolling ridges.
     - **Desert + Oasis** (East: `x > 700, z in [-1600, 1400]`): wind-sculpted sand dunes (`y ~ 15–45 m`), an oasis basin around `(1600, -100)` with pond water, and a flat compound apron around `(1200, 300)` (radius ~140 m) where Kestrel Range fits.
     - **Grassland** (SW: `x < -400, z in [100, 1700]`): gentle rolling hills (`y ~ 12–45 m`).
     - **Proving ground** (Centre-south: `x in [-500, 500], z in [600, 1100]` — exact `1000 m × 500 m` flat apron at `y = 20.0 m`, smoothly blended outside its border).
     - **Coast** (South edge: `z > 1800`): slopes gently down to sea level `y = 0.0` around `z ≈ 2050` and underwater to `y ≈ -18 m` at `z = 2560`.
     - **River & Lake**: polyline/spline running from NW mountain headwaters `(-1700, -1700)` through a lake basin around `(-100, -150)` (radius ~220 m, flat water surface) then south-east around `(650, 1100)` to the south coast `(900, 2100)`, carving a continuous downhill riverbed!

4. **`roads.rs` (Road splines & terrain carving)**:
   - Deterministic Catmull-Rom / piecewise-cubic spline `RoadSpline` with `sample_distance(x: f64, z: f64) -> RoadHit { dist: f32, half_width: f32, target_y: f32, paved: bool }`.
   - Build the test-ground road network:
     - **Main paved loop** (~8 km total length) including a **dead-straight 1.5 km flat test strip** running through the Proving Ground (`z = 850`, `x` from `-750` to `+750`), looping north through Forest, east near Desert/Oasis, and west through Grassland.
     - **Mountain switchback road** climbing from the foothills into the NW Mountains.
     - **Dirt/off-road track** branching across the river ford and dunes.
   - Smooth height blending along roads so slopes along the road centerline are driveable (no vertical cliffs cutting across the road!).

5. **`field.rs` (`WorldTerrain` deterministic evaluator)**:
   - `TerrainConfig { pub seed: u64, pub tile_size: f64, pub map_half_extent: f64, pub sea_level: f32 }` with `Default` (`seed = 0x4E4F_4354_5552_4E45`, `tile_size = 128.0`, `map_half_extent = 2560.0`, `sea_level = 0.0`).
   - `WorldTerrain::new(config)` (immutable, `Send + Sync`, shareable via `Arc<WorldTerrain>` across streaming worker threads!).
   - `sample_height(&self, x: f64, z: f64) -> f32` (finite, deterministic, continuous everywhere).
   - `sample_normal(&self, x: f64, z: f64, eps: f64) -> Vec3` (unit-length, `y > 0.0`).
   - `sample_biome(&self, x: f64, z: f64) -> BiomeSample`.
   - `sample_heightfield_tile(&self, coord: TileCoord, samples_per_side: usize) -> Heightfield`: populates a `nocturne_core::Heightfield` whose boundary samples at `ix = samples_per_side - 1` match `ix = 0` of `(tx + 1, tz)` **bit-for-bit** (evaluate both at the exact integer grid coordinate `(tx * (n-1) + ix)` mapped to `f64`!).

6. **`mesh.rs` (LOD tile mesher with crack-free skirts)**:
   - `pub const MAX_LOD: u8 = 4;`
   - Grid cells per tile by LOD: LOD 0 = `64` cells (`65×65` verts, `2.0 m` spacing), LOD 1 = `32` (`4.0 m`), LOD 2 = `16` (`8.0 m`), LOD 3 = `8` (`16.0 m`), LOD 4 = `4` (`32.0 m`).
   - `TileMeshData`: holds `coord: TileCoord`, `lod: u8`, `origin: WorldPos`, `mesh: MeshData` (positions in **tile-local** `[0..tile_size]` space, unit normals, UVs in world-metres or `[0..1]`, tangents filled, vertex colours encoding biome/road/moisture/snow tint so the terrain looks rich and readable immediately in vertex-coloured or splat rendering!), `local_aabb: Aabb`, `heightfield: Option<Heightfield>` (populated at LOD 0 and LOD 1 for collision/physics!).
   - **Crack-free skirts**: along all 4 tile edges, drop a skirt strip downward by `skirt_depth = 2.0 * cell_size` (using the edge vertex normal so lighting doesn't show a dark seam!) so neighboring tiles at different LODs NEVER show sky cracks!
   - `MeshData::is_consistent()` MUST return `true` for every generated tile at every LOD `0..=4`.

7. **`stream.rs` (Budgeted background streaming scheduler)**:
   - `StreamConfig { pub lod_distances: [f64; 5], pub unload_distance: f64, pub max_uploads_per_frame: usize, pub max_cached_tiles: usize, pub worker_threads: usize }` (default `worker_threads = nocturne_procgen::noise::worker_threads()` so `NOCTURNE_MAX_THREADS` is honoured!).
   - `TerrainStreamer::new(terrain: Arc<WorldTerrain>, config: StreamConfig)` spawns bounded background worker thread(s) (and joins cleanly in `Drop`).
   - `update(&mut self, focus: WorldPos) -> StreamStep`:
     - Computes desired `(TileCoord, lod)` set within `lod_distances[4]` around `focus` (clamped to the map's tile bounds `[-20..20)`).
     - Enqueues missing or higher-detail tiles prioritized by distance (closest first!).
     - Drains at most `config.max_uploads_per_frame` completed `TileMeshData` items into `StreamStep.ready_tiles: Vec<TileMeshData>` (leaving any remaining finished tiles queued for the next frame so frame upload budgets are strictly obeyed!).
     - Evicts tiles beyond `unload_distance` or over `max_cached_tiles` (LRU), returning their `TileCoord`s in `StreamStep.unloaded: Vec<TileCoord>`.
     - Reports `StreamStats { active_tiles, pending_jobs, ready_backlog, total_generated, total_evicted }`.

8. **`README.md`**: concise crate README with a checked "Public types and functions" table so `tools/check_docs.py` passes.

## Acceptance criteria (all must pass)

A1. `nice -n 10 cargo test --release -p nocturne_terrain` passes with at least 16 unit tests covering:
    - **Precision (`WorldPos` & `OriginShifter`):** relative coordinates at `(500_000.0, 0.0, 500_000.0)` keep sub-millimetre accuracy (`< 1e-4 m` error) when shifted.
    - **Determinism:** two `WorldTerrain` instances with the same seed produce bit-identical heights and biome weights across 500 sample points.
    - **All 7 test-ground sections exist & meet specs (`ROADMAP.md` §11):**
      - Mountains NW has peak height `> 200 m` and snow `> 0.5` at high elevation.
      - Proving ground `[-480..480] × [620..1080]` is flat within `±0.05 m` of its pad height (`20.0 m`).
      - Coast south (`z = 2400`) is below sea level (`y < -2.0 m`).
      - River/lake has `water_depth > 0.5 m` in the lake basin and flows downhill from NW headwaters to the coast.
      - Desert east has `BiomeKind::Desert` dominant and Oasis has `water_depth > 0.2 m`.
      - Forest and Grassland each cover substantial area (`> 0.8 km²` estimated on a grid sample).
      - Main road loop length is between `6.5 km` and `11.0 km` and includes a straight segment `>= 1.4 km` through the Proving Ground.
    - **Tile boundary seam test:** adjacent tiles `(tx, tz)` and `(tx+1, tz)` and `(tx, tz+1)` have **exact bit-for-bit identical** edge heights (`max_diff == 0.0`).
    - **LOD mesh validity:** every LOD `0..=4` produces `mesh.is_consistent() == true`, finite positions/normals, unit-length normals, valid skirt triangles, decreasing triangle count from LOD 0 to LOD 4, and valid `local_aabb`.
    - **Biome weights:** across 1000 points spanning the whole 5×5 km map, all weights are finite, `>= 0.0`, and sum to `1.0 ± 1e-3`.
    - **Background streaming test:** start `TerrainStreamer`, move `focus` across 2 km over several steps, verify `ready_tiles.len() <= max_uploads_per_frame` on every single `update` call, tiles eventually stream in for all nearby coordinates, moving far away triggers `unloaded` evictions, and dropping `TerrainStreamer` joins worker threads cleanly without hanging!
A2. Performance check inside a test (or printed summary): generating one LOD 0 tile (`65×65`) takes `< 25 ms` on 1 core in release mode.
A3. `nice -n 10 cargo build --release --workspace` succeeds with 0 errors and no warnings in `nocturne_terrain`.
A4. `nice -n 10 python3 -I tools/check_docs.py` exits 0 (`check_docs: ok`).
A5. Verify `nocturne_terrain/Cargo.toml` adds ZERO new third-party dependencies and has ZERO `kestrel*`/`wgpu`/`winit` dependencies.

## Finishing

Do NOT run `git commit` or `git push`. Leave your edited/created files cleanly on disk and report:
1. Exact files created/modified.
2. Exact test counts, measured tile generation time (LOD 0 ms), biome coverage summary, and command outputs for A1–A5.
