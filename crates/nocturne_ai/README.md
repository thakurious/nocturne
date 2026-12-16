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
| `Perceiver::see` | `pub fn see(&mut self, id: u32, obs: &Observer, target: &SightTarget, los: &mut dyn FnMut(Vec3, Vec3) -> bool) -> SightSample` | Feed one sight evaluation with a caller-supplied line-of-sight closure. |
| `Perceiver::hear` | `pub fn hear(&mut self, listener: Vec3, ev: &NoiseEvent, source: Option<u32>, occlusion: Option<&mut dyn FnMut(Vec3, Vec3) -> f32>) -> Option<Heard>` | Feed a noise event; awareness rises with distance falloff and occlusion. |
| `BehaviorTree` | `pub struct BehaviorTree<C>` | Reactive behaviour tree over a user context `C` with a typed blackboard. |
| `action` | `pub fn action<C: 'static>(name: &str, f: impl FnMut(&mut Tick<C>) -> Status + 'static) -> N<C>` | Leaf action node in a behaviour tree. |
| `seek` | `pub fn seek<V: Vector>(pos: V, target: V, max_speed: f32) -> V` | Steering desired velocity toward a target (works for `Vec2` and `Vec3`). |
| `Vehicle` | `pub struct Vehicle<V: Vector>` | Acceleration- and turn-rate-limited point mass; `step` integrates steering. |

## Tests

- `nice -n 10 cargo test --release -p nocturne_ai` — measured 54 passed, 0 failed, 2 ignored, about 0.43 s wall time.
- Navigation performance test prints (measured here): 1025x1025 = 1,050,625 cells build 102 ms, 11.6 MB, 15 components;
  typical ~100 m paths mean 0.033 ms, worst 0.266 ms; worst across map 0.771 ms; unreachable 0.0001 ms;
  stamp 10x10 m box 0.11 ms; component refresh (512x512) 3.49 ms.

## Feature limits

- Navigation is a 2D grid over a `Heightfield`, not a polygon navmesh; there are no off-mesh links, jump links or 3D flight paths (use `FlightField` separately).
- Grid resolution is uniform (`cell_size` 0.5 to 1.0 m typical); 1M-cell worlds cost about 11.6 MB and 100 ms to build.
- Behaviour tree nodes require `C: 'static`; machine AI in `kestrel_enemies` uses explicit state machines instead.
- Perception line of sight and occlusion are closures; the crate never touches physics, render or audio directly.
- No crowd simulation beyond ORCA/avoidance helpers; no cover graph search beyond the sample-based `find_cover`.
