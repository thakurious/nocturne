# nocturne

Single public facade crate for games built on the Nocturne engine. Games depend only on `nocturne`, import
`nocturne::prelude::*`, and implement the small `Game` trait instead of wiring every subsystem crate directly.

## Re-exported subsystems

`nocturne::core`, `nocturne::world`, `nocturne::physics`, `nocturne::audio`, `nocturne::procgen`,
`nocturne::ai`, `nocturne::render`, `nocturne::asset`, `nocturne::ui`, `nocturne::gameplay`,
`nocturne::terrain`, `nocturne::foliage`, `nocturne::platform`, `nocturne::app`, `nocturne::cloth`,
`nocturne::fracture`, `nocturne::vehicle`, `nocturne::rig`, `nocturne::anim`, plus `nocturne::glam`.

`nocturne::prelude` exposes `World`, `EntityId`, `Transform`, `CommandBus`, `Camera`, `RenderFrame`,
`RenderSettings`, `QualityPreset`, `Environment`, `WorldTerrain`, `TerrainBlueprint`, `FoliageBlueprint`,
`FixedStep`, `Game`, `Vec2`, `Vec3`, `Quat`, `Mat4`.

## Entry points

| Name | Signature | When to use |
|---|---|---|
| `Game` | `pub trait Game` | Game hook trait: `name()`, `tick(&mut World, dt)`, and default `on_command(&mut World, &str)` forwarding to the validated JSON command bus. |

## Tests

- `nice -n 10 cargo test --release -p nocturne -p nocturne_world -p nocturne_cli` — includes the
  `tests/prelude_only.rs` integration test proving a minimal game struct compiles and runs using only
  `use nocturne::prelude::*;` with the world, render, terrain, foliage and core prelude types.
- `nice -n 10 cargo run --release -p nocturne_cli -- accept --skip-gpu` — runs docs/architecture gates and the
  facade plus world/CLI acceptance tests and emits one JSON envelope.

## Feature limits

- The facade is a pure re-export layer with no logic beyond the `Game` trait; it compiles every subsystem
  crate dependency listed above, including renderer/platform crates.
- `Game` defines only `name`, `tick` and `on_command`; windowed looping, rendering and asset staging remain
  owned by the game or `nocturne::platform` / `nocturne::app`.
