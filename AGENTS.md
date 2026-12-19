# Nocturne workspace: read this first

Nocturne is a from-scratch Rust game engine; Kestrel Range is the first game built on it. Engine crates live
under `crates/` and are named `nocturne_*`; game crates live in separate game repositories such as Kestrel
Range and depend on the engine, never the reverse. Start with `docs/ENGINE_GUIDE.md` for how to build a game
and `docs/ARCHITECTURE.md` for the engine contract. Each crate has a `README.md` with its modules, entry
points, test commands and limits. For writing or tuning WGSL shaders, read `docs/SHADER_SKILL.md` (Nocturne
shader conventions, verified stdlib function index, hard hygiene rules, visual/GPU-budget protocol and the
automated GPU shader-math QA suite). Runnable proofs live in `samples/` (`examples/` and `tests/samples.rs`),
and `tools/check_docs.py` / `tools/check_arch.py` check this documentation and the engine boundary against the
source. Water, dynamic fluid (`nocturne_fluid`) and experimental pieces are in progress (`docs/WAVE4.md`) and
are not documented as stable yet.

## Crates

| Crate | Path | Purpose | Kind |
|---|---|---|---|
| `nocturne_core` | `crates/nocturne_core` | Shared types (Transform, Aabb, Obb, Ray, Heightfield, MeshData, TextureData, Rng), `FixedStep`, profiler | engine |
| `nocturne_physics` | `crates/nocturne_physics` | Rigid bodies, colliders, solver, queries, character controller, articulated joints, active ragdoll PD motors | engine |
| `nocturne_audio` | `crates/nocturne_audio` | Mixer, synthesis, spatialisation, reverb, adaptive music, WAV I/O and vehicle audio bank | engine |
| `nocturne_procgen` | `crates/nocturne_procgen` | Noise, terrain/erosion, mesh kit, procedural textures, scatter, architecture grammar, city plans | engine |
| `nocturne_ai` | `crates/nocturne_ai` | Nav grid/A*, tiled nav, perception, behaviour trees, steering, utility, multi-lane traffic | engine |
| `nocturne_asset` | `crates/nocturne_asset` | Binary glTF 2.0 loader with skins/clips, PNG helpers, PBR pack loader, LOD and mesh metadata helpers | engine |
| `nocturne_render` | `crates/nocturne_render` | wgpu renderer: PBR/clearcoat/subsurface/sheen, Hi-Z SSR, probes, shadows, froxel fog, TAA, DQS skinning | engine |
| `nocturne_fluid` | `crates/nocturne_fluid` | Simulated fluid CPU reference solver (in progress, see `docs/WAVE4.md`) | engine |
| `nocturne_trace` | `crates/nocturne_trace` | CPU BVH ray tracing and DDGI light-probe baking | engine |
| `nocturne_ui` | `crates/nocturne_ui` | Immediate-mode 2D UI, SDF font atlas and widgets | engine |
| `nocturne_gameplay` | `crates/nocturne_gameplay` | Feel primitives, camera rigs, probes and physical-presence helpers | engine |
| `nocturne_terrain` | `crates/nocturne_terrain` | Tiled multi-biome terrain blueprint, erosion and progressive streaming | engine |
| `nocturne_platform` | `crates/nocturne_platform` | Surface/input/window platform helpers | engine |
| `nocturne_app` | `crates/nocturne_app` | App loop, fixed-step driver, capture and benchmark helpers | engine |
| `nocturne_foliage` | `crates/nocturne_foliage` | Foliage blueprint, scatter, GPU grass and impostors | engine |
| `nocturne_world` | `crates/nocturne_world` | Deterministic ECS world, `AnimPlayer`, scene description, JSON command bus, environment, `WorldStreamer` | engine |
| `nocturne_cloth` | `crates/nocturne_cloth` | Hybrid XPBD + GPU NeDO cloth simulation | engine |
| `nocturne_vehicle` | `crates/nocturne_vehicle` | Raycast suspension, Pacejka tires, drivetrain, vehicle archetypes/doors, chase/FPS cameras | engine |
| `nocturne_fracture` | `crates/nocturne_fracture` | Voronoi structural fracture, support graphs, topple and rubble | engine |
| `nocturne_rig` | `crates/nocturne_rig` | Any-topology skeleton, Geodesic Voxel Binding, DQS math, deformation QA and rigged GLB export | engine |
| `nocturne_anim` | `crates/nocturne_anim` | Clips, `AnimGraph`, motion matching, warping, FBIK/quadruped gait, spring chains, skill compiler | engine |
| `nocturne` | `crates/nocturne` | Single public facade crate, `Game` trait and prelude | engine |
| `nocturne_lab` | `tools/lab` | Render/effects laboratory binary (captures, benches, `--fx`, `--bc-report`) | tool |
| `nocturne_cli` | `tools/cli` | Agent-first deterministic JSON CLI (`commands`, `probe-image`, `world-run`, `accept`) | tool |
| `nocturne_samples` | `samples` | Small runnable samples proving this documentation | docs/tool |

