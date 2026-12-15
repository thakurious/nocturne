# kestrel_enemies

The range's three machines — Wasp hover drone, Tick hexapod walker, Sentry turret — on top of `nocturne_ai`. They see
and act on the world only through `kestrel_proto::EnemyHost`, so the crate is pure CPU, deterministic (seeded RNG,
no wall clock) and independent of physics/render/audio crates.

## Modules

- `src/lib.rs`: `EnemySystem` facade (`new`, `spawn`, `remove`, `clear`, `set_passive`, `tick`, `raycast`, `volumes`,
  `damage`, `health_fraction`, `alive_count`, `views`, `views_with_host`).
- `src/wasp.rs`: Wasp flight model, perception, strafe/burst fire, death debris.
- `src/tick.rs`: Tick walker locomotion (procedural IK on the nav grid), pounce/burst, death.
- `src/sentry.rs`: Sentry turret sweep, laser lock-on, burst fire, death.
- `src/perceive.rs`: perception wiring helpers shared by machines.
- `src/parts.rs`: part/socket table lookup and per-assembly dimensions from `PartLibrary`.
- `src/geom.rs`: ray/sphere hit helpers, transform composition, two-bone IK and springs.

## Entry points

| Name | Signature | When to use |
|---|---|---|
| `EnemySystem::new` | `pub fn new(parts: &PartLibrary, seed: u64) -> Self` | Create the machine system from the level's part library and a seed. |
| `EnemySystem::spawn` | `pub fn spawn(&mut self, host: &mut dyn EnemyHost, kind: EnemyKind, pos: Vec3) -> EntityId` | Spawn a machine near ground position; emits `GameEvent::EnemySpawned`. |
| `EnemySystem::tick` | `pub fn tick(&mut self, host: &mut dyn EnemyHost, dt: f32)` | Advance every machine, broadcast alerts and resolve deaths. |
| `EnemySystem::raycast` | `pub fn raycast(&self, from: Vec3, dir: Vec3, max_t: f32) -> Option<EnemyRayHit>` | Hit test player shots against weak spots and bodies. |
| `EnemySystem::damage` | `pub fn damage(&mut self, host: &mut dyn EnemyHost, id: EntityId, amount: f32, impulse: Vec3, point: Vec3) -> bool` | Apply damage and knockback; `amount` 0 is a stagger; returns true if killed. |
| `EnemySystem::volumes` | `pub fn volumes(&self, out: &mut Vec<EnemyVolume>)` | Get hit volumes for explosions, thrown props and the Gauntlet shockwave. |
| `EnemySystem::views_with_host` | `pub fn views_with_host(&self, host: &dyn EnemyHost, entities: &mut Vec<EntityView>, lights: &mut Vec<LightView>, beams: &mut Vec<BeamView>)` | Append drawable parts, lights and the Sentry laser beam. |
| `EnemySystem::set_passive` | `pub fn set_passive(&mut self, passive: bool)` | Stop machines perceiving the player for captures/inspection. |
| `EnemySystem::health_fraction` | `pub fn health_fraction(&self, id: EntityId) -> Option<f32>` | Crosshair target health fraction. |
| `EnemySystem::alive_count` | `pub fn alive_count(&self) -> u32` | Count live machines for HUD/sandbox state. |
| `EnemySystem::clear` | `pub fn clear(&mut self)` | Remove all machines without death effects (world reset). |
| `EnemySystem::remove` | `pub fn remove(&mut self, id: EntityId)` | Remove one machine by id. |

## Tests

- `nice -n 10 cargo test --release -p kestrel_enemies` — measured 20 passed, 0 failed, about 4.5 s wall time
  (wasp, tick, sentry, determinism and performance test files).
- Recorded in `docs/WAVE3.md`: 12-machine tick averages 0.17 ms (budget 0.5 ms).

## Feature limits

- Only the three built-in machine kinds exist; their state machines are hand-written implicit enums rather than
  `nocturne_ai::bt` trees (the BT context requires `'static`; see `src/lib.rs`).
- Machines act only through `EnemyHost`; there is no direct physics, nav-grid ownership or rendering here.
- `EnemySystem` has no save/load yet (still listed as open in `docs/WAVE3.md`); quick save covers the sim, not machine state.
- `views()` omits the Sentry beam because it has no host; callers should use `views_with_host`.
- Machine dimensions/sockets depend on `LevelDesc::parts` assemblies named "drone", "walker", "turret".

## Game-specific vs general

- Game-specific: the three machine designs, weapon patterns, health values, debris assemblies and part dimensions.
- General enough to move into the engine: the `EnemySystem` host-boundary pattern (machines never touch physics
  directly), perception wiring helpers and two-bone IK/spring math (`src/geom.rs`).
