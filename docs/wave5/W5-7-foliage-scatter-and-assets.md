# W5-7: `nocturne_foliage` (Data-Driven Multi-Biome Scatter & Grass Rules) + Curated `ProcThreeTree` Multi-Biome Pack

Read these files FIRST (do NOT skip the Blueprint Bin guides!):
1. `AGENTS.md` (NOTE rule #1: hard two-part engine vs. game separation!)
2. `docs/WAVE5.md` and `docs/wave5/RESEARCH-foliage-and-rocks.md`
3. Blueprint Bin guides (MANDATORY — summarize in `docs/guide-notes/wave5-foliage.md`):
   - `/data/blueprintbin/library/guides/vegetation/procedural-scatter/procedural-scatter--hungryproton-scatter.md`
   - `/data/blueprintbin/library/guides/vegetation/procedural-tree-growth/procedural-tree-growth--samg-coder-procthreetree.md`
4. `docs/wave4/reports/treegen.md` (how `tools/treegen_export.mjs` exports offline plants)
5. `engine/crates/nocturne_terrain/src/{lib,coords,biomes,field}.rs`

Workspace root `R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d` (shared workspace; sibling agent W5-8 is concurrently editing `engine/crates/nocturne_render/` — strictly disjoint file ownership!).

## Goal

Build the reusable, data-driven engine crate `engine/crates/nocturne_foliage/` AND export a compact curated pack of 6 additional multi-biome `ProcThreeTree` species into `assets/plants/` so every biome of the 5 × 5 km world (Mountains, Forest, Desert & Oasis, Grassland, River/Lake) has authentic flora and rocks ready for Batch 3b rendering!

## Files you own

- `engine/crates/nocturne_foliage/README.md` (NEW) and `engine/crates/nocturne_foliage/src/{lib,palette,scatter,stream,presets}.rs`
- NEW: `docs/guide-notes/wave5-foliage.md`
- NEW asset exports under `assets/plants/<slug>/` (6 new species via `tools/treegen_export.mjs --actions glb`, keeping total `assets/plants/` under 130 MB!)
- Do NOT edit ANY `Cargo.toml`, `engine/crates/nocturne_render/*`, `engine/crates/nocturne_terrain/*`, `tools/lab/*`, or any `kestrel*` crate. Do NOT run `git commit/reset/checkout/stash`.

## What to build

### Part 1: Curated Multi-Biome Species Export (`tools/treegen_export.mjs`, offline — NO network, NO GPU lock needed!)
Check what already exists in `assets/plants/` (`blue-grama`, `canary-island-date-palm`, `creosote-bush`, `english-oak`, `red-sandstone`, `scots-pine`, `silver-birch-dead`) and `assets/props/` (`namaqualand_boulder_03/05/06`, `wild_rooibos_bush`, `dead_quiver_trunk`).
Export 6 additional biome species using `nice -n 10 node tools/treegen_export.mjs --plant "<Name>" --out /data/kestrel-scratch/w5-foliage/<slug> --seed <N> --actions glb` and copy ONLY the main `.glb` (plus `LICENSES.md` if generated, or a concise `LICENSES.md` citing ProcThreeTree MIT + species + seed!) into `assets/plants/<slug>/<slug>-<seed>.glb`:
1. `"Blue Spruce"` (`blue-spruce`, seed 107) — alpine conifer for Mountains
2. `"Western Sword Fern"` (`western-sword-fern`, seed 43) — forest floor undergrowth
3. `"Saguaro"` (`saguaro`, seed 19) — desert cactus
4. `"Golden Barrel Cactus"` (`golden-barrel-cactus`, seed 29) — desert ground cactus
5. `"Broadleaf Cattail"` (`broadleaf-cattail`, seed 61) — river/lake/oasis shoreline reeds
6. `"Granite Boulder"` (`granite-boulder`, seed 83) — mountain & forest rocks
*(If any exact species name differs slightly in `/data/kestrel-scratch/w4-W7/list.jsonl`, check `list.jsonl` for the exact spelling and pick the closest match!)*
Verify every new `.glb` loads cleanly via `nocturne_asset::load_glb` in a test or quick check (or inspect file size > 10 KB and valid `glTF` magic header!).

### Part 2: `engine/crates/nocturne_foliage/` (100% Generic Engine Crate + Data Preset)
1. **`palette.rs`** (100% game-agnostic data contract):
   - `#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)] pub struct SpeciesId(pub u16);`
   - `#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum FoliageClass { Tree, Shrub, Cactus, Fern, Rock, Reed }`
   - `pub struct SpeciesRule`:
     - `pub id: SpeciesId`, `pub name: String`, `pub asset_rel_path: String`, `pub class: FoliageClass`
     - `pub biome_affinity: [f32; 8]` (weight per `BiomeKind` index `0..8`)
     - `pub min_elevation: f32`, `pub max_elevation: f32`
     - `pub max_slope_deg: f32`
     - `pub min_moisture: f32`, `pub max_moisture: f32`
     - `pub min_water_depth: f32`, `pub max_water_depth: f32` (e.g. `0.0..=0.0` for dry land; `-0.05..=0.35` for shoreline cattails!)
     - `pub road_clearance_blend: f32` (reject if `sample.road_blend > road_clearance_blend || sample.dirt_track_blend > road_clearance_blend`)
     - `pub spacing_m: f32` (minimum center-to-center Poisson radius `r`!)
     - `pub scale_range: (f32, f32)`
     - `pub sink_m: f32` (buries base slightly into sloped ground so roots/rocks never float!)
     - `pub align_to_normal: f32` (`0.0` = upright trees, `0.3..0.8` = boulders/ferns hugging slopes)
     - `pub wind_scale: f32` (`0.0` for rocks, `1.0` for trees/ferns/reeds)
     - `pub casts_shadow: bool`
     - `pub max_draw_distance_m: f32` and `pub impostor_start_m: Option<f32>` (trees use impostors beyond e.g. `130 m`; small ferns/cacti fade out smoothly without impostors!)
   - `pub struct GrassBiomeRule`:
     - `pub density: f32` (`0.0..=1.0`), `pub min_height_m: f32`, `pub max_height_m: f32`, `pub blade_width_m: f32`
     - `pub base_color: [f32; 3]` (linear RGB), `pub tip_color: [f32; 3]` (linear RGB)
     - `pub wind_bend: f32`, `pub max_slope_deg: f32`
   - `pub struct FoliageBlueprint`:
     - `pub seed: u64`
     - `pub species: Vec<SpeciesRule>`
     - `pub grass: [GrassBiomeRule; 8]` (indexed by `BiomeKind::index()`, blended smoothly by `BiomeSample.weights`!)
     - Helper `pub fn sample_grass_at(&self, terrain: &WorldTerrain, x: f64, z: f64) -> GrassSample { pub height_y: f32, pub density: f32, pub blade_height: f32, pub blade_width: f32, pub base_rgb: [f32; 3], pub tip_rgb: [f32; 3], pub wind_bend: f32 }` (zero density on roads, proving ground, underwater, snow > 0.35, or cliffs exceeding `max_slope_deg` — ready to feed W5-8's GPU grass map!).

2. **`scatter.rs`** (Blueprint Bin `procedural-scatter--hungryproton-scatter.md`):
   - `pub struct FoliageInstance { pub stable_id: u64, pub species: SpeciesId, pub world_pos: WorldPos, pub yaw: f32, pub tilt_x: f32, pub tilt_z: f32, pub scale: f32, pub tint_shift: f32 }`
     - **`stable_id`** is derived strictly from `(seed, coord.tx, coord.tz, species.0, local_idx)` — NEVER depends on camera position!
   - `pub struct TileFoliage { pub coord: TileCoord, pub instances: Vec<FoliageInstance> }`
   - Implement exact **seeded Bridson Poisson disk scatter** over the tile's `[0, tile_size] × [0, tile_size]` domain using a 2D spatial grid (`cell = r / sqrt(2)`, `±2` cell stencil, `k = 15` candidates per active point, exact corrected `x-fast` stride `iz * nx + ix` from the Blueprint Bin guide, plus a multi-point fallback seed search across a coarse jittered grid so disconnected biome islands inside one tile are NEVER missed — fixing the guide's "Missing islands from single startup center" pitfall!).
   - Also implement `pub fn relax_positions_cpu(pts: &mut [Vec2], iterations: usize, initial_step: f32, decay: f32)` using the guide's **snapshot nearest-neighbor relaxation** (3 iterations, `0.01 * 0.5^k`, ascending-index tie order) with post-pass containment validation!
   - Filter every candidate against `terrain.sample_height`, `sample_normal`, `sample_biome`: enforce biome affinity probability, elevation range, slope limit, moisture, water depth, road/dirt exclusion, and flat-pad (Proving Ground) exclusion!
   - Target speed: `scatter_tile` for a single 128 m tile MUST run in **`< 3 ms`** in release mode!

3. **`stream.rs`**:
   - `pub struct FoliageCache`: stores `HashMap<TileCoord, TileFoliage>`, exposes `get_or_generate(&mut self, coord, terrain, blueprint) -> &TileFoliage`, `evict(&mut self, coord)`, `retain_coords`, `active_tiles()`, `total_instances()`.

4. **`presets.rs`** (Game/Test-ground data preset — strictly separated from engine algorithms!):
   - `pub fn test_ground_foliage(seed: u64) -> FoliageBlueprint`:
     - **Forest:** English Oak (`spacing 13 m`), Silver Birch (`spacing 16 m`), Western Sword Fern (`spacing 5.5 m`), Granite Boulder (`spacing 22 m`), lush dark forest grass (`density 0.55`).
     - **Mountains:** Scots Pine (`spacing 12 m`), Blue Spruce (`spacing 14 m`), Granite Boulder (`spacing 16 m`), short alpine grass (`density 0.35`, stops at snowline).
     - **Desert & Oasis:** Saguaro (`spacing 24 m`), Golden Barrel Cactus (`spacing 14 m`), Creosote Bush (`spacing 11 m`), Canary Island Date Palm (Oasis only, `spacing 9 m`), Red Sandstone & Namaqualand Boulder (`spacing 20 m`), sparse dry beige tufts (`density 0.18`).
     - **Grassland:** lush rolling meadow grass (`density 0.92`, height `0.35..0.75 m`, golden-green tips), scattered occasional Oak & rocks (`spacing 45 m`).
     - **River & Lake banks:** Broadleaf Cattail along moist/shallow banks (`spacing 3.5 m`), lush bank reeds grass (`density 0.80`).
     - **Proving Ground & Roads:** **0.0 density** (zero trees, rocks, or grass ever spawn on the Proving Ground pad or paved roads!).

5. **`README.md` + `docs/guide-notes/wave5-foliage.md`**:
   - `engine/crates/nocturne_foliage/README.md` with checked "Public types and functions" table.
   - `docs/guide-notes/wave5-foliage.md` citing `procedural-scatter--hungryproton-scatter` and `procedural-tree-growth--samg-coder-procthreetree` (adopted techniques, fixes to the guide's known pitfalls like multi-island seeding & x-fast stride, deviations, timings).

## Acceptance criteria (all must pass)

A1. All 6 new `ProcThreeTree` `.glb` files exist under `assets/plants/`, each > 10 KB with valid glTF magic `glTF`, and total `assets/plants/` size `< 140 MB`.
A2. `nice -n 10 cargo test --release -p nocturne_foliage -- --nocapture` passes with **at least 16 unit tests** covering:
    - Exact Blueprint Bin worked acceptance case for `relax_positions_cpu` (`[0.5, 0.5]` & `[1.5, 0.5]` -> exact `[0.4825, 0.5]` & `[1.5175, 0.5]` within `1e-5`!).
    - Minimum spacing invariant (`dist >= spacing_m - 1e-4` for every same-species pair on a tile).
    - Determinism: two calls to `scatter_tile` with same `(coord, seed)` produce bit-identical `TileFoliage` (same `stable_id`, `world_pos`, `scale`, `yaw`).
    - Multi-biome differentiation: Forest tile spawns Oaks/Birches/Ferns (zero Saguaro); Desert tile spawns Saguaro/Barrel Cactus/Creosote Bush (zero Oak/Spruce); Mountain tile spawns Scots Pine/Blue Spruce/Granite Boulder (zero Palm/Cactus); Oasis tile spawns Date Palms!
    - Zero contamination: Proving Ground tile `(0, 6)` has **0 trees, 0 rocks, 0 grass** (`density == 0.0`), and paved road samples have `density == 0.0` and zero placed trees!
    - `sample_grass_at` returns smooth blended colors and valid finite heights across all 8 biomes.
    - Performance test: `scatter_tile` on a dense Forest tile runs in `< 5 ms` in release mode (print measured ms!).
    - Second-world reusability test: build a custom `FoliageBlueprint` for a custom `TerrainBlueprint` (e.g. small island) and verify scatter works with zero engine changes!
A3. `nice -n 10 cargo build --release -p nocturne_foliage` succeeds with **0 warnings**.
A4. `nice -n 10 python3 -I tools/check_docs.py` exits 0 (`check_docs: ok`).
A5. Verify `engine/crates/nocturne_foliage/Cargo.toml` has ZERO `kestrel*`, `wgpu`, or `winit` dependencies.

## Finishing

Do NOT run `git commit` or `git push`. Report files created/modified, exported plant list + sizes, test counts, measured `scatter_tile` ms, and A1–A5 results.
