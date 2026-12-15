# W5-3c: Dynamic GPU Streaming Terrain (`Renderer::update_mesh` + `nocturne_lab --scene terrain`)

Read these files FIRST:
1. `AGENTS.md` and `docs/WAVE5.md`
2. Blueprint Bin guide: `/data/blueprintbin/library/guides/big-terrain/terrain-lod/terrain-lod--reanschwarzer1-somniumengine.md` and `/data/blueprintbin/library/guides/big-terrain/planet-terrain/planet-terrain--hoimar-planet-generator.md`
3. `engine/crates/nocturne_render/src/resources.rs` (lines 1–260: `LodRange`, `MeshRecord`, `MeshPool`)
4. `engine/crates/nocturne_render/src/renderer.rs` (`upload_mesh`, `upload_mesh_lods`, `mesh_count`)
5. `engine/crates/nocturne_terrain/src/{lib,coords,field,mesh,stream}.rs` (read-only! Sibling agent W5-3b is concurrently hardening `nocturne_terrain` — do NOT edit `nocturne_terrain`!)
6. `tools/lab/src/{main,cli,waterscene,app}.rs` and `tools/lab/src/modes/{capture,bench}.rs`

Workspace root `R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d` (shared workspace; sibling agent W5-3b is concurrently editing `nocturne_terrain` — strictly disjoint file ownership!).

## Goal

Make Nocturne's 5 × 5 km `nocturne_terrain` **render live, dynamically, and lag-free on the GPU** with:
1. **Zero-allocation, zero-leak GPU mesh slot reuse** in `nocturne_render` (`MeshPool::update_in_place` + `Renderer::update_mesh`), so flying across a 5×5 km world forever reuses fixed-capacity vertex/index slots via `queue.write_buffer` with ZERO VRAM growth and ZERO reallocation stutters.
2. **Dynamic streaming terrain scene (`--scene terrain`) in `nocturne_lab`** supporting:
   - `--list-views --scene terrain`
   - `--capture <views> --scene terrain --out <dir> ...` (8 named camera views covering all biomes & roads)
   - `--bench --scene terrain --seconds 4 [--pipelined] [--drs on|off]` (dynamic high-speed 180 m/s fly-through across multiple biomes triggering real-time background tile streaming, LOD swaps, evictions, and `OriginShifter` snaps!)
   - Interactive windowed play (`nocturne_lab --scene terrain`) with free-fly camera streaming tiles live around the viewer!

## Files you own

- `engine/crates/nocturne_render/src/resources.rs` (add `vertex_cap`/`index_cap` to `LodRange` and `MeshPool::update_in_place` + unit tests; additive only!)
- `engine/crates/nocturne_render/src/renderer.rs` (add `pub fn update_mesh(&mut self, id: MeshId, mesh: &MeshData) -> Result<(), String>`)
- `engine/crates/nocturne_render/README.md` (add `update_mesh` if appropriate; verify `check_docs.py` stays green)
- NEW: `tools/lab/src/terrainscene.rs`
- MODIFY: `tools/lab/src/main.rs`, `tools/lab/src/cli.rs`, `tools/lab/src/modes/capture.rs`, `tools/lab/src/modes/bench.rs`, `tools/lab/src/app.rs` (`tools/lab/Cargo.toml` ALREADY has `nocturne_terrain = { workspace = true }` — do NOT edit any `Cargo.toml`!)
- Do NOT edit `engine/crates/nocturne_terrain/*` or any `kestrel*` crate. Do NOT run `git commit/reset/checkout/stash`.
- **Important compatibility note:** sibling agent W5-3b is concurrently adding fields with defaults (`enable_erosion`, `hysteresis_m`, etc.) to `TerrainConfig`, `StreamConfig`, and `StreamStats`. ALWAYS construct `TerrainConfig` / `StreamConfig` with `..Default::default()` (never exhaustive struct literals or exhaustive struct destructuring!). Implement and test Part 1 (`nocturne_render`) first; if a later `nocturne_lab` build hits a transient error inside `nocturne_terrain`, wait a few seconds and retry without touching `nocturne_terrain`.

## What to build

