# nocturne_terrain

5 x 5 km multi-biome tiled terrain for Nocturne: camera-relative `f64` world coordinates, a deterministic
multi-biome height/splat evaluator, quadtree-style LOD tile meshes with crack-free skirts, and a budgeted
background streamer using only `std::thread` (no extra dependencies).

Coordinates follow the engine convention: right-handed, +Y up, -Z north (`x < 0` west, `x > 0` east,
`z < 0` north, `z > 0` south). The default map spans `[-2560, 2560]` on X and Z (5120 x 5120 m, 26.21 km^2)
in 40 x 40 tiles of 128 m.

## Modules

- `src/coords.rs`: `WorldPos` (f64), `TileCoord`, `OriginShifter` for a floating camera-relative render origin.
- `src/biomes.rs`: `BiomeKind` (8 sections), `BiomeSample`, layout weights, lake/river geometry, surface mapping.
- `src/roads.rs`: Catmull-Rom `RoadSpline`, `RoadNetwork` (main paved loop, mountain switchback spur, dirt tracks),
  nearest-road queries and spatial index.
- `src/field.rs`: `TerrainConfig`, immutable `WorldTerrain` (`sample_height`, `sample_normal`, `sample_biome`,
  `sample_heightfield_tile`), exact bit-for-bit tile seams.
- `src/mesh.rs`: LOD `0..=4` tile mesher (`build_tile_mesh`) producing tile-local `MeshData`, edge skirts,
  vertex biome/road/moisture/snow colours, `local_aabb` and LOD 0/1 physics heightfields.
- `src/stream.rs`: `TerrainStreamer` worker pool, ring LOD selection, per-frame upload budget, LRU eviction.

## Public types and functions

| Name | Purpose |
|---|---|
| `WorldPos` | Absolute f64 world position with `relative_to` for camera-relative f32 rendering. |
| `TileCoord` | Integer tile index; `world_origin` / `world_center`. |
| `OriginShifter` | Snaps the floating render origin when the camera leaves the threshold radius. |
| `BiomeKind` | Mountains, Forest, Desert, Grassland, Coast, RiverBed, ProvingGround, Oasis. |
| `BiomeSample` | Dominant biome, surface kind, 8 weights, road/dirt/water/moisture/snow fields. |
| `biome_weights` | Smooth normalised biome weights at a world point. |
| `TerrainConfig` | Seed, tile size, map half extent and sea level (see `Default`). |
| `WorldTerrain` | Immutable `Send + Sync` evaluator shared across streaming workers. |
| `TileMeshData` | Renderer-ready tile mesh, tile-local coordinates, AABB and optional heightfield. |
| `MAX_LOD` | Coarsest LOD index (4). |
| `build_tile_mesh` | Build a tile mesh at a given LOD (`0..=4`). |
| `cells_for_lod` | Grid cells per tile edge for an LOD. |
| `RoadControlPoint` | Spline control point with target surface height. |
| `RoadHit` | Nearest road distance, half width, target height and paved flag. |
| `RoadProximity` | Combined nearest paved and dirt road hits plus shoulder blend widths. |
| `RoadSample` | One sampled point on a road polyline. |
| `RoadSpline` | Deterministic Catmull-Rom road spline with length and straight-run queries. |
| `RoadNetwork` | Test-ground road network with spatial index and test-ground constructor. |
| `StreamConfig` | LOD distances, unload distance, upload budget, cache cap and worker count. |
| `StreamStats` | Active tiles, pending jobs, ready backlog, totals generated/evicted. |
| `StreamStep` | Tiles ready this frame, unloaded tile coords and stats. |
| `TerrainStreamer` | Background tile streamer; joins workers cleanly in `Drop`. |

## Tests

- `nice -n 10 cargo test --release -p nocturne_terrain` covers world precision at 500 km, same-seed
  determinism over 500 points, all seven test-ground sections, exact tile seams, all five LOD meshes,
  heightfield consistency, biome weight validity over 1000 points, streaming budget/eviction/drop, and LOD 0
  tile generation time (< 25 ms on one core in release).

## Feature limits

- The layout is the fixed 5 x 5 km test ground described in `docs/ROADMAP.md` section 11; `seed` changes noise
  detail, not the section placement.
- LOD 0 has 2 m vertex spacing (65 x 65 samples) and LOD 4 has 32 m; there is no GPU displacement or virtual
  geometry, and skirts hide LOD seams rather than stitching exact edge triangles.
- `TerrainStreamer` returns generated meshes to the caller and caches only tile metadata + LODs; GPU upload and
  mesh lifetime stay with the renderer.
