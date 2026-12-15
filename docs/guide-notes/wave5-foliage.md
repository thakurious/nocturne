# Wave 5 foliage — Blueprint Bin guide notes (W5-7)

Task: `docs/wave5/W5-7-foliage-scatter-and-assets.md`. This note records what was adopted from the
two mandatory Blueprint Bin vegetation guides, the fixes made to their known pitfalls, the
deliberate deviations, the curated ProcThreeTree exports and the measured timings.

## Guides read

1. `procedural-scatter--hungryproton-scatter` (HungryProton/scatter, GDScript / GLSL, MIT) —
   `/data/blueprintbin/library/guides/vegetation/procedural-scatter/procedural-scatter--hungryproton-scatter.md`
2. `procedural-tree-growth--samg-coder-procthreetree` (SamG-Coder/ProcThreeTree, Three.js, MIT) —
   `/data/blueprintbin/library/guides/vegetation/procedural-tree-growth/procedural-tree-growth--samg-coder-procthreetree.md`

Also used: `docs/wave5/RESEARCH-foliage-and-rocks.md` and `docs/wave4/reports/treegen.md`.

## Adopted

### `procedural-scatter--hungryproton-scatter`

- **Seeded active-list Bridson Poisson disk.** Each species rule owns its own seeded `Rng`; the
  generator starts from seed points, selects an active centre uniformly, and tries `k = 15`
  candidates per round. Directions are uniform on the XZ circle and radial distance is uniform in
  `r..2r` (`spacing_m` is an exact centre-to-centre minimum radius, not a mesh radius). A failed
  candidate set retires the active centre via `swap_remove`.
- **neighbour grid layout.** Cell side is `r / sqrt(2)`; the search stencil is inclusive `±2` cells
  on each axis; accepted points are stored with the explicit x-fast stride `iz * nx + ix`. Requests
  have a single startup centre is not trusted; multiple seeds are inserted into the same grid and
  all seed indices start active for growth.
- **Snapshot relaxation.** `relax_positions_cpu(pts, iterations, initial_step, decay)` freezes a
  copy of the positions each iteration, finds each point's nearest other point with a strict squared
  distance comparison in ascending index order (ties keep the lower index), leaves zero-direction /
  coincident points stationary and moves along `d / |d|` by `initial_step * decay^k`. The default
  scatter call uses 3 iterations, `initial_step = 0.01`, `decay = 0.5`.
- **Worked acceptance case.** `[0.5, 0.5]` and `[1.5, 0.5]` relax to `[0.4825, 0.5]` and
  `[1.5175, 0.5]` (separation `1.035`) within `1e-5`; the snapshot update-order regression on
  collinear `[0, 2, 4]` with step `0.25` yields `[-0.25, 2.25, 4.25]`, proving the snapshot path,
  not the observed in-place CPU path.
- **Post-pass validation.** After relaxation the relaxed list is validated for finite values, tile
  containment `[0, tile_size]^2` and minimum pairwise spacing `>= r - 1e-4`; any violation reverts
  the whole species tile to the pre-relaxation list, as the guide's portable fallback recommends.

### `procedural-tree-growth--samg-coder-procthreetree`

- **Seed-isolated structure and leaf streams.** The guide documents ProcThreeTree's separate
  structure stream and leaf stream (`seed + 893`), low-discrepancy candidate rank
  `fract(0.754877666 * i)`, opening rule `rank <= 0.22 + 1.6 * development`, per-candidate seeds
  `seed + 104729 * (i + 1)` and azimuth step `2.39996 rad`. Those mechanisms are already realised
  by the offline ProcThreeTree exports used here; the engine does not reimplement tree growth in
  Rust, it scatters exported meshes with deterministic transforms and leaves wind to the renderer's
  `_WIND` vertex data.
- **Stable per-instance transforms.** `FoliageInstance` stores `stable_id`, species, `WorldPos`,
  `yaw`, `tilt_x`/`tilt_z` and `scale`; `stable_id = splitmix64` over only
  `(seed, coord.tx, coord.tz, species.0, local_idx)`, never camera state, so streaming tiles keep
  the same ids across reloads and future LOD/impostor fades can key on them.