## Rules for working here

- **Hard two-part separation (engine vs. game).** Everything built in this workspace MUST split cleanly into two
  separate parts:
  1. **Engine part (`crates/`)**: generic, data-driven, reusable for ANY future 3D game or world condition
     (RPG, open world, FPS, driving, etc.). Engine crates must NEVER hardcode a specific game's map layout, biome
     placements, weapons, enemies, or assets, and must NEVER depend on `kestrel*` or any game crate.
  2. **Game / demo part (separate game repository or application package)**: built strictly ON TOP of engine
     capabilities by passing data/blueprints/config into the engine. Kestrel Range is a showcase made *from* the
     engine, never fused *into* the engine.
  Every new engine capability must expose a clean reusable API and be documented in `docs/ENGINE_GUIDE.md` with a
  runnable proof in `samples/` so future agents automatically know how to use it.
- **Version control and ownership.** This workspace is a git repository (with git-lfs for `assets/`). Delegated
  tasks run in isolated git worktrees; never push, force-reset, rewrite history, run `rm -rf`, `cargo clean`, or
  `cargo update`. Never change dependency versions unless your specification allows it. Only edit files listed in
  your task specification; stay inside your assigned scope.
- **Shared target dir in worktrees.** When running cargo inside a git worktree, prefer a per-worktree target dir
  (for example `CARGO_TARGET_DIR=<worktree>/target`) or follow your task spec so parallel builds do not contend
  on the Cargo lock. Never run two cargo builds against the same `CARGO_TARGET_DIR` at the same time.
- **Machine courtesy.** Prefix every cargo command with `nice -n 10`. Run one heavy command at a time. Build with
  `--release`; test/build only your crate with `-p <crate>`, never `--workspace` except the single final workspace
  check. Cargo is capped at 3 jobs and 2 test threads by `.cargo/config.toml`; do not override it.
- **GPU lock.** Wrap EVERY command that creates a GPU device (captures, benches, GPU tests, anything in
  `nocturne_lab`, `nocturne_samples` `render_scene`/`mini_game`, or GPU examples) like this from the workspace
  root: `flock target/gpu.lock nice -n 10 cargo ...` (create `target/` first if needed or run cargo once).
  Two GPU programs at once crash the Mesa driver and corrupt timings.
- **No windows, mouse grab or audio playback.** Use headless captures and `AudioEngine::offline` + WAV dumps.
  Benchmarks run for 4 seconds or less. Scratch files go under `target/scratch/<your task id>/` (gitignored) or a
  temporary directory, not tracked in the workspace. No network, accounts, API keys or unrelated sibling projects.
  If a build fails in a file you do not own, wait and retry; never "fix" it.
- **Engine conventions.** Right-handed, +Y up, -Z forward, metres, seconds, radians, column vectors (`glam`).
  Depth is reverse-Z with an infinite far plane: near = 1.0, far and sky = 0.0, compare `Greater`. Scene colour is
  linear HDR `Rgba16Float`, pre-exposed: multiply radiance by `G.exposure.x` when writing. Light units: illuminance
  in kilolux, luminance in kilonits, intensity in kilocandela. Simulation is fixed 60 Hz (`nocturne_core::SIM_DT`).
  Anything random uses `nocturne_core::Rng` with a seed: same seed must give the same result every run. No `unsafe`
  unless a specification allows it; library code never panics on bad input (return `Result` or clamp). Comments say
  WHY in plain sentences, no decorative banners.

## How to check your work without a screen

All commands are run from the workspace root. Prefix with `nice -n 10`; add the `flock` wrapper for GPU runs.
Test captures write under `NOCTURNE_TEST_OUT` when set, otherwise under the system temp directory
(`<temp>/nocturne-tests/<test>`); sample outputs write under `captures/samples/`.

