# kestrel_sound

Turns simulation events and snapshots into sound: one-shots, ambient loops, the listener pose, acoustic enclosure,
combat-aware ducking and the adaptive music intensity. Built on `nocturne_audio`; deterministic in the seed given to
`SoundDirector::new` (variant selection, pitch, gain jitter and propagation delay all come from seeded RNG).

## Modules

- `src/director.rs`: `SoundDirector` facade (`new`, `on_events`, `update`, `set_paused`, `engine`, `music`, `set_enclosure`, `paused`, `combat`, `intensity`, `bank_buffers`, `loop_count`).
- `src/map.rs`: event-to-cue mapping tables and helpers (`Category`, `Prio`, `Cue`, `preset`, `weapon_layers`, `impact_layers`, `explosion_gain`, `SPEED_OF_SOUND`).
- `src/loops.rs`: loop tracking and ambient beds (`LoopTracker`, `Beds`, `Role`, `Want`, `Upd`, `Sync`).
- `src/mix.rs`: enclosure estimate, combat state and mix ducking (`Mix`, `Enclosure`, `CombatState`, `estimate_enclosure`).
- `src/lib.rs`: re-exports `SoundDirector`, `machine_part`, `Category`, `Prio`, `SPEED_OF_SOUND`, `CombatState`, `Enclosure`.

## Entry points

| Name | Signature | When to use |
|---|---|---|
| `SoundDirector::new` | `pub fn new(mut engine: AudioEngine, seed: u64) -> Self` | Build the whole sound bank and director (slow call; once at startup). |
| `SoundDirector::on_events` | `pub fn on_events(&mut self, events: &[GameEvent], snap: &Snapshot)` | Call once per sim tick with that tick's events and snapshot. |
| `SoundDirector::update` | `pub fn update(&mut self, snap: &Snapshot, dt: f32)` | Call once per frame with the snapshot and REAL frame time (not scaled sim time). |
| `SoundDirector::set_paused` | `pub fn set_paused(&mut self, paused: bool)` | Pause/resume the mix and loops. |
| `SoundDirector::paused` | `pub fn paused(&self) -> bool` | Read whether the director is paused. |
| `SoundDirector::engine` | `pub fn engine(&mut self) -> &mut AudioEngine` | Access the underlying engine (e.g. to render offline or stop voices). |
| `SoundDirector::music` | `pub fn music(&mut self) -> &mut nocturne_audio::MusicDirector` | Enable music and drive intensity/stingers (music starts disabled). |
| `SoundDirector::set_enclosure` | `pub fn set_enclosure(&mut self, amount: Option<f32>)` | Override the 0..1 enclosure estimate (container/bunker vs open desert). |
| `SoundDirector::combat` | `pub fn combat(&self) -> CombatState` | Read the combat-state machine that drives ducking and music intensity. |
| `Category` | `pub enum Category` | Sound cue category (weapon, enemy shot, impact, footstep, prop, explosion...). |
| `CombatState` | `pub enum CombatState` | Combat state reported by the mix (calm/combat etc.). |
| `machine_part` | `pub fn machine_part(id: EntityId, assembly: &'static str, pos: Vec3) -> kestrel_proto::EntityView` | Helper to build an entity view for a machine part. |

## Tests

- `nice -n 10 cargo test --release -p kestrel_sound` — measured 14 passed, 0 failed, about 8.9 s wall time
  (includes synthesising the full sound bank per test scenario).
- Recorded in `docs/WAVE3.md`: music starts OFF; call `director.music().set_enabled(true)` when play begins;
  `set_enclosure(Some(0..1))` optional; `SoundKind::Explosion` split into `ExplosionClose` / `ExplosionFar`.

## Feature limits

- The event map, cue presets and layers cover the current `GameEvent` variants only; new events need entries in `map.rs`.
- Enclosure is an estimate from the snapshot (prop counts) unless overridden; there is no room/portal system.
- `SoundDirector::new` synthesises and registers the full bank (slow); do not call per frame or per world reset.
- Maximum real voices is fixed by `nocturne_audio::AudioConfig` (48 by default); the director caps ambient loops by kind.
- No wall-clock time in the director; determinism requires passing the same seed and event timeline.

## Game-specific vs general

- Game-specific: cue tables, weapon/enemy/machine sound mapping, mix priority values and preset volumes.
- General enough to move into the engine: the director facade pattern (events + snapshot -> engine calls), the
  propagation-delay/loop-tracking mix helpers, and enclosure estimation as a reference implementation.
