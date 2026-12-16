# nocturne_lab

Developer render laboratory binary for the Nocturne engine: fly camera, 5×5 km multi-biome terrain scene
(`--scene terrain`), ocean/pond water scene (`--scene water`), and synthetic PBR test scene (`--scene test`),
with named camera views, deterministic PNG captures, and scripted-route benchmarks with `--set`/`--ab` overrides.

## Modules

- `src/main.rs`: entry point wiring `Cli` modes to `app` / `modes`.
- `src/cli.rs`: `Cli`, `Mode`, `USAGE`, `parse`, `Cli::apply_list` (`--set` render overrides).
- `src/app.rs`: windowed fly-camera loop.
- `src/input.rs`: keyboard/mouse state (`Input`, `key_event`, `mouse_motion`).
- `src/camera.rs`: `FlyCamera` (WASD + mouse).
- `src/scene.rs`: `Scene` wrapper for the synthetic test scene.
- `src/terrainscene.rs`: live GPU-streamed 5×5 km multi-biome terrain, foliage, grass & impostor scene (`--scene terrain`).
- `src/waterscene.rs`: ocean & pond water review scene (`--scene water`).
- `src/testscene.rs` (+ `src/testscene/meshes.rs`, `src/testscene/textures.rs`): synthetic PBR grid/sphere/plane scene.
- `src/views.rs`: named camera views (`View`, `VIEWS`, `find`).
- `src/modes/capture.rs`: deterministic view capture (`run`, `list_views`, `write_png`).
- `src/modes/bench.rs`: scripted route benchmark (`run`, `Recorder`, `route_camera`).

## Entry points

| Name | Signature | When to use |
|---|---|---|
| `Cli` | `pub struct Cli` | Parsed lab arguments. |
| `Mode` | `pub enum Mode` | Selected lab mode (Play, Capture, Bench, ListViews). |
| `USAGE` | `pub const USAGE: &str` | Usage text printed by `--help`. |
| `parse` | `pub fn parse(args: &[String]) -> Result<Cli, String>` | Parse command-line arguments. |
| `Cli::apply_list` | `pub fn apply_list(list: &[(String, f32)], s: &mut nocturne_render::RenderSettings)` | Apply `--set` overrides to render settings. |
| `View` | `pub struct View` | One named camera view (position, target, lens, description). |
| `FlyCamera` | `pub struct FlyCamera` | Interactive fly camera for windowed play. |
| `Scene` | `pub enum Scene` | Synthetic test scene; builds `RenderFrame`s. |
| `Scene::new` | `pub fn new(r: &mut Renderer, cli: &Cli) -> Self` | Create the scene and upload its meshes/materials. |
| `Scene::frame` | `pub fn frame(&mut self, camera: Camera, alpha: f32, time: f32, dt: f32) -> RenderFrame<'_>` | Build this frame's `RenderFrame` for the renderer. |
| `Recorder` | `pub struct Recorder` | Accumulates frame/pass timings and formats bench JSON. |
| `find` | `pub fn find(name: &str) -> Option<&'static View>` | Look up a named camera view. |

## Tests and usage

- `nice -n 10 cargo test --release -p nocturne_lab`
- `nice -n 10 cargo run --release -p nocturne_lab -- --help`
- GPU commands (`--capture`, `--bench`) must be wrapped in the GPU lock:
  `flock /data/nocturne/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- ...`.

## Feature limits

- A developer tool, not a reusable engine library: modules are public only inside the binary crate and CLI options drive everything.
- Windowed play needs a display; agents use `--capture`/`--bench` with the GPU lock.
