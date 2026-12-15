# nocturne_foliage

Reusable, data-driven multi-biome foliage rules for any 3D game built on the Nocturne engine:
a species/grass data contract, deterministic seeded per-tile Poisson-disk scatter with snapshot
relaxation, a tile cache, and a game/test-ground preset kept strictly separate from the algorithms.

Depends only on `glam`, `nocturne_core` and `nocturne_terrain` — no `kestrel*`, `wgpu`, `winit` or
renderer dependencies.

## Modules

- `engine/crates/nocturne_foliage/src/palette.rs`: `SpeciesId`, `FoliageClass`, `SpeciesRule`,
  `GrassBiomeRule`, `GrassSample`, `FoliageBlueprint`, `empty_blueprint`, `sample_grass_at` — data
  contract, rule predicates and smoothly biome-blended grass sampling with road/pad/water/snow/slope
  exclusions.
- `engine/crates/nocturne_foliage/src/scatter.rs`: `FoliageInstance`, `TileFoliage`,
  `stable_instance_id`, `relax_positions_cpu`, `scatter_tile` — seeded Bridson Poisson disk per
  species with a 2D x-fast grid (`cell = r / sqrt(2)`, inclusive ±2 stencil, `k = 15` candidates at
  `r..2r`), stratified multi-point seed search for disconnected valid regions, snapshot nearest
  neighbour relaxation (3 iterations, step `0.01 * 0.5^k`, ascending-index tie order) with
  containment/spacing validation, terrain rule filtering and tilt/yaw/scale/tint generation.
- `engine/crates/nocturne_foliage/src/stream.rs`: `FoliageCache` — `HashMap<TileCoord, TileFoliage>`
  with `get_or_generate`, `get`, `evict`, `retain_coords`, `clear`, `active_tiles` and
  `total_instances`.
- `engine/crates/nocturne_foliage/src/presets.rs`: `test_ground_foliage` — Nocturne test-ground data
  preset (14 species rules covering Forest, Mountains, Desert, Oasis and River/Lake banks, plus 8
  grass biome rules; zero density on Proving Ground and roads).

## Public types and functions

