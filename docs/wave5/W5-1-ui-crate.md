# W5-1: Extract `nocturne_ui` crate + generic immediate-mode UI widgets

Read `AGENTS.md` and `docs/WAVE5.md` first.
Workspace root `R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d` (shared workspace; strictly disjoint file ownership with sibling agents W5-2 and W5-3).

## Goal

Extract the generic 2D immediate-mode drawing, SDF bitmap font, and text layout code out of `games/kestrel/crates/kestrel_present` into a new reusable engine crate `engine/crates/nocturne_ui/`, and add clean reusable UI layout/widget helpers so any 3D game (FPS HUD, RPG inventory/dialogue, driving telemetry, debug panels) can build crisp antialiased UI directly on top of `nocturne_render::UiDrawList`.

Rewire `games/kestrel/crates/kestrel_present` to depend on `nocturne_ui` so Kestrel Range's HUD and menus remain **behaviourally and visually identical** with zero API regressions.

## Read before writing code

- `games/kestrel/crates/kestrel_present/Cargo.toml`
- `games/kestrel/crates/kestrel_present/src/lib.rs`
- `games/kestrel/crates/kestrel_present/src/draw.rs`
- `games/kestrel/crates/kestrel_present/src/font.rs`
- `games/kestrel/crates/kestrel_present/src/text.rs`
- `games/kestrel/crates/kestrel_present/src/hud.rs`
- `engine/crates/nocturne_render/src/types.rs` (check `UiDrawList`, `UiVertex`, `UiCmd`, `UiTexture`)

## Files you own

- `engine/crates/nocturne_ui/README.md` and `engine/crates/nocturne_ui/src/{lib,draw,font,text,widgets}.rs` (`engine/crates/nocturne_ui/Cargo.toml` and root `Cargo.toml` and `games/kestrel/crates/kestrel_present/Cargo.toml` are ALREADY wired — do NOT edit root `Cargo.toml` or any `Cargo.toml` unless strictly needed inside `nocturne_ui/Cargo.toml` without adding external crates!)
- `games/kestrel/crates/kestrel_present/src/{lib,hud,draw,font,text}.rs` (replace duplicated code in `draw.rs`, `font.rs`, `text.rs` with `nocturne_ui` imports or thin re-export shims; do NOT touch `fx.rs` or `menu.rs` unless needed for imports).
- Do NOT edit root `Cargo.toml`, `kestrel`, `nocturne_render`, `nocturne_gameplay`, `nocturne_terrain`, or any other crate. Do NOT run any `git commit`, `git reset`, `git checkout`, or `git stash` commands (the orchestrator commits after review).

## What to build

