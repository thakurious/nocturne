# W5-11a — `nocturne_world`, `nocturne` Facade Crate, `nocturne` CLI, `check_arch` Gate & `CAPABILITY_MATRIX`

## Goal
Give Nocturne its clean public game-facing shape and agent-first command interface (`ROADMAP.md` §5.7, §5.9 + `project-forge` & `FormFrame` CLI patterns recorded in `docs/WAVE5.md`):
1. **`crates/nocturne_world/`:** Lightweight, deterministic generational entity/component store (`World`, `EntityId`, `Transform`, `Name`, `MeshRef`, `LightComponent`, `ColliderRef`, `TagSet`) + unified data-driven `SceneDesc` + **typed JSON Command/Event Bus (`CommandBus::handle_command`)** with strict finite/range input validation returning structured `{ ok, value, error: { code, message, expected, hint } }` envelopes (inspired by `Tristan578/project-forge` — zero external deps, pure Rust!).
2. **`crates/nocturne/` (Facade crate):** Single entry point (`use nocturne::prelude::*;`) re-exporting core engine crates + defining the clean `Game` trait (`init`, `tick`, `render`, `on_command`) so future games link ONLY `nocturne`!
3. **`tools/cli/` (`nocturne` binary crate):** Unified agent & developer CLI (`ROADMAP.md` §5.9):
   - Every command prints a single deterministic JSON envelope (`{ "ok": bool, "command": "...", "value": ..., "files": [...], "error": { "code", "message", "expected", "hint" } | null }`).
   - `nocturne commands` (progressive JSON discovery of the entire command tree + argument schemas!).
   - `nocturne accept` (runs workspace build/test + `check_docs.py` + `check_arch.py`; any "could not check" is a hard failure!).
   - `nocturne probe-image <png> [--pixels x,y;...]` (returns image dimensions, mean/min/max/p95 luminance, mean RGB, dark/bright pixel fractions, and exact sRGB + linear luma values at requested `(x, y)` pixels — for AI agents without vision!).
   - `nocturne world-run <script.json>` (executes a data-driven sequence of `CommandBus` JSON commands / ticks / state assertions deterministically and prints the structured event + state transcript!).
4. **`tools/check_arch.py`:** Machine-enforced architecture boundary gate:
   - Fails if ANY file in `crates/`, `samples/`, `tools/`, or `Cargo.toml` imports or depends on `kestrel*`.
   - Fails if low-level foundation crates (`nocturne_core`, `nocturne_physics`, `nocturne_ai`, `nocturne_trace`) depend on `nocturne_render` or `nocturne_app`.
   - Verifies every crate in `crates/` has a `README.md`.
5. **`docs/CAPABILITY_MATRIX.md`:** Honest end-to-end capability matrix categorizing Nocturne's subsystems strictly as `proven` (backed by real tests/captures/benchmarks in this repo — NO mocked proofs!), `partial`, or `planned`, with exact proof command/file citations.

## Owned Files (STRICTLY DISJOINT from W5-11b and FormFrame spike — ONLY modify/create these in `/data/nocturne`)
- `Cargo.toml` (add `crates/nocturne_world`, `crates/nocturne`, `tools/cli` to workspace members & `[workspace.dependencies]`)
- `crates/nocturne_world/**` (new crate: `Cargo.toml`, `README.md`, `src/lib.rs`, `src/entity.rs`, `src/scene.rs`, `src/command.rs`)
- `crates/nocturne/**` (new crate: `Cargo.toml`, `README.md`, `src/lib.rs`)
- `tools/cli/**` (new binary crate `nocturne`: `Cargo.toml`, `README.md`, `src/main.rs`, `src/probe.rs`, `src/envelope.rs`)
- `tools/check_arch.py` (new script)
- `docs/CAPABILITY_MATRIX.md` (new doc)

Do NOT touch `crates/nocturne_ai/**`, `crates/nocturne_render/**`, `tools/lab/**`, or `docs/WAVE5.md`. Do NOT run `git commit`, `git reset`, `git checkout`, or `git stash`.

