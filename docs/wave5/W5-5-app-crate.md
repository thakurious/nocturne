# W5-5: Extract `nocturne_app` crate (Fixed-Step Loop, Deterministic Capture, Bench Recorder, Common CLI Flags)

Read `AGENTS.md` (NOTE rule #1: hard two-part engine vs. game separation!) and `docs/WAVE5.md` first.
Workspace root `R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d` (shared workspace; sibling agents W5-4 and W5-6 are running concurrently on disjoint files — do NOT touch files outside your ownership!).

## Goal

Build the reusable engine crate `engine/crates/nocturne_app/` that gives EVERY game built on Nocturne the engine's agent-drivable verification harness out of the box:
1. Deterministic PNG writer & named camera views (`capture.rs`).
2. Unified benchmark recorder + serialised/pipelined pacing controller (`bench.rs`) — eliminating duplicate benchmark code across games and tools!
3. Fixed-step simulation loop runner + synthetic-dt selftest harness (`loop_step.rs`).
4. Reusable render-settings & common CLI flag parser (`cli.rs`: `--size`, `--preset`, `--debug-view`, `--set key=value`, `--ab key=value`, `--drs on|off`, `--time-of-day`, `--pipelined`).

Rewire `tools/lab/src/modes/{bench.rs,capture.rs}` to use `nocturne_app` (`write_png`, `BenchRecorder`, `PacingTracker`) so `nocturne_lab` proves the engine crate end-to-end with zero regressions!

## Read before writing code

- `tools/lab/src/modes/bench.rs` and `tools/lab/src/modes/capture.rs`
- `games/kestrel/crates/kestrel/src/modes/bench.rs` and `games/kestrel/crates/kestrel/src/modes/selftest.rs` (read-only reference! Do NOT edit `kestrel` files!)
- `games/kestrel/crates/kestrel/src/cli.rs` (read-only reference for `--set` / `--size` / `--preset` parsing!)

## Files you own

- `engine/crates/nocturne_app/README.md` (NEW) and `engine/crates/nocturne_app/src/{lib,capture,bench,loop_step,cli}.rs`
- `tools/lab/src/modes/bench.rs` and `tools/lab/src/modes/capture.rs`
- Do NOT edit ANY `Cargo.toml` (`nocturne_app` is already scaffolded & wired into `tools/lab/Cargo.toml`!), `docs/ENGINE_GUIDE.md`, `tools/lab/src/{levelscene,testscene,terrainscene,cli,app}.rs`, `nocturne_render`, `nocturne_procgen`, `nocturne_platform`, or any `kestrel*` crate. Do NOT run `git commit/reset/checkout/stash`.

## What to build

1. **`engine/crates/nocturne_app/src/capture.rs`**:
   - `pub struct NamedView { pub name: &'static str, pub eye: Vec3, pub target: Vec3, pub fov_deg: f32, pub about: &'static str }` with `camera(&self) -> Camera`.
   - `pub fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), String>` (validates buffer length `width * height * 4`, creates parent dirs, writes RGBA8 PNG).
   - `pub fn image_stats(rgba: &[u8]) -> ImageStats { pub mean_luma: f32, pub min_luma: u8, pub max_luma: u8, pub non_black_fraction: f32 }` (useful for agent self-checks!).
2. **`engine/crates/nocturne_app/src/bench.rs`**:
   - `pub const DEFAULT_WARMUP_FRAMES: usize = 30;`
   - `pub struct BenchRecorder` (tracks `frame_ms`, `cpu_ms`, `gpu_frame_ms`, `sim_ms`, `scale`, `pass_cpu`, `pass_gpu`, `draw_calls`, `triangles`, `triangles_main`, `lod_switches`, `lod_switches_max`, `drawn`, `culled`, `batches`, `lights`, `seen`, `warmup_frames`):
     - `BenchRecorder::new(warmup_frames: usize)` + `Default`
     - `push(&mut self, frame_ms: f32, sim_ms: f32, render_scale: f32, stats: &FrameStats)`
     - `summary(&self) -> BenchSummary` (structured Rust summary with `frames`, `avg_fps`, `frame_ms_avg`, `p50`, `p95`, `p99`, `max`, `frames_over_16_7_ms`, `gpu_ms_avg`, `cpu_ms_avg`, `sim_ms_avg`)
     - `to_json(&self, adapter: &str, settings: &RenderSettings, output_size: (u32, u32), render_size: (u32, u32), seconds: f32, windowed: bool, extra_fields: &str) -> String`
   - `pub struct PacingController`: encapsulates the `MAX_IN_FLIGHT = 2` pipelined vs `wait_idle()` serialised GPU frame pacing used by both `kestrel --bench` and `nocturne_lab --bench`:
     - `PacingController::new(pipelined: bool, max_in_flight: usize)`
     - `finish_frame(&mut self, renderer: &Renderer, frame_start: Instant) -> f32` (returns frame time in ms!).
3. **`engine/crates/nocturne_app/src/loop_step.rs`**:
   - `pub struct LoopConfig { pub fixed_dt: f32, pub max_frame_dt: f32, pub max_ticks_per_frame: u32 }` (`Default`: `1/60`, `0.10`, `5`).
   - `pub struct FrameStep { pub clamped_dt: f32, pub ticks: u32, pub alpha: f32 }`.
   - `pub struct FixedLoop`: wraps accumulator + clamp logic (`advance(&mut self, raw_dt: f32) -> FrameStep`, `reset(&mut self)`), ensuring deterministic fixed-step simulation with bounded spiral-of-death protection!
   - `pub fn run_synthetic_selftest(frame_dts: &[f32], cfg: LoopConfig) -> SelftestReport { pub frames: usize, pub total_ticks: u64, pub max_ticks_in_one_frame: u32, pub alpha_in_bounds: bool }` (so any game can verify its loop pacing without a window!).
4. **`engine/crates/nocturne_app/src/cli.rs`**:
   - Reusable parsers: `parse_size("1280x800") -> Result<(u32, u32), String>`, `parse_preset("low|medium|high|ultra") -> Result<QualityPreset, String>`, `parse_debug_view(s) -> Result<DebugView, String>`, `parse_kv("key=1.5") -> Result<(String, f32), String>`, `apply_setting(key: &str, value: f32, s: &mut RenderSettings) -> bool` (handles `scale`, `drs`, `drs_target`, `drs_min`, `gtao`, `taa`, `shadows`, `shadow_size`, `lod_bias`, `parallax`, `aniso`, `gi`, `ssr`, `water`, `clouds`, etc.).
5. **Rewire `tools/lab/src/modes/capture.rs` and `tools/lab/src/modes/bench.rs`**:
   - `tools/lab/src/modes/capture.rs` delegates `write_png` to `nocturne_app::capture::write_png`.
   - `tools/lab/src/modes/bench.rs` re-exports / wraps `nocturne_app::bench::BenchRecorder` (keeping `Recorder`, `WARMUP_FRAMES`, `route_camera`, and `run` working identically for `terrainscene.rs` and `waterscene.rs` without touching those files!).
6. **`engine/crates/nocturne_app/README.md`**: concise crate README with checked "Public types and functions" table so `tools/check_docs.py` passes.

## Acceptance criteria (all must pass)

A1. `nice -n 10 cargo test --release -p nocturne_app` passes with at least 15 unit tests covering:
    - `write_png` roundtrip (writes valid PNG to temp path and verifies magic bytes + dimensions) and rejects mismatched buffer length.
    - `image_stats` on all-black, mid-grey, and gradient RGBA buffers.
    - `BenchRecorder` warmup discarding, percentile calculation (`p50`, `p95`, `p99`, `max`), `frames_over_16_7_ms`, JSON formatting validity.
    - `FixedLoop` steady 60 Hz (`1 tick/frame`), 120 Hz (`0..1 tick/frame`, `alpha in [0, 1)`), giant stall `dt = 5.0` clamped cleanly (`max_ticks_per_frame` respected, no spiral of death), negative/NaN `dt` handled safely.
    - `cli` parsers (`parse_size`, `parse_preset`, `parse_kv`, `apply_setting`).
A2. `nice -n 10 cargo build --release -p nocturne_lab` succeeds with 0 errors and 0 new warnings (if sibling W5-6 is mid-editing `nocturne_procgen`/`tools/lab/src/levelscene.rs`, wait a few seconds and retry without touching those files!).
A3. `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --bench --seconds 2 --size 640x400 --drs off --pipelined` exits 0 and prints valid JSON with 0 wgpu errors.
A4. `nice -n 10 python3 -I tools/check_docs.py` exits 0 (or verify `nocturne_app/README.md` passes cleanly).
A5. Verify `engine/crates/nocturne_app/Cargo.toml` has ZERO `kestrel*` dependencies.

## Finishing

Do NOT run `git commit` or `git push`. Report exact files changed, test counts, and A1–A5 results.
