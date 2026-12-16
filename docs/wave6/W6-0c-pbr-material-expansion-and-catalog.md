# W6-0c: Expand `texgen::materials` Library (8 → 24 Game-World PBR Presets) + `glsl-studies` Catalog Index

Workspace: `/data/nocturne` (standalone MIT engine repo).
Reference repo (MIT, read-only): `/data/nocturne-scratch/refs/glsl-studies/`.

## Goal

1. **Polish 2 minor visual findings** from the W6-0b village visual audit in `crates/nocturne_procgen/src/texgen/materials.rs`:
   - **`timber_planks`**: reduce butt-joint frequency (long boards: 1 staggered butt joint per plank across the tile instead of short parquet blocks) and slightly softer plank seam darkness so ceiling rafters, beams, and floorboards read as long hand-hewn timber planks.
   - **`dry_stone_wall`**: soften mortar groove width and raise mortar albedo slightly (`~0.16–0.22` sRGB limestone mortar instead of ink-black lines) so interior stone hearths & cottage foundations look naturally mortared rather than cartoon-outlined.
2. **Expand `nocturne_procgen::texgen::materials` from 8 → 24 core game-world PBR presets**, ported cleanly from MIT studies in `/data/nocturne-scratch/refs/glsl-studies/` onto the 100%-tileable unit torus `[0, 1)^2`:
   - Existing 8 (preserved with exact signatures):
     1. `dry_stone_wall(size, seed)`
     2. `slate_shingles(size, seed)`
     3. `aged_lime_plaster(size, seed)`
     4. `timber_planks(size, seed)`
     5. `cobblestones(size, seed)`
     6. `forged_iron(size, seed)`
     7. `woven_cloth(size, seed, base_srgb)`
     8. `granular_snow_ice(size, seed)`
   - **16 NEW presets** (covering medieval/fantasy, modern/urban, desert/off-road, armor/props, and interiors):
     9. `flemish_brick(size, seed)` — from `construction/lib/08_flemish_brick_bond.glsl`: alternating stretchers/headers, kiln-fired terracotta-to-clinker hue range, recessed lime mortar, chipped edges.
     10. `clay_roof_tiles(size, seed)` — from `construction/lib/13_clay_roof_tiles.glsl`: curved Mediterranean/terracotta barrel/mission tiles, overlapping drip ribs, warm sun-baked clay + soot/lichen weathering.
     11. `terracotta_stucco(size, seed)` — from `urban/lib/09_weathered_terracotta_stucco_wash.glsl`: warm sun-washed ochre/terracotta lime stucco with rain-streak wash and subtle aggregate grit.
     12. `board_concrete(size, seed)` — from `urban/lib/02_board_formed_architectural_concrete.glsl`: architectural poured concrete with horizontal timber formwork grain imprint, tie-rod dimples, subtle efflorescence.
     13. `asphalt(size, seed)` — from `urban/lib/01_asphalt_aggregate_and_tar_crack.glsl`: dark bituminous road surface with speckled mineral aggregate stones and occasional sealed tar hairline cracks.
     14. `wet_asphalt(size, seed)` — from `urban/lib/04_wet_asphalt_puddle_and_oil_slick.glsl`: rain-slick asphalt with low-roughness shallow puddle basins (`roughness ~0.08–0.18` in puddles vs `0.62–0.78` on damp aggregate crowns) and subtle iridescence hint.
     15. `granite_rock(size, seed)` — fractured cliff/boulder granite with quartz/feldspar/mica crystal speckle, multi-scale stratified cleavage planes, crevice AO.
     16. `tree_bark(size, seed)` — vertically furrowed oak/pine bark ridges, deep dark fissures, horizontal lenticel cracks, subtle pale lichen flecks.
     17. `sand_ripples(size, seed)` — from `granular/lib/09_wind_sorted_ripple_crests.glsl`: wind-sculpted desert/beach sand ripples with fine sparkling quartz grain micro-normals.
     18. `cracked_mud(size, seed)` — from `granular/lib/10_crumbling_dried_clay_clods.glsl`: polygonal desiccation mud/clay plates with curled rims, deep dry fissures, earthy roughness.
     19. `brushed_aluminum(size, seed)` — from `metals/lib/01_radial_turned_brushed_aluminum.glsl`: clean directional satin-brushed alloy (`metallic ~0.92`, fine anisotropic linear scratch normals, roughness `0.24–0.38`).
     20. `copper_patina(size, seed)` — from `wear/lib/05_copper_verdigris_runoff.glsl`: burnished metallic copper (`metallic ~0.90` on clean spots) with matte turquoise-green verdigris oxidation streaks running down `+V` (`metallic ~0.05`, `roughness ~0.82` in patina).
     21. `rusted_steel(size, seed)` — from `wear/lib/12_rust_spread.glsl` & `04_pitting_corrosion.glsl`: pitted industrial steel plate transitioning between bare dark steel (`metallic ~0.85`) and rough flaky orange-brown rust crust (`metallic ~0.05`, `roughness ~0.88`).
     22. `stitched_leather(size, seed, base_srgb)` — from `materials/lib/15_leather.glsl`: pebbled grain leather with natural pores, subtle crease patina, and warm satin sheen (`roughness 0.42–0.65`).
     23. `chainmail(size, seed)` — from `textiles/lib/14_chainmail.glsl`: interlocking 4-in-1 riveted steel rings with crisp height/normal relief, dark cavities between links, metallic gleam (`metallic ~0.88` on rings, `0.0` in gaps).
     24. `glazed_ceramic_tiles(size, seed, base_srgb)` — from `ceramics/lib/01_crazed_celadon_crackle_glaze.glsl`: glossy square/subway ceramic tiles with delicate fine glaze crackle micro-normals, low tile roughness (`0.14–0.24`), and matte recessed grout lines (`roughness ~0.88`).
   - Update `MaterialPreset` enum & `MaterialPreset::ALL` to include all **24** presets cleanly (with sensible default `base_srgb` for `WovenCloth`, `StitchedLeather`, `GlazedCeramicTiles` in `MaterialPreset::generate`).
   - Organize cleanly (e.g., `crates/nocturne_procgen/src/texgen/materials.rs` or `materials/{mod,masonry,natural,metals,fabric}.rs` — whichever keeps files crisp and readable!).