## Exact Specification

### 1. `crates/nocturne_world` (Pure Rust, deps: `nocturne_core`, `glam`)
- **Entity Storage Decision (`README.md` + `src/entity.rs`):**
  - Keep zero external ECS crates (`hecs`/`bevy_ecs` deferred unless archetype scale demands them later): implement a clean, deterministic generational slot-map (`EntityId { index: u32, generation: u32 }`) with dense typed component columns (`SparseSet<T>`), `spawn()`, `despawn()`, `is_alive()`, `insert/get/get_mut/remove`, and deterministic sorted-slot iteration (`iter()`).
  - Standard built-in components: `Name(String)`, `Transform { pos: Vec3, rot: glam::Quat, scale: Vec3 }`, `Bounds { half_extents: Vec3 }`, `Tags(Vec<String>)`, `Kind(String)`, `Velocity(Vec3)`, `LightNode { color: [f32; 3], intensity: f32, radius: f32, casts_shadow: bool }`.
- **Unified `SceneDesc` (`src/scene.rs`):**
  - `SceneDesc { name, seed, time_of_day, entities: Vec<EntitySpec> }` with deterministic `apply_to(&self, world: &mut World) -> Vec<EntityId>` and `snapshot(world: &World) -> SceneDesc`.
- **Typed JSON Command/Event Bus (`src/command.rs`):**
  - `Command` enum: `Spawn`, `Despawn`, `SetTransform`, `SetVelocity`, `Step { ticks: u32, dt: f32 }`, `QueryEntity`, `ListEntities`, `WorldStats`.
  - `CommandResult { ok: bool, value_json: String, events: Vec<WorldEvent>, error: Option<CommandError> }` where `CommandError { code: String, message: String, expected: String, hint: String }`.
  - **Strict validation at the boundary:** reject NaN/Inf positions/rotations/scales/dt, zero or negative scale/dt, `ticks > 10_000`, dead/stale `EntityId`, unknown command names — NEVER panic, ALWAYS return actionable `CommandError`!
  - `handle_command_json(world: &mut World, json_str: &str) -> CommandResult` (hand-written minimal zero-dep JSON parser/serializer, consistent with Nocturne's zero-bloat rule!).
- Unit tests (`>= 18` tests): generational reuse + stale-id rejection, deterministic iteration order, scene snapshot roundtrip, valid & invalid JSON commands (NaN, out-of-range dt, dead entity, malformed JSON), and fixed-step velocity integration determinism.

### 2. `crates/nocturne` (Facade Crate)
- Dependencies: `nocturne_core`, `nocturne_world`, `nocturne_physics`, `nocturne_audio`, `nocturne_procgen`, `nocturne_ai`, `nocturne_render`, `nocturne_asset`, `nocturne_ui`, `nocturne_gameplay`, `nocturne_terrain`, `nocturne_foliage`, `nocturne_platform`, `nocturne_app`, `glam`.
- Re-export each subsystem cleanly (`pub use nocturne_core as core;`, `pub use nocturne_world as world;`, etc.) plus `pub mod prelude` exposing the essential types (`World`, `EntityId`, `Transform`, `CommandBus`, `Camera`, `RenderFrame`, `RenderSettings`, `QualityPreset`, `Environment`, `WorldTerrain`, `TerrainBlueprint`, `FoliageBlueprint`, `FixedStep`, `Game`, `Vec2`, `Vec3`, `Quat`, `Mat4`).
- Define `pub trait Game`:
  ```rust
  pub trait Game {
      fn name(&self) -> &str;
      fn tick(&mut self, world: &mut nocturne_world::World, dt: f32);
      fn on_command(&mut self, world: &mut nocturne_world::World, cmd_json: &str) -> nocturne_world::CommandResult {
          nocturne_world::handle_command_json(world, cmd_json)
      }
  }
  ```
- Include a clean unit test proving a minimal game struct compiles and runs using ONLY `use nocturne::prelude::*;`!

### 3. `tools/cli` (`nocturne` CLI Binary)
- Dependencies: `nocturne_world`, `nocturne_core`, `png`, `glam`.
- Binary name `nocturne` (`[[bin]] name = "nocturne"`).
- Subcommands (ALL emit one compact valid JSON envelope to stdout):
  - `nocturne commands` — prints the full command tree, flags, descriptions, and expected output schema as JSON.
  - `nocturne probe-image <path.png> [--pixels x1,y1;x2,y2]` — decodes PNG via `png` crate, computes width/height, mean/min/max/p50/p95 linear luminance & sRGB luma, mean RGB, dark (<0.02) and bright (>0.95) pixel ratios, plus exact pixel sRGB/linear values at each requested `(x, y)`. Rejects missing/invalid paths or out-of-bounds pixels with structured `error { code, message, expected, hint }` and exit code 1.
  - `nocturne world-run <script.json>` — reads a JSON array of command objects (or inline `--inline '[...]'`), executes them sequentially on a fresh `nocturne_world::World`, stops on first error (or runs all), and returns the final `WorldStats` + per-step results as a JSON envelope.
  - `nocturne accept [--skip-gpu]` — runs `python3 tools/check_docs.py`, `python3 tools/check_arch.py`, and `cargo test --release -p nocturne_world -p nocturne -p nocturne_cli` (or full non-GPU check), failing strictly if any check cannot be executed ("could not check" = failure!).
- Unit tests (`>= 10` tests): envelope formatting, `commands` discovery JSON, `probe-image` on synthetic PNG (verifying exact RGB & luma + OOB error), `world-run` multi-step deterministic script execution + invalid-command rejection.

### 4. `tools/check_arch.py` & `docs/CAPABILITY_MATRIX.md`
- `tools/check_arch.py`:
  - Executable Python 3 (stdlib only).
  - Scans `Cargo.toml`, `crates/**`, `samples/**`, `tools/**`:
    1. Fails if any Cargo.toml or `.rs` file references `kestrel` as a crate dependency or `use kestrel`.
    2. Enforces layering: `nocturne_core`, `nocturne_trace`, `nocturne_physics`, `nocturne_ai`, `nocturne_world` MUST NOT depend on `nocturne_render` or `nocturne_app`.
    3. Verifies every workspace member under `crates/` has a non-empty `README.md`.
  - Exits 0 with concise summary when clean; exits 1 with exact file:line violations otherwise.
- `docs/CAPABILITY_MATRIX.md`:
  - Honest markdown table covering every Nocturne subsystem (Core/Math, World/ECS/CommandBus, Render PBR/Shadows/Water/Clouds/TAAU/24h GI, Terrain 5×5 km, Foliage/Grass/Impostors, Physics, AI/Nav, Audio, UI/Font, Asset/glTF/LOD, Procgen/Arch, Platform/App, Facade/CLI, and Post-Wave-5 Planned: Animation/Rigging, Destruction/XPBD, Vehicles, Weather, Studio, Multiplayer).
  - Status column strictly one of: `proven`, `partial`, `planned`, with real verification command/file column (zero mocked proofs).

## Acceptance Criteria
1. **A1 (Build & Tests):**
   - `nice -n 10 cargo test --release -p nocturne_world -p nocturne -p nocturne_cli` — 100% pass, **0 warnings**.
   - `nice -n 10 cargo run --release -p nocturne_cli -- commands` — valid JSON envelope, exit 0.
   - `nice -n 10 cargo run --release -p nocturne_cli -- probe-image /data/nocturne-scratch/w5-10b/t1200/village_exterior.png --pixels 640,400;100,100` — valid JSON envelope with real luminance & pixel values, exit 0.
2. **A2 (Gates & Docs):**
   - `nice -n 10 python3 tools/check_arch.py` — exit 0.
   - `nice -n 10 python3 tools/check_docs.py` — exit 0 (ensure all new crate `README.md` tables match actual public items!).
   - `nice -n 10 cargo run --release -p nocturne_cli -- accept --skip-gpu` — exit 0, `"ok": true`.
