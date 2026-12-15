# W5-9b — Live Multi-Biome Foliage, Toroidal Grass & Impostor Integration + Engine Sample & Docs

**Wave:** 5 (Batch 3b, Part 2 — Live Demo Integration + Engine Documentation)
**Owner:** Subagent (`opencode-go/deepseek-v4.1-flash`), reviewed by orchestrator
**Depends on:** W5-7 (`nocturne_foliage`), W5-8 (`GrassField` + mip alpha-coverage), W5-9a (`ImpostorPass` + screen-door dither fade)
**Hard Architectural Rule:** `tools/lab/src/terrainscene.rs` is a game/demo showcase built strictly *from* `nocturne_terrain`, `nocturne_foliage`, `nocturne_asset`, and `nocturne_render` APIs; `engine/samples/src/foliage_world.rs` and `docs/ENGINE_GUIDE.md` document the generic engine APIs cleanly with zero Kestrel dependencies.

---

## 1. Purpose

Wire every piece of Batch 3 together into the live 5×5 km dynamic streaming terrain scene (`nocturne_lab --scene terrain`) and prove it both visually and in a 1920×1200 live streaming benchmark:
1. Load all multi-biome `ProcThreeTree` / boulder GLB assets referenced by `FoliageBlueprint::test_ground_foliage(42)` into `nocturne_render` (with mip alpha-coverage preservation and `_WIND` sway), and bake hemisphere octahedral impostors (`grid: 5, tile_size: 128`) for every tree species (`impostor_start_m.is_some()`).
2. Stream per-tile Poisson foliage via `FoliageCache` alongside `GpuTerrainPool`, with smooth complementary screen-door dither cross-fades between 3D trees and octahedral impostors, and smooth distance fade-outs for undergrowth/rocks/cacti — **zero popping, zero density flickering, zero frame stalls**.
3. Drive `GrassField` + camera-centered `GrassPatchData` (`128 × 128`, `160 m` span, `radius_m = 55.0`, `grid_n = 208`) directly from `FoliageBlueprint::sample_grass_at`, rebuilt only when the camera moves `> 18 m` from the patch center (with multi-threaded strip fill so rebuilds take `< 2 ms`).
4. Add 4 close-up ground-level biome showcase views (`forest_floor`, `grassland_low`, `desert_close`, `mountain_pines`) and an env-gated consecutive-frame motion sequence (`NOCTURNE_TERRAIN_MOTION_FRAMES`) so the orchestrator can visually audit foliage stability in motion.
5. Add a Kestrel-free engine proof sample `engine/samples/src/foliage_world.rs` and document `nocturne_foliage`, `GrassField`, `ImpostorPass`, and dither fade in `docs/ENGINE_GUIDE.md` and `docs/guide-notes/wave5-foliage.md`.

---

## 2. Owned Files (Strict Scope)

Create / edit ONLY these files:
- `tools/lab/src/terrainscene.rs` (wire foliage assets, impostor baking, `FoliageCache` streaming, `GrassField`/`GrassPatchData`, complementary dither LOD/distance fades, 4 new close-up views, `NOCTURNE_TERRAIN_MOTION_FRAMES`, foliage bench JSON metrics)
- `engine/samples/src/foliage_world.rs` (NEW — concise, runnable, Kestrel-free sample demonstrating `FoliageBlueprint`, `FoliageCache`, `GrassField`/`GrassPatchData`, `Renderer::bake_impostor`, and `ImpostorInstance`)
- `engine/samples/src/lib.rs` (export `pub mod foliage_world;`)
- `engine/samples/Cargo.toml` (add `nocturne_foliage = { workspace = true }` if not already present)
- `docs/ENGINE_GUIDE.md` (add `nocturne_foliage` section + update `nocturne_render` table with `GrassField`, `GrassPatchData`, `bake_impostor`, `ImpostorInstance`, `ImpostorDesc`, `ImpostorMeta`; include sourced code block from `engine/samples/src/foliage_world.rs`)
- `docs/guide-notes/wave5-foliage.md` (append `grass-rendering--brunosimon-folio-2025` and `tree-impostor-capture--samg-coder-procthreetree` design & verification notes)

Do NOT edit `nocturne_render`, `nocturne_foliage`, `nocturne_terrain`, `kestrel*`, or root `Cargo.toml`. Do NOT run `git commit`, `git reset`, `git checkout`, or `git stash`.

---

## 3. Technical Specification

### 3.1 Asset Loading & Impostor Baking in `TerrainScene::new`

