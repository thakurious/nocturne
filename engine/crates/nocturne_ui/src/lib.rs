//! nocturne_ui: immediate-mode 2D drawing, SDF font, text layout, and reusable widgets.
//!
//! `Draw` builds a `nocturne_render::UiDrawList` of antialiased shapes and font-atlas glyphs; `Font` is a
//! from-scratch monoline SDF typeface covering ASCII 32..126; `text` measures, aligns, wraps and clips strings;
//! `widgets` provides a rectangle layout helper, a dark-translucent `Theme`, and panel/progress-bar/list/stat
//! widgets reusable by any game.

pub mod draw;
pub mod font;
pub mod text;
pub mod widgets;

pub use draw::{clip_rect, rgba, Draw, Rgba, AA, NO_CLIP};
pub use font::Font;
pub use text::{align_x, clip_to_width, wrap, HAlign};
pub use widgets::{Anchor, Rect, Theme};
