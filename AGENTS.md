# Nocturne workspace: read this first

Nocturne is a from-scratch Rust game engine; Kestrel Range is the first game built on it. The engine crates are
`nocturne_*` and the game crates are `kestrel*`. Start with `docs/ENGINE_GUIDE.md` for how to build a game and
`docs/ARCHITECTURE.md` for the engine contract. Each crate has a `README.md` with its modules, entry points, test
commands and limits. Runnable proofs live in `engine/samples/` (`examples/` and `tests/samples.rs`), and
`tools/check_docs.py` checks this documentation against the source. Water, fluid and the rifle's newer moving-part
animation are in progress (`docs/WAVE4.md`) and are not documented as stable yet.

## Crates

| Crate | Purpose | Kind | Depends on (workspace crates) |
|---|---|---|---|
| `nocturne_core` | Shared types (Transform, Aabb, Obb, Ray, Heightfield, MeshData, TextureData, Rng), `FixedStep`, profiler | engine | none |
| `nocturne_physics` | Rigid bodies, colliders, solver, queries, character controller | engine | `nocturne_core` |
| `nocturne_audio` | Mixer, synthesis, spatialisation, reverb, adaptive music, WAV/analysis | engine | `nocturne_core` |
| `nocturne_procgen` | Noise, terrain/erosion, mesh kit, procedural textures, scatter, level layout | engine | `nocturne_core` |
| `nocturne_ai` | Nav grid/A*, perception, behaviour trees, steering, utility, path following | engine | `nocturne_core` |
| `nocturne_asset` | Binary glTF 2.0 loader, PNG helpers, mesh/weapon metadata helpers | engine | `nocturne_core` |
| `nocturne_render` | wgpu renderer: takes `RenderFrame` and draws it; headless RGBA8 readback | engine | `nocturne_core` |
| `nocturne_fluid` | Simulated fluid CPU reference solver (in progress, see `docs/WAVE4.md`) | engine | `nocturne_core` |
| `nocturne_lab` | Render/effects laboratory binary (captures, benches, `--fx`, `--bc-report`) | engine tool | `nocturne_core`, `nocturne_physics`, `nocturne_audio`, `nocturne_procgen`, `nocturne_ai`, `nocturne_render`, `kestrel_proto`, `kestrel_present` |
| `nocturne_samples` | Small runnable samples proving this documentation | docs/tool | `nocturne_core`, `nocturne_render`, `nocturne_physics`, `nocturne_audio`, `nocturne_procgen`, `nocturne_ai`, `nocturne_asset` |
| `kestrel_proto` | Frozen sim/presentation/sound/shell contract data types and `EnemyHost` | game | `nocturne_core` |
| `kestrel_sim` | Game simulation: player, weapons, props, explosions, sandbox, save/load, headless soak | game | `nocturne_core`, `nocturne_physics`, `nocturne_ai`, `nocturne_procgen`, `kestrel_proto`, `kestrel_enemies` |
| `kestrel_enemies` | Wasp, Tick and Sentry machine AI on top of `nocturne_ai` and `EnemyHost` | game | `nocturne_core`, `nocturne_ai`, `nocturne_procgen`, `kestrel_proto` |
| `kestrel_present` | Events/snapshot to particles, decals, lights, beams, HUD and menus | game | `nocturne_core`, `nocturne_render`, `nocturne_procgen`, `kestrel_proto` |
| `kestrel_sound` | Events/snapshot to voices, loops, listener, mix, music intensity | game | `nocturne_core`, `nocturne_audio`, `kestrel_proto` |
| `kestrel` | Game binary: window/input, scene upload, viewmodel, menus, CLI modes | game | all `nocturne_*` except `nocturne_fluid`, plus `kestrel_proto`, `kestrel_sim`, `kestrel_present`, `kestrel_sound` |

## Rules for working here