| Check | Command | What success looks like | What counts as failure |
|---|---|---|---|
| Unit / sample tests | `nice -n 10 cargo test --release -p nocturne_samples` (or `-p <crate>`) | `test result: ok` for the lib unit test (1 passed) and integration tests (6 passed), 0 failed | Non-zero exit, any `FAILED` or `error[` line |
| GPU tests | `flock target/gpu.lock nice -n 10 cargo test --release -p nocturne_render` | `test result: ok` for unit and GPU suites, 0 failed, 0 wgpu validation errors; `SKIP` only if no adapter | Non-zero exit, wgpu validation panic, failed assertion |
| GPU calibration capture | `flock target/gpu.lock nice -n 10 cargo test --release -p nocturne_render --test photoreal_materials` | 5 tests pass; writes `material_and_grounding_qa.png` and `contact_shadow_comparison.png` under `NOCTURNE_TEST_OUT` or `<temp>/nocturne-tests/photoreal_materials`; added GPU overhead remains under 0.5 ms | Non-zero exit, wgpu validation error, missing PNG |
| Headless showcase smoke | `nice -n 10 cargo run --release -p nocturne_procgen --example cyberpunk_city_3km -- --play-smoke-ticks 240` | One JSON line with `"ok":true`, `"nan_count":0`, exit 0 (no window, GPU or audio device) | Exit 1 or non-empty `failures` |
| GPU sample | `flock target/gpu.lock nice -n 10 cargo run --release -p nocturne_samples --example render_scene` (and `mini_game`) | One JSON line with `"gpu_errors":0`, `mean_luma > 1`; writes PNG(s) to `captures/samples/` | Non-zero exit, black frame, non-zero `gpu_errors` |
| Offline sound | `nice -n 10 cargo run --release -p nocturne_samples --example audio_offline` | One JSON line with peak 0.2828, rms 0.1999, clipped 0; writes `captures/samples/audio_offline.wav` (384,044 bytes) | Non-zero exit, silent/NaN output, missing WAV |
| Docs & architecture gates | `nice -n 10 python3 -I tools/check_docs.py` and `nice -n 10 python3 -I tools/check_arch.py` | `check_docs: ok (...)` and `check_arch: ok (...)` with exit 0 | One line per failed item and non-zero exit |

## Where to go next

| Task | Document section | Sample to copy from |
|---|---|---|
| Draw something | `docs/ENGINE_GUIDE.md`, nocturne_render chapter; `crates/nocturne_render/README.md` | `render_scene` (`samples/examples/render_scene.rs`) |
| Add a rigid body | `docs/ENGINE_GUIDE.md`, nocturne_physics chapter; `crates/nocturne_physics/README.md` | `physics_drop` (`samples/examples/physics_drop.rs`) |
| Play a sound | `docs/ENGINE_GUIDE.md`, nocturne_audio chapter; `crates/nocturne_audio/README.md` | `audio_offline` (`samples/examples/audio_offline.rs`) |
| Add an AI behaviour | `docs/ENGINE_GUIDE.md`, nocturne_ai chapter; `crates/nocturne_ai/README.md` | `nav_path` (`samples/examples/nav_path.rs`) |
| Import a model | `docs/ENGINE_GUIDE.md`, nocturne_asset chapter; `crates/nocturne_asset/README.md` | `load_model` (`samples/examples/load_model.rs`) |
| Generate a level | `docs/ENGINE_GUIDE.md`, nocturne_procgen chapter; `crates/nocturne_procgen/README.md` | `gen_level` (`samples/examples/gen_level.rs`) |
| Stream terrain | `docs/ENGINE_GUIDE.md`, nocturne_terrain chapter; `crates/nocturne_terrain/README.md` | `terrain_stream` (`samples/examples/terrain_stream.rs`) |
| Animate a character or creature | `docs/WAVE7.md`, Pillar 1; `crates/nocturne_anim/README.md`, `crates/nocturne_rig/README.md` | `wave7_locomotion_gym` (`crates/nocturne_anim/tests/wave7_locomotion_gym.rs`) |
| Synthesize a city or drive it | `docs/WAVE7.md`, Pillar 3; `crates/nocturne_procgen/README.md`, `crates/nocturne_vehicle/README.md` | `cyberpunk_city_3km` (`crates/nocturne_procgen/examples/cyberpunk_city_3km.rs`) |
| Understand the whole game loop | `docs/WAVE3.md` section 3; `crates/nocturne_world/README.md` and `crates/nocturne_anim/README.md` | `mini_game` (`samples/examples/mini_game.rs`) |