- **Curated multi-biome exports.** Used the offline TreeGen Studio driver
  `tools/treegen_export.mjs --actions glb` (no network, no GPU) with the exact species spellings
  from `/data/kestrel-scratch/w4-W7/list.jsonl`:

| Plant (botanical name) | Kind | Seed | Slug / file | GLB bytes |
|---|---|---:|---|---:|
| Blue Spruce (Picea pungens) | tree | 107 | blue-spruce / blue-spruce-107.glb | 15,006,840 |
| Western Sword Fern (Polystichum munitum) | fern | 43 | western-sword-fern / western-sword-fern-43.glb | 3,571,344 |
| Saguaro (Carnegiea gigantea) | cactus | 19 | saguaro / saguaro-19.glb | 2,244,400 |
| Golden Barrel Cactus (Echinocactus grusonii) | cactus | 29 | golden-barrel-cactus / golden-barrel-cactus-29.glb | 2,349,992 |
| Broadleaf Cattail (Typha latifolia) | aquatic | 61 | broadleaf-cattail / broadleaf-cattail-61.glb | 2,007,136 |
| Granite Boulder (Igneous boulder) | rock | 83 | granite-boulder / granite-boulder-83.glb | 10,822,588 |

  Each directory also carries a concise `LICENSES.md` citing ProcThreeTree MIT
  (`Copyright (c) 2026 SamG-Coder and contributors`, clone commit
  `591002a62b6807d3876162e84773770ed8c5f1d5d`, version 2.15.0), the species and seed. All six files
  have `glTF` magic, are > 10 KB and were exported with zero console errors/blocked requests.

## Fixes to the guide's known pitfalls

- **Missing islands from the single startup centre.** Instead of one bounds-centre seed, each
  species runs a stratified jittered seed search over a coarse grid (`cell ≈ 2r`, clamped to a
  12 x 12 grid, bounded attempts) and tests every seed against the 2D grid before the terrain
  predicate. All accepted seeds enter the active list, so disconnected valid regions in one tile
  are seeded. Tested by `multi_point_seed_search_finds_disconnected_valid_regions`: a diagonal paved
  road cuts a Forest tile in two (tile centre invalid) and the scatter places instances on both
  sides (291 vs 281 in the measured run).
- **Wrong axis stride / alias cells.** The grid uses explicit x-fast `iz * nx + ix` indexing with
  bounds checks on every cell access; no flattened 3D stride is reused.
- **Startup hang and sentinel bugs.** The seed search and candidate loops are bounded; nearest
  neighbour search starts from `f32::INFINITY` with an explicit `found` check, never the old
  `99999` cutoff; zero-length directions stay stationary.
- **Relaxation drifts out of bounds / packs below r.** Post-pass containment and spacing checks
  revert to the generated positions on any violation.
- **CPU in-place update ambiguity.** The CPU port snapshots positions each iteration (matching the
  GPU shader), covered by the update-order regression test above.
- **O(N²) relaxation cost at tile scale.** The guide's CPU scan is `N(N-1)` directed comparisons per
  iteration (2.99M at N=1000). For sets of 32+ points the nearest neighbour is found with a uniform
  spatial grid and expanding Chebyshev rings with a conservative lower-bound stop; tie order
  (squared distance, then lower index) and motion maths are unchanged, verified bit-for-bit against
  the brute snapshot reference on 80 pseudo-random points. Relaxation containment/spacing validation
  also uses a ±2 grid instead of an O(N²) pair scan.

## Deviations and why

- **Per-tile coarse biome cache for performance.** The terrain predicate is expensive:
  `WorldTerrain::sample_biome` measures ~2.5–2.9 µs and `sample_height` ~0.5–0.7 µs in release on
  this machine. Calling `sample_biome` for every Poisson candidate cost ~3.8–4.5 ms on the dense
  Forest tile, over the 3 ms target. `scatter_tile` therefore samples `BiomeSample` once on a
  shared ~12 m grid per tile (11 x 11 for a 128 m tile, 121 samples, ~0.27 ms), reuses it for
  candidate rejection across all species, uses the exact road network blend formula for road
  exclusion and evaluates exact `sample_height` + `sample_normal` for every accepted point, with an
  exact `sample_biome` fallback for cells touching concrete/pad edges or water and for candidates
  within 0.04 moisture of a species threshold. Consequence: biome affinity probabilities are
  quantized to ~12 m near biome borders; height, normal, slope, elevation, road and water/pad
  exclusions remain exact for accepted instances. Forest/desert/mountain/oasis tiles all pass the
  exact rule-constraint test at every instance position.
