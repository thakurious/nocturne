# nocturne_ai

Engine-agnostic AI toolkit on pure CPU: navigation grid and pathfinding, perception (sight, hearing, awareness,
stimulus log), behaviour tree runtime with blackboard, steering behaviours with collision avoidance, path
following/queues and small utility scoring. World queries come in as closures or the caller's host type.

## Modules

- `src/nav/mod.rs`: `NavGrid`, `NavParams`, component labelling, `find_path`, `stamp_obstacle`, `memory_bytes`; re-exports submodules.
- `src/nav/search.rs`: `PathSearch` incremental A*, `SearchStatus`, `path_length_xz`.
- `src/nav/follow.rs`: `PathFollower`, `FollowParams`, `FollowOutput`, `FollowStatus` for corridor following and replanning.
- `src/nav/queue.rs`: `PathQueue`, `PathRequest`, `PathResult`, `Ticket` for time-sliced path requests.
- `src/nav/flight.rs`: `FlightField` altitude/clearance field for flying agents.
- `src/nav/tactics.rs`: `CoverParams`, `CoverResult`, `find_cover`, flank and random walkable points.
- `src/nav/tiled.rs`: `TiledNavMesh`, `TiledNavConfig`, `NavSample`, `NavTileCoord`, `NavTile`, `NavPortal`, `NavSide` for streaming tiled navigation on 5x5 km worlds, with tile-region portal links, hierarchical cross-tile A* and walkable line-of-sight smoothing.
- `src/perception/mod.rs`: `Perceiver` bundling `see`, `hear`, `damaged`, `tick`, awareness queries.
- `src/perception/sight.rs`: `SightConfig`, `Observer`, `SightTarget`, `SightSample`, `evaluate_sight`.
- `src/perception/hearing.rs`: `NoiseKind`, `NoiseEvent`, `HearingConfig`, `Heard`, `hear`.
- `src/perception/awareness.rs`: `Awareness`, `AwarenessConfig`, `AwarenessState`, `LastKnown`, `SightObs`.
- `src/perception/stimulus.rs`: `Stimulus`, `StimulusKind`, `StimulusLog`.
- `src/bt/mod.rs`: `Status`, `Tick`, `Node`, `BehaviorTree`; `nodes.rs` (`seq`, `sel`, `parallel`, decorators, `Build`) and `blackboard.rs` (`BbSchema`, `Blackboard`, `Key`, `Value`).
- `src/steering/mod.rs`: behaviours (`seek`, `flee`, `arrive`, `pursue`, `evade`, `Wander`), `predictive_avoid`, `Whiskers`, `Arbiter`, `Orca`, `Vehicle`.
- `src/utility.rs`: `Curve`, `Consideration`, `Chooser`, `combine` for utility scoring.

## Entry points