| Name | Signature | When to use |
|---|---|---|
| `SpeciesId` | `pub struct SpeciesId(pub u16)` | Stable species identifier inside a blueprint. |
| `FoliageClass` | `pub enum FoliageClass { Tree, Shrub, Cactus, Fern, Rock, Reed }` | Coarse asset class for shading/LOD policy. |
| `SpeciesRule` | `pub struct SpeciesRule` | Per-species affinity, elevation/slope/moisture/water/road windows, spacing, scale, sink, tilt, wind, shadow and draw/impostor distances. |
| `FoliageBlueprint` | `pub struct FoliageBlueprint` | Seed + species rules + `[GrassBiomeRule; 8]` data preset. |
| `GrassBiomeRule` | `pub struct GrassBiomeRule` | Per-biome grass density, height range, blade width, linear base/tip colours, wind bend and slope limit. |
| `GrassSample` | `pub struct GrassSample` | Sampled height, density, blade height/width, blended colours and wind bend at a world point. |
| `empty_blueprint` | `pub fn empty_blueprint(seed: u64) -> FoliageBlueprint` | Blueprint with no species and zero-density grass. |
| `SpeciesRule::affinity` | `pub fn affinity(&self, biome_weights: &[f32; 8]) -> f32` | Weighted biome affinity for a sample's biome weights. |
| `SpeciesRule::elevation_ok` | `pub fn elevation_ok(&self, height: f32) -> bool` | Inclusive elevation window check. |
| `SpeciesRule::slope_ok` | `pub fn slope_ok(&self, normal_y: f32) -> bool` | Slope in degrees from a surface normal's Y component. |
| `SpeciesRule::moisture_ok` | `pub fn moisture_ok(&self, moisture: f32) -> bool` | Inclusive moisture window check. |
| `SpeciesRule::water_ok` | `pub fn water_ok(&self, water_depth: f32) -> bool` | Inclusive signed water-depth window check. |
| `SpeciesRule::road_ok` | `pub fn road_ok(&self, sample: &BiomeSample) -> bool` | Paved/dirt road blend clearance check. |
| `SpeciesRule::pad_excluded` | `pub fn pad_excluded(sample: &BiomeSample) -> bool` | Flat-pad / Proving Ground / concrete exclusion test. |
| `FoliageBlueprint::species` | `pub fn species(&self, id: SpeciesId) -> Option<&SpeciesRule>` | Look up a species rule by id. |
| `FoliageBlueprint::sample_grass_at` | `pub fn sample_grass_at(&self, terrain: &WorldTerrain, x: f64, z: f64) -> GrassSample` | Biome-blended grass sample with zero density on roads, flat pads, underwater, snow > 0.35 and over-limit slopes. |
| `FoliageInstance` | `pub struct FoliageInstance` | One scattered instance: `stable_id`, `species`, `world_pos`, `yaw`, `tilt_x`, `tilt_z`, `scale`, `tint_shift`. |
| `TileFoliage` | `pub struct TileFoliage` | Coordinate + deterministic instance vector and `is_empty`. |
| `stable_instance_id` | `pub fn stable_instance_id(seed: u64, coord: TileCoord, species: SpeciesId, local_idx: u32) -> u64` | Stable id from the identity tuple only (never camera position). |
| `relax_positions_cpu` | `pub fn relax_positions_cpu(pts: &mut [Vec2], iterations: usize, initial_step: f32, decay: f32)` | Snapshot nearest-neighbour relaxation; matches the Blueprint Bin worked case exactly. |
| `scatter_tile` | `pub fn scatter_tile(coord: TileCoord, terrain: &WorldTerrain, blueprint: &FoliageBlueprint) -> TileFoliage` | Deterministic scatter of every species over one tile. |
| `FoliageCache` | `pub struct FoliageCache` | Tile cache with lazy generation, eviction and retain-by-coord. |
| `FoliageCache::get_or_generate` | `pub fn get_or_generate(&mut self, coord: TileCoord, terrain: &WorldTerrain, blueprint: &FoliageBlueprint) -> &TileFoliage` | Generate a tile on first use and cache it. |
| `FoliageCache::get` | `pub fn get(&self, coord: TileCoord) -> Option<&TileFoliage>` | Read a cached tile without generating. |
| `FoliageCache::evict` | `pub fn evict(&mut self, coord: TileCoord) -> bool` | Remove one cached tile. |
| `FoliageCache::retain_coords` | `pub fn retain_coords(&mut self, keep: &[TileCoord]) -> usize` | Keep only listed tile coordinates; returns evicted count. |
| `FoliageCache::clear` | `pub fn clear(&mut self)` | Drop all cached tiles. |
| `FoliageCache::active_tiles` | `pub fn active_tiles(&self) -> usize` | Cached tile count. |
| `FoliageCache::total_instances` | `pub fn total_instances(&self) -> usize` | Total instances across cached tiles. |
| `test_ground_foliage` | `pub fn test_ground_foliage(seed: u64) -> FoliageBlueprint` | Data preset for the Nocturne test ground (kept out of engine algorithms). |

## Tests

- `nice -n 10 cargo test --release -p nocturne_foliage -- --nocapture` — 22 unit tests covering the
  exact Blueprint Bin `relax_positions_cpu` acceptance case (`[0.5, 0.5]` and `[1.5, 0.5]` ->
  `[0.4825, 0.5]` and `[1.5175, 0.5]`), snapshot-vs-in-place ordering, the spatial-grid relax path
  matching the brute reference bit-for-bit, spacing invariants, bit-level determinism, stable-id
  identity, rule constraints on four biome tiles, forest/desert/mountain/oasis species
  differentiation, Proving Ground and road zero contamination, grass blending and exclusions,
  preset asset paths, performance (`scatter_tile` dense forest ~1.8–2.0 ms measured in release),
  cache lifecycle, a custom second-world island blueprint and multi-region seed search.

## Feature limits

- Scatter is synchronous CPU work per tile; the cache does not spawn workers or stream on its own.
- Candidate biome rejection uses a coarse per-tile 12 m `BiomeSample` cache to stay under the 3 ms
  budget; exact height, normal and road checks plus exact biome fallback near pad/water/moisture
  thresholds keep final instances exact, but biome affinity probabilities are quantized to ~12 m
  near biome borders. Height, elevation, slope and minimum spacing remain exact.
- Relaxation shifts positions by at most ~1.75 cm with the default parameters; the tile scatter
  validates containment and spacing and reverts the relaxed set on any violation.
- No asset loading or GPU drawing lives here: `asset_rel_path` is data for `nocturne_asset` /
  renderers, and grass output is a map-ready `GrassSample` for the GPU grass pass.
- Species rules are single-region windows (one elevation/moisture/water range and one spacing per
  rule); a species needing different spacing per biome is represented by two rules with distinct
  `SpeciesId`s (the preset does this for Granite Boulder: 22 m in Forest, 16 m in Mountains).