- **Hard two-part separation (engine vs. game).** Everything built in this workspace MUST split cleanly into two
  separate parts:
  1. **Engine part (`engine/crates/`)**: generic, data-driven, reusable for ANY future 3D game or world condition
     (RPG, open world, FPS, driving, etc.). Engine crates must NEVER hardcode a specific game's map layout, biome
     placements, weapons, enemies, or assets, and must NEVER depend on `kestrel*`.
  2. **Game / demo part (`games/` — e.g. `games/kestrel/` and future test maps)**: built strictly ON TOP of
     engine capabilities by passing data/blueprints/config into the engine. Kestrel Range is a showcase made *from*
     the engine, never fused *into* the engine.
  Every new engine capability must expose a clean reusable API and be documented in `docs/ENGINE_GUIDE.md` with a
  runnable proof in `engine/samples/` so future agents automatically know how to use it.
- **Version control and ownership.** This workspace is a local git repository (with git-lfs for `assets/`). Delegated
  tasks run in isolated git worktrees; never push, force-reset, rewrite history, run `rm -rf`, `cargo clean`, or
  `cargo update`. Never change dependency versions unless your specification allows it. Only edit files listed in
  your task specification; stay inside your assigned scope.
- **Shared target dir in worktrees.** When running cargo inside a git worktree, set
  `CARGO_TARGET_DIR=/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target` only if instructed;
  actually, prefer a per-worktree target or follow your task spec so parallel builds do not contend on the Cargo lock.
  (Never run two cargo builds against the same `CARGO_TARGET_DIR` at the same time.)
- **Machine courtesy.** Prefix every cargo command with `nice -n 10`. Run one heavy command at a time. Build with
  `--release`; test/build only your crate with `-p <crate>`, never `--workspace` except the single final workspace
  check. Cargo is capped at 3 jobs and 2 test threads by `.cargo/config.toml`; do not override it.
- **GPU lock.** Wrap EVERY command that creates a GPU device (captures, benches, GPU tests, anything in `nocturne_lab`,
  `kestrel --capture/--bench/--selftest`, `nocturne_samples` `render_scene`/`mini_game`) like this:
  `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo ...`
  Two GPU programs at once crash the Mesa driver and corrupt timings.
- **No windows, mouse grab or audio playback.** Use headless captures and `AudioEngine::offline` + WAV dumps.
  Benchmarks run for 4 seconds or less. Scratch files go under `/data/kestrel-scratch/<your task id>/`, not in the workspace.
  No network, accounts, API keys or other projects (`/data/stealth-game*`, `/data/jungle-test`, `/data/gamedev` are
  off limits). If a build fails in a file you do not own, wait and retry; never "fix" it.
- **Engine conventions.** Right-handed, +Y up, -Z forward, metres, seconds, radians, column vectors (`glam`).
  Depth is reverse-Z with an infinite far plane: near = 1.0, far and sky = 0.0, compare `Greater`. Scene colour is
  linear HDR `Rgba16Float`, pre-exposed: multiply radiance by `G.exposure.x` when writing. Light units: illuminance
  in kilolux, luminance in kilonits, intensity in kilocandela. Simulation is fixed 60 Hz (`nocturne_core::SIM_DT`).
  Anything random uses `nocturne_core::Rng` with a seed: same seed must give the same result every run. No `unsafe`
  unless a specification allows it; library code never panics on bad input (return `Result` or clamp). Comments say
  WHY in plain sentences, no decorative banners.

## How to check your work without a screen

All commands are run from the workspace root `R`. Prefix with `nice -n 10`; add the `flock` wrapper for GPU runs.

