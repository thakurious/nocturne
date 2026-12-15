# nocturne_lab

Developer render laboratory binary: fly camera, generated-level and synthetic test scenes, named camera views,
deterministic PNG captures, scripted-route benchmarks with `--set`/`--ab` overrides, effects/HUD scenario demos and
`--bc-report` texture compression checks. Used to inspect renderer features without the game shell.

## Modules

- `src/main.rs`: entry point wiring `Cli` modes to `app` / `modes`.
- `src/cli.rs`: `Cli`, `Mode`, `USAGE`, `parse`, `Cli::apply_list` (`--set` render overrides).
- `src/app.rs`: windowed fly-camera loop.
- `src/input.rs`: keyboard/mouse state (`Input`, `key_event`, `mouse_motion`).
- `src/camera.rs`: `FlyCamera` (WASD + mouse).
- `src/scene.rs`: `Scene` enum (level or test scene), per-frame `RenderFrame` assembly.
- `src/levelscene.rs`: generated level upload to the renderer (`LevelView`, `relief_depth_m`, light/emissive scales).
- `src/testscene.rs` (+ `src/testscene/meshes.rs`, `src/testscene/textures.rs`): synthetic PBR grid/sphere/plane scene and pattern textures.
- `src/fxscene.rs`: effects + HUD demo scene fed by `kestrel_present::Presenter`.
- `src/views.rs`: named camera views (`View`, `VIEWS`, `find`).
- `src/modes/capture.rs`: deterministic view capture (`run`, `list_views`, `write_png`).
- `src/modes/bench.rs`: scripted route benchmark (`run`, `Recorder`, `route_camera`).
- `src/modes/fx.rs`: `--fx` scenario capture.
- `src/modes/bcreport.rs`: no-GPU BC7/BC5 compression report.

## Entry points

| Name | Signature | When to use |
|---|---|---|
| `Cli` | `pub struct Cli` | Parsed lab arguments. |
| `Mode` | `pub enum Mode` | Selected lab mode (Play, Capture, Bench, ListViews, BcReport, Fx). |
| `USAGE` | `pub const USAGE: &str` | Usage text printed by `--help`. |
| `parse` | `pub fn parse(args: &[String]) -> Result<Cli, String>` | Parse command-line arguments. |
| `Cli::apply_list` | `pub fn apply_list(list: &[(String, f32)], s: &mut nocturne_render::RenderSettings)` | Apply `--set` overrides to render settings. |
| `View` | `pub struct View` | One named camera view (position, target, lens, description). |
| `FlyCamera` | `pub struct FlyCamera` | Interactive fly camera for windowed play. |
| `Scene` | `pub enum Scene` | Level or synthetic test scene; builds `RenderFrame`s. |
| `Scene::new` | `pub fn new(r: &mut Renderer, cli: &Cli) -> Self` | Create the scene and upload its meshes/materials. |
| `Scene::frame` | `pub fn frame(&mut self, camera: Camera, alpha: f32, time: f32, dt: f32) -> RenderFrame<'_>` | Build this frame's `RenderFrame` for the renderer. |
| `Recorder` | `pub struct Recorder` | Accumulates frame/pass timings and formats bench JSON. |
| `find` | `pub fn find(name: &str) -> Option<&'static View>` | Look up a named camera view. |

## Tests and usage

- `nice -n 10 cargo test --release -p nocturne_lab` — measured 11 passed, 0 failed, about 0.1 s wall time.
- `nice -n 10 cargo run --release -p nocturne_lab -- --help` — prints the full option list and exits 0 (verified).
- GPU commands (`--capture`, `--bench`, `--fx`) must be wrapped in the GPU lock:
  `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- ...`.
  `--bc-report` needs no GPU but is still a heavy CPU command; prefix it with `nice -n 10`.

## Feature limits

- A developer tool, not a reusable engine library: modules are public only inside the binary crate and CLI options drive everything.
- Windowed play needs a display; agents use `--capture`/`--bench`/`--fx` with the GPU lock.
- The synthetic test scene covers simple PBR patterns only; it does not replace the real level for look checks.
- Render pass features in progress (water/fluid) are owned by other agents (`docs/WAVE4.md`).
