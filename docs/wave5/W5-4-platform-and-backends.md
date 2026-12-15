# W5-4: Extract `nocturne_platform` crate + Cross-Platform `wgpu::Backends::PRIMARY`

Read `AGENTS.md` (NOTE rule #1: hard two-part engine vs. game separation!) and `docs/WAVE5.md` first.
Workspace root `R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d` (shared workspace; sibling agents W5-5 and W5-6 are running concurrently on disjoint files — do NOT touch files outside your ownership!).

## Goal

1. Build the reusable engine crate `engine/crates/nocturne_platform/` extracting window/surface setup, generic rebindable action input accumulation (with sub-tick tap preservation), and asset-root path resolution out of `games/kestrel/crates/kestrel`.
2. Upgrade `engine/crates/nocturne_render/src/gpu.rs` to support **Linux (Vulkan), Windows (DX12/Vulkan), and macOS (Metal)** via `wgpu::Backends::PRIMARY` (per owner's D8 decision) with an explicit `GpuCapabilities` struct reporting optional hardware features (`timestamps`, `bc_textures`, `multi_draw_indirect`, `shader_f16`, `backend`) so Metal/DX12 fallbacks are clean and queryable.
3. Rewire `games/kestrel/crates/kestrel/src/{app.rs,input.rs}` to use `nocturne_platform` while keeping all existing `kestrel` tests passing unchanged.

## Read before writing code

- `engine/crates/nocturne_render/src/gpu.rs` and `engine/crates/nocturne_render/src/lib.rs`
- `games/kestrel/crates/kestrel/src/app.rs` (surface config, present mode, format picker, cursor grab)
- `games/kestrel/crates/kestrel/src/input.rs` (sub-tick tap-preserving input accumulator)
- `games/kestrel/crates/kestrel/src/assets.rs` (asset root resolution pattern — read-only!)

## Files you own

- `engine/crates/nocturne_platform/README.md` (NEW) and `engine/crates/nocturne_platform/src/{lib,surface,input,paths}.rs`
- `engine/crates/nocturne_render/src/gpu.rs` and `engine/crates/nocturne_render/src/lib.rs` (export `GpuCapabilities` if added; do NOT edit `resources.rs`, `renderer.rs`, `passes/`, or `shaders/`)
- `games/kestrel/crates/kestrel/src/app.rs` and `games/kestrel/crates/kestrel/src/input.rs`
- Do NOT edit ANY `Cargo.toml` (`nocturne_platform` is already scaffolded & wired into `kestrel/Cargo.toml`!), `docs/ENGINE_GUIDE.md`, `tools/lab/`, `nocturne_procgen`, `nocturne_app`, or `kestrel_content`. Do NOT run `git commit/reset/checkout/stash`.

## What to build

1. **`engine/crates/nocturne_platform/src/surface.rs`**:
   - `pick_surface_format(caps: &wgpu::SurfaceCapabilities) -> wgpu::TextureFormat` (prefers sRGB surface format).
   - `pick_present_mode(caps: &wgpu::SurfaceCapabilities, vsync: bool) -> wgpu::PresentMode` (`Fifo` if vsync, else `Immediate` -> `Mailbox` -> `Fifo`).
   - `configure_surface(device: &wgpu::Device, adapter: &wgpu::Adapter, surface: &wgpu::Surface, width: u32, height: u32, vsync: bool, max_frame_latency: u32) -> Result<wgpu::SurfaceConfiguration, String>`.
   - `set_cursor_grab(window: &winit::window::Window, grab: bool) -> bool` (tries `Locked` then `Confined`, sets cursor visibility cleanly).
   - `toggle_fullscreen(window: &winit::window::Window)` helper.
2. **`engine/crates/nocturne_platform/src/input.rs`** (100% generic — works for FPS, RPG, driving, strategy!):
   - `pub struct ActionId(pub u16);` (Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord).
   - `pub enum InputBinding { Key(KeyCode), Mouse(MouseButton) }`
   - `pub struct InputMap`: binds `InputBinding` -> `ActionId`, plus configurable 4-way movement axis bindings (`forward`, `backward`, `left`, `right`, with `InputMap::wasd_and_arrows()` default!).
   - `pub struct LookSettings { pub sensitivity: f32, pub invert_y: bool, pub rad_per_count: f32 }` (`Default`: `sensitivity = 1.0`, `invert_y = false`, `rad_per_count = 0.0022`).
   - `pub struct ActionFrame`: output of one `take_tick()` call:
     - `move_axis: Vec2` (normalized when length > 1.0)
     - `look_delta: Vec2` (radians, `(dyaw, dpitch)`)
     - `wheel: f32`
     - `held_mask: u64` / `pressed_mask: u64` (plus helper methods `is_held(ActionId) -> bool`, `was_pressed(ActionId) -> bool`, supporting up to 64 actions cleanly!)
   - `pub struct ActionInput`: accumulates `on_key(KeyCode, bool)`, `on_mouse_button(MouseButton, bool)`, `on_mouse_motion(dx: f64, dy: f64)`, `on_wheel(delta: f32)`, `clear_all()` (for focus loss!), `pending_look() -> Vec2`, `last_tick_look() -> Vec2`, `take_tick() -> ActionFrame`. Preserves sub-tick taps (key down AND up between two ticks still reports held + pressed for that tick!).
3. **`engine/crates/nocturne_platform/src/paths.rs`**:
   - `resolve_dir(env_var: &str, candidates: &[&Path]) -> Option<PathBuf>`: checks `env_var` first, then each candidate path, returning the first existing directory.
   - `exe_relative(rel: &str) -> Option<PathBuf>`: resolves relative to `std::env::current_exe()`.
4. **Cross-platform `engine/crates/nocturne_render/src/gpu.rs`**:
   - Switch `desc.backends = wgpu::Backends::PRIMARY;` (Vulkan on Linux, DX12/Vulkan on Windows, Metal on macOS; still avoids probing broken OpenGL drivers! Allow `NOCTURNE_BACKEND=vulkan|dx12|metal|primary` override if set).
   - Add `#[derive(Clone, Copy, Debug)] pub struct GpuCapabilities { pub backend: wgpu::Backend, pub timestamps: bool, pub bc_textures: bool, pub multi_draw_indirect: bool, pub shader_f16: bool }` on `Gpu` (`pub caps: GpuCapabilities`), keeping existing `gpu.timestamps` and `gpu.bc_textures` fields intact so ZERO callers break!
   - Request optional `MULTI_DRAW_INDIRECT` / `SHADER_F16` only when supported by the adapter (never failing device creation on Metal/older GPUs!).
5. **Rewire `games/kestrel/crates/kestrel/src/{app.rs,input.rs}`**:
   - `kestrel/src/app.rs` calls `nocturne_platform::surface::{configure_surface, pick_present_mode, set_cursor_grab}`.
   - `kestrel/src/input.rs` builds its Kestrel FPS bindings on top of `nocturne_platform::input::{ActionInput, InputMap, ActionId, LookSettings}` while preserving Kestrel's `InputAccum`, `InputSettings`, and `PlayerInput` contract & tests!
6. **`engine/crates/nocturne_platform/README.md`**: concise crate README with checked "Public types and functions" table so `tools/check_docs.py` passes.

## Acceptance criteria (all must pass)

A1. `nice -n 10 cargo test --release -p nocturne_platform` passes with at least 12 unit tests covering:
    - `ActionInput` sub-tick tap preservation (down + up before `take_tick` still registers held & pressed once, then clears next tick).
    - Diagonal movement normalization (`length <= 1.0001`).
    - Rebinding an `ActionId` to a different key or mouse button.
    - `LookSettings` sensitivity & `invert_y`, `pending_look` vs `last_tick_look`, `clear_all` on focus loss.
    - `resolve_dir` env override and fallback order.
A2. `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo test --release -p nocturne_render` passes with 0 failures (verifying `Backends::PRIMARY` & `GpuCapabilities` work cleanly on this Intel Arc 140V adapter!).
A3. `nice -n 10 cargo test --release -p kestrel` passes with 0 failures (note: if sibling W5-6 is mid-editing `kestrel` files outside your ownership, wait a few seconds and retry without touching them!).
A4. `nice -n 10 python3 -I tools/check_docs.py` exits 0 (or verify `nocturne_platform/README.md` passes cleanly).
A5. Verify `engine/crates/nocturne_platform/Cargo.toml` has ZERO `kestrel*` dependencies.

## Finishing

Do NOT run `git commit` or `git push`. Report exact files changed, test counts, and A1–A5 results.