### Part 1: In-place GPU mesh slot reuse in `nocturne_render`
1. In `engine/crates/nocturne_render/src/resources.rs`:
   - Add `pub vertex_cap: u32` and `pub index_cap: u32` to `LodRange` (initialized to the uploaded vertex/index count in `upload_level`).
   - Add `pub fn update_in_place(&mut self, queue: &wgpu::Queue, id: MeshId, mesh: &MeshData) -> Result<(), String>`:
     - Looks up `self.meshes.get_mut(id.0 as usize)` (returns `Err` if invalid `MeshId`).
     - Packs vertices/indices using the exact same conversion logic as `upload_level` (extract a clean helper `pack_mesh(mesh: &MeshData) -> (Vec<Vertex>, Vec<u32>, Aabb, Vec3, f32)` shared by `upload_level` and `update_in_place`!).
     - Checks `verts.len() as u32 <= rec.lods[0].vertex_cap && indices.len() as u32 <= rec.lods[0].index_cap`; if exceeded, returns `Err(...)` (never corrupts neighboring slots!).
     - Writes directly into `self.vbuf` at byte offset `rec.lods[0].base_vertex as u64 * VERTEX_STRIDE` and `self.ibuf` at byte offset `rec.lods[0].first_index as u64 * 4` via `queue.write_buffer`!
     - Updates `rec.lods[0].index_count = indices.len() as u32`, `rec.bounds`, `rec.center`, `rec.radius`.
2. In `engine/crates/nocturne_render/src/renderer.rs`:
   - Expose `pub fn update_mesh(&mut self, id: MeshId, mesh: &MeshData) -> Result<(), String>` delegating to `self.meshes.update_in_place(&self.queue, id, mesh)`.

### Part 2: Live Dynamic Streaming Terrain Scene (`tools/lab/src/terrainscene.rs`)
1. **`--scene terrain` wiring** (same clean pattern as `--scene water` in `waterscene.rs`):
   - In `cli.rs`: accept `"terrain"` in `--scene test|level|water|terrain` (storing a clean marker or enum/field, keeping `--scene test|level|water` 100% intact!).
   - In `modes/capture.rs` (`list_views` and `run`), `modes/bench.rs`, and `app.rs`: route `--scene terrain` to `terrainscene`.
2. **Zero-leak GPU Tile Pool (`GpuTerrainPool`)**:
   - Holds `terrain: Arc<WorldTerrain>`, `streamer: TerrainStreamer`, `shifter: OriginShifter` (`snap_step = 256.0`, `threshold = 512.0`).
   - Maintains:
     - `active: HashMap<TileCoord, ActiveTile { mesh: MeshId, lod: u8, origin: WorldPos }>`
     - `free_slots: [Vec<MeshId>; 5]` (one free-list per LOD `0..=4`!)
     - Counters: `total_uploads: u64`, `total_reuses: u64`, `total_evictions: u64`, `origin_shifts: u64`.
   - When `step = streamer.update(focus)` returns:
     - For each `coord` in `step.unloaded`: remove from `active`, push its `mesh` back onto `free_slots[old.lod as usize]` (increment `total_evictions`).
     - For each `tile` in `step.ready_tiles`:
       - If `coord` is already in `active` with the **same LOD**: call `renderer.update_mesh(slot, &tile.mesh)` in place!
       - If `coord` is already in `active` with a **different LOD**: return old `mesh` to `free_slots[old.lod as usize]`, acquire a slot for `tile.lod` (pop from `free_slots[tile.lod as usize]` and call `renderer.update_mesh`, OR if free-list empty, call `renderer.upload_mesh(&tile.mesh)` once!), and store in `active`!
       - If `coord` is new: pop from `free_slots[tile.lod as usize]` + `update_mesh`, or `upload_mesh` if free-list empty!
   - **Camera-relative transforms**: every frame, pass `shifter.update(focus_world)` (returns whether shifted); emit one `MeshInstance` per active tile with `model = Mat4::from_translation(tile.origin.relative_to(shifter.origin))`, `prev_model` using the previous frame's relative offset (or same `model` on the frame an origin shift occurs so motion vectors don't smear TAA — even better: reset TAA history or set `prev_model = model` on origin shift frames!).
   - **Terrain material**: generate a crisp procedural neutral-bright rock/soil/grit triplanar PBR material (using `nocturne_procgen::texgen` or procedural tileable noise normal + roughness + subtle luminance-only grain albedo around `0.85..1.0` so vertex biome colours shine accurately without muddying; `triplanar: true`, `uv_scale: 0.25` repeats/m so `256 m` origin shifts are exact integer UV multiples -> ZERO texture jump!). Set `casts_shadow: true` on near tiles (LOD 0..=2) and `false` on far horizon tiles (LOD 3..=4) to keep shadow pass super fast!
   - **Water surfaces** (so Coast, Lake, and Oasis look alive with real reflections!): add `WaterPlane` / `WaterConfig` entries to `RenderFrame` positioned camera-relatively (`WorldPos::new(..., surface_y, ...).relative_to(shifter.origin)`) for:
     - Ocean along the south coast (`z` around `2000..2600`, `y = 0.0`, waves enabled)
     - Mountain lake basin (`center ≈ (-100, lake_y, -150)`, calm water)
     - Desert oasis pond (`center ≈ (1600, oasis_y, -100)`, calm water)
     (Read exact lake/oasis coords/levels from `terrain.sample_biome(...)` so water height matches the terrain automatically!)
