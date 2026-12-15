# kestrel_present

Turns simulation events and snapshots into what the renderer draws: particle sprites, decals, short-lived effect
lights, beam/tracer visuals and the immediate-mode HUD with menus. Call `on_events` once per sim tick and `update`
once per render frame, then read `particles()`, `decals()`, `lights()` and build the UI with `hud()`.

## Modules

- `src/lib.rs`: `Presenter` facade, `HudInput`, `Menu`.
- `src/fx.rs`: particle/decal/light pools (`FxSim`), event-to-effect mapping, pools capped at `MAX_PARTICLES` 5000, `MAX_DECALS` 300, `MAX_LIGHTS` 32.
- `src/hud.rs`: HUD layout and state (`HudState`, `HudCtx`), crosshair, health/shield, ammo, menus, perf overlay.
- `src/menu.rs`: spawn/sandbox menu rows, labels, commands and catalog (`Catalog`, `SandboxRow`).
- `src/draw.rs`: immediate-mode 2D draw helper (`Draw`, `rgba`) producing `UiDrawList`.
- `src/font.rs`: SDF glyph atlas builder and metrics (`Font`, `GlyphMetrics`, ASCII 32..126).
- `src/text.rs`: text alignment/drawing helpers (`HAlign`).

## Entry points

| Name | Signature | When to use |
|---|---|---|
| `Presenter::new` | `pub fn new(seed: u64) -> Self` | Create the effects/HUD presenter with a deterministic seed. |
| `Presenter::on_events` | `pub fn on_events(&mut self, events: &[GameEvent], snap: &Snapshot)` | Feed one sim tick's events with that tick's snapshot. |
| `Presenter::update` | `pub fn update(&mut self, dt: f32, _camera: &Camera, snap: &Snapshot)` | Advance particles/decals once per render frame. |
| `Presenter::particles` | `pub fn particles(&self) -> &[ParticleSprite]` | Get this frame's particle sprites for `RenderFrame::particles`. |
| `Presenter::decals` | `pub fn decals(&self) -> &[Decal]` | Get this frame's decals for `RenderFrame::decals`. |
| `Presenter::lights` | `pub fn lights(&self, out: &mut Vec<Light>)` | Append effect lights (kilocandela) for `RenderFrame::lights`. |
| `Presenter::hud` | `pub fn hud(&mut self, snap: &Snapshot, input: &HudInput, out: &mut UiDrawList)` | Build HUD and menu geometry into `out` (cleared first). |
| `Presenter::font_atlas` | `pub fn font_atlas(&self) -> (u32, u32, &[u8])` | Read the SDF glyph atlas once and pass it to `Renderer::set_ui_font_atlas`. |
| `Presenter::set_prop_catalog` | `pub fn set_prop_catalog(&mut self, names: Vec<String>)` | Supply real prop names for the Fabricator spawn menu. |
| `Presenter::menu_rows` | `pub fn menu_rows(&self, menu: Menu, _snap: &Snapshot) -> usize` | Number of selectable rows in the open menu. |
| `HudInput` | `pub struct HudInput<'a>` | Per-frame HUD inputs: screen size, time, perf stats, flags, open menu and cursor. |
| `Menu` | `pub enum Menu` | Which overlay panel is open: `None`, `Spawn`, or `Sandbox`. |

## Tests

- `nice -n 10 cargo test --release -p kestrel_present` — measured 23 passed, 0 failed, about 2.6 s wall time
  (tests cover every `GameEvent`, pool caps, determinism, menu consistency and font atlas coverage).
- Costs from `docs/guide-notes/wave3-effects-hud.md`: one explosion at 8 m 0.3 to 0.8 ms GPU; scripted firefight
  transparent pass 0.19 ms GPU mean; stress 40 simultaneous explosions 1.6 to 2.5 ms (over the 0.7 ms budget);
  40 large scorch decals 0.7 ms after back-face culling.

## Feature limits

- HUD font covers ASCII 32..126 only; no unicode, rich text or layout engine.
- Pools are fixed-size and drop/recycle oldest items under pressure; not an arbitrary particle authoring system.
- Effect recipes cover the current `GameEvent` set; new event variants need matching arms in `fx.rs`.
- Menus are rendered here, but input dispatch/cursor ownership lives in the game shell (`kestrel/src/menu.rs`).
- `font_atlas()` must be uploaded once at startup: without `Renderer::set_ui_font_atlas`, HUD text draws blank glyphs.

## Game-specific vs general

- Game-specific: event-to-effect recipes, weapon/machine visuals, HUD layout, menus, prop catalog and colours.
- General enough to move into the engine: particle/decal/light pools and their build/update API, the immediate-mode
  UI draw list builder, and the SDF font atlas + text renderer.
