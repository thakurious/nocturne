# nocturne_ui

Generic immediate-mode 2D UI for any Nocturne game: antialiased shape primitives and text drawn into a
`nocturne_render::UiDrawList`, a from-scratch SDF bitmap font covering ASCII 32..126, text measurement/alignment/
wrapping/clipping helpers, and reusable layout and widgets (panels, progress bars, key/value lists, stat rows).
No windowing, GPU or game-specific code lives here.

## Modules

- `src/draw.rs`: `Draw`, `Rgba`/`rgba`, `AA`, `NO_CLIP`, `clip_rect` and primitives (`clear`, `vignette`,
  `fill_convex`, `rect`, `rounded_rect`, `rounded_rect_outline`, `line`, `polyline`, `circle`, `arc_pie`,
  `arc_stroke`, `text`) emitting `UiVertex`/index/`UiCmd` buffers for `UiDrawList`.
- `src/font.rs`: code-drawn technical sans typeface (`Font`, `GlyphMetrics`, `build_atlas`, `FIRST_CHAR`,
  `LAST_CHAR`); rasterises monoline strokes into a signed-distance atlas (R8 coverage) for
  `Renderer::set_ui_font_atlas`, with proportional tabular-digit advances and kerning. `Font::new()` /
  `Font::atlas()` return the atlas as `(width, height, bytes)` and `Font::measure(...)` measures strings.
- `src/text.rs`: `HAlign`, `align_x`, `wrap`, `clip_to_width` built on `Font::measure`.
- `src/widgets.rs`: `Rect` layout (`inset`, `split_top`/`split_bottom`/`split_left`/`split_right`, `anchor_in` with
  all nine `Anchor` placements), `Theme` default dark-translucent palette, and `panel`, `progress_bar`, `list_rows`,
  `stat_row`.
- `src/lib.rs`: module declarations and top-level re-exports.

## Public types and functions

| Name | Signature | When to use |
|---|---|---|
| `Draw` | `pub struct Draw { pub list: UiDrawList }` | Immediate-mode 2D drawing into a `UiDrawList` (clear each frame, read `draw.list`). |
| `Rgba` | `pub type Rgba = [u8; 4]` | sRGB-encoded RGBA colour bytes on `UiVertex`. |
| `AA` | `pub const AA: f32` | Default 1-pixel antialias feather used by shape primitives. |
| `NO_CLIP` | `pub const NO_CLIP: [u32; 4]` | Unclipped scissor rectangle for UI commands. |
| `clip_rect` | `pub fn clip_rect(x: f32, y: f32, w: f32, h: f32) -> [u32; 4]` | Build a scissor rectangle from pixel bounds. |
| `Font` | `pub struct Font` | SDF glyph atlas and metrics returned by `build_atlas`; read `atlas_w`, `atlas_h`, `atlas` for upload. |
| `GlyphMetrics` | `pub struct GlyphMetrics` | Per-glyph advance, atlas rectangle and bearings in em. |
| `build_atlas` | `pub fn build_atlas() -> Font` | Build the ASCII 32..126 SDF atlas once at startup. |
| `FIRST_CHAR` | `pub const FIRST_CHAR: u32` | First covered codepoint (space, 32). |
| `LAST_CHAR` | `pub const LAST_CHAR: u32` | Last covered codepoint (tilde, 126). |
| `HAlign` | `pub enum HAlign` | Horizontal alignment for `align_x` (`Left`, `Center`, `Right`). |
| `align_x` | `pub fn align_x(font: &Font, text: &str, size_px: f32, x: f32, w: f32, align: HAlign) -> f32` | Left edge x so text is aligned inside `[x, x+w]`. |
| `wrap` | `pub fn wrap(font: &Font, text: &str, size_px: f32, max_w: f32) -> Vec<String>` | Greedy word wrap to a pixel width; keeps `\n` paragraph breaks. |
| `clip_to_width` | `pub fn clip_to_width(font: &Font, text: &str, size_px: f32, max_w: f32) -> String` | Truncate text to `max_w` pixels, appending `..` when cut. |
| `Anchor` | `pub enum Anchor` | One of nine screen anchors (top/center/bottom x left/center/right). |
| `Rect` | `pub struct Rect { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }` | Pixel layout rect with `inset`, splitting and `anchor_in`. |
| `Theme` | `pub struct Theme` | Dark-translucent panel/list/bar colour palette; `Theme::default()`. |
| `panel` | `pub fn panel(draw: &mut Draw, font: &Font, rect: Rect, title: Option<&str>, theme: &Theme) -> Rect` | Draw a rounded translucent frame with optional header, returning the inner content rect. |
| `progress_bar` | `pub fn progress_bar(draw: &mut Draw, rect: Rect, fraction: f32, fill: Rgba, track: Rgba, clip: [u32; 4])` | Clamped rounded track + fill bar; NaN draws an empty bar. |
| `list_rows` | `pub fn list_rows(draw: &mut Draw, font: &Font, rect: Rect, items: &[(&str, &str)], selected: Option<usize>, row_h: f32, text_px: f32, theme: &Theme)` | Left labels + right values with a highlighted selection band, clipped to `rect`. |
| `stat_row` | `pub fn stat_row(draw: &mut Draw, font: &Font, rect: Rect, label: &str, value: &str, text_px: f32, theme: &Theme)` | Single left-label / right-value row. |

## Tests

- `nice -n 10 cargo test --release -p nocturne_ui` — measured 24 passed, 0 failed, about 0.05 s wall time
  (covers font atlas creation and ASCII metrics, every draw primitive's vertex/index validity, text
  wrap/clip/align edge cases, all nine anchors and rect splits, and panel/progress-bar/list/stat-row output
  including NaN/bounds edge cases).

## Feature limits

- Font covers ASCII 32..126 only; no unicode, rich text, glyph shaping or layout engine.
- UI is immediate mode with no input routing, focus, scrolling or retained widget state; the game shell owns input
  dispatch and passes selection/cursor values in.
- Shapes emit scissor-clipped geometry but do not perform CPU-side clipping; the renderer applies the clip rect.
