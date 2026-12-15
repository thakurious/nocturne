# nocturne_platform

Reusable platform primitives for any game built on the Nocturne engine: cross-platform surface configuration, a
generic rebindable action-input accumulator with sub-tick tap preservation, and asset-root path resolution.

Depends only on engine crates (`nocturne_core`, `glam`, `wgpu`, `winit`) — no `kestrel*` or game code.

## Modules

- `engine/crates/nocturne_platform/src/surface.rs`: `pick_surface_format`, `pick_present_mode`, `configure_surface`, `set_cursor_grab`, `toggle_fullscreen` — sRGB format selection, vsync-aware present mode, safe frame-latency configuration, cursor grab with `Locked` -> `Confined` fallback, and borderless fullscreen toggle.
- `engine/crates/nocturne_platform/src/input.rs`: `ActionId`, `InputBinding`, `InputMap`, `LookSettings`, `ActionFrame`, `ActionInput` — generic key/mouse to action bindings (64 actions in `u64` masks), configurable 4-way movement axis (default WASD + arrows), diagonal normalization, sub-tick tap preservation, mouse look in radians and wheel accumulation.
- `engine/crates/nocturne_platform/src/paths.rs`: `resolve_dir`, `exe_relative` — environment-override-first directory probing and paths relative to the executable's directory.

## Public types and functions

| Name | Signature | When to use |
|---|---|---|
| `pick_surface_format` | `pub fn pick_surface_format(caps: &wgpu::SurfaceCapabilities) -> wgpu::TextureFormat` | Choose an sRGB surface format with a safe non-panicking fallback. |
| `pick_present_mode` | `pub fn pick_present_mode(caps: &wgpu::SurfaceCapabilities, vsync: bool) -> wgpu::PresentMode` | Pick `Fifo` for vsync, else `Immediate` -> `Mailbox` -> `Fifo`. |
| `configure_surface` | `pub fn configure_surface(device: &wgpu::Device, adapter: &wgpu::Adapter, surface: &wgpu::Surface, width: u32, height: u32, vsync: bool, max_frame_latency: u32) -> Result<wgpu::SurfaceConfiguration, String>` | Build and apply a surface configuration in one call. |
| `set_cursor_grab` | `pub fn set_cursor_grab(window: &winit::window::Window, grab: bool) -> bool` | Grab with `Locked` then `Confined` fallback, or release and show the cursor. |
| `toggle_fullscreen` | `pub fn toggle_fullscreen(window: &winit::window::Window)` | Toggle borderless fullscreen (F11). |
| `ActionId` | `pub struct ActionId(pub u16);` | Stable action identifier; ids 0..64 fit the frame masks. |
| `InputBinding` | `pub enum InputBinding { Key(KeyCode), Mouse(MouseButton) }` | A physical input that can trigger an action or movement direction. |
| `InputMap` | `pub struct InputMap` | Binding table plus configurable forward/backward/left/right movement bindings; `wasd_and_arrows()` default. |
| `LookSettings` | `pub struct LookSettings` | `sensitivity`, `invert_y`, `rad_per_count` (default 0.0022). |
| `ActionFrame` | `pub struct ActionFrame` | Per-tick `move_axis`, `look_delta`, `wheel`, `held_mask`, `pressed_mask` plus `is_held` / `was_pressed`. |
| `ActionInput` | `pub struct ActionInput` | Accumulate raw events (`on_key`, `on_mouse_button`, `on_mouse_motion`, `on_wheel`, `clear_all`) and `take_tick()`. |
| `resolve_dir` | `pub fn resolve_dir(env_var: &str, candidates: &[&Path]) -> Option<PathBuf>` | Find an asset/config directory: env override first, then first existing candidate. |
| `exe_relative` | `pub fn exe_relative(rel: &str) -> Option<PathBuf>` | Resolve a path relative to the running executable's directory. |

## Tests

- `nice -n 10 cargo test --release -p nocturne_platform` — surface format/present-mode picks, sub-tick taps, diagonal
  normalization, rebinding, multiple bindings, look sensitivity/inversion, `pending_look` vs `last_tick_look`,
  `clear_all`, wheel consumption and `resolve_dir` override/fallback order.

## Limits

- Masks cover 64 actions (`ActionId(0..64)`); higher ids are ignored rather than panicking.
- `ActionInput` only accumulates events: window creation, event-loop policy and deadzones are the caller's job.
- `exe_relative` does not check that the joined path exists.