- **Granite Boulder represented by two rules.** `SpeciesRule` has one `spacing_m` and one
  `biome_affinity` per rule, while the preset asks for 22 m in Forest and 16 m in Mountains, so the
  preset lists two rules with the same name/asset and distinct `SpeciesId`s (4 and 14).
- **ProcThreeTree growth not ported.** The tree-growth guide is a mechanism reference for the
  offline asset generator; runtime scatter consumes exported GLBs and preserves stable transforms
  for future impostor/LOD cross-fades rather than regenerating branches in Rust.
- **Foliage preset is data, not engine logic.** Per the two-part separation rule, all biome names,
  species windows, spacing and grass densities live in `presets.rs` as data; the algorithms in
  `palette.rs`/`scatter.rs`/`stream.rs` are generic.

## Measured results

- `nice -n 10 cargo test --release -p nocturne_foliage -- --nocapture`: **22 passed, 0 failed**,
  including the exact relaxation acceptance case, the spatial-grid relax path matching the brute
  reference bit-for-bit, spacing/determinism/multi-biome/zero-contamination tests, grass tests,
  cache lifecycle, second-world custom island and multi-region seed search.
- `scatter_tile` dense Forest tile `(0, -8)` (469 instances: 65 English Oak, 43 Silver Birch, 338
  Western Sword Fern, 23 Granite Boulder): **1.79–1.91 ms best / 1.87–2.01 ms average** across
  repeated release runs (measured via `Instant`, including the per-tile cache, Poisson growth,
  relaxation validation and instance generation), under the 3 ms target.
- `assets/plants/` total after adding the 6 new species: **99,960,529 bytes = 95.33 MiB / 99.96 MB**
  (well under 130/140 MB).
- `nice -n 10 cargo build --release -p nocturne_foliage`: succeeds with 0 warnings.
- `nice -n 10 python3 -I tools/check_docs.py`: exits 0.
- `engine/crates/nocturne_foliage/Cargo.toml` depends only on `glam`, `nocturne_core` and
  `nocturne_terrain` (zero `kestrel*`, `wgpu`, `winit` dependencies).

---

## W5-8 — GPU toroidal Bézier grass & mip alpha-coverage

Guide read: `grass-rendering--brunosimon-folio-2025` (brunosimon/folio-2025, rev `70764a94`,
MIT). Design and verification notes for `engine/crates/nocturne_render` + the terrain integration.

### Adopted

- **Floor-based toroidal wrap, never signed remainder.** The guide's `mod(p - c + S/2, S)` is
  implemented in `shaders/grass.wgsl` and mirrored by `passes/grass.rs::wrap_toroidal` with
  `S = 2 * radius_m`:
  `rel = anchor - center + 0.5*S; wrapped = center + (rel - floor(rel / S) * S) - 0.5*S`.
  Worked fixture (S = 40, center = (-2, 3), anchor = (19, -19)) wraps to (-21, 21); +20 and -20
  both map to -20; -21 maps to +19 (unit test in `passes/grass.rs`).
- **One persistent jittered anchor buffer.** `grid_n x grid_n` anchors (cell origin
  `-S/2 + i*S/N` plus `[0, d0)` jitter per axis, plus height/yaw randoms) are uploaded once per
  `(grid_n, radius_m)` pair; moving the camera only updates the grass uniform buffer, with zero
  vertex uploads or buffer reallocations. The integration uses `radius_m = 55`, `grid_n = 208`
  (43,264 blades), `GrassField::center_xz = camera XZ in render space`.
- **Solid curved blade, no alpha overdraw.** Each blade is a 5-vertex, 3-triangle tapered ribbon
  (base-L/R, mid-L/R, tip) with a Ghost-of-Tsushima style `h^2` Bézier bend, dual-wave rolling
  wind evaluated at both `time` and `time - dt` for exact TAA velocity, and a smooth
  `1 - smoothstep(0.68*r, 0.96*r, dist)` outer toroidal fade. Blades outside the patch map or with
  low density collapse behind the camera instead of lifting into the air (the guide's aerial-grass
  pitfall is avoided).
