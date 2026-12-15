# nocturne_app

Reusable application layer for any 3D game built on the Nocturne engine: deterministic PNG capture and named
camera views, a unified benchmark recorder with serialised/pipelined GPU pacing, a bounded fixed-step
simulation loop with a synthetic-dt selftest, and common CLI render-setting parsers.

Depends only on `glam`, `png`, `wgpu`, `nocturne_core` and `nocturne_render` — no `kestrel*` crates and no
game-specific content.

## Modules

- `engine/crates/nocturne_app/src/capture.rs`: `NamedView`, `write_png`, `ImageStats`, `image_stats` — deterministic
  RGBA8 PNG output with parent-directory creation, camera views and luma statistics for headless self-checks.
- `engine/crates/nocturne_app/src/bench.rs`: `DEFAULT_WARMUP_FRAMES`, `MAX_IN_FLIGHT`, `BenchRecorder`, `BenchSummary`,
  `PacingController` — one benchmark recorder and JSON format for every game/tool, with sorted-index percentiles,
  warm-up discard and serialised (`wait_idle`) versus pipelined (`2 in flight`) frame pacing.
- `engine/crates/nocturne_app/src/loop_step.rs`: `LoopConfig`, `FrameStep`, `FixedLoop`, `SelftestReport`,
  `run_synthetic_selftest` — clamped frame deltas, bounded catch-up ticks, spiral-of-death protection and an
  alpha in `[0, 1)`.
- `engine/crates/nocturne_app/src/cli.rs`: `parse_size`, `parse_preset`, `parse_debug_view`, `parse_kv`,
  `apply_setting` — shared CLI parsers and `--set key=value` render-setting overrides.

## Public types and functions

| Name | Signature | When to use |
|---|---|---|
| `NamedView` | `pub struct NamedView` | Named camera view with `eye`, `target`, `fov_deg`, `about` and `camera()`. |
| `write_png` | `pub fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), String>` | Write validated RGBA8 PNG, creating parent directories. |
| `ImageStats` | `pub struct ImageStats` | Luma summary: `mean_luma`, `min_luma`, `max_luma`, `non_black_fraction`. |
| `image_stats` | `pub fn image_stats(rgba: &[u8]) -> ImageStats` | Quick black-frame / exposure / contrast self-check. |
| `DEFAULT_WARMUP_FRAMES` | `pub const DEFAULT_WARMUP_FRAMES: usize` | Default 30 warm-up frames discarded before sampling. |
| `MAX_IN_FLIGHT` | `pub const MAX_IN_FLIGHT: usize` | Default pipelined pacing depth (2 frames in flight). |
| `BenchRecorder` | `pub struct BenchRecorder` | `new`, `push(frame_ms, sim_ms, scale, stats)`, `summary()`, `to_json(...)`; discards warm-up frames. |
| `BenchSummary` | `pub struct BenchSummary` | Structured averages, `p50`/`p95`/`p99`/`max`, tail count, GPU/CPU/sim averages. |
| `PacingController` | `pub struct PacingController` | `new(pipelined, max_in_flight)` and `finish_frame(&Renderer, Instant) -> f32`. |
| `LoopConfig` | `pub struct LoopConfig` | `fixed_dt`, `max_frame_dt`, `max_ticks_per_frame` (default 1/60, 0.10, 5). |
| `FrameStep` | `pub struct FrameStep` | `clamped_dt`, `ticks`, `alpha` returned by one loop advance. |
| `FixedLoop` | `pub struct FixedLoop` | `advance(raw_dt)` and `reset()`; clamps stalls and bounds catch-up. |
| `SelftestReport` | `pub struct SelftestReport` | `frames`, `total_ticks`, `max_ticks_in_one_frame`, `alpha_in_bounds`. |
| `run_synthetic_selftest` | `pub fn run_synthetic_selftest(frame_dts: &[f32], cfg: LoopConfig) -> SelftestReport` | Verify loop pacing on synthetic frame deltas without a window. |
| `parse_size` | `pub fn parse_size(s: &str) -> Result<(u32, u32), String>` | Parse `WxH` CLI sizes. |
| `parse_preset` | `pub fn parse_preset(s: &str) -> Result<QualityPreset, String>` | Parse `low|medium|high|ultra`. |
| `parse_debug_view` | `pub fn parse_debug_view(s: &str) -> Result<DebugView, String>` | Parse debug view names. |
| `parse_kv` | `pub fn parse_kv(s: &str) -> Result<(String, f32), String>` | Parse `key=value` overrides. |
| `apply_setting` | `pub fn apply_setting(key: &str, value: f32, s: &mut RenderSettings) -> bool` | Apply one override key to render settings. |

## Tests

- `nice -n 10 cargo test --release -p nocturne_app` — PNG roundtrip/mismatch/parent-dir, image statistics on
  black/grey/gradient buffers, bench warm-up discard and percentiles/tail count/JSON validity, pacing-safe
  fixed loop at 60/120 Hz and stall/negative/NaN inputs, synthetic selftest, and CLI parsers/settings.

## Feature limits

- `BenchRecorder::to_json` writes its own JSON string (no serialiser dependency); callers pass extra JSON fields
  as pre-formatted text and are responsible for their validity.
- `PacingController::finish_frame` requires a live `Renderer`; only its construction is unit-testable without a GPU.
- `FixedLoop` drops accumulated backlog when `max_ticks_per_frame` is reached (deliberate spiral protection).
- `apply_setting` covers render settings only; game-specific keys are left to the game crate.