1. Construct `blueprint = FoliageBlueprint::test_ground_foliage(42)`.
2. Resolve the workspace asset directory cleanly: try `PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")`, falling back to `std::env::current_dir()` if needed, so `assets/plants/...` resolves whether run via `cargo run` or directly from `target/release/nocturne_lab`.
3. Deduplicate `SpeciesRule::asset_rel_path` (e.g. Granite Boulder is shared by SpeciesId 4 and 14) so each `.glb` is loaded, uploaded, and (when needed) impostor-baked only ONCE.
4. Load each unique `.glb` via `nocturne_asset::load_glb_file`. Sum total materials across all unique models and call `renderer.reserve_hero_materials(total_mats)` BEFORE creating materials (and `renderer.reserve_materials(4)` for terrain!).
5. For each loaded model:
   - Compute `bounds = model_bounds(&model)`, `cx = 0.5 * (bounds.min.x + bounds.max.x)`, `cz = 0.5 * (bounds.min.z + bounds.max.z)`, `placement = Mat4::from_translation(Vec3::new(-cx, -bounds.min.y, -cz))` (centers horizontally and seats lowest vertex at `y = 0`).
   - Create imported materials (`renderer.create_imported_material(&ImportedMaterialDesc { ... })` preserving `alpha_cutoff` and `double_sided`).
   - Upload each part mesh (`renderer.upload_mesh(&part.mesh)`) and store `{ mesh, material, local: placement * part.local.matrix(), has_wind: part.has_wind }`.
   - For every species whose `rule.impostor_start_m.is_some()` (the 5 tree species):
     - Build `Vec<ImpostorBakePart>` using each part's `{ mesh, material, local: placement * part.local.matrix() }`.
     - Bake via `renderer.bake_impostor(&bake_parts, &ImpostorDesc { grid: 5, tile_size: 128, yaw_rad: 0.0, alpha_cutoff: 0.45 })`.
     - Log or store the baked `ImpostorId` on the species asset record.

### 3.2 Streaming Foliage Tiles & Zero-Pop Distance / Impostor Transitions

1. `TerrainScene` owns:
   - `blueprint: FoliageBlueprint`
   - `foliage_cache: FoliageCache`
   - `impostors: Vec<ImpostorInstance>`
   - `prev_render_origin: WorldPos` (to compute exact `prev_transform` / `prev_position` for TAA velocity; on origin-shift frames, `prev == cur`).
2. **Desired foliage tiles:**
   - Compute `max_radius = blueprint.species.iter().map(|s| s.max_draw_distance_m).fold(0.0f32, f32::max)` (520 m).
   - Tile grid size is `TILE_WORLD_SIZE` (256 m). Enumerate all `TileCoord { tx, tz }` whose center is within `max_radius + 200.0` m of camera XZ (clipped to terrain map bounds).
   - Sort missing tiles by squared distance to camera XZ.
   - In `prewarm(...)`: generate ALL missing desired tiles synchronously so captures never have missing trees.
   - In live `frame(...)`: generate at most **1 missing foliage tile per frame** (nearest first!) so CPU scatter (~1.8 ms/tile) never stalls the 60+ FPS bench!
   - Evict cached tiles further than `max_radius + 320.0` m via `foliage_cache.retain_coords(&keep)`.
