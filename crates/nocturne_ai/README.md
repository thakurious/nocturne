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
- `src/traffic.rs`: engine-generic multi-lane AI traffic (`TrafficNode`, `TrafficLane`, `TrafficNetwork`, `IntersectionSignalState`, `SignalColor`, `SignalPhase`, `TrafficVehicleSpec`, `TrafficObstacle`, `TrafficAgent`, `TrafficConfig`, `TrafficSim`) with IDM car-following, signalized grid axis groups, obstacle yielding and focus-bubble recycling.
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
| `TrafficNode` | `pub struct TrafficNode` | Graph intersection/waypoint with `id`, `pos`, `is_signalized` and `is_roundabout`. |
| `TrafficLane` | `pub struct TrafficLane` | Directed lane with `from_node`, `to_node`, `speed_limit_mps`, `width_m`, `waypoints` and `next_lanes`. |
| `TrafficNetwork` | `pub struct TrafficNetwork` | Precomputed lane graph with cumulative arc lengths, smooth position/tangent sampling, stop-line distances and lane axes. |
| `TrafficNetwork::from_nodes_and_lanes` | `pub fn from_nodes_and_lanes(nodes: Vec<TrafficNode>, lanes: Vec<TrafficLane>) -> Self` | Build/sanitize the network and precompute lane geometry/links. |
| `TrafficNetwork::sample_lane` | `pub fn sample_lane(&self, lane_id: u32, dist_m: f32) -> (Vec3, Vec3)` | Smoothly sample `(position, unit tangent)` at arc distance along a lane. |
| `TrafficNetwork::lane_length` | `pub fn lane_length(&self, lane_id: u32) -> f32` | Arc length of a lane in metres. |
| `TrafficNetwork::stop_line_distance` | `pub fn stop_line_distance(&self, lane_id: u32) -> f32` | Stop-line distance from lane start before the end node. |
| `TrafficNetwork::lane_axis` | `pub fn lane_axis(&self, lane_id: u32) -> u8` | Flow axis (`0` = N/S along Z, `1` = E/W along X). |
| `TrafficNetwork::node` | `pub fn node(&self, id: u32) -> Option<&TrafficNode>` | Node lookup by id. |
| `TrafficNetwork::lane` | `pub fn lane(&self, id: u32) -> Option<&TrafficLane>` | Lane lookup by id. |
| `TrafficNetwork::node_count` | `pub fn node_count(&self) -> usize` | Node count. |
| `TrafficNetwork::lane_count` | `pub fn lane_count(&self) -> usize` | Lane count. |
| `STOP_LINE_BACKOFF_M` | `pub const STOP_LINE_BACKOFF_M: f32` | Stop-line backoff before lane end (`3.0 m`). |
| `SignalColor` | `pub enum SignalColor` | `Green`, `Yellow`, `Red`. |
| `SignalPhase` | `pub enum SignalPhase` | `Green`, `Yellow`, `AllRed`. |
| `IntersectionSignalState` | `pub struct IntersectionSignalState` | `node_id`, `phase_timer_s`, `green_axis` (`0` = N/S, `1` = E/W) and `phase`. |
| `IntersectionSignalState::color_for_dir` | `pub fn color_for_dir(&self, dir_xz: Vec2) -> SignalColor` | Lamp color for traffic travelling along `dir_xz`. |
| `TrafficVehicleSpec` | `pub struct TrafficVehicleSpec` | Multi-class dimensions/IDM parameters: `class_id`, length/width, max speed/accel, comfortable decel, min gap, headway and wheel radius. |
| `TrafficObstacle` | `pub struct TrafficObstacle` | Dynamic obstacle (`pos`, `vel`, `radius_m`) such as the player car / hazards for lane yielding. |
| `TrafficAgent` | `pub struct TrafficAgent` | Live traffic actor state: id/class/color seed, lane/dist/speed/accel, pos/forward/yaw/steer/wheel spin, brake/headlights and body pitch/roll. |
| `TrafficConfig` | `pub struct TrafficConfig` | Bubble/spawn/despawn radii, target active count and green/yellow/all-red signal durations. |
| `TrafficSim` | `pub struct TrafficSim` | Deterministic traffic simulator: signals, IDM following, red-light stops, obstacle yielding, lane transitions and recycling. |
| `TrafficSim::new` | `pub fn new(network: TrafficNetwork, specs: Vec<TrafficVehicleSpec>, config: TrafficConfig, seed: u64) -> Self` | Create signals and deterministic state for a network/spec set. |
| `TrafficSim::populate_initial` | `pub fn populate_initial(&mut self, focus_pos: Vec3)` | Fill the focus bubble with safely spaced non-overlapping agents. |
| `TrafficSim::spawn_on_lane` | `pub fn spawn_on_lane(&mut self, lane_id: u32, dist_m: f32, speed_mps: f32, class_index: usize) -> Option<usize>` | Deterministically place one extra agent on a lane. |
| `TrafficSim::step` | `pub fn step(&mut self, dt: f32, focus_pos: Vec3, obstacles: &[TrafficObstacle], headlights_on: bool)` | Advance signals, IDM following, stops/yielding, transitions and bubble respawning. |
| `TrafficSim::agents` | `pub fn agents(&self) -> &[TrafficAgent]` | Current agents in stable slot order. |
| `TrafficSim::signal_state` | `pub fn signal_state(&self, node_id: u32) -> Option<&IntersectionSignalState>` | Signal state for a signalized node id. |
| `TrafficSim::nearest_agents` | `pub fn nearest_agents(&self, pos: Vec3, max_count: usize) -> Vec<usize>` | Nearest agent slot indices sorted by horizontal distance for audio/Doppler budgeting. |

## Tests

- `nice -n 10 cargo test --release -p nocturne_ai` — all unit/integration tests pass (61 pre-existing + 5 traffic tests = 66 passed, 0 failed, 2 ignored).
- Traffic tests (`crates/nocturne_ai/tests/traffic_tests.rs`): 5 passed covering the 100-agent 3x3 km grid stress test (zero overlaps, red-light stops + green restarts, measured ~0.027 ms/step release CPU), focused signal yellow/all-red/green cycle, player-car obstacle brake-and-resume, 1.5 km focus bubble recycling and deterministic replay/nearest-agent queries.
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
- No polygon-navmesh crowd simulation beyond `TrafficSim` lane-based IDM traffic, ORCA/avoidance helpers and sample-based cover search.
- `TrafficSim` is a lane-graph simulator (no free-roam off-road driving, no car-vs-car physics collision response beyond IDM gaps/clamps); it stays dependency-free and takes player/hazard positions as `TrafficObstacle` inputs.
