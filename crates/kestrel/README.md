# kestrel

The Kestrel Range game binary: window/input loop, level loading and GPU scene upload, simulation tick/render
interpolation, first-person camera feel and viewmodel, menus, sound/presentation glue, and the headless CLI modes
used to verify the build without a screen.

## Modules

- `src/main.rs`: entry point dispatching CLI modes to `modes::*` / `app::run`.
- `src/cli.rs`: argument parser, `Cli`, `Mode`, `USAGE`, `shell_defaults`, `apply_list`.
- `src/app.rs`: windowed play loop (winit window, input, vsync, pause on focus loss).
- `src/game.rs`: `Game` owning sim world, presenter, sound director, renderer scene, clock and per-frame update.
- `src/input.rs`: raw keyboard/mouse accumulation into per-tick `PlayerInput` (edges, wheel, focus loss release).
- `src/interp.rs`: render interpolation between sim snapshots and late-look correction.
- `src/camera_fx.rs`: trauma shake, bob, sway, FOV effects and reduced-motion support.
- `src/viewmodel.rs`: first-person weapon viewmodel pose and animation; `src/assets.rs` weapon asset loading; the rifle's newer part animation is in progress (`docs/WAVE4.md`).
- `src/spring.rs`: critically/under/over-damped closed-form springs.
- `src/freecam.rs`: F2 free camera override.
- `src/scene.rs`: level loading, mesh/material upload, named camera views, instance building.
- `src/menu.rs`: spawn/sandbox menu cursor and command dispatch.
- `src/probe.rs`: wall probe for viewmodel retraction.
- `src/script.rs`: scripted input sequences (`--script`, `--list-scripts`).
- `src/modes/`: `headless`, `capture`, `bench`, `selftest` modes.

## Entry points

| Name | Signature | When to use |
|---|---|---|
| `Cli` | `pub struct Cli` | Parsed command-line options passed to every mode. |
| `Mode` | `pub enum Mode` | Selected mode: Play, Capture, Bench, HeadlessSim, ListViews, ListScripts, SelfTest. |
| `parse` | `pub fn parse(args: &[String]) -> Result<Cli, String>` | Parse `std::env::args()` into a `Cli`; returns `Err` on bad flags. |
| `USAGE` | `pub const USAGE: &str` | Help text printed by `--help` and on argument errors. |
| `shell_defaults` | `pub fn shell_defaults(s: &mut nocturne_render::RenderSettings)` | Apply game defaults (66 degree viewmodel FOV) on top of a quality preset. |
| `apply_list` | `pub fn apply_list(list: &[(String, f32)], s: &mut nocturne_render::RenderSettings)` | Apply `--set key=value` overrides to render settings. |
| `Script` | `pub struct Script` | Scripted input sequence state for captures/benches. |
| `ScriptKind` | `pub enum ScriptKind` | Kind of scripted sequence (input/movement/firefight etc.). |
| `list` | `pub fn list()` | Print available script names (`--list-scripts`). |

## CLI modes (verified commands)

- `nice -n 10 cargo run --release -p kestrel -- --help` — prints usage and exits 0.
- `nice -n 10 cargo run --release -p kestrel -- --list-views` — prints the 28 named camera views.
- `nice -n 10 cargo run --release -p kestrel -- --headless-sim --ticks 3600 --bot` — no GPU; prints one JSON line and
  exits non-zero on any invariant failure (`failures: []` and exit 0 measured).
- `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p kestrel -- --capture spawn --out /data/kestrel-scratch/w4-W4/capture --size 640x400 --tex 256`
  — headless capture; writes `spawn.png` and prints `captured spawn (...) -> <path>` (measured ~6.9 s including level load).
- `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p kestrel -- --bench --seconds 4 --size 1280x800 --tex 256`
  — one JSON object with frame times, pass timings, draw calls and triangles; keep `--seconds` at 4 or below.

## Tests

- `nice -n 10 cargo test --release -p kestrel` — measured 58 passed, 0 failed, about 3.3 s wall time (unit tests for
  input accumulation, springs, camera feel, viewmodel, menu and script parsing; no GPU needed).
- Bench sample measured at 1280x800 High, tex 256: 240 frames, avg frame 15.11 ms, avg fps 66.18, GPU avg 12.38 ms,
  569.3 draw calls, 1,912,520 triangles average.

## Feature limits

- The binary is game-specific: Kestrel Range's level, five weapons, sandbox and machines are hard-wired into the shell.
- Windowed play needs a display and input device; agents verify via the headless modes above.
- `--bench --windowed` prints that it is not implemented and falls back to the offscreen bench.
- Quick save/load covers simulation state (`kestrel_sim::World`); machine state save/load is still open (`docs/WAVE3.md`).
- Water, fluid and the rifle's newer moving-part animation are in progress by other agents (`docs/WAVE4.md`).

## Game-specific vs general

- Game-specific: level scene assembly, weapon assets/viewmodel, player camera feel, menu dispatch and all gameplay
  scripting keyed to Kestrel weapons/machines.
- General enough to move into the engine: the fixed-step game loop + interpolation pattern, input edge/wheel/focus
  accumulation, scripted deterministic capture/bench harness, and spring camera effects.
