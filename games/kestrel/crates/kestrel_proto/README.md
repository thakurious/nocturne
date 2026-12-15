# kestrel_proto

Frozen contract between the simulation (`kestrel_sim`), the machines (`kestrel_enemies`), presentation
(`kestrel_present`), sound (`kestrel_sound`) and the game shell (`kestrel`): input, sandbox commands, events,
snapshot views, the `EnemyHost` trait, and machine/player target types. Pure data; no engine behavior.

## Modules

- `src/lib.rs`: one file in sections: identities (`EntityId`, `WeaponKind`, `EnemyKind`, `ProjectileKind`, `Model`),
  input (`Buttons`, `PlayerInput`, `SandboxCmd`, `FabItem`), events (`GameEvent`, `TracerKind`, `ImpactKind`),
  snapshot (`Snapshot`, `PlayerView`, `WeaponView`, `WeaponPhase`, `EntityView`, `LightView`, `BeamView`, `HudView`,
  `SimStats`, `view_flags`), and machines<->sim (`PlayerTarget`, `HostHit`, `Noise`, `EnemyHost`, `EnemyVolume`,
  `EnemyRayHit`).

## Entry points

| Name | Signature | When to use |
|---|---|---|
| `PlayerInput` | `pub struct PlayerInput` | One sim tick of player intent: move axis, look delta, held/pressed buttons, weapon select/scroll. |
| `SandboxCmd` | `pub enum SandboxCmd` | Sandbox/debug command applied at the start of a tick (spawn, delete, freeze, time of day, god mode...). |
| `GameEvent` | `pub enum GameEvent` | One tick's presentation and sound events (shots, impacts, footsteps, explosions, machine actions). |
| `Snapshot` | `pub struct Snapshot` | Whole drawable/audible state after a tick: player, entities, lights, beams, HUD, stats, wind. |
| `PlayerView` | `pub struct PlayerView` | Player eye pose, yaw/pitch, velocity, health/shield, weapon state; `forward()` and `view_rot()` helpers. |
| `EntityView` | `pub struct EntityView` | One rigid piece to draw: model, current/previous pose, scale, emissive, tint, flags. |
| `LightView` | `pub struct LightView` | One gameplay light in kilocandela with radius, colour and optional spot cone. |
| `HudView` | `pub struct HudView` | HUD state: fabricator item, toggles, kills, enemy/prop counts, target health. |
| `Model` | `pub enum Model` | What to draw for an entity: a prop index or a named part from `LevelDesc::parts`. |
| `EnemyHost` | `pub trait EnemyHost` | What machines can know/do to the world; implemented by `kestrel_sim`, mocked in machine tests. |
| `PlayerTarget` | `pub struct PlayerTarget` | What a machine knows about the player: position, eye, velocity, alive/crouched, visibility. |
| `EntityId` | `pub struct EntityId(pub u32)` | Stable object id; values at or above `ENEMY_ID_BASE` belong to machines. |

## Tests

- `nice -n 10 cargo test --release -p kestrel_proto` — measured 0 tests (the crate is pure data), about 0.2 s wall time.
- The types are exercised by `kestrel_sim`, `kestrel_enemies`, `kestrel_present`, `kestrel_sound` and `kestrel` tests.

## Feature limits

- The contract is intentionally frozen; additive fields go at the end of structs/enums with `Default`.
- Snapshot vectors are cleared and refilled every tick; consumers must copy what they keep.
- IDs are plain `u32` wrappers with no generational validation at this layer.
- All data is in memory only; there is no serialization derive here (save/load is `kestrel_sim::World`).

## Game-specific vs general

- Game-specific: `WeaponKind`, `EnemyKind`, `SandboxCmd`, `GameEvent` variants, `HudView`, weapon/machine fields and
  `Model::Part` assembly names describe Kestrel Range's arsenal and machines.
- General enough to move into the engine: the one-way data flow (`PlayerInput` -> tick -> events + snapshot) and the
  `EnemyHost` capability trait are a reusable simulation/presentation boundary; a generic engine would template or
  split out the game-specific enums.
