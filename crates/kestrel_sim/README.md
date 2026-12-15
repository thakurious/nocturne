# kestrel_sim

The whole Kestrel Range game simulation without GPU or audio: player movement, five weapons, rigid-body props and
breakage, projectiles, explosions, the Grav Gauntlet and Fabricator tools, damage/shield, sandbox commands, save/load,
a scripted bot and headless invariant checking. Pure CPU, deterministic from a seed.

## Modules

- `src/world.rs`: `World` facade (`new`, `tick`, `snapshot`, `fab_preview`, `reset_world`).
- `src/core.rs`: all simulation state except machines; fixed-step constants and world bounds.
- `src/player.rs`: kinematic player controller integration, movement, jump/slide/crouch, eye pose.
- `src/weapons.rs`: weapon definitions, firing/reload/switch, hitscan, pellets, projectiles.
- `src/tools.rs`: Grav Gauntlet grab/hold/throw/shockwave and Fabricator spawn/preview.
- `src/props.rs`: prop spawning/breaking, surface/health/explosive handling, prop-to-body mapping.
- `src/explosion.rs`: explosion damage, radial impulses, chain reactions.
- `src/ents.rs`: entity id allocation and body<->entity tracking.
- `src/host.rs`: `EnemyHost` implementation that machines use to query/modify the world.
- `src/save.rs`: `World::save` / `World::load` byte serialization of simulation state.
- `src/bot.rs`: scripted bot for headless soak runs.
- `src/headless.rs`: `run_headless`, `run_headless_seeded`, `check_invariants`, `event_name`.
- `src/testkit.rs`: `flat_level()` and `Harness` for fast tests.
- `src/util.rs`: small math/finite-check helpers.

## Entry points

| Name | Signature | When to use |
|---|---|---|
| `World::new` | `pub fn new(level: &LevelDesc, seed: u64) -> Self` | Build the simulation from a generated level and a seed. |
| `World::tick` | `pub fn tick(&mut self, input: &PlayerInput, cmds: &[SandboxCmd], events: &mut Vec<GameEvent>)` | Run one fixed 60 Hz simulation tick and collect its events. |
| `World::snapshot` | `pub fn snapshot(&self, out: &mut Snapshot)` | Fill the presentation/sound snapshot after a tick (`out` is cleared and refilled). |
| `World::save` | `pub fn save(&self) -> Vec<u8>` | Serialize the simulation state for quick save. |
| `World::load` | `pub fn load(&mut self, bytes: &[u8]) -> Result<(), String>` | Restore a saved simulation state (rejects malformed data). |
| `run_headless` | `pub fn run_headless(level: &LevelDesc, ticks: u64, bot: bool) -> HeadlessReport` | Run the full sim with no GPU/audio and collect invariant checks and JSON stats. |
| `run_headless_seeded` | `pub fn run_headless_seeded(level: &LevelDesc, ticks: u64, bot: bool, seed: u64) -> HeadlessReport` | Same with an explicit world/bot seed. |
| `HeadlessReport` | `pub struct HeadlessReport` | `ticks`, `json`, and `failures` (non-empty means exit non-zero). |
| `check_invariants` | `pub fn check_invariants(w: &World, snap: &Snapshot) -> Option<String>` | Check NaN, bounds, health range and body limits after a tick. |
| `event_name` | `pub fn event_name(e: &GameEvent) -> &'static str` | Stable event name for JSON counts and logs. |
| `flat_level` | `pub fn flat_level() -> LevelDesc` | Synthetic flat proving-ground level for tests (milliseconds to build). |
| `Harness` | `pub struct Harness` | Drives a `World` with edge-correct input and records events for integration tests. |

## Tests

- `nice -n 10 cargo test --release -p kestrel_sim` — measured 63 passed, 0 failed, 3 ignored, about 11.1 s wall time.
- `nice -n 10 cargo run --release -p kestrel -- --headless-sim --ticks 3600 --bot` — measured output: `avg_tick_ms`
  0.1310, `p99_tick_ms` 0.5962, `avg_physics_ms` 0.0272, `avg_enemies_ms` 0.0900, kills 3, damage_taken 54.0,
  `failures: []`, exit 0.

## Feature limits

- The simulation is specific to Kestrel Range's player, weapons, props and sandbox; only its facade pattern is reusable.
- Fixed 60 Hz sim with no wall-clock reads; rendering interpolates `prev_*` poses itself.
- Maximum body count (`MAX_BODIES`) and world bounds are enforced by invariant checks; exceeding them fails headless runs.
- The bot is a simple scripted player, not an AI player; save/load format is private and version-tied to this crate.
- No networking or multi-world support; one `World` owns one physics world and one enemy system.

## Game-specific vs general

- Game-specific: weapons, projectiles, Grav Gauntlet, Fabricator, prop health/destruction, explosion rules, HUD state,
  sandbox commands and the bot.
- General enough to move into the engine: the `World::{new, tick, snapshot}` facade shape, fixed-step event+snapshot
  boundary, and the `run_headless`/`check_invariants` soak-test pattern.
