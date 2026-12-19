# nocturne_world

Lightweight deterministic game world storage, scene description and validated JSON command/event bus for
Nocturne. Pure Rust with only `nocturne_core` and `glam`; no ECS or serialization crates.

## Entity storage decision

`World` is a generational slot map (`EntityId { index, generation }`) with one dense typed `SparseSet<T>`
column per built-in component. No external ECS crate (`hecs`, `bevy_ecs`) is used: the slot map is small,
deterministic, easy to snapshot and keeps command validation explicit. Archetype ECS crates can be deferred
until archetype-scale query workloads require them later.

Built-in components: `Name`, `Transform`, `Bounds`, `Tags`, `Kind`, `Velocity`, `LightNode` (aliases
`LightComponent`, `TagSet`), `MeshRef`, `ColliderRef` and the data-driven `AnimPlayer` animation component.

## Modules

- `src/entity.rs`: `EntityId`, `SparseSet`, `Component`, all built-in components, `World` and `WorldStats`.
- `src/anim_player.rs`: `AnimPlayer` playback state (`graph_id`, `clip_id`, time/speed/paused/looping,
  blend weight, root-motion flag, named float/bool parameter maps, last root delta/yaw and active notify
  names) with non-finite-safe parameter helpers.
- `src/scene.rs`: `SceneDesc` and `EntitySpec` with deterministic `apply_to` and `snapshot` (including
  `AnimPlayer` round-trips).
- `src/command.rs`: `Command`, `CommandBus`, `CommandResult`, `CommandError`, `WorldEvent`, the
  zero-dependency `JsonValue` parser/serializer and strict validation/execution helpers.
- `src/environment.rs`: the unified top/bottom **Environment & Weather Framework** (wave 6 W6-4b):
  `EnvironmentController`, `Season`, `ClimateProfile`, `WeatherPreset` and the per-tick
  `WorldEnvironmentSnapshot` integration outputs for renderer, vegetation, cloth, vehicles and audio.
  Pure CPU with only `glam` (no `nocturne_render` dependency, preserving foundation layering).
- `src/streaming.rs`: generic progressive world streaming (`CellCoord`, `StreamLod`, `StreamingConfig`,
  `StreamingEvent`, `StreamingStats`, `WorldStreamer`): deterministic three-ring LOD scheduling with
  hysteresis, velocity lookahead and per-tick load/unload budgets, independent of any game content.
- `src/lib.rs`: public re-exports and unit tests.

## Entry points

