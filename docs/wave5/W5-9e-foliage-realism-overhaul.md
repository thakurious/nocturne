# W5-9e — Foliage Realism Overhaul: Fine Natural Meadow Grass, Multi-Species Diversity & Craggy Rocks

**Wave:** 5 (Batch 3b — Final Photorealism Pass)
**Owner:** Subagent (`opencode-go/deepseek-v4.1-flash`), reviewed by orchestrator
**Hard Architectural Rule:** Engine improvements (`grass.rs`, `grass.wgsl`) stay 100% generic and data-driven; species & biome palettes live purely in `nocturne_foliage/src/presets.rs` and `tools/lab/src/terrainscene.rs`.

---

## 1. Exact Problems to Fix (Owner Visual Review of Review 3)

1. **Grass looked like a cornfield:** blades were `10–13 cm` wide and up to `1.4 m` tall with harsh flat-shaded polygon kinks and stark brightness contrast against the smooth terrain beyond `56 m`.
2. **Single-tree clone fatigue:** Forest was almost 100% one `english-oak-42.glb` silhouette stamped hundreds of times; Mountains had only 2 conifers; Grassland had zero wildflower variety; Forest floor had no fallen logs.
3. **Smooth pale "potato" boulders:** `granite-boulder-83.glb` read like smooth pink-grey pebbles against crisp ferns and trunks, whereas we already have craggy Poly Haven photogrammetry boulders (`namaqualand_boulder_05`, `namaqualand_boulder_06`) in `assets/props/`.

---

## 2. Detailed Technical Specification

### Part 1 — Fine, Slender, Softly-Shaded Real Meadow Grass (`grass.rs`, `grass.wgsl`, `presets.rs`, `terrainscene.rs`)

Replace wide 12 cm corn-leaf ribbons with **delicate, fine, softly-lit real meadow grass & woodland turf**:

