# W5-3d: Data-Driven `TerrainBlueprint` + Fix Visual Sculpt & Erosion Defects (`nocturne_terrain`)

Read these files FIRST:
1. `AGENTS.md` (NOTE THE NEW FIRST RULE: Hard two-part engine vs. game separation!)
2. `docs/WAVE5.md`
3. `engine/crates/nocturne_terrain/src/{lib,coords,biomes,roads,field,mesh,stream}.rs`

Workspace root `R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d` (shared workspace; sibling agent W5-3e is concurrently editing `nocturne_render`, `tools/lab`, `engine/samples`, and `docs/ENGINE_GUIDE.md` — strictly disjoint file ownership!).

## Goal

Fix every terrain shape & erosion defect found during the orchestrator's visual review of the 8 biome captures, AND refactor `nocturne_terrain` to obey the owner's **hard two-part separation rule**:
1. **Engine part (`TerrainBlueprint`):** `WorldTerrain::from_blueprint(bp: TerrainBlueprint)` builds ANY multi-biome world purely from data (world size, tile size, sea level, erosion config, list of biome zones with elevation/noise profiles, flat pads, organic lakes, rivers, roads) — so any future game (volcanic island, alpine rally, canyon RPG, desert) passes a `TerrainBlueprint` without touching engine code!
2. **Test-ground preset:** `TerrainBlueprint::test_ground(seed: u64)` produces the 5 × 5 km test ground (`ROADMAP.md` §11) as a pure data preset (`WorldTerrain::new(config)` stays as a thin wrapper calling `from_blueprint(TerrainBlueprint::test_ground(...))` so all existing callers continue compiling!).

## Files you own

- `engine/crates/nocturne_terrain/src/blueprint.rs` (NEW)
- `engine/crates/nocturne_terrain/src/{lib,biomes,roads,field,mesh}.rs`
- `engine/crates/nocturne_terrain/README.md`
- Do NOT edit `Cargo.toml`, `nocturne_render`, `tools/lab`, `engine/samples`, `docs/ENGINE_GUIDE.md`, or any `kestrel*` crate. Do NOT run `git commit/reset/checkout/stash`.

## Visual review defects you MUST fix (every single one was observed in the rendered PNGs!)

### Defect 1 — Stalagmite / "Bed of Nails" Mountains + Right-Edge Vertical Cliff Wall (`field.rs`)
Visual review of `mountains.png` and `forest.png` showed narrow vertical spikes sticking up like needles and a giant straight vertical cliff wall near the edge of the mountains.
**Exact root causes found in `field.rs`:**
1. **Erosion unit bug (lines 486–550):** SebLague hydraulic erosion assumes height in **grid-cell units** (`~0..1` per cell), NOT raw metres (`0..300 m`)! Running directly in metres made `delta_h = -40`, `speed = 12.7`, `capacity = 2032`, causing single droplets to dig 40 m holes and pile 50 m stalagmite pillars (`RMS delta = 11.56 m`) plus a vertical wall along the `EROSION_RADIUS` border!
   - **Fix:** Normalize heights by dividing by `EROSION_CELL` (`20.0 m`) BEFORE running droplet simulation (so `gx, gz` are true dimensionless slopes `dh/dx`, `speed` stays `~1..2`, `capacity` stays `~0.1..2.0`!). Multiply the resulting `(height - base)` delta back by `EROSION_CELL`, clamp the final delta smoothly to `[-14.0, +8.0]` metres, AND multiply by a smooth edge fade (`smoothstep(0.0, 140.0, dist_to_grid_edge)`) so there is **ZERO vertical border wall**! Expected mountain RMS erosion delta: realistic **`0.8–4.5 m`** (NOT 11.5 m spikes!).