3. **Emitting `MeshInstance`s and `ImpostorInstance`s each frame:**
   - For each cached tile in deterministic sorted `TileCoord` order, iterate `tile.instances`:
     - `rel = inst.world_pos.relative_to(render_origin)`
     - `prev_rel = if shifted { rel } else { inst.world_pos.relative_to(prev_render_origin) }`
     - `dist = (rel - cam_rel).length()`
     - Look up `rule` and loaded asset. Skip if `dist >= rule.max_draw_distance_m`.
     - Build natural linear RGB tint from `inst.tint_shift`: `let s = inst.tint_shift * 0.07; let rgb = [1.0 + s * 0.6, 1.0 + s, 1.0 - s * 0.5];`.
     - Build base world transform `T(rel) * R_z(tilt_z) * R_x(tilt_x) * R_y(yaw) * S(scale)` (and matching `prev_base` using `prev_rel`).
     - **If species has a baked impostor (`rule.impostor_start_m = Some(imp_start)`):**
       - Cross-fade band: `x0 = (imp_start - 12.0).max(20.0)`, `x1 = imp_start + 12.0` (24 m smooth complementary dissolve!).
       - If `dist < x1`:
         - `mesh_alpha = ((x1 - dist) / (x1 - x0)).clamp(0.0, 1.0)`
         - For each asset part:
           - `let mut mi = MeshInstance::new(part.mesh, part.material, base * part.local);`
           - `mi.prev_transform = prev_base * part.local;`
           - `mi.tint = [rgb[0], rgb[1], rgb[2], mesh_alpha];`
           - `let mut flags = InstanceFlags::NONE;`
           - `if rule.casts_shadow && dist < 145.0 { flags = flags | InstanceFlags::CAST_SHADOW; }`
           - `if part.has_wind && rule.wind_scale > 0.01 && dist < 110.0 { flags = flags | InstanceFlags::WIND; }`
           - `mi.flags = flags;`
           - push `mi` to `self.instances`.
       - If `dist > x0`:
         - `let mut imp = ImpostorInstance::new(impostor_id, rel, inst.scale, inst.yaw);`
         - `imp.prev_position = prev_rel;`
         - `imp.tint = rgb;`
         - If `dist < x1`:
           - `imp = imp.with_fade_in(((dist - x0) / (x1 - x0)).clamp(0.0, 1.0));`
         - Else if `dist > rule.max_draw_distance_m - 35.0`:
           - `imp = imp.with_fade_out(((rule.max_draw_distance_m - dist) / 35.0).clamp(0.0, 1.0));`
         - push `imp` to `self.impostors`.
     - **If species has NO impostor (ferns, shrubs, cacti, reeds, boulders):**
       - `fade_start = (rule.max_draw_distance_m - 20.0).max(0.0)`
       - `alpha = ((rule.max_draw_distance_m - dist) / 20.0).clamp(0.0, 1.0)`
       - Emit each part with `tint = [rgb[0], rgb[1], rgb[2], alpha]`, `CAST_SHADOW` when `rule.casts_shadow && dist < 120.0`, `WIND` when `part.has_wind && rule.wind_scale > 0.01 && dist < 85.0`.

### 3.3 Camera-Centered GPU Toroidal Bézier Grass (`GrassField` + `GrassPatchData`)

1. Parameters:
   - `GRASS_RADIUS_M = 55.0`
   - `GRASS_GRID_N = 208` (`43,264` blades)
   - `GRASS_MAP_SIZE = 128`
   - `GRASS_SPAN_M = 160.0` (1.25 m texels; `±80 m` around patch center gives `25 m` buffer beyond `55 m` grass radius!)
   - `GRASS_REBUILD_DIST_M = 18.0`
2. Store `grass_patch: Arc<GrassPatchData>`, `grass_patch_world_origin: (f64, f64)`, `grass_patch_valid: bool`, `grass_revision: u64`, `grass_rebuilds: u64`.
3. When `!grass_patch_valid` or `hypot(cam_world.x - patch_center_x, cam_world.z - patch_center_z) > GRASS_REBUILD_DIST_M`:
   - Snap new `patch_center` to an integer multiple of `4.0 m` near `(cam_world.x, cam_world.z)` so texel grid stays aligned during motion!
   - `world_origin = (patch_center_x - 0.5 * GRASS_SPAN_M as f64, patch_center_z - 0.5 * GRASS_SPAN_M as f64)`.
   - Fill `height_density`, `color_wind`, `tip_color` across `128 × 128` texels using `std::thread::scope` (4 horizontal row strips, 32 rows each) calling `blueprint.sample_grass_at(&terrain, wx, wz)` at texel center `wx = origin_x + (ix + 0.5) * texel_m`, `wz = origin_z + (iz + 0.5) * texel_m`!
   - Encode linear `[0..1]` colors to unorm8 `(c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8`.
   - Bump `grass_revision += 1`, `grass_rebuilds += 1`, set `grass_patch_valid = true`.