1. **11-Blade Fine Curved Tuft (`grass.rs` + `grass.wgsl`):**
   - Change each anchor instance from `7 blades × 7 vertices (105 indices)` to **`11 slender blades × 5 vertices (99 indices)`** (`55` vertices, `33` triangles max per tussock — FEWER indices than before, and on slender `1.8 cm × 30 cm` blades a 5-vertex quadratic Bézier curve `t ∈ {0.0, 0.45, 1.0}` is silky smooth!):
     - `blade_idx = vi / 5u`, `local_vi = vi % 5u`:
       - `0`: `t = 0.0, side = -1.0`
       - `1`: `t = 0.0, side = +1.0`
       - `2`: `t = 0.45, side = -1.0`
       - `3`: `t = 0.45, side = +1.0`
       - `4`: `t = 1.0, side = 0.0`
     - Local indices per blade `b` (`base = b * 5`): `[0,1,3, 0,3,2, 2,3,4]` (9 indices × 11 blades = `99` indices).
   - **True Real-World Grass Dimensions (ZERO CORN LEAVES!):**
     - In `presets.rs`:
       - **Grassland (`3`):** `density: 0.98`, `min_height_m: 0.16`, `max_height_m: 0.42` (natural ankle-to-knee meadow, NOT chest-high corn!), `blade_width_m: 0.017` (`1.7 cm`!), `base_color: [0.095, 0.145, 0.048]` (closely matched to Grassland terrain tint `[0.12, 0.18, 0.065]`!), `tip_color: [0.25, 0.33, 0.10]`.
       - **Forest (`1`):** `density: 0.92`, `min_height_m: 0.11`, `max_height_m: 0.28` (lush low woodland sedge/mossy floor woven beneath the ferns!), `blade_width_m: 0.016`, `base_color: [0.045, 0.080, 0.028]`, `tip_color: [0.14, 0.22, 0.065]`.
       - **Mountains (`0`):** `density: 0.45`, `min_height_m: 0.07`, `max_height_m: 0.20`, `blade_width_m: 0.013`, `base_color: [0.085, 0.115, 0.055]`, `tip_color: [0.20, 0.24, 0.12]`.
       - **Desert (`2`):** `density: 0.16`, `min_height_m: 0.10`, `max_height_m: 0.28`, `blade_width_m: 0.012`.
       - **RiverBed (`5`) & Oasis (`7`):** `density: 0.92`, `min_height_m: 0.22`, `max_height_m: 0.52`, `blade_width_m: 0.019`.
     - In `grass.wgsl`:
       - Remove the `1.55 + 0.65 * rnd_w` corn-leaf inflation! Use **`base_width = width_m * (0.85 + 0.45 * rnd_w) * width_lod`** (`~1.4–2.3 cm` at base near camera!), tapering finely along `pow(1.0 - t, 0.78)` so upper blades are delicate and wispy!
       - Keep natural height modulation subtle and realistic (`mix(0.55, 1.32, smoothstep(0.18, 0.82, h_wave))`, so Grassland peaks around `0.50–0.55 m` in lush drifts and drops to `0.15 m` in short patches — NEVER 1.4 m corn!).
       - Graceful organic arch (`arch` in `0.38 .. 0.95`), irregular scatter radius `0.03 .. 0.32 m` per blade so the 11 fine blades weave together seamlessly with neighboring tussocks!
   - **Soft AAA Grass Shading (Eliminate Faceted Paper Strips & Distant Brightness Step!):**
     - **Terrain-blended soft normal:** in `grass.wgsl`, blend the blade's curved geometric normal **`72%` toward `+Y` (`vec3f(0.0, 1.0, 0.0)`)** and keep only `28%` blade curvature + gentle `0.15 * side_sign` cross-blade fold! This removes harsh polygonal faceting AND makes the far grass match the terrain's diffuse irradiance!
     - **Subtle sunlit grass sheen + soft backlit subsurface glow:**
       - Add a subtle specular sun sheen on upper blade tips (`let h_vec = normalize(sun_l + v); let spec = pow(max(dot(n, h_vec), 0.0), 24.0) * 0.18 * t * sun_vis;`).
       - Warm sunlit translucency when looking toward the sun (`pow(clamp(dot(v, -sun_l), 0.0, 1.0), 2.5) * 0.48 * t * max(sun_vis, 0.15)`).
       - Soft root AO `mix(0.50, 1.0, pow(t, 0.6))` (not over-dark `0.26` which made the grass carpet read much darker than the bare terrain at distance!).
     - **Seamless Distance Fade & Color Harmony:**
       - In `terrainscene.rs`: `GRASS_RADIUS_M = 48.0`, `GRASS_GRID_N = 240` (`57,600` tufts × `11` fine blades = **`633,600` max blades**), `GRASS_SPAN_M = 136.0`, `GRASS_REBUILD_DIST_M = 14.0`.
       - Radius-relative LOD in `grass.wgsl`:
         - `cam_d <= 0.30 * radius` (~14.5 m): all **11** fine blades (`width_lod = 1.0`)
         - `0.30 * radius < cam_d <= 0.58 * radius` (~14.5..28 m): **6** blades (`width_lod = 1.38`)
         - `cam_d > 0.58 * radius` (~28..48 m): **3** blades (`width_lod = 1.85`)
       - Keep the world-space noise-warped `edge_dist` fade (`0.42 * radius .. 0.96 * radius`) and blend far blade albedo smoothly toward `in.base_rgb * 1.18` over `0.45 * radius .. 0.95 * radius` so the grass merges invisibly into the meadow!
   - **Terrain Ground Color Harmony (`engine/crates/nocturne_terrain/src/{biomes,blueprint}.rs`):**
     - Deepen `BiomeKind::Forest` tint slightly from `[0.10, 0.14, 0.07]` → `[0.068, 0.100, 0.042]` (rich dark woodland earth & moss instead of pale grey-green!) and refine `BiomeKind::Grassland` tint slightly from `[0.14, 0.22, 0.08]` → `[0.115, 0.175, 0.062]` so distant hills match the shaded 3D grass carpet seamlessly! (Update both `biomes.rs` `BiomeKind::tint()` and `blueprint.rs` `test_ground` profiles cleanly so `nocturne_terrain` tests stay 100% green!)