3. **Append a curated `glsl-studies` Catalog Index to `docs/SHADER_SKILL.md`** mapping Nocturne engine domains (Architecture/Settlements W6-5, Weather/Wetness/Tracks W6-4, Metals/Armor W6-7, Textiles/Cloth W6-1a, Terrain/Granular/Ice, VFX/Liquids/Thermal) to the exact MIT reference files under `/data/nocturne-scratch/refs/glsl-studies/` so future game & engine agents know immediately which procedural studies exist and can port them on demand.

## Hard Rules & File Ownership

**Owned files ONLY (strictly disjoint from W6-1a and W6-1c):**
- `crates/nocturne_procgen/src/texgen/materials.rs` (or `crates/nocturne_procgen/src/texgen/materials/**`)
- `crates/nocturne_procgen/src/texgen/mod.rs`
- `crates/nocturne_procgen/README.md`
- `docs/SHADER_SKILL.md` (append curated `glsl-studies` index section only; keep existing sections intact!)

**Do NOT touch** `crates/nocturne_physics/**`, `crates/nocturne_render/**`, `tools/lab/**`, `THIRD_PARTY_NOTICES.md`, `Cargo.toml`, `Cargo.lock`, `docs/ROADMAP.md`, or `docs/WAVE6.md`.
- Do NOT run `git commit`, `git reset`, `git checkout`, `git stash`, or `cargo clean`.
- Prefix every `cargo` / `python3` command with `nice -n 10`.
- Pure CPU crate — zero GPU lock needed except if you optionally re-capture `t2300/cottage_interior.png` (no GPU capture required unless you want to verify the timber/stone polish — CPU unit tests + contact-sheet PNG saved to `/data/nocturne-scratch/w6-0c/materials_grid.png` via pure-Rust PNG write or `nocturne_asset` is even cleaner and zero GPU contention!).
- Keep all 24 presets **100% tileable**, **deterministic**, **0 warnings**, **0 unsafe**, and **fast (`< 150 ms` at 512×512 in `--release`)**!

## Acceptance Criteria

- **A1 (`nocturne_procgen` tests & timings):**
  `nice -n 10 cargo test --release -p nocturne_procgen` → 0 warnings, 0 failed; all **24** `MaterialPreset::ALL` pass determinism, valid PBR ranges (metallic check on metals vs dielectrics, wet_asphalt low-roughness puddle check), finite normals, and seamless edge-wrap tiling tests! Report worst & average 512×512 generation ms.
- **A2 (Visual contact sheet for orchestrator audit):**
  Write a quick test or example helper (or run a small test) that dumps a **6×4 contact sheet PNG** of all 24 presets' albedo tiles (`128×128` each → `768×512` PNG) to `/data/nocturne-scratch/w6-0c/materials_albedo_24.png` (and optionally `materials_normal_24.png`) so the orchestrator can visually inspect every single material!
- **A3 (Docs & architecture gates):**
  `nice -n 10 python3 -I tools/check_docs.py && nice -n 10 python3 -I tools/check_arch.py` → both exit 0.

Return a concise summary with modified/created files, test counts, 512×512 timing summary across the 24 presets, contact sheet PNG path(s), and gate outputs.
