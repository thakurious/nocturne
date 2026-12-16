# nocturne_terrain

Multi-biome tiled terrain for Nocturne: camera-relative `f64` world coordinates, a data-driven
`TerrainBlueprint` evaluator with baked macro hydraulic erosion and cavity AO, organic warped lakes, river
water patches, quadtree-style LOD tile meshes with adaptive crack-free skirts, and a budgeted background
streamer using only `std::thread` (no extra dependencies) with generation tokens, zero-hole interim
acceptance and LOD hysteresis.

Coordinates follow the engine convention: right-handed, +Y up, -Z north (`x < 0` west, `x > 0` east,
`z < 0` north, `z > 0` south). The engine part builds any world from a `TerrainBlueprint`; the 5 x 5 km
test ground is only the `TerrainBlueprint::test_ground(seed)` data preset (5120 x 5120 m, 26.21 km^2 in
40 x 40 tiles of 128 m by default).

## Modules

- `src/blueprint.rs`: `TerrainBlueprint` data model (`BiomeProfile`, `BiomeRegion`/`RegionShape`, `FlatPadSpec`,
  `LakeSpec`, `RiverSpec`, `RoadSpec`) and the `test_ground(seed)` preset; domain-warped lake distance helper.
- `src/coords.rs`: `WorldPos` (f64), `TileCoord`, `OriginShifter` for a floating camera-relative render origin.
- `src/biomes.rs`: `BiomeKind` (8 sections), `BiomeSample`, `TerrainWaterBody`, river course query and snow
  cover helpers.
- `src/roads.rs`: Catmull-Rom `RoadSpline`, `RoadNetwork` (built from any list of splines), nearest-road
  queries and spatial index.
- `src/field.rs`: `TerrainConfig` (`enable_erosion`, default `true`), immutable `WorldTerrain`
  (`new` / `from_blueprint`, `sample_height`, `sample_normal`, `sample_biome`, `sample_heightfield_tile`,
  `water_bodies`, `river_water_bodies`, `erosion_grid`). Seeded 257 x 257 macro hydraulic erosion runs in
  grid-cell height units, is converted back to metres, soft-limited and faded at the map border; flat pads,
  warped organic lakes, adaptive-bank rivers and roads are carved after erosion. Tile seams are exact
  bit-for-bit.
- `src/mesh.rs`: LOD `0..=4` tile mesher (`build_tile_mesh`) producing tile-local `MeshData`, adaptive edge
  skirts whose depth grows with steep edge slope, grounded linear vertex colours with baked cavity AO in
  `color.a` (`0.60..=1.0`), `local_aabb` and LOD 0/1 physics heightfields.
- `src/stream.rs`: `TerrainStreamer` worker pool, ring LOD selection with `hysteresis_m` hysteresis and
  coarsening on retreat, monotonic generation tokens (`skipped_stale`), zero-hole interim tile acceptance,
  per-frame upload budget and LRU eviction.

## Public types and functions