| Name | Signature | When to use |
|---|---|---|
| `EntityId` | `pub struct EntityId { pub index: u32, pub generation: u32 }` | Stable entity handle; stale generations are rejected after slot reuse. |
| `World` | `pub struct World` | Deterministic entity/component store; `spawn`, `despawn`, `is_alive`, typed `insert`/`get`/`get_mut`/`remove`, sorted `iter`. |
| `SparseSet` | `pub struct SparseSet<T>` | Dense typed component column with insert/get/get_mut/remove and sorted-slot iteration. |
| `World::spawn` | `pub fn spawn(&mut self) -> EntityId` | Create an entity, reusing a freed slot with a bumped generation. |
| `World::despawn` | `pub fn despawn(&mut self, id: EntityId) -> bool` | Remove an entity and all its components; stale ids return false. |
| `World::iter` | `pub fn iter(&self) -> impl Iterator<Item = EntityId> + '_` | Deterministic ascending-slot iteration over alive entities. |
| `World::integrate_velocity` | `pub fn integrate_velocity(&mut self, dt: f32) -> usize` | Fixed-step position integration for entities with `Velocity` and `Transform`. |
| `World::set_anim_player` | `pub fn set_anim_player(&mut self, id: EntityId, player: AnimPlayer) -> bool` | Attach or replace an `AnimPlayer` on a live entity. |
| `World::anim_player` | `pub fn anim_player(&self, id: EntityId) -> Option<&AnimPlayer>` | Borrow an entity's `AnimPlayer`; stale/dead ids return `None`. |
| `World::anim_player_mut` | `pub fn anim_player_mut(&mut self, id: EntityId) -> Option<&mut AnimPlayer>` | Mutably borrow an entity's `AnimPlayer`. |
| `World::remove_anim_player` | `pub fn remove_anim_player(&mut self, id: EntityId) -> Option<AnimPlayer>` | Detach and return an entity's animation state. |
| `World::anim_players_iter` | `pub fn anim_players_iter(&self) -> impl Iterator<Item = (EntityId, &AnimPlayer)> + '_` | Deterministic ascending-slot iteration over entities with `AnimPlayer`. |
| `World::anim_players_iter_mut` | `pub fn anim_players_iter_mut(&mut self) -> impl Iterator<Item = (EntityId, &mut AnimPlayer)> + '_` | Mutable deterministic ascending-slot iteration over `AnimPlayer` components. |
| `World::stats` | `pub fn stats(&self) -> WorldStats` | Entity, slot, free-slot and per-component counts (including `anim_players`). |
| `AnimPlayer` | `pub struct AnimPlayer` | Data-driven animation playback component: graph/clip keys, time/speed/paused/looping, blend weight, root-motion flag, float/bool params, last root delta/yaw and active notify names. |
| `AnimPlayer::new` | `pub fn new(graph_id: impl Into<String>) -> Self` | Create a player with neutral defaults (speed 1, looping, full weight, root motion on). |
| `AnimPlayer::with_clip` | `pub fn with_clip(mut self, clip_id: impl Into<String>) -> Self` | Select the initial clip key. |
| `AnimPlayer::set_float` | `pub fn set_float(&mut self, name: impl Into<String>, value: f32)` | Set/insert a named float parameter; non-finite values clamp safely to `0.0`. |
| `AnimPlayer::get_float` | `pub fn get_float(&self, name: &str) -> f32` | Read a named float parameter (`0.0` when absent). |
| `AnimPlayer::set_bool` | `pub fn set_bool(&mut self, name: impl Into<String>, value: bool)` | Set/insert a named boolean parameter. |
| `AnimPlayer::get_bool` | `pub fn get_bool(&self, name: &str) -> bool` | Read a named boolean parameter (`false` when absent). |
| `Transform` | `pub struct Transform { pub pos: Vec3, pub rot: Quat, pub scale: Vec3 }` | Position/rotation/scale component with `matrix()` and finite validation helper. |
| `Name` | `pub struct Name(pub String)` | Optional human-readable entity name component. |
| `Bounds` | `pub struct Bounds { pub half_extents: Vec3 }` | Local AABB half-extents component. |
| `Tags` | `pub struct Tags(pub Vec<String>)` | Free-form string tags component. |
| `Kind` | `pub struct Kind(pub String)` | Entity kind/category component. |
| `Velocity` | `pub struct Velocity(pub Vec3)` | Linear velocity component used by fixed-step integration. |
| `LightNode` | `pub struct LightNode` | Light component: colour, intensity, radius and shadow flag. |
| `MeshRef` | `pub struct MeshRef(pub String)` | Mesh asset reference component. |
| `ColliderRef` | `pub struct ColliderRef(pub String)` | Collider reference component. |
| `SceneDesc` | `pub struct SceneDesc` | Unified scene description: name, seed, time_of_day and entities. |
| `EntitySpec` | `pub struct EntitySpec` | Optional component fields for one scene entity; builder helpers `with_name`, `with_kind`, `with_transform`, `with_anim_player`. |
| `SceneDesc::apply_to` | `pub fn apply_to(&self, world: &mut World) -> Vec<EntityId>` | Spawn all described entities deterministically and return their ids. |
| `SceneDesc::snapshot` | `pub fn snapshot(world: &World) -> SceneDesc` | Capture the world in deterministic ascending slot order. |
| `Command` | `pub enum Command` | Typed commands: `Spawn`, `Despawn`, `SetTransform`, `SetVelocity`, `Step`, `QueryEntity`, `ListEntities`, `WorldStats`. |
| `CommandBus` | `pub struct CommandBus` | Typed JSON command/event bus facade with `handle_command(&mut self, &mut World, &str)`. |
| `handle_command` | `pub fn handle_command(world: &mut World, command: &Command) -> CommandResult` | Execute a typed command after boundary validation. |
| `handle_command_json` | `pub fn handle_command_json(world: &mut World, json_str: &str) -> CommandResult` | Parse and execute one JSON command, returning structured ok/error/events. |
| `parse_command_json` | `pub fn parse_command_json(json_str: &str) -> Result<Command, CommandError>` | Parse a command without mutating a world. |
| `CommandResult` | `pub struct CommandResult` | Result envelope: `ok`, `value_json`, `events`, optional `error`. |
| `CommandError` | `pub struct CommandError` | Structured error with `code`, `message`, `expected` and `hint`. |
| `WorldEvent` | `pub enum WorldEvent` | State-change events (`Spawned`, `Despawned`, `TransformSet`, `VelocitySet`, `Stepped`) with JSON serialiser. |
| `JsonValue` | `pub enum JsonValue` | Minimal zero-dependency JSON value tree with deterministic compact serialization. |
| `parse_json` | `pub fn parse_json(input: &str) -> Result<JsonValue, String>` | Strict JSON parser with depth/duplicate-key checks; NaN/Infinity tokens decode for validation errors. |
| `WorldStats` | `pub struct WorldStats` | Entity/slot/component counters with `to_json`. |
| `MAX_STEP_TICKS` | `pub const MAX_STEP_TICKS: u32 = 10_000` | Maximum ticks allowed in one `step` command. |
| `MAX_STEP_DT` | `pub const MAX_STEP_DT: f32 = 1.0` | Maximum `dt` in seconds allowed in one `step` command. |
| `EnvironmentController` | `pub struct EnvironmentController` | Deterministic time/calendar/season/climate/weather controller; pure CPU, renderer-agnostic. |
| `EnvironmentController::advance` | `pub fn advance(&mut self, dt: f32) -> WorldEnvironmentSnapshot` | Integrate time, weather transitions, wetness/puddle/snow lags, gust envelope and lightning schedule. |
| `EnvironmentController::snapshot` | `pub fn snapshot(&self) -> WorldEnvironmentSnapshot` | Read the current world-integration outputs without advancing. |
| `EnvironmentController::set_weather` | `pub fn set_weather(&mut self, preset: WeatherPreset)` | Begin a smooth transition to a weather preset (soak/dry, puddle and snow lags). |
| `EnvironmentController::set_weather_instant` | `pub fn set_weather_instant(&mut self, preset: WeatherPreset)` | Jump to a preset's steady-state targets for deterministic captures. |
| `EnvironmentController::set_season` | `pub fn set_season(&mut self, season: Season)` | Select the season driving foliage tint, daylight bias, temperature and snowline. |
| `EnvironmentController::set_climate` | `pub fn set_climate(&mut self, climate: ClimateProfile)` | Select the climate profile driving weather probabilities, wind, fog and temperature. |
| `EnvironmentController::sample_weather_preset` | `pub fn sample_weather_preset(&self, roll: f32) -> WeatherPreset` | Deterministic weighted preset choice in `0..1`. |
| `Season` | `pub enum Season { Spring, Summer, Autumn, Winter }` | Seasonal tint, daylight bias, base temperature and snowline. |
| `ClimateProfile` | `pub enum ClimateProfile { Temperate, Alpine, Arid, Coastal }` | Climate weights, wind baseline, fog tendency and temperature curve. |
| `WeatherPreset` | `pub enum WeatherPreset` | Clear, Overcast, LightRain, HeavyRain, Thunderstorm, LightSnow, Blizzard, DustStorm. |
| `WorldEnvironmentSnapshot` | `pub struct WorldEnvironmentSnapshot` | Per-tick outputs: weather/wetness/puddles/snow/fog/cloud/lightning, wind + gust, season tint, grip scale, audio levels/trigger. |
| `CellCoord` | `pub struct CellCoord { pub x: i32, pub z: i32 }` | Integer cell key in the streaming grid; `Copy + Ord + Hash` for deterministic maps and iteration. |
| `StreamLod` | `pub enum StreamLod` | Ordered cell detail level: `Unloaded`, `Far`, `Mid`, `Near` (coarsest to finest). |
| `StreamingConfig` | `pub struct StreamingConfig` | Cell size, near/mid/far radii, hysteresis band, lookahead seconds/max metres, per-tick load/unload budgets and optional inclusive world cell bounds. |
| `StreamingConfig::sanitized` | `pub fn sanitized(&self) -> Self` | Clamp NaN/Inf/negative radii, zero cell sizes, inverted bounds and unsafe hysteresis bands to valid defaults. |
| `StreamingEvent` | `pub enum StreamingEvent` | Emitted transitions: `Load { cell, lod }`, `Upgrade { cell, from, to }`, `Downgrade { cell, from, to }`, `Unload { cell, from }`. |
| `StreamingStats` | `pub struct StreamingStats` | Snapshot `near`, `mid`, `far`, `pending_upgrades` and `total_loaded` counts after the last update. |
| `WorldStreamer` | `pub struct WorldStreamer` | Deterministic progressive cell streamer with three LOD rings, hysteresis, forward lookahead and per-tick load/unload budgets. |
| `WorldStreamer::new` | `pub fn new(config: StreamingConfig) -> Self` | Construct a streamer from sanitised configuration. |
| `WorldStreamer::cell_for_pos` | `pub fn cell_for_pos(&self, pos: Vec3) -> CellCoord` | Map a world position to its grid cell (safe on NaN/Inf/extreme coordinates). |
| `WorldStreamer::cell_center` | `pub fn cell_center(&self, cell: CellCoord) -> Vec3` | World-space centre of a cell at `y = 0`. |
| `WorldStreamer::cell_lod` | `pub fn cell_lod(&self, cell: CellCoord) -> StreamLod` | Current loaded LOD of a cell (`Unloaded` when absent). |
| `WorldStreamer::update` | `pub fn update(&mut self, focus_pos: Vec3, velocity_mps: Vec3) -> Vec<StreamingEvent>` | Apply hysteresis and velocity lookahead, emit deterministic closest/forward-first upgrades and farthest-first unloads within per-tick budgets. |
| `WorldStreamer::stats` | `pub fn stats(&self) -> StreamingStats` | Occupancy and pending-upgrade summary. |
| `WorldStreamer::loaded_cells` | `pub fn loaded_cells(&self) -> impl Iterator<Item = (CellCoord, StreamLod)> + '_` | Loaded cells with LOD in deterministic ascending `CellCoord` order. |

