# nocturne_samples

Small runnable programs that prove the engine documentation. Each file in `examples/` prints one JSON line with its
result and exits non-zero on failure; the logic lives in `src/<sample>.rs` so `tests/samples.rs` can run the non-GPU
samples without spawning processes.

## Modules

- `src/lib.rs`: JSON escaping, PNG writing and mean-luminance helpers, module declarations.
- `src/physics_drop.rs`: floor + 20 boxes, 300 fixed 60 Hz ticks, final heights.
- `src/audio_offline.rs`: 2 s offline tone render, WAV dump, peak/RMS report.
- `src/nav_path.rs`: small nav grid with one wall, path search around it, length.
- `src/gen_level.rs`: procedural level with seed 2026 generated twice, counts and equality.
- `src/load_model.rs`: load `assets/weapons/mk4_pistol/mk4_pistol.glb`, parts/materials/triangles.
- `src/render_scene.rs` (GPU): headless device, one mesh + one material, sunlit floor and three objects, PNG.
- `src/mini_game.rs` (GPU): 180 fixed 60 Hz ticks, kinematic player + crates, PNG every 60 ticks.
- `tests/samples.rs`: checks the five non-GPU samples' logic.

## Entry points

| Name | Signature | When to use |
|---|---|---|
| `physics_drop::run` | `pub fn run() -> Result<PhysicsDropResult, String>` | Run the physics drop sample logic from tests or tools. |
| `audio_offline::run` | `pub fn run(path: &str) -> Result<AudioOfflineResult, String>` | Render the offline tone to a chosen WAV path and report peak/RMS. |
| `nav_path::run` | `pub fn run() -> Result<NavPathResult, String>` | Build the nav grid and path sample. |
| `gen_level::run` | `pub fn run() -> Result<GenLevelResult, String>` | Generate the level twice and compare. |
| `load_model::run` | `pub fn run() -> Result<LoadModelResult, String>` | Load and summarise the pistol model. |
| `render_scene::run` | `pub fn run(path: &str) -> Result<RenderSceneResult, String>` | Headless GPU render sample (GPU lock required). |
| `mini_game::run` | `pub fn run(out_dir: &str) -> Result<MiniGameResult, String>` | Headless game-loop sample (GPU lock required). |
| `write_png` | `pub fn write_png(path: &str, width: u32, height: u32, rgba: &[u8]) -> Result<usize, String>` | Write tightly packed RGBA8 pixels as a PNG. |
| `json_escape` | `pub fn json_escape(s: &str) -> String` | Escape a string for a JSON value. |
| `mean_luma` | `pub fn mean_luma(rgba: &[u8]) -> f32` | Mean luminance of an RGBA8 image for a black-frame check. |

## Commands and tests

- `nice -n 10 cargo test --release -p nocturne_samples` — measured 5 passed, 0 failed, about 6.9 s wall time.
- `nice -n 10 cargo run --release -p nocturne_samples --example physics_drop` (and `audio_offline`, `nav_path`, `gen_level`, `load_model`).
- `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_samples --example render_scene`
- `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_samples --example mini_game`
- Measured outputs: `render_scene` writes `render_scene.png` (291,666 bytes, mean luma 167.58, 9 draw calls,
  6000 triangles, 4 instances, cpu 0.555 ms, gpu 3.706 ms); `mini_game` writes 3 PNGs and reports grounded true,
  1 crate moved; `gen_level` reports 601 meshes, 31 materials, 334 statics, 3631 scatter instances, 113 dynamics,
  61 lights, 18 enemy spawns, 2,540,695 triangles, identical hashes across two runs.

## Feature limits

- All samples use only public engine APIs; the two GPU samples need a Vulkan adapter and the GPU lock.
- Outputs default to `/data/kestrel-scratch/w4-W4/`; pass a path argument to override the file or directory.
- No window, no audio playback and no user input: samples are deterministic CLI checks.
- `gen_level` uses `LevelGenParams::fast()` and runs twice (about 7.9 s), so it is the slowest sample.