| Name | Purpose |
|---|---|
| `WorldPos` | Absolute f64 world position with `relative_to` for camera-relative f32 rendering. |
| `TileCoord` | Integer tile index; `world_origin` / `world_center`. |
| `OriginShifter` | Snaps the floating render origin when the camera leaves the threshold radius. |
| `BiomeKind` | Mountains, Forest, Desert, Grassland, Coast, RiverBed, ProvingGround, Oasis. |
| `BiomeSample` | Dominant biome, surface kind, 8 weights, road/dirt/water/moisture/snow fields. |
| `TerrainWaterBody` | Water plane descriptor (`center_world`, `half_extent`, `surface_y`, `depth`) for sea, lakes/oasis and river channel patches. |
| `biome_weights` | Smooth normalised biome weights at a world point for the default test ground. |
| `BiomeProfile` | Data-driven elevation/noise/material profile for one `BiomeKind`. |
| `BiomeRegion` | Places a `BiomeProfile` with a `RegionShape`, priority and relative weight. |
| `RegionShape` | `GlobalBase`, `HalfPlane`, `Box` or `Circle` spatial region with smooth falloff. |
| `FlatPadSpec` | Named rectangular flattened pad with height, tint and surface kind. |
| `LakeSpec` | Named organic lake/oasis basin (centre, radius, warp fraction, surface, depth, bank width, green ring). |
| `RiverSpec` | Named river centre-line (`[x, z, water_surface_y]`), half width and channel depth. |
| `RoadSpec` | Named road spline control points, half width, paved flag and closed-loop flag. |
| `TerrainBlueprint` | Complete world description (`config`, `regions`, `flat_pads`, `lakes`, `rivers`, `roads`) with `test_ground(seed)` and `with_config`. |
| `TerrainConfig` | Seed, tile size, map half extent, sea level and `enable_erosion` (see `Default`). |
| `WorldTerrain` | Immutable `Send + Sync` evaluator shared across streaming workers; `new` uses the test-ground blueprint, `from_blueprint` evaluates any world. |
| `TileMeshData` | Renderer-ready tile mesh, tile-local coordinates, AABB and optional heightfield. |
| `MAX_LOD` | Coarsest LOD index (4). |
| `build_tile_mesh` | Build a tile mesh at a given LOD (`0..=4`). |
| `cells_for_lod` | Grid cells per tile edge for an LOD. |
| `RoadControlPoint` | Spline control point with target surface height. |
| `RoadHit` | Nearest road distance, half width, target height and paved flag. |
| `RoadProximity` | Combined nearest paved and dirt road hits plus shoulder blend widths. |
| `RoadSample` | One sampled point on a road polyline. |
| `RoadSpline` | Deterministic Catmull-Rom road spline with length and straight-run queries. |
| `RoadNetwork` | Road network with spatial index, `test_ground` layout and generic spline-list construction. |
| `StreamConfig` | LOD distances, unload distance, upload budget, cache cap, worker count and `hysteresis_m`. |
| `StreamStats` | Active tiles, pending jobs, ready backlog, totals generated/evicted and `skipped_stale`. |
| `StreamStep` | Tiles ready this frame, unloaded tile coords and stats. |
| `TerrainStreamer` | Background tile streamer; joins workers cleanly in `Drop`. |

## Tests

- `nice -n 10 cargo test --release -p nocturne_terrain` covers world precision at 500 km, same-seed
  determinism over 500 points, all eight test-ground sections through the blueprint preset, exact tile seams,
  all five LOD meshes, heightfield consistency, biome weight validity over 1000 points, cavity AO, realistic
  erosion determinism/effect and border fade, sea/lake/oasis/river water bodies, organic lake shoreline
  variance, smooth desert dune and mountain slope/step sanity, snow-cap visibility, streaming
  budget/eviction/drop, zero-hole interim tiles, coarsening + hysteresis, stale generation tokens, a completely
  different volcanic-island `TerrainBlueprint` (valid crack-free LOD 0-4 tiles and exact seams with zero code
  changes), and LOD 0 tile generation time (< 6 ms on one core in release with erosion).

## Feature limits

- The default `WorldTerrain::new` layout is the 5 x 5 km test-ground blueprint described in `docs/ROADMAP.md`
  section 11; `seed` changes noise detail, not region placement. Any other world supplies its own
  `TerrainBlueprint` to `WorldTerrain::from_blueprint`.
- LOD 0 has 2 m vertex spacing (65 x 65 samples) and LOD 4 has 32 m; there is no GPU displacement or virtual
  geometry, and adaptive skirts hide LOD seams rather than stitching exact edge triangles.
- Erosion is a coarse 257 x 257 deterministic macro pass sampled bicubically; it is not a high-resolution
  flow simulation, and it is faded out around flat pads, lakes, the proving ground, compound and coastline.
- River water bodies are stepped axis-aligned `TerrainWaterBody` patches tucked inside the carved channels
  (rotated/oriented water polygons are not part of the descriptor yet).
- `TerrainStreamer` returns generated meshes to the caller and caches only tile metadata + LODs; GPU upload and
  mesh lifetime stay with the renderer.