2. **Mountain noise wavelength & sharpness (`mountain_macro_height`):** `ridged2(xf / 380.0, ...)` with 5 octaves and `ridge.powf(1.4)` + `detail` at 95 m created narrow needles too steep for snow to stick!
   - **Fix:** Build realistic alpine massifs:
     - Broad tectonic massif uplift: `fbm2` at wavelength `1100 m` (3 octaves, gain `0.48`) + smooth northwest rise, giving wide 1 km valleys and sweeping ridges (`40..170 m`).
     - Medium alpine ridgelines: domain-warped (`warp2`, amp `120 m`, freq `1/650`) `ridged2` at wavelength `680 m` (4 octaves, gain `0.46`, **NO `powf(1.4)` spike amplification** — use gentle `ridge * ridge` only weighted softly or `0.7 * ridge + 0.3 * ridge * ridge` with amplitude `~75 m`!) so peaks reach **`210–275 m`** with realistic **22°–45° alpine slopes** (NO vertical stalagmites!).
     - Gentle strata (subtle 15% blend, not harsh 45% stair-stepping) and small micro rock detail (`2.5 m` amp).
     - Lower snowline slightly (`~150 m` with slope threshold `normal.y > 0.62`) so the high mountain peaks & upper valleys clearly show crisp white snow caps contrasting with dark grey-brown alpine rock cliffs!

### Defect 2 — Spiky Shark-Tooth Desert Dunes (`field.rs`)
Visual review of `desert_oasis.png` showed jagged sawtooth spikes in the desert instead of sweeping wind-sculpted dunes.
- **Fix:** Replace harsh `ridged2(along / 85.0, across / 38.0)` with **smooth sweeping barchan/transverse dunes**:
  - Gentle domain-warped rolling waves along the prevailing wind (`0.5 + 0.5 * (across / 55.0 + warp).sin()` shaped smoothly via `(0.5 + 0.5 * sin).powf(1.4)` with amplitude `7–11 m` modulated by low-frequency `fbm2` at `320 m`), plus subtle smooth sand ripples (`0.25 m`).
  - Maximum desert dune slope stays gentle (`< 24°`) — looks like real sweeping sand dunes!

### Defect 3 — Geometric Circular Lake Crater & Oasis Circle (`biomes.rs` / `field.rs`)
Visual review of `river_lake.png` and `desert_oasis.png` showed an unnatural perfectly circular lake and perfectly circular oasis.
- **Fix:** Domain-warp the radial distance of EVERY `LakeSpec` (including the main mountain lake and the desert oasis!) using 2-octave low-frequency noise (`warp_amp` ~`0.28 * radius` at wavelength `~1.1 * radius`, plus secondary cove noise `0.10 * radius`) so shorelines form **natural coves, bays, peninsulas, and gently sloping beaches**!
- Also make lake and oasis shorelines slope gently (`80–120 m` soft bank transition) rather than dropping like a vertical punch-out crater, and ensure `water_bodies()` returns tight bounding extents matching the warped basin (so the water plane never pokes outside the terrain!).

### Defect 4 — Dry Riverbed (Expose River Water Segments!)
Visual review of `river_lake.png` showed the river valley exiting the lake was completely dry.
- **Fix:** In `WorldTerrain::water_bodies()` (or `river_water_bodies()` included in `water_bodies()`), emit stepped/sloped water body rectangles (or oriented/axis-aligned `TerrainWaterBody` patches) tucked cleanly inside the carved river channel from the lake outlet down toward the coast (or keep the river valley floor slightly below the coastal/lake water table near the lower river & lake mouth so real reflective water fills the river channel!). Wait: make sure every emitted `TerrainWaterBody`'s `surface_y` is strictly below the surrounding riverbanks (never floating above dry hillsides!).

