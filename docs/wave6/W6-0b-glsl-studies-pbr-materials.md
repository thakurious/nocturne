# W6-0b: Studio-Grade Procedural PBR Material Library (`glsl-studies` MIT Port) & Village Visual Upgrade

Workspace: `/data/nocturne` (standalone MIT Rust game engine repo).
Reference repo (MIT, read-only): `/data/nocturne-scratch/refs/glsl-studies/` (`gokayfem/glsl-studies`).

## Goal

Elevate Nocturne's built-in procedural PBR material library by porting studio-grade material synthesis recipes from `gokayfem/glsl-studies` (MIT) into `crates/nocturne_procgen/src/texgen/materials.rs` (built cleanly on `texgen::kit` + `TextureSet`), and prove them live by upgrading the village architecture materials in `tools/lab/src/terrainscene.rs`.

## Hard Rules & File Ownership

**Owned files ONLY (strictly disjoint from W6-0a — do NOT touch `crates/nocturne_render/**`, `THIRD_PARTY_NOTICES.md`, `docs/SHADER_SKILL.md`, `AGENTS.md`, `docs/ROADMAP.md`, or `docs/WAVE6.md`):**
- `crates/nocturne_procgen/src/texgen/materials.rs` (new)
- `crates/nocturne_procgen/src/texgen/mod.rs`
- `crates/nocturne_procgen/README.md`
- `tools/lab/src/terrainscene.rs` (ONLY the `Village::new` material generation lines ~801–900 — keep ALL village geometry, lighting, shadows, cameras, grass, and terrain logic untouched!)

**Constraints:**
- Do NOT run `git commit`, `git reset`, `git checkout`, `git stash`, or `cargo clean`.
- Prefix every `cargo` / `python3` command with `nice -n 10`.
- Wrap EVERY GPU command (`nocturne_lab` captures) with `flock /data/nocturne/target/gpu.lock nice -n 10 ...`.
- Zero compiler warnings, zero `unsafe`, deterministic from `seed: u32`, 100% tileable on the unit torus `[0, 1)^2` (so opposite edges wrap seamlessly with zero seam!).
- Keep generation fast: each `512×512` material should synthesize in `< 250 ms` in `--release` so startup stays snappy! (Avoid expensive `ao_horizon` with huge step counts on 512×512 if a fast multi-scale cavity/bevel AO gives crisp results in < 60 ms.)
- Respect Nocturne's texture conventions documented in `texgen/mod.rs`:
  - `+V` points DOWN the image (weathering/stains run toward `+V`).
  - `albedo` is `TextureKind::Srgb`, physically grounded mid-values (NEVER chalk-white `> 0.85` sRGB on stone/plaster, NEVER pitch-black `< 0.03` on wood/stone).
  - `normal` is `TextureKind::Normal` (`+Y` up OpenGL convention, derived via `kit::Field::normals` / `kit::Pbr`, unit vectors encoded in `[0..255]`, `z > 0.5`).
  - `orm` is `TextureKind::Orm`: `R = AO [0.25..1.0]`, `G = roughness [0.20..0.98]`, `B = metallic [0.0..1.0]`, `A = height [0.0..1.0]` (`0.5` mean).

---

## Detailed Design