| Name | Signature | When to use |
|---|---|---|
| `NavGrid::build` | `pub fn build(hf: &Heightfield, obstacles: &[Obb], params: &NavParams) -> Self` | Build the walkability/clearance grid from terrain and static OBB obstacles. |
| `NavGrid::find_path` | `pub fn find_path(&self, from: Vec3, to: Vec3, out: &mut Vec<Vec3>) -> bool` | Find a smoothed any-angle path between two world positions. |
| `NavGrid::nearest_walkable` | `pub fn nearest_walkable(&self, p: Vec3, max_radius: f32) -> Option<Vec3>` | Snap a point to the nearest walkable cell, or reject if too far. |
| `NavGrid::stamp_obstacle` | `pub fn stamp_obstacle(&mut self, obb: &Obb, blocked: bool)` | Mark/unmark a dynamic obstacle on the grid. |
| `NavParams` | `pub struct NavParams` | Grid cell size, slope limit, step height, agent height/radius, snap radius and heuristic weight. |
| `path_length_xz` | `pub fn path_length_xz(p: &[Vec3]) -> f32` | Measure horizontal path length. |
| `TiledNavMesh::new` | `pub fn new(config: TiledNavConfig) -> Self` | Create a streaming tiled navigation mesh. |
| `TiledNavMesh::ensure_radius` | `pub fn ensure_radius(&mut self, center_xz: Vec2, radius_m: f32, sample: &impl Fn(f32, f32) -> NavSample) -> usize` | Bake missing tiles around a point, evict the furthest tiles above the cache cap, and relink portals. |
| `TiledNavMesh::build_or_insert_tile` | `pub fn build_or_insert_tile(&mut self, coord: NavTileCoord, sample: &impl Fn(f32, f32) -> NavSample) -> &NavTile` | Bake or rebuild one tile and refresh its neighbour portal links. |
| `TiledNavMesh::find_path` | `pub fn find_path(&self, start: Vec3, goal: Vec3) -> Option<Vec<Vec3>>` | Find a smoothed cross-tile path through the coarse portal graph and local corridor refinement. |
| `TiledNavMesh::invalidate_tile` | `pub fn invalidate_tile(&mut self, coord: NavTileCoord) -> bool` | Drop a cached tile and its portal links so it can be rebuilt after a dynamic change. |
| `TiledNavMesh::remove_tile` | `pub fn remove_tile(&mut self, coord: NavTileCoord) -> bool` | Remove a tile from the mesh and refresh neighbour portal links. |
| `TiledNavMesh::is_walkable` | `pub fn is_walkable(&self, world_xz: Vec2) -> bool` | Test whether the loaded walkable cell under a world position is traversable. |
| `TiledNavMesh::sample_height` | `pub fn sample_height(&self, world_xz: Vec2) -> Option<f32>` | Read the baked cell height under a world position when its tile is loaded. |
| `TiledNavMesh::tile_count` | `pub fn tile_count(&self) -> usize` | Number of tiles currently cached. |
| `TiledNavMesh::portal_link_count` | `pub fn portal_link_count(&self) -> usize` | Number of cross-tile portal links currently active. |
| `TiledNavConfig` | `pub struct TiledNavConfig` | Tile size, cells per tile, slope limit, step height, agent radius and tile cache cap. |
| `NavSample` | `pub struct NavSample` | Caller-supplied height, slope, blocked flag and traversal cost for one world point. |
| `NavTileCoord` | `pub struct NavTileCoord` | Tile coordinate (`tx`, `tz`) used to stream and cache tiles. |
| `NavTile::bake` | `pub fn bake(coord: NavTileCoord, config: &TiledNavConfig, sample: &impl Fn(f32, f32) -> NavSample) -> Self` | Bake walkability, heights, costs, regions and border portals for one tile. |
| `NavTile` | `pub struct NavTile` | Baked tile data: walkable flags, heights, costs, region IDs and portals. |
| `NavPortal` | `pub struct NavPortal` | Contiguous walkable border span with side, range, region ID and midpoint height. |
| `NavSide` | `pub enum NavSide` | Tile edge orientation: North, South, East or West. |
| `Perceiver::see` | `pub fn see(&mut self, id: u32, obs: &Observer, target: &SightTarget, los: &mut dyn FnMut(Vec3, Vec3) -> bool) -> SightSample` | Feed one sight evaluation with a caller-supplied line-of-sight closure. |
| `Perceiver::hear` | `pub fn hear(&mut self, listener: Vec3, ev: &NoiseEvent, source: Option<u32>, occlusion: Option<&mut dyn FnMut(Vec3, Vec3) -> f32>) -> Option<Heard>` | Feed a noise event; awareness rises with distance falloff and occlusion. |
| `BehaviorTree` | `pub struct BehaviorTree<C>` | Reactive behaviour tree over a user context `C` with a typed blackboard. |
| `action` | `pub fn action<C: 'static>(name: &str, f: impl FnMut(&mut Tick<C>) -> Status + 'static) -> N<C>` | Leaf action node in a behaviour tree. |
| `seek` | `pub fn seek<V: Vector>(pos: V, target: V, max_speed: f32) -> V` | Steering desired velocity toward a target (works for `Vec2` and `Vec3`). |
| `Vehicle` | `pub struct Vehicle<V: Vector>` | Acceleration- and turn-rate-limited point mass; `step` integrates steering. |

## Tests

- `nice -n 10 cargo test --release -p nocturne_ai` — 61 passed, 0 failed, 2 ignored across the lib unit tests and integration suites.
- Tiled navigation tests (`crates/nocturne_ai/tests/tiled_nav_tests.rs`): 7 passed covering single-tile and cross-tile detours,
  river bridge string pulling, 5x5 km streaming/eviction with cheaper road preference, unreachable island/cliff queries,
  dynamic tile rebuild rerouting, tile metadata/erosion, and determinism/performance.
- Tiled navigation performance prints (measured in `--release`): tile bake min 0.028 ms, mean 0.031 ms;
  500 m cross-tile path query min 0.860 ms, mean 1.001 ms; unreachable island query 0.0054 ms, cliff query 0.0035 ms.
- Navigation performance test prints (measured here): 1025x1025 = 1,050,625 cells build 102 ms, 11.6 MB, 15 components;
  typical ~100 m paths mean 0.033 ms, worst 0.266 ms; worst across map 0.771 ms; unreachable 0.0001 ms;
  stamp 10x10 m box 0.11 ms; component refresh (512x512) 3.49 ms.

## Feature limits

- Navigation is a 2D grid over a `Heightfield`, not a polygon navmesh; there are no off-mesh links, jump links or 3D flight paths (use `FlightField` separately).
- `TiledNavMesh` is a streaming square-cell tile grid (default 64 m tiles, 32x32 cells, 2 m resolution) rather than a Recast polygon mesh;
  cross-tile paths use tile-region portal links and local corridor refinement, with tile-local obstacle erosion for wider agents.
- Grid resolution is uniform (`cell_size` 0.5 to 1.0 m typical); 1M-cell worlds cost about 11.6 MB and 100 ms to build.
- Behaviour tree nodes require `C: 'static`; machine AI in `kestrel_enemies` uses explicit state machines instead.
- Perception line of sight and occlusion are closures; the crate never touches physics, render or audio directly.
- No crowd simulation beyond ORCA/avoidance helpers; no cover graph search beyond the sample-based `find_cover`.