### Part 2 — Export 5 New Offline `ProcThreeTree` Species for Real Multi-Species Diversity

Run `nice -n 10 node tools/treegen_export.mjs` offline (zero network requests!) to export 5 new species into `assets/plants/` (with `LICENSES.md` MIT notices matching existing plant folders):
1. `assets/plants/european-beech/european-beech-53.glb` — `--plant "European Beech" --seed 53` (tall stately broadleaf Forest tree!)
2. `assets/plants/paper-birch/paper-birch-67.glb` — `--plant "Paper Birch" --seed 67` (**live leafy** white-barked Forest tree!)
3. `assets/plants/douglas-fir/douglas-fir-79.glb` — `--plant "Douglas Fir" --seed 79` (soaring Mountain conifer!)
4. `assets/plants/mossy-fallen-timber/mossy-fallen-timber-31.glb` — `--plant "Mossy Fallen Timber" --seed 31` (mossy decaying Forest floor logs!)
5. `assets/plants/oxeye-daisy/oxeye-daisy-19.glb` — `--plant "Oxeye Daisy" --seed 19` (wildflower patches across Grassland meadows!)
6. `assets/plants/blue-agave/blue-agave-41.glb` — `--plant "Blue Agave" --seed 41` (Desert succulent variety alongside Saguaros & Barrel Cacti!)

*(Verify each exported `.glb` loads cleanly with `nocturne_asset::load_glb_file` and has non-zero triangles and finite bounds! If any species fails to export cleanly, substitute a close species from `/data/kestrel-scratch/w4-W7/list.jsonl` such as `Red Maple`, `Siberian Fir`, or `White Clover` and report it.)*

### Part 3 — Wire Diverse Species & Craggy Poly Haven Rocks into `presets.rs` & `terrainscene.rs`

1. **Replace smooth pale boulders with craggy Poly Haven scanned rocks (`presets.rs` + `terrainscene.rs`):**
   - Point `"Granite Boulder"` (ids 4 & 14) to `assets/props/namaqualand_boulder_05/namaqualand_boulder_05.glb` (craggy scanned boulder!), and add a second craggy rock variant (`id 16`, `"Mossy Outcrop Rock"`, `assets/props/namaqualand_boulder_06/namaqualand_boulder_06.glb`) in Forest & Mountains!
   - In `terrainscene.rs`, tint Forest boulders cool mossy granite (`[0.54, 0.59, 0.50]`) and Mountain boulders cool alpine slate (`[0.62, 0.64, 0.66]`) so they NEVER look like pale pink potatoes!
2. **Add the 6 new species to `presets.rs` (`test_ground_foliage`):**
   - **Forest:**
     - `English Oak` (id 1): `spacing_m: 11.5`, `scale_range: (0.65, 1.38)` (no longer the only tree!)
     - `European Beech` (id 17, `impostor_start_m: Some(130.0)`, `max_draw_distance_m: 850.0`): `affinity(&[(1, 1.0)])`, `min_elevation: 8.0`, `spacing_m: 12.5`, `scale_range: (0.68, 1.42)`
     - `Paper Birch` (id 18, live leafy birch, `impostor_start_m: Some(130.0)`, `max_draw_distance_m: 800.0`): `affinity(&[(1, 0.95), (3, 0.08)])`, `min_elevation: 8.0`, `spacing_m: 14.5`, `scale_range: (0.65, 1.32)`
     - `Silver Birch` (id 2, dead snag): keep present for tests, raise `spacing_m: 58.0` (rare authentic dead snags!)
     - `Mossy Fallen Timber` (id 19, `FoliageClass::Rock` or `Shrub`, `casts_shadow: true`, `max_draw_distance_m: 140.0`): `affinity(&[(1, 0.9)])`, `spacing_m: 18.0`, `scale_range: (0.75, 1.45)`, `align_to_normal: 0.85`
   - **Mountains:**
     - `Douglas Fir` (id 20, `impostor_start_m: Some(140.0)`, `max_draw_distance_m: 900.0`): `affinity(&[(0, 1.0)])`, `min_elevation: 28.0`, `max_elevation: 182.0`, `spacing_m: 10.0`, `scale_range: (0.65, 1.48)`
     - Slightly relax `Scots Pine` (`spacing_m: 10.5`) & `Blue Spruce` (`spacing_m: 10.5`) so all 3 mountain conifers interweave into a rich, varied alpine timberline!
   - **Grassland:**
     - `Oxeye Daisy` (id 21, `FoliageClass::Fern`, `casts_shadow: false`, `max_draw_distance_m: 75.0`): `affinity(&[(3, 0.85)])`, `spacing_m: 4.5`, `scale_range: (0.65, 1.35)` (delicate white/gold wildflower clumps dotting the fine meadow grass!)
   - **Desert:**
     - `Blue Agave` (id 22, `FoliageClass::Shrub`, `casts_shadow: true`, `max_draw_distance_m: 140.0`): `affinity(&[(2, 0.9)])`, `spacing_m: 9.5`, `scale_range: (0.65, 1.45)`
     - `Wild Rooibos Bush` (id 23, `assets/props/wild_rooibos_bush/wild_rooibos_bush.glb`, `FoliageClass::Shrub`, `max_draw_distance_m: 150.0`): `affinity(&[(2, 0.75), (4, 0.55)])`, `spacing_m: 10.0`, `scale_range: (0.7, 1.4)`