3. **8 Named Capture Views (`terrainscene::VIEWS`)**:
   Evaluate ground height via `terrain.sample_height(x, z)` so cameras NEVER clip underground!
   - `mountains`: NW mountains looking across peaks, snow line, and switchback road (e.g. eye ~`(-950, h+70, -950)` looking NW toward `(-1650, h+40, -1650)`).
   - `forest`: foothills forest looking across rolling ridges and main loop road.
   - `river_lake`: overlooking the lake basin & river channel flowing SE.
   - `coast`: south beach looking out over the sea & shoreline (`z ≈ 1950` looking south).
   - `desert_oasis`: eastern dunes overlooking the oasis pond and flat compound pad.
   - `grassland`: SW rolling meadows & road curve.
   - `proving_ground`: centre-south flat 1000×500 m pad and 1.5 km straight road.
   - `overview`: high aerial vantage (`y = 650 m`) looking across multiple biomes and the road loop.
   For `--capture`: pre-warm `TerrainStreamer` synchronously for each view (call `update` in a tight bounded loop with short sleep until `pending_jobs == 0 && ready_backlog == 0`, max ~3 s timeout) so every capture renders with **100% loaded LODs and zero holes**!
4. **Live Dynamic Streaming Benchmark (`--bench --scene terrain --seconds 4`)**:
   - Flies smoothly along a 5×5 km multi-biome spline at **~180 m/s** (~720 m covered in 4 s, crossing Proving Ground → River/Lake → Forest → Mountains foothills!), keeping the camera `60 m` above `terrain.sample_height(x, z)`.
   - Streams tiles LIVE every frame with `max_uploads_per_frame = 2` (NO pre-loading the whole route — only warm up the starting point for `WARMUP_FRAMES`!).
   - Prints ONE JSON object on stdout containing standard bench metrics (`frame_ms`, `avg_fps`, `gpu_ms_avg`, `render_cpu_ms_avg`, `draw_calls_avg`, `triangles_avg`, `pass_gpu_ms`) PLUS a `"terrain_streaming"` object:
     `{"active_tiles_avg", "tiles_uploaded", "tiles_reused", "tiles_evicted", "origin_shifts", "mesh_pool_count", "peak_upload_ms"}`!
   - Also support `--pipelined` (2 frames in flight, same as `kestrel --bench --pipelined`)!

## Acceptance criteria (all must pass)

A1. `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo test --release -p nocturne_render` passes with 0 failures, including a new unit/GPU test verifying `Renderer::update_mesh` updates vertices/bounds in place without increasing `mesh_count()` and rejects oversized meshes cleanly.
A2. `nice -n 10 cargo build --release -p nocturne_lab` succeeds with 0 errors and 0 new warnings.
A3. `nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --list-views` prints all 8 views and exits 0.
A4. Headless capture check (under GPU flock):
    `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --capture mountains,river_lake,coast,desert_oasis,proving_ground,overview --out /data/kestrel-scratch/w5-terrain/views --size 1280x800 --time-of-day 10`
    exits 0 with 0 wgpu errors and writes all 6 non-black PNGs.
A5. Live dynamic streaming fly-through benchmark (under GPU flock):
    `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --bench --seconds 4 --size 1280x800 --drs off`
    exits 0 with valid JSON showing live `tiles_uploaded > 0`, bounded `mesh_pool_count`, and zero wgpu errors.
A6. `nice -n 10 python3 -I tools/check_docs.py` exits 0 (`check_docs: ok`).

## Finishing

Do NOT run `git commit` or `git push`. Report:
1. Exact files created/modified.
2. Exact test counts, capture paths + sizes, and the full benchmark JSON summary (frame_ms avg/p95/p99, gpu_ms_avg, pass breakdown, terrain_streaming stats).