4. Every frame, ensure `grass_patch.origin_xz` reflects render-space `[(world_origin.0 - render_origin.x) as f32, (world_origin.1 - render_origin.z) as f32]` (updating `origin_xz` cleanly if `OriginShifter` snapped, without bumping `revision` if world texels didn't change!), and pass:
   ```rust
   grass: Some(&self.grass_field), // center_xz = [cam_rel.x, cam_rel.z]
   impostors: &self.impostors,
   ```
   in `RenderFrame`.

### 3.4 Showcase Views, Motion Sequence & Bench Metrics

1. Keep all 8 existing `VIEWS` names and positions untouched, AND add 4 low-altitude showcase views (verify every camera stays well above ground and looks into populated biome areas!):
   - `forest_floor`: low-altitude forest view (`eye_dy: 3.2`, inside the Forest quadrant looking across oaks, birches, ferns, boulders, and grass blades)
   - `grassland_low`: low-altitude grassland view (`eye_dy: 2.2`, inside Grassland looking across dense Bézier grass blades toward scattered oaks & mountains)
   - `desert_close`: low-altitude desert view (`eye_dy: 3.5`, inside Desert looking at saguaros, golden barrel cacti, creosote bushes, sandstone rocks, toward the oasis)
   - `mountain_pines`: low-altitude mountain slope view (`eye_dy: 6.0`, inside Mountains looking through Scots pines, blue spruces, granite boulders toward snowy peaks)
2. In `run_capture`, support optional env var `NOCTURNE_TERRAIN_MOTION_FRAMES`:
   - If unset or `<= 1`: unchanged single PNG `{name}.png`.
   - If set to `N > 1` (e.g. `6`): after convergence, step the camera smoothly forward along its horizontal forward vector by `1.2 m` per step (re-sampling ground height + `eye_dy` so height above ground stays smooth) advancing `time += 1.0 / 30.0` (2 ticks per shot, advancing wind too!) and save `{name}_f00.png .. {name}_f{N-1:02}.png` alongside `{name}.png`.
3. In `run_bench`, include a `"foliage"` object in `extra` JSON alongside `"terrain_streaming"`:
   `"foliage": {"tiles_cached": ..., "mesh_instances_avg": ..., "impostor_instances_avg": ..., "grass_blades": ..., "grass_rebuilds": ..., "impostor_species": ...}`.

### 3.5 Engine Sample & Documentation

1. Create `engine/samples/src/foliage_world.rs` (exported from `engine/samples/src/lib.rs`, with a unit test or runnable `pub fn run()`):
   - Minimal, 100% Kestrel-free example constructing a small custom `TerrainBlueprint` + `WorldTerrain`, a minimal `FoliageBlueprint` + `FoliageCache`, building a `GrassPatchData` + `GrassField`, baking a simple synthetic tree into an `ImpostorId` via `Renderer::bake_impostor`, and rendering a frame with `ImpostorInstance` + `GrassField`!
2. Update `docs/ENGINE_GUIDE.md`:
   - Add `GrassField`, `GrassPatchData`, `Renderer::bake_impostor`, `ImpostorDesc`, `ImpostorBakePart`, `ImpostorMeta`, `ImpostorInstance` to the `nocturne_render` table.
   - Add a `## nocturne_foliage` chapter following the exact structure of `nocturne_terrain` (What it does, What it does not do, Types and functions table, Minimal working example sourced from `engine/samples/src/foliage_world.rs`, Units & conventions, Costs, Mistakes that fail silently).
3. Append W5-8 (`grass-rendering--brunosimon-folio-2025`) and W5-9 (`tree-impostor-capture--samg-coder-procthreetree`) implementation notes to `docs/guide-notes/wave5-foliage.md`.

---

## 4. Acceptance Criteria (All Must Pass)

- **A1 — Build & Unit Tests:**
  - `nice -n 10 cargo test --release -p nocturne_lab` passes (including updated view tests verifying all 12 views are unique, include the original 8 + 4 close-ups, and stay above ground).
  - `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo test --release -p nocturne_samples` passes (including `foliage_world`).
  - `nice -n 10 python3 -I tools/check_docs.py` exits 0 with 0 errors.
- **A2 — Live Multi-Biome Capture (All 12 Views):**
  - `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- capture --scene terrain --views mountains,forest,river_lake,coast,desert_oasis,grassland,proving_ground,overview,forest_floor,grassland_low,desert_close,mountain_pines --out /data/kestrel-scratch/w5-foliage/views --size 1280x800 --time 10.5`
  - Exits 0 with **0 wgpu validation errors** and writes all 12 non-black PNGs.
  - Report active foliage tile count, 3D foliage instances, impostor instances, and draw calls per view.
- **A3 — Motion Sequence Capture:**
  - `NOCTURNE_TERRAIN_MOTION_FRAMES=6 flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- capture --scene terrain --views forest_floor,grassland_low --out /data/kestrel-scratch/w5-foliage/motion --size 1280x800 --time 10.5`
  - Exits 0 with 0 wgpu errors and writes `forest_floor_f00.png..f05.png` and `grassland_low_f00.png..f05.png`.
- **A4 — 1920×1200 Live Streaming Benchmark (Performance Target):**
  - `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- bench --scene terrain --size 1920x1200 --preset high --pipelined --drs off --seconds 4`
  - Exits 0 with **0 wgpu errors**, valid single-line JSON including `"terrain_streaming"` and `"foliage"` blocks, `avg_fps >= 55.0` (target `>= 60.0`), `peak_upload_ms < 8.0`, and bounded `mesh_pool_count`.