### Defect 5 — Data-Driven `TerrainBlueprint` (`blueprint.rs`, Owner's Hard Two-Part Rule!)
- Define clean, documented, cloneable public structs in `engine/crates/nocturne_terrain/src/blueprint.rs`:
  - `BiomeProfile`: `kind: BiomeKind`, `base_height: f32`, `massif_amp: f32`, `massif_scale: f32`, `ridge_amp: f32`, `ridge_scale: f32`, `detail_amp: f32`, `dune_amp: f32`, `snowline_y: Option<f32>`, `tint: [f32; 3]`, `surface: SurfaceKind`, `erosion_weight: f32`.
  - `BiomeRegion`: defines where a `BiomeProfile` applies on the map (e.g. `RegionShape::HalfPlane`, `Box { center, half_extent, blend }`, `Circle { center, radius, blend }`, or `GlobalBase`) with `priority` / smooth falloff weight.
  - `FlatPadSpec`: `name: String`, `center: [f64; 2]`, `half_extent: [f64; 2]`, `blend_m: f64`, `height_y: f32`, `tint: [f32; 3]`, `surface: SurfaceKind`.
  - `LakeSpec`: `name: String`, `center: [f64; 2]`, `radius: f64`, `warp_fraction: f32`, `surface_y: f32`, `max_depth: f32`, `bank_width: f64`, `oasis_green_ring: bool`.
  - `RiverSpec`: `name: String`, `control_points: Vec<[f64; 3]>` (`[x, z, water_surface_y]`), `half_width: f32`, `channel_depth: f32`.
  - `RoadSpec`: `name: String`, `control_points: Vec<[f64; 2]>`, `half_width: f32`, `paved: bool`, `closed_loop: bool`.
  - `TerrainBlueprint`: `config: TerrainConfig`, `regions: Vec<BiomeRegion>`, `flat_pads: Vec<FlatPadSpec>`, `lakes: Vec<LakeSpec>`, `rivers: Vec<RiverSpec>`, `roads: Vec<RoadSpec>`.
  - `TerrainBlueprint::test_ground(seed: u64) -> Self` builds the full 5 × 5 km test ground (`ROADMAP.md` §11) purely as data!
  - `WorldTerrain::from_blueprint(blueprint: TerrainBlueprint) -> Self` evaluates ANY `TerrainBlueprint` cleanly, with `WorldTerrain::new(config)` calling `Self::from_blueprint(TerrainBlueprint::test_ground(config.seed).with_config(config))`!
- Keep `WorldTerrain`, `TerrainConfig`, `TerrainStreamer`, `StreamConfig`, `TileMeshData`, `TerrainWaterBody`, `water_bodies()` 100% backward-compatible for sibling agent W5-3e!

## Acceptance criteria (all must pass)

A1. `nice -n 10 cargo test --release -p nocturne_terrain -- --nocapture` passes with **at least 30 tests**, including:
    - All existing terrain/biome/road/seam/streaming/erosion/cavity-AO tests updated for realistic erosion delta (`0.5 m < mountain_rms_delta < 6.0 m`, NOT 11.5 m spikes!).
    - **No-stalagmite slope sanity test**: across 2,000 samples in the Mountains region, 95th-percentile terrain slope is `< 52 degrees` and max single-cell step (`20 m` macro grid) is `< 28 m` (proving no needle spikes and no vertical border cliff wall!).
    - **Smooth desert dune test**: across 1,000 samples in the Desert region (outside oasis), 95th-percentile slope is `< 26 degrees`.
    - **Organic lake test**: sample lake shoreline radius at 16 angles around the lake centre; verify radius varies naturally (`max_r / min_r > 1.15`, NOT a circle!).
    - **Mountain snow visibility test**: at least 15% of Mountain samples above 160 m have `snow > 0.4`.
    - **Second-world `TerrainBlueprint` reusability test**: construct a completely different `TerrainBlueprint` (e.g., a 1024×1024 m volcanic island with 1 central mountain, 1 coastal ring, 1 flat helipad, 1 road) and verify `WorldTerrain::from_blueprint` generates valid, seamless, crack-free LOD 0–4 tiles with zero code changes!
A2. Performance: `WorldTerrain::new` `< 350 ms`, LOD 0 tile gen `< 6 ms` in release mode.
A3. `nice -n 10 cargo build --release -p nocturne_terrain` succeeds with **0 warnings**.
A4. `nice -n 10 python3 -I tools/check_docs.py` exits 0 (`check_docs: ok`).

## Finishing

Do NOT run `git commit` or `git push`. Report exact files changed, test counts, measured mountain slope p95 / erosion RMS / tile gen ms, and A1–A4 results.