1. **Create `engine/crates/nocturne_ui`**:
   - Dependencies: `nocturne_core = { workspace = true }` (only if needed) and `nocturne_render = { workspace = true }`. NO dependency on any `kestrel*` crate, NO `wgpu`, NO `winit`.
   - `draw.rs`: Move `Rgba`, `rgba`, `AA`, `Draw` and all shape primitives (`clear`, `vignette`, `fill_convex`, `rect`, `rounded_rect`, `line`, `circle`, `arc`, `text`, etc.) verbatim from `kestrel_present/src/draw.rs`, making all public methods/types `pub`.
   - `font.rs`: Move `Font` and its embedded SDF atlas builder / glyph metrics verbatim from `kestrel_present/src/font.rs`. Keep `Font::new()`, `Font::atlas()` (the RGBA8 texture data expected by `Renderer::set_ui_font_atlas`), `measure(...)`, etc.
   - `text.rs`: Move `HAlign`, `align_x`, `wrap`, `clip_to_width` (and any other helpers) verbatim from `kestrel_present/src/text.rs`.
   - `widgets.rs` (NEW — reusable immediate-mode layout & widgets for any 3D game):
     - `Rect { x: f32, y: f32, w: f32, h: f32 }` with `inset(pad)`, `split_top(h)`, `split_bottom(h)`, `split_left(w)`, `split_right(w)`, `anchor_in(screen_w, screen_h, anchor, margin)` where `Anchor` covers all 9 screen anchors (`TopLeft`, `TopCenter`, `TopRight`, `CenterLeft`, `Center`, `CenterRight`, `BottomLeft`, `BottomCenter`, `BottomRight`).
     - `Theme`: clean dark-translucent panel style (background, border, title text, body text, accent, highlight, bar fill, bar track colors) with `Theme::default()`.
     - `panel(draw, font, rect, title: Option<&str>, theme) -> Rect`: draws a rounded translucent frame with subtle border and optional header bar, returning the inner content `Rect`.
     - `progress_bar(draw, rect, fraction: f32, fill: Rgba, track: Rgba, clip)`: clamps `fraction` to `[0.0, 1.0]`, draws track + filled bar cleanly without NaN or zero-width crashes.
     - `list_rows(draw, font, rect, items: &[(&str, &str)], selected: Option<usize>, row_h: f32, text_px: f32, theme)`: draws left-aligned labels + right-aligned values with a highlighted selection band, clipped to `rect`.
     - `stat_row(draw, font, rect, label: &str, value: &str, text_px: f32, theme)`: single key-value row.
   - `lib.rs`: `pub mod draw; pub mod font; pub mod text; pub mod widgets;` plus clean top-level re-exports (`pub use draw::{Draw, Rgba, rgba, AA}; pub use font::Font; pub use text::{HAlign, align_x, wrap, clip_to_width}; pub use widgets::{Anchor, Rect, Theme};`).
   - `README.md`: short crate README matching the style of other engine crate READMEs (with a checked "Public types and functions" table so `tools/check_docs.py` verifies it!).
2. **Rewire `kestrel_present`**:
   - Replace internal `draw`, `font`, `text` implementations with `nocturne_ui` imports.
   - Preserve every public item and signature of `kestrel_present` (including `Presenter`, `HudInput`, `Menu`, `Catalog`, `font_atlas()`, `hud(...)`, etc.) so `kestrel` and `nocturne_lab` compile without any changes.
   - Do NOT alter Kestrel's HUD layout, colours, or glyph coordinates.

## Acceptance criteria (all must pass)

A1. `nice -n 10 cargo test --release -p nocturne_ui` passes with at least 12 unit tests covering:
    - `Font` atlas creation (non-empty dimensions, finite glyph advances, positive `measure` for ASCII).
    - `Draw` primitives (`rect`, `rounded_rect`, `line`, `circle`, `vignette`, `text`) producing valid vertex/index buffers (all indices `< vertices.len()`, finite coordinates, non-zero triangle count).
    - `text::wrap` and `text::clip_to_width` edge cases (empty string, single long word, multi-line).
    - `widgets::Rect` splitting & all 9 `Anchor` placements stay inside screen bounds.
    - `widgets::panel`, `progress_bar` (including `fraction = -0.5, 0.0, 0.5, 1.5, NaN` — never panics, all coords finite), and `list_rows` (including empty list and out-of-bounds `selected`) produce valid non-empty draw commands.
A2. `nice -n 10 cargo test --release -p kestrel_present` passes with 0 failures (all existing tests intact).
A3. `nice -n 10 cargo build --release -p kestrel -p nocturne_lab` succeeds with 0 errors and no new warnings in files you touched.
A4. `nice -n 10 python3 -I tools/check_docs.py` exits 0 (`check_docs: ok`).
A5. Verify `nocturne_ui/Cargo.toml` has ZERO `kestrel*` dependencies and ZERO `wgpu`/`winit` dependencies.

## Finishing

Do NOT run `git commit` or `git push`. Leave your edited/created files cleanly on disk and report:
1. Exact files created/modified/removed.
2. Exact test counts and command outputs for A1–A5.