## JSON command shapes

All commands are objects with `"cmd"` (lowercase snake_case; PascalCase also accepted), optional `"command"` alias:

- `{"cmd":"spawn","name":"crate","kind":"prop","pos":[x,y,z],"rot":[x,y,z,w],"scale":[sx,sy,sz],"velocity":[vx,vy,vz],"bounds":[hx,hy,hz],"tags":["solid"],"mesh":"crate.glb","collider":"box","light":{"color":[r,g,b],"intensity":2,"radius":10,"casts_shadow":false}}`
- `{"cmd":"despawn","entity":{"index":0,"generation":1}}` (`entity` also accepts `[index,generation]`)
- `{"cmd":"set_transform","entity":[0,1],"pos":[x,y,z],"rot":[x,y,z,w],"scale":[sx,sy,sz]}` (omitted fields keep current values)
- `{"cmd":"set_velocity","entity":[0,1],"velocity":[vx,vy,vz]}`
- `{"cmd":"step","ticks":60,"dt":0.016666668}`
- `{"cmd":"query_entity","entity":[0,1]}`
- `{"cmd":"list_entities"}`
- `{"cmd":"world_stats"}`

Strict validation rejects malformed JSON, missing/unknown command names, unknown/dead/stale entity ids,
NaN/Infinity in vectors/rotations/dt/light values, zero or negative scales/bounds/radius, zero-norm rotations,
out-of-range `ticks > 10000`, and `dt` outside `(0, 1]`. Errors never panic and return
`CommandError { code, message, expected, hint }`; failed commands leave world state unchanged.