### 1. Inspect `gokayfem/glsl-studies` Reference Studies (read-only)
Study the procedural height, joint, weathering, and mineral color formulas from these MIT files under `/data/nocturne-scratch/refs/glsl-studies/`:
- `construction/lib/12_dry_stone_wall.glsl` (irregular coursed limestone/granite flags, wavy bedding courses, corner clips, recessed mortar, rock face facets)
- `construction/lib/10_overlapping_slate_shingles.glsl` (double-lapped blue-slate courses, hand-nibbled scalloped edges, cleavage foliation, warm iron-oxide blooms, recessed lap AO)
- `urban/lib/05_flaking_lime_plaster_over_lath.glsl` & `wear/lib/16_water_staining.glsl` (troweled limewash plaster, soft trowel sweeps, hairline shrinkage cracks, subtle damp edge stains)
- `construction/lib/04_tongue_and_groove_boards.glsl` & `materials/lib/07_endgrain.glsl` (jointed timber boards, chamfered plank seams, domain-warped cathedral woodgrain rings, knots, fibrous relief)
- `construction/lib/14_cobblestones.glsl` (rounded worn granite/basalt setts, domed crowns smoother at tops, rough dark recessed joints with moss hints)
- `metals/lib/05_sand_cast_iron_stipple_and_parting_line.glsl` & `wear/lib/12_rust_spread.glsl` (hammered/sand-cast dark wrought iron with micro-stipple, subtle rust pitting in cavities)
- `textiles/lib/10_woven_selvedge.glsl` (warp/weft woven linen/wool cloth with yarn micro-relief & dye variation — ready for Wave 6 cloth/capes/banners!)
- `ice/lib/09_refrozen_granular_crust.glsl` (wind-sculpted snow/granular ice crust with crystalline micro-facet normal detail)
- `wear/lib/13_lichen_growth.glsl` (crustose lichen & moss growth hugging damp cavities)

### 2. `crates/nocturne_procgen/src/texgen/materials.rs`
Expose a clean, generic, data-driven public API re-exported as `pub mod materials;` from `texgen/mod.rs`:

```rust
/// Reusable procedural PBR material presets synthesized on the unit torus (100% tileable).
/// Recipes adapted from MIT-licensed procedural studies (`gokayfem/glsl-studies`) on top of `texgen::kit`.
pub fn dry_stone_wall(size: usize, seed: u32) -> TextureSet
pub fn slate_shingles(size: usize, seed: u32) -> TextureSet
pub fn aged_lime_plaster(size: usize, seed: u32) -> TextureSet
pub fn timber_planks(size: usize, seed: u32) -> TextureSet
pub fn cobblestones(size: usize, seed: u32) -> TextureSet
pub fn forged_iron(size: usize, seed: u32) -> TextureSet
pub fn woven_cloth(size: usize, seed: u32, base_srgb: [f32; 3]) -> TextureSet
pub fn granular_snow_ice(size: usize, seed: u32) -> TextureSet

/// Layer cavity-hugging moss/lichen and downward (+V) rain/water staining onto any tileable `TextureSet`.
pub fn apply_weathering(set: &mut TextureSet, moss_amount: f32, stain_amount: f32, seed: u32)
```

Also provide a convenient enum `MaterialPreset` (`DryStoneWall`, `SlateShingles`, `AgedLimePlaster`, `TimberPlanks`, `Cobblestones`, `ForgedIron`, `WovenCloth`, `GranularSnowIce`) with `MaterialPreset::generate(self, size: usize, seed: u32) -> TextureSet` and `MaterialPreset::ALL` so callers and tests can iterate all presets cleanly!

**Critical tileability rule:**
Every coordinate / course / plank / shingle / cobble count MUST divide evenly across `[0, 1)` on both `u` and `v` (using integer periods and periodic noise from `crate::texgen::kit::{fbm, ridged, noise, cells}` or periodic wrapped cell hashes `ix.rem_euclid(cols)` / `iy.rem_euclid(rows)`). Never use non-periodic raw `noise(p)` on unwrapped `(u, v)` or the texture will show visible tile seams!