| Check | Command | What success looks like | What counts as failure |
|---|---|---|---|
| Unit / sample tests | `nice -n 10 cargo test --release -p nocturne_samples` (or `-p <crate>`) | `test result: ok. N passed; 0 failed`; `nocturne_samples` measured 5 passed in ~6.9 s | Non-zero exit, any `FAILED` or `error[` line |
| GPU tests | `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo test --release -p nocturne_render` | `86 passed` unit + `5 passed` GPU, 1 ignored, ~5.5 s | Non-zero exit, wgpu validation panic, `SKIP` only if no adapter |
| Headless simulation | `nice -n 10 cargo run --release -p kestrel -- --headless-sim --ticks 3600 --bot` | One JSON line with `"failures":[]`, exit 0; measured avg_tick_ms 0.1310, p99 0.5962, kills 3 | Exit 1 or non-empty `failures` array |
| Capture | `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p kestrel -- --capture spawn --out /data/kestrel-scratch/w4-W4/capture --size 640x400 --tex 256` | Prints `captured spawn ... -> .../spawn.png` and writes a PNG (~391 KB, ~6.9 s) | Non-zero exit or `error:`; missing PNG |
| GPU sample | `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_samples --example render_scene` (and `mini_game`) | One JSON line with `"gpu_errors":0`, `mean_luma > 1`; writes PNG(s) to `/data/kestrel-scratch/w4-W4/` | Non-zero exit, black frame, non-zero `gpu_errors` |
| Benchmark | `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p kestrel -- --bench --seconds 4 --size 1280x800 --tex 256` | One JSON object with frame_ms, gpu_ms_avg, draw_calls_avg, triangles_avg (measured 240 frames, avg 15.11 ms, 66.18 fps, GPU 12.38 ms) | Non-zero exit, `error:`, NaN/timing failure; never use `--seconds` above 4 |
| Offline sound | `nice -n 10 cargo run --release -p nocturne_samples --example audio_offline` | One JSON line with peak 0.2828, rms 0.1999, clipped 0; writes `/data/kestrel-scratch/w4-W4/audio_offline.wav` (384,044 bytes) | Non-zero exit, silent/NaN output, missing WAV |
| Docs check | `python3 -I tools/check_docs.py` | `check_docs: ok (...)` and exit 0 | One line per failed item and non-zero exit |

## Where to go next

| Task | Document section | Sample to copy from |
|---|---|---|
| Draw something | `docs/ENGINE_GUIDE.md`, nocturne_render chapter; `engine/crates/nocturne_render/README.md` | `render_scene` (`engine/samples/examples/render_scene.rs`) |
| Add a rigid body | `docs/ENGINE_GUIDE.md`, nocturne_physics chapter; `engine/crates/nocturne_physics/README.md` | `physics_drop` (`engine/samples/examples/physics_drop.rs`) |
| Play a sound | `docs/ENGINE_GUIDE.md`, nocturne_audio chapter; `engine/crates/nocturne_audio/README.md` | `audio_offline` (`engine/samples/examples/audio_offline.rs`) |
| Add an enemy behaviour | `docs/ENGINE_GUIDE.md`, nocturne_ai chapter; `engine/crates/nocturne_ai/README.md` and `games/kestrel/crates/kestrel_enemies/README.md` | `nav_path` (`engine/samples/examples/nav_path.rs`) |
| Import a model | `docs/ENGINE_GUIDE.md`, nocturne_asset chapter; `engine/crates/nocturne_asset/README.md` | `load_model` (`engine/samples/examples/load_model.rs`) |
| Generate a level | `docs/ENGINE_GUIDE.md`, nocturne_procgen chapter; `engine/crates/nocturne_procgen/README.md` | `gen_level` (`engine/samples/examples/gen_level.rs`) |
| Add a weapon to the game | `docs/ENGINE_GUIDE.md`, "How Kestrel puts them together"; `games/kestrel/crates/kestrel/README.md` | `mini_game` (`engine/samples/examples/mini_game.rs`) |
| Understand the whole game loop | `docs/WAVE3.md` section 3; `kestrel_proto` and `kestrel_sim` READMEs | `mini_game` (`engine/samples/examples/mini_game.rs`) |