## Tests

- `nice -n 10 cargo test --release -p nocturne_world` — 39 unit tests: generational reuse and stale-id
  rejection, dense component insert/get/remove, deterministic sorted-slot iteration, scene apply/snapshot
  round-trip, `AnimPlayer` defaults/param clamping, CRUD + sorted iteration + despawn cleanup + scene
  round-trip, valid and invalid JSON commands (NaN, Inf, out-of-range dt/ticks, dead/stale/unknown entities,
  malformed JSON, unknown command, invalid scale/rotation/light), JSON parser escapes/duplicate keys/depth,
  bit-deterministic fixed-step velocity integration, 7 environment tests covering season tints/daylight,
  climate weights, rain soak/dry and puddle lag, snow accumulation/melt and vehicle grip scaling, storm gust
  sweep envelope, deterministic lightning/thunder triggers and time/calendar determinism, plus 4 streaming
  tests covering deterministic three-ring 24x24 population, zero-thrash hysteresis across Near/Mid,
  high-speed 200 km/h 3 km loop budget/lookahead/unload behavior and NaN/Inf/extreme config safety.

## Feature limits

- No archetype/query scheduler, parallel iteration or change detection; single-threaded deterministic storage.
- Built-in component columns are fixed; adding custom components requires editing the crate.
- JSON is the only command wire format; there is no binary protocol and no schema code generation.
- `Step` integrates positions only (`pos += velocity * dt`); no rotation integration or collisions.
- Limits are same-machine, same-binary determinism with deterministic slot order.