**Physical PBR & visual quality targets per material:**
- `dry_stone_wall`: 6–8 irregular coursed rows (wavy periodic mortar beds), staggered stones with slight width jitter, bevelled & chipped stone edges, distinct per-stone limestone/granite hue variation (warm buff-grey + cool slate-grey, mean sRGB ~`0.32–0.52`), recessed dark mortar joints (`height ~0.10–0.22`, low AO `~0.40`), crisp rock cleavage micro-relief, roughness `0.78–0.95`, metallic `0.0`.
- `slate_shingles`: 8 staggered lapped rows × 6 cols of double-lapped blue-grey slate (`sRGB ~0.14–0.28`) with subtle iron-oxide rust/lichen blooms (`sRGB ~0.28, 0.21, 0.14`), sawtooth overlap height profile (sharp step down at each course bottom edge + subtle lap-shadow AO right beneath the overlapping edge!), fine vertical cleavage grain, roughness `0.56–0.84`, metallic `0.0`.
- `aged_lime_plaster`: warm cream-ochre limewash (`sRGB ~0.62–0.78` — NEVER blown-out white, matches the calibrated LotR cottage interior/exterior brightness from W5-10c!), subtle curved hand-trowel relief (`normal` strength restrained ~`0.7–1.1` so walls stay clean and plaster-like, not bumpy gravel!), delicate hairline plaster cracks, subtle warm mineral dappling and faint dampness near bottom, roughness `0.82–0.96`, metallic `0.0`.
- `timber_planks`: 6 horizontal or vertical jointed oak planks (match existing cottage UV orientation: horizontal beams/planks along `u`, seams along `v` — check how `build_cottage` maps timber UVs in `crates/nocturne_procgen/src/arch.rs` before picking axis!), dark V-groove plank joints, per-plank warm oak/cedar tint (`sRGB ~0.24–0.46`, warm amber-brown so cottage interiors stay bright & inviting like W5-10c!), elongated domain-warped growth rings + occasional dark wood knots, crisp grain normals, roughness `0.62–0.88`, metallic `0.0`.
- `cobblestones`: 8×10 organic staggered/jittered rounded stone setts using periodic warped Worley/course cells; smooth slightly domed tops (`roughness ~0.58–0.74`, subtle foot-worn specular glint under village lanterns at night!), dark damp earth + hints of mossy crevices in joints (`roughness ~0.92`, deep AO `~0.35`, height drop into joints), warm/cool stone color variety (`sRGB ~0.18–0.42`).
- `forged_iron`: dark hammered wrought/cast iron (`sRGB ~0.12–0.24` metal base), subtle hammer dimples + cast micro-stipple normals, `metallic ~0.82–0.94` on clean facets dropping to `0.15–0.35` in sparse dark-amber oxidized pits, roughness `0.34–0.68`.
- `woven_cloth`: crisp periodic basket/twill weave (over/under warp & weft threads with periodic sinusoidal thread profile + micro-twist normal), modulated around `base_srgb`, high matte roughness `0.82–0.96`, metallic `0.0`.
- `granular_snow_ice`: wind-carved sastrugi drift ripples + sparkly fine granular frost micro-normals, clean cool-white snow albedo (`sRGB ~0.76–0.86`, cool blue-tinted cavities), roughness `0.30–0.64`, metallic `0.0`.
- `apply_weathering`: reads ORM height (`A`) & AO (`R`); adds organic patchy moss/lichen preferentially into crevices (`low height / low AO`) and subtle downward-streaking rain/water darkening along `+V`, raising roughness slightly in mossy patches and slightly lowering roughness in damp streaks.

