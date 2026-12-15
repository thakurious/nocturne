# W5-3e: Fix World Shadow Layer Bug, Full-Horizon Terrain Rendering, Distant Foam Dots, Engine `DynamicMeshPool`, and `ENGINE_GUIDE` + Sample

Read these files FIRST:
1. `AGENTS.md` (note rule #1: hard two-part engine vs. game separation!)
2. `docs/WAVE5.md`
3. `engine/crates/nocturne_render/src/passes/shadows.rs` (lines 380–510 — world shadow layer invalidation!)
4. `engine/crates/nocturne_render/src/shaders/water.wgsl` (lines 515–560 — crest foam distance tiling!)
5. `engine/crates/nocturne_render/src/resources.rs` (`MeshPool::update_in_place`) and `engine/crates/nocturne_render/src/renderer.rs` (`reset_history`, `update_mesh`)
6. `tools/lab/src/terrainscene.rs`
7. `docs/ENGINE_GUIDE.md` and `engine/samples/src/lib.rs` (to match existing guide & sample style so `tools/check_docs.py` passes!)

Workspace root `R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d` (shared workspace; sibling agent W5-3d is concurrently refactoring `engine/crates/nocturne_terrain/*` — strictly disjoint file ownership! Do NOT touch `nocturne_terrain` or any `Cargo.toml`!).

## Files you own

- `engine/crates/nocturne_render/src/passes/shadows.rs`
- `engine/crates/nocturne_render/src/shaders/water.wgsl`
- `engine/crates/nocturne_render/src/resources.rs`, `engine/crates/nocturne_render/src/lib.rs`, `engine/crates/nocturne_render/README.md`
- `tools/lab/src/terrainscene.rs`
- `engine/samples/src/terrain_stream.rs` (NEW), `engine/samples/examples/terrain_stream.rs` (NEW), `engine/samples/src/lib.rs`, `engine/samples/tests/samples.rs` (`engine/samples/Cargo.toml` ALREADY has `nocturne_terrain`!)
- `docs/ENGINE_GUIDE.md` (add a concise, verified `nocturne_terrain` chapter referencing `terrain_stream.rs`!)
- Do NOT edit `engine/crates/nocturne_terrain/*`, any `Cargo.toml`, or any `kestrel*` crate. Do NOT run `git commit/reset/checkout/stash`.
- Compatibility note: sibling agent W5-3d keeps `WorldTerrain::new`, `TerrainConfig`, `TerrainStreamer`, `StreamConfig`, `TileMeshData`, `water_bodies()` backward-compatible (always use `..Default::default()`). If a build hits a transient error inside `nocturne_terrain`, wait a few seconds and retry without touching `nocturne_terrain`.

## Visual review defects & engine upgrades to build

### 1. Fix Stale Blocky Square Shadows in `nocturne_render` (`passes/shadows.rs`)
Visual review of `grassland.png` and `overview.png` showed giant sharp-edged rectangular shadows cast onto flat ground from stale cached world shadow maps!
- **Root cause:** `shadows.rs:468` only refreshes `WORLD_SLOT` every `WORLD_REFRESH_FRAMES = 30`, ignoring both camera teleports/cuts AND bounding-box jumps (`jumped` was checked for near cascades on line 455, NEVER for `WORLD_SLOT`!).
- **Fix in `shadows.rs`:**
  - When `WORLD_SLOT` computes the new caster `center` and `radius` (lines 470–482), check `let jumped = (center - l.center).length() > 0.035 * radius.max(1.0) || (radius - l.radius).abs() > 1e-2;` (compute `center`/`radius` before skipping, or invalidate `WORLD_SLOT` whenever `ctx.frame.reset_history` is true!).
  - When `ctx.frame.reset_history` is true, set `l.valid = false` for ALL shadow layers including `WORLD_SLOT`!
  - Add a unit test in `shadows.rs` (or `nocturne_render`) confirming `WORLD_SLOT` invalidates on `reset_history` / caster jump!

### 2. Fix Distant Ocean Polka-Dot Crest Foam in `nocturne_render` (`shaders/water.wgsl`)
Visual review of `coast.png` and `overview.png` showed a regular 61 m grid of bright white dots across the distant ocean.
- **Root cause:** `water.wgsl:529` samples `foam_history` tiled every `61.0 m` with no distance fade or large-scale breakup.
- **Fix in `water.wgsl`:**
  - Multiply `crest` foam by a gentle distance fade (`1.0 - smoothstep(140.0, 420.0, view_dist)` where `view_dist = length(G.camera_pos.xyz - in.world)`) AND subtle low-frequency breakup (`0.55 + 0.45 * foam_cell(in.rest_xz * 0.13 + vec2f(17.3, 41.7), 61.0)`) so close-up breaking crests (including all 31 existing water tests and `waterscene` views!) stay vivid while distant ocean looks smooth and natural with zero repeating dots!
  - Verify all 31 existing `nocturne_render` water tests still pass!

### 3. Promote Reusable `DynamicMeshPool` into `nocturne_render` (`resources.rs` & `lib.rs`)
Obey the owner's hard two-part separation rule: zero-leak per-LOD GPU mesh slot reuse belongs in the **engine**, NOT trapped inside `tools/lab/src/terrainscene.rs`!
- Add a clean, generic, reusable `pub struct DynamicMeshPool` in `engine/crates/nocturne_render/src/resources.rs` (re-exported from `nocturne_render::lib.rs` and listed in `nocturne_render/README.md`):
  - Generic over bucket index (`bucket: usize`, e.g. LOD level `0..5`):
  - `DynamicMeshPool::new(bucket_count: usize)`
  - `acquire_or_update(&mut self, renderer: &mut Renderer, bucket: usize, existing: Option<(MeshId, usize)>, mesh: &MeshData) -> Result<MeshId, String>`: reuses `existing` in place if same bucket, else returns old slot to its free-list and pops a free slot from `bucket` (calling `renderer.update_mesh`), or calls `renderer.upload_mesh` once if free-list is empty!
  - `release(&mut self, bucket: usize, id: MeshId)` returns a slot to `bucket`'s free-list.
  - `stats(&self) -> DynamicMeshPoolStats { allocated: u64, reused: u64, released: u64, free_slots: usize }`.
- Rewire `tools/lab/src/terrainscene.rs` to use `nocturne_render::DynamicMeshPool` directly!

### 4. Fix Full-Horizon Terrain Streaming, Shadows, Water, and Crisp PBR Ground Material (`tools/lab/src/terrainscene.rs`)
Visual review of `overview.png`, `proving_ground.png`, `grassland.png`, `river_lake.png`, `desert_oasis.png`:
- **Full-horizon coverage (NO jagged floating island edges in `overview.png`!):**
  - Update `terrainscene.rs`'s `StreamConfig`: `lod_distances: [220.0, 480.0, 950.0, 1750.0, 3800.0]`, `unload_distance: 4200.0`, `max_cached_tiles: 1700` (LOD 4 is only 32 tris per tile, so covering the entire 5×5 km map keeps the horizon solid from every altitude including `overview` at 650 m!).
  - Wait for full convergence in `--capture` (increase capture prewarm loop cap if needed, e.g. 600 steps / 6 s timeout so all LOD 4 horizon tiles load before taking the picture).
- **Consistent shadow casting (NO blocky T-shaped shadow cutouts!):**
  - Set `InstanceFlags::CAST_SHADOW` on ALL active terrain tiles (not just `lod <= 2`) so there is never an artificial shadow boundary between LOD rings!
  - On any `OriginShifter` snap frame AND on every capture view switch, set `reset_history: true` on `RenderFrame` so both TAA and `WORLD_SLOT` shadows refresh immediately!
- **Tight water placement:**
  - Use `terrain.water_bodies()` (from `nocturne_terrain`) for ocean/lake/oasis/river water planes so the lake and oasis water planes NEVER hang outside their terrain basins!
  - Keep ocean water at `y = 0.0` (with full-horizon terrain loaded, everything north of `z = 2050` is above `y = 0.0`, so ocean only appears along the south coast!).
- **Crisp, natural triplanar terrain PBR material (NO blurry flat clay or diagonal striping!):**
  - Build the terrain triplanar texture at `512 × 512` using multi-octave value/worley stone & soil micro-relief (strictly tileable via `nocturne_procgen::noise::pfbm2xy` / `pworley2xy` so there is ZERO seam and ZERO diagonal grid banding!):
    - Albedo: neutral high-key micro-grain (`0.82..1.00`) with subtle fine gravel/pebble contrast so vertex biome colours stay true and rich.
    - Normal: crisp multi-frequency rock/soil micro-normal map (strength ~1.8) that catches grazing sunlight on hills, ridges, dunes, and flat pads!
    - ORM: subtle micro-AO (`0.80..1.0`) in R, varied realistic roughness (`0.78..0.94`) in G, `0.0` metallic in B.
    - `uv_scale = 0.25` repeats/m (`4 m` exact tile dividing `256 m` origin snaps -> ZERO texture jump on origin shift!).

### 5. Document & Prove Engine Reusability (`engine/samples/` + `docs/ENGINE_GUIDE.md`)
Per the owner's hard rule, future agents must immediately know how to use `nocturne_terrain` + `DynamicMeshPool`:
- Add `engine/samples/src/terrain_stream.rs` + `engine/samples/examples/terrain_stream.rs` (CPU-only deterministic sample — no GPU needed! — showing how to build a custom streaming terrain with `WorldTerrain`, `TerrainStreamer`, and `OriginShifter`, printing a clean JSON summary, wired into `engine/samples/tests/samples.rs`).
- Add a concise `nocturne_terrain` chapter to `docs/ENGINE_GUIDE.md` with a checked "Public types and functions" table and a `Source: engine/samples/src/terrain_stream.rs` code block (verified by `tools/check_docs.py`!).

## Acceptance criteria (all must pass)

A1. `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo test --release -p nocturne_render` passes with 0 failures (including all 31 water tests + new `DynamicMeshPool` and shadow `WORLD_SLOT` invalidation tests).
A2. `nice -n 10 cargo test --release -p nocturne_samples` passes with 0 failures (including the new `terrain_stream` sample test).
A3. `nice -n 10 cargo build --release -p nocturne_lab` succeeds with 0 errors and 0 new warnings.
A4. Headless captures (under GPU flock):
    `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --capture mountains,forest,river_lake,coast,desert_oasis,grassland,proving_ground,overview --out /data/kestrel-scratch/w5-terrain/review2 --size 1280x800 --time-of-day 10`
    exits 0 with 0 wgpu errors and writes all 8 PNGs.
A5. Live 1920×1200 pipelined streaming benchmark (under GPU flock):
    `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --bench --seconds 4 --size 1920x1200 --drs off --pipelined`
    exits 0 with valid JSON, `avg_fps >= 60.0`, `peak_upload_ms < 2.0`, 0 wgpu errors.
A6. `nice -n 10 python3 -I tools/check_docs.py` exits 0 (`check_docs: ok`).

## Finishing

Do NOT run `git commit` or `git push`. Report exact files changed, test counts, capture paths, and full benchmark JSON summary.