3. **Keep `forest_floor`, `grassland_low`, `desert_close`, `mountain_pines` clean and unobstructed** (re-verify camera clearance against the new species so no tree trunk blocks the lens!).
4. **Verify 1920×1200 High DRS-off live bench stays `>= 65 FPS`** (target `>= 70 FPS`, hard floor `>= 60 FPS`) with all 9 impostor tree species baked!

---

## 3. Owned Files (Strict Scope)

Create / edit ONLY these files:
- `assets/plants/{european-beech,paper-birch,douglas-fir,mossy-fallen-timber,oxeye-daisy,blue-agave}/` (NEW exported GLBs + `LICENSES.md`)
- `engine/crates/nocturne_render/src/passes/grass.rs`
- `engine/crates/nocturne_render/src/shaders/grass.wgsl`
- `engine/crates/nocturne_terrain/src/biomes.rs` (only Forest & Grassland tint refinement)
- `engine/crates/nocturne_terrain/src/blueprint.rs` (only matching Forest & Grassland tint refinement)
- `engine/crates/nocturne_foliage/src/presets.rs`
- `engine/crates/nocturne_foliage/src/lib.rs` (ONLY if a preset test expectation needs updating)
- `tools/lab/src/terrainscene.rs`

Do NOT edit `Cargo.toml`, `kestrel*`, or run `git commit` / `git reset` / `git checkout` / `git stash`.

---

## 4. Acceptance Criteria (All Must Pass)

- **A1 — All Unit & GPU Tests Pass:**
  - `nice -n 10 cargo test --release -p nocturne_terrain -p nocturne_foliage -p nocturne_lab` — 0 failures.
  - `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo test --release -p nocturne_render -p nocturne_samples` — 0 failures.
  - `nice -n 10 python3 -I tools/check_docs.py` — exits 0.
- **A2 — Fresh 12-View Captures (Review 4):**
  - `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --capture mountains,forest,river_lake,coast,desert_oasis,grassland,proving_ground,overview,forest_floor,grassland_low,desert_close,mountain_pines --out /data/kestrel-scratch/w5-foliage/review4 --size 1280x800 --time-of-day 10.5`
  - 0 wgpu errors, all 12 non-black PNGs written to `/data/kestrel-scratch/w5-foliage/review4/`.
- **A3 — 1920×1200 Live Streaming Benchmark (High, DRS off, Pipelined):**
  - `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --bench --size 1920x1200 --preset high --pipelined --drs off --seconds 4`
  - 0 wgpu errors, `avg_fps >= 65.0` (hard floor `>= 60.0`), report full JSON including `pass_gpu_ms.grass`, `pass_gpu_ms.impostors`, and `foliage` stats.
