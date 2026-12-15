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