- **Compact camera-centred data map.** `GrassPatchData` (128 x 128 texels, 160 m span, 1.25 m
  texels, ±80 m around patch centre giving 25 m margin beyond the 55 m grass radius) stores
  `height_density` (Rgba32Float: ground y, density, height, width), `color_wind` (Rgba8Unorm
  linear base rgb + wind bend) and `tip_color` (Rgba8Unorm linear tip rgb). `revision` gates the
  three texture uploads; the renderer keys the pass on `(size, revision, Arc pointer)`.
- **Mip alpha-coverage preservation.** Alpha-cutout albedo mips run `preserve_alpha_coverage` (10
  bisection iterations scaling alpha in `[0.5, 4.0]` to match mip 0's cutoff coverage) via
  `build_mips_cutout`, so distant trees and ferns keep the same silhouette density instead of
  thinning/flickering as mips switch.

### Integration notes (`tools/lab/src/terrainscene.rs`)

- `TerrainScene` rebuilds the grass patch only when the camera leaves an 18 m radius of the patch
  centre; the centre snaps to a 4 m grid and `world_origin = patch_center - 80 m`. `origin_xz` is
  recomputed every frame as `world_origin - render_origin`, so an `OriginShifter` snap shifts
  `origin_xz` and `center_xz` together by the same 256 m while world-locked blade positions stay
  identical (no revision bump, no texture re-upload).
- `sample_grass_at` costs ~6–10 us per call (biome + height + normal stack), so a direct 16,384
  sample fill took ~40 ms on 4 threads and stalled a moving 60 FPS bench. The final fill samples a
  32 x 32 grid across four parallel row strips with `std::thread::scope` and bilinearly upsamples
  every field to the 128 x 128 GPU map in four strips (~2 ms, <0.5 ms average frame cost at
  180 m/s with 37 rebuilds in the 4 s route).
- Complementing the impostor pass, `MeshInstance::tint[3]` drives screen-door dither fades for
  non-impostor species (undergrowth/rocks/cacti/reeds) over the last 20 m of their draw distance,
  and shadows/wind disable with distance (120/85 m) to keep the forward and shadow passes cheap.

### Verification

- `nocturne_render` unit + GPU tests: mip coverage, toroidal wrap fixture, grass headless render
  (zero errors, green pixels present, moving `center_xz` by 10 m does not rebuild anchors or
  re-upload the patch) pass.
- Live 1920 x 1200 High pipelined bench on Intel Arc 140V (4 s route, DRS off): grass pass GPU
  ~0.3–0.4 ms, 43,264 blades drawn with 37 patch rebuilds, `peak_upload_ms` ~1.2 ms.

---

## W5-9 — Hemisphere octahedral impostors, dither cross-fade & live integration

Guide read: `tree-impostor-capture--samg-coder-procthreetree` (SamG-Coder/ProcThreeTree, rev
`b50623b6`, MIT). Design and verification notes for `engine/crates/nocturne_render` + the terrain
integration.

### Adopted

- **Folded hemisphere grid.** For view `(i, j)` of a `grid x grid` atlas:
  `x = (i + j)/(grid - 1) - 1`, `z = (i - j)/(grid - 1)`, `y = max(0, 1 - |x| - |z|)`, normalized
  and yawed around `+Y`; the inverse rotates by `-yaw`, clamps `y >= 0`, folds onto the L1
  octahedron and maps back to grid coordinates. `grid` is clamped to `3..=13`, `tile_size` to
  `32..=512`. Unit tests cover `grid = 3` centre `(0,1,0)` and horizon corners, and round trips
  across grids 3/5/7 and yaws 0/0.73/-1.9.
- **Capture basis never degenerates.** Near-vertical views (`|dir.y| > 0.995`) use signed `Z` as
  the up reference; `right = up_ref x dir`, `up = dir x right`, right-handed with view forward
  `-dir`. The ortho bounds fit the shared bounding sphere (`center`, `radius = half-diagonal *
  1.04`) and every atlas cell is cleared to transparent and edge-dilated strictly inside its own
  `tile_size x tile_size` cell so bilinear filtering never bleeds neighbouring tree silhouettes.
- **Lighting-independent two-atlas bake.** `Renderer::bake_impostor` renders every cell into
  `albedo+alpha` (Rgba8UnormSrgb) and object-space `normal+AO` (Rgba8Unorm) with a transient
  depth buffer, stores a persistent bind group + `ImpostorMeta` (`vram_bytes = 2 * atlas_dim^2 *
  4`, so a 5 x 5 x 128 atlas is 819,200 bytes) and never mutates frame targets, history or the
  shared instance buffer.
- **Runtime multi-view blend + dynamic lighting.** Each `ImpostorInstance` is a camera-facing quad
  sized by `meta.radius * scale`, centred at `position + rot_yaw(meta.center, yaw) * scale`, with
  `prev_position` driving exact TAA velocity. The fragment shader looks up the 2 x 2 enclosing
  atlas cells (half-texel inset), weights albedo/normal by `w * alpha` to avoid transparent
  darkening, applies the material `alpha_cutoff`, rotates the sampled normal by instance yaw and
  lights it with scene sun shadows, ambient, fog and exposure.
- **Complementary screen-door fade.** `MeshInstance::tint[3]` in `prepass.wgsl` + `forward.wgsl`
  and `ImpostorInstance::fade` in `impostor.wgsl` share the 4 x 4 Bayer `dither_discard` /
  `dither_discard_complementary` helpers; CPU tests verify exact boolean complementarity for all
  16 screen cells, and culling skips `tint[3] <= 0.001`. 3D mesh `alpha in (0,1)` pairs with
  `with_fade_in(1 - alpha)` for a 24 m gap-free dissolve.

### Integration notes (`tools/lab/src/terrainscene.rs`)

- 13 unique GLBs (Granite Boulder deduplicated across species 4 and 14; 18 materials total, hero
  arrays reserved once) are loaded at scene start. Each part is uploaded with a 5-level
  `nocturne_asset::build_lods` chain (renderer selects by screen-space error) and the five tree
  species assets (English Oak 216k tris, Silver Birch 40k, Scots Pine 144k, Blue Spruce 183k,
  Canary Island Date Palm 64k) bake one 5 x 5 x 128 atlas each (`alpha_cutoff = 0.45`).
- Because the exported crowns are dense, the 3D-to-impostor hand-off is capped at 40 m
  (complementary dither band 28..52 m) where one 128 px atlas tile still matches on-screen texel
  density; uncapped 130/140 m 3D crowns pushed the 1920 x 1200 bench to ~22 FPS. With the cap,
  googly-free impostors for all trees beyond 52 m, 3D LODs for undergrowth/rocks/cacti, and
  complementary mesh/impostor fades, the live route runs at ~61–68 FPS (`avg_fps`, High preset,
  pipelined, DRS off) with `peak_upload_ms` ~1.1–1.3 ms and bounded `mesh_pool_count` 556.
- Foliage streaming uses the terrain tile size (128 m) so `FoliageCache` keys match
  `scatter_tile`; prewarm populates all desired tiles within `max_radius + 200 m` synchronously for
  captures, live frames generate at most one nearest missing tile per frame, and tiles beyond
  `max_radius + 320 m` are evicted via `retain_coords`. `prev_transform` / `prev_position` use the
  previous render origin except on `OriginShifter` snap frames where `prev == cur` (no TAA smear).
- Four extra low-altitude views (`forest_floor`, `grassland_low`, `desert_close`, `mountain_pines`)
  sit inside populated Forest/Grassland/Desert/Mountains tiles with 1.1k–1.7k 3D foliage instances
  and 5.8k–6.4k impostors in view; `NOCTURNE_TERRAIN_MOTION_FRAMES=N` writes `{name}_f00..f(N-1).png`
  while stepping 1.2 m forward and advancing 2 ticks (1/30 s) per shot so wind, grass and fades can
  be audited frame-to-frame.
- `engine/samples/src/foliage_world.rs` is a runnable, dependency-clean sample proving the public
  `FoliageBlueprint` + `FoliageCache` + `GrassPatchData`/`GrassField` + `bake_impostor` +
  `ImpostorInstance` path without any game crate (unit test passes with 0 wgpu errors, 5 x 5 x 128
  atlas = 819,200 bytes, 96 x 96 grass blades).
