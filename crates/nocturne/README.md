# nocturne

Single public facade crate for games built on the Nocturne engine. Games depend only on `nocturne`, import
`nocturne::prelude::*`, and implement the small `Game` trait instead of wiring every subsystem crate directly.

## Re-exported subsystems

`nocturne::core`, `nocturne::world`, `nocturne::physics`, `nocturne::audio`, `nocturne::procgen`,
`nocturne::ai`, `nocturne::render`, `nocturne::asset`, `nocturne::ui`, `nocturne::gameplay`,
`nocturne::terrain`, `nocturne::foliage`, `nocturne::platform`, `nocturne::app`, `nocturne::cloth`,
`nocturne::fracture`, `nocturne::vehicle`, `nocturne::rig`, `nocturne::anim`, plus `nocturne::glam`.

`nocturne::prelude` exposes `World`, `EntityId`, `Transform`, `AnimPlayer`, `AnimWorldBridge`,
`step_world_anim_players`, `CommandBus`, `Camera`, `RenderFrame`, `RenderSettings`, `QualityPreset`,
`Environment`, `WorldTerrain`, `TerrainBlueprint`, `FoliageBlueprint`, `FixedStep`, `Game`, `Vec2`,
`Vec3`, `Quat`, `Mat4`.

## Entry points

| Name | Signature | When to use |
|---|---|---|
| `Game` | `pub trait Game` | Game hook trait: `name()`, `tick(&mut World, dt)`, and default `on_command(&mut World, &str)` forwarding to the validated JSON command bus. |
| `AnimWorldBridge` | `pub struct AnimWorldBridge` | Reusable ECS bridge between `AnimPlayer` entities and `nocturne_anim` graphs/clips: register graph templates or clip-driven graphs, per-entity graph state, root-motion/speed/looping/parameter handling. |
| `AnimWorldBridge::register_graph` | `pub fn register_graph(&mut self, graph_id: impl Into<String>, skeleton: Skeleton, graph: AnimGraph)` | Register an `AnimGraph` template under a graph key. |
| `AnimWorldBridge::register_clip` | `pub fn register_clip(&mut self, graph_id: impl Into<String>, clip_id: impl Into<String>, skeleton: Skeleton, clip: Clip)` | Register a clip-driven graph (or add a named clip) keyed by graph/clip ids. |
| `AnimWorldBridge::step_world` | `pub fn step_world(&mut self, world: &mut World, dt: f32) -> usize` | Advance every `AnimPlayer` entity deterministically, apply root motion to `Transform`, and record fired notify names. |
| `step_world_anim_players` | `pub fn step_world_anim_players(world: &mut World, bridge: &mut AnimWorldBridge, dt: f32) -> usize` | Free-function ECS system facade calling `AnimWorldBridge::step_world`. |

## Tests

- `nice -n 10 cargo test --release -p nocturne -p nocturne_world -p nocturne_cli` — includes the
  `tests/prelude_only.rs` integration test proving a minimal game struct compiles and runs using only
  `use nocturne::prelude::*;` with the world, render, terrain, foliage and core prelude types, plus
  `tests/anim_player_bridge.rs` proving deterministic spawning/stepping of `Transform` + `AnimPlayer`
  entities through `step_world_anim_players` (root motion, notifies and pause behavior).
- `nice -n 10 cargo run --release -p nocturne_cli -- accept --skip-gpu` — runs docs/architecture gates and the
  facade plus world/CLI acceptance tests and emits one JSON envelope.

## Feature limits

- The facade is a pure re-export layer with no logic beyond the `Game` trait; it compiles every subsystem
  crate dependency listed above, including renderer/platform crates.
- `Game` defines only `name`, `tick` and `on_command`; windowed looping, rendering and asset staging remain
  owned by the game or `nocturne::platform` / `nocturne::app`.