### 3. Upgrade Village Materials in `tools/lab/src/terrainscene.rs`
- Inspect `crates/nocturne_procgen/src/arch.rs` (read-only) to confirm UV orientation & tiling scale on cottage walls, roofs, floors, stone foundations, well, and cobble lane.
- In `tools/lab/src/terrainscene.rs` (`Village::new` ONLY):
  - Replace the 6 placeholder `textures::make_set(...)` calls (`stone_set`, `plaster_set`, `timber_set`, `roof_set`, `cobble_set`, `iron_set`) with:
    - `materials::dry_stone_wall(512, 301)` (+ light `apply_weathering(&mut stone_set, 0.18, 0.15, 311)`)
    - `materials::aged_lime_plaster(512, 302)` (+ very subtle `apply_weathering(&mut plaster_set, 0.0, 0.10, 312)`)
    - `materials::timber_planks(512, 303)`
    - `materials::slate_shingles(512, 304)` (+ subtle `apply_weathering(&mut roof_set, 0.14, 0.12, 314)`)
    - `materials::cobblestones(512, 305)` (+ `apply_weathering(&mut cobble_set, 0.20, 0.10, 315)`)
    - `materials::forged_iron(256, 306)`
  - Keep `uv_scale` and `detail_strength` well-proportioned to the architectural geometry (stones ~30–40 cm tall, shingles ~25 cm courses, cobbles ~15–20 cm, timber planks ~18 cm wide) and keep `m_ember`, `m_glass`, lights, shadows, and GI tags untouched!

### 4. Unit Tests (`crates/nocturne_procgen/src/texgen/materials.rs`)
Add thorough unit tests inside `materials.rs`:
1. `all_presets_valid_pbr_and_deterministic`:
   - Generates every `MaterialPreset` at `size = 128` twice with the same seed and checks byte-exact determinism.
   - Verifies dimensions, `TextureKind` (`Srgb`, `Normal`, `Orm`), zero flat/solid degenerate maps (albedo/height std-dev > threshold), physically plausible mean albedo (neither crushed black nor clipped white), valid unit-ish normals (`z > 128` everywhere, mean normal near `(128, 128, 255)`), and metallic range (`forged_iron` mean metallic > 0.5, non-metals < 0.05).
2. `all_presets_tile_seamlessly`:
   - Checks wrap-edge continuity between column `0` vs `size - 1` and row `0` vs `size - 1` across albedo and height (`orm.a`) for every `MaterialPreset` (mean absolute border delta stays close to interior neighbor delta — no sudden tile seam!).
3. `apply_weathering_modifies_cavities_deterministically`:
   - Verifies `apply_weathering` is deterministic, preserves dimensions/kinds, shifts mossy cavity pixels greener/rougher, and is a no-op when `moss_amount == 0.0 && stain_amount == 0.0`.

### 5. Update `crates/nocturne_procgen/README.md`
Document `src/texgen/materials.rs` and its public entry points cleanly in the Modules and Entry points tables so `python3 -I tools/check_docs.py` exits 0.

---

## Acceptance Criteria

- **A1 (`nocturne_procgen` tests & timing):**
  `nice -n 10 cargo test --release -p nocturne_procgen`
  → 0 warnings, 0 failed tests (all existing + new `materials` tests pass). Also report generation wall-clock time for a `512×512` set (target `< 250 ms` per material in `--release`).
- **A2 (Docs & architecture gates):**
  `nice -n 10 python3 -I tools/check_docs.py && nice -n 10 python3 -I tools/check_arch.py`
  → both exit 0.
- **A3 (Visual proof captures for orchestrator audit):**
  Capture village views from `nocturne_lab --scene terrain` at `1280×800` High into `/data/nocturne-scratch/w6-0b/`:
  - Noon (`--time 12:00`): `village_exterior`, `village_lane`, `cottage_interior`
  - Night (`--time 23:00`): `village_exterior`, `cottage_interior`
  Command pattern:
  `flock /data/nocturne/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --time 12:00 --capture village_exterior,village_lane,cottage_interior --size 1280x800 --out /data/nocturne-scratch/w6-0b/t1200`
  `flock /data/nocturne/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --time 23:00 --capture village_exterior,cottage_interior --size 1280x800 --out /data/nocturne-scratch/w6-0b/t2300`
  Report exact PNG paths and mean luma / clipped % for each. (Note: `t1200/cottage_interior` mean luma8 should stay ~22–45 and `t2300/cottage_interior` ~40–65 with < 1% clipped white!)

Report all results concisely with file paths, test counts, per-material 512×512 generation ms, and capture paths.
