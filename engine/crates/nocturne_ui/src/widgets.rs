//! Reusable immediate-mode layout and widgets built on `Draw`, `Font` and `text`: a rectangle layout helper with
//! splitting and screen anchoring, a dark-translucent `Theme`, and panel/progress-bar/list/stat-row widgets.
//! Everything draws into the caller's `UiDrawList` and clamps or sanitises bad input instead of panicking.

use crate::draw::{clip_rect, rgba, Draw, Rgba};
use crate::font::Font;
use crate::text::{align_x, clip_to_width, HAlign};

/// One of the nine screen anchor points used by `Rect::anchor_in`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    TopLeft,
    TopCenter,
    TopRight,
    CenterLeft,
    Center,
    CenterRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

/// Axis-aligned rectangle in output pixels, origin top-left, +Y down.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

fn clean_rect(rect: Rect) -> Rect {
    Rect {
        x: if rect.x.is_finite() { rect.x } else { 0.0 },
        y: if rect.y.is_finite() { rect.y } else { 0.0 },
        w: if rect.w.is_finite() { rect.w.max(0.0) } else { 0.0 },
        h: if rect.h.is_finite() { rect.h.max(0.0) } else { 0.0 },
    }
}

fn finite_non_negative(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.max(0.0)
    } else {
        fallback
    }
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// Shrink on all sides by `pad`, never inverting: padding is clamped to half the width/height.
    pub fn inset(self, pad: f32) -> Self {
        let r = clean_rect(self);
        let pad = finite_non_negative(pad, 0.0);
        let px = pad.min(r.w * 0.5);
        let py = pad.min(r.h * 0.5);
        Rect { x: r.x + px, y: r.y + py, w: r.w - px * 2.0, h: r.h - py * 2.0 }
    }

    /// Remove a strip of height `h` from the top of this rect and return it.
    pub fn split_top(&mut self, h: f32) -> Rect {
        *self = clean_rect(*self);
        let take = finite_non_negative(h, 0.0).min(self.h);
        let strip = Rect { x: self.x, y: self.y, w: self.w, h: take };
        self.y += take;
        self.h -= take;
        strip
    }

    /// Remove a strip of height `h` from the bottom of this rect and return it.
    pub fn split_bottom(&mut self, h: f32) -> Rect {
        *self = clean_rect(*self);
        let take = finite_non_negative(h, 0.0).min(self.h);
        let strip = Rect { x: self.x, y: self.y + self.h - take, w: self.w, h: take };
        self.h -= take;
        strip
    }

    /// Remove a strip of width `w` from the left of this rect and return it.
    pub fn split_left(&mut self, w: f32) -> Rect {
        *self = clean_rect(*self);
        let take = finite_non_negative(w, 0.0).min(self.w);
        let strip = Rect { x: self.x, y: self.y, w: take, h: self.h };
        self.x += take;
        self.w -= take;
        strip
    }

    /// Remove a strip of width `w` from the right of this rect and return it.
    pub fn split_right(&mut self, w: f32) -> Rect {
        *self = clean_rect(*self);
        let take = finite_non_negative(w, 0.0).min(self.w);
        let strip = Rect { x: self.x + self.w - take, y: self.y, w: take, h: self.h };
        self.w -= take;
        strip
    }

    /// Place this rect inside a `screen_w` x `screen_h` screen at `anchor`, keeping `margin` pixels from the
    /// screen edges. Oversized rects are shrunk to fit and the result is always clamped inside the screen.
    pub fn anchor_in(self, screen_w: f32, screen_h: f32, anchor: Anchor, margin: f32) -> Rect {
        let r = clean_rect(self);
        let sw = finite_non_negative(screen_w, 0.0);
        let sh = finite_non_negative(screen_h, 0.0);
        let m = finite_non_negative(margin, 0.0);
        let w = r.w.min((sw - m * 2.0).max(0.0)).min(sw);
        let h = r.h.min((sh - m * 2.0).max(0.0)).min(sh);
        let raw_x = match anchor {
            Anchor::TopLeft | Anchor::CenterLeft | Anchor::BottomLeft => m,
            Anchor::TopCenter | Anchor::Center | Anchor::BottomCenter => (sw - w) * 0.5,
            Anchor::TopRight | Anchor::CenterRight | Anchor::BottomRight => sw - w - m,
        };
        let raw_y = match anchor {
            Anchor::TopLeft | Anchor::TopCenter | Anchor::TopRight => m,
            Anchor::CenterLeft | Anchor::Center | Anchor::CenterRight => (sh - h) * 0.5,
            Anchor::BottomLeft | Anchor::BottomCenter | Anchor::BottomRight => sh - h - m,
        };
        Rect {
            x: raw_x.clamp(0.0, (sw - w).max(0.0)),
            y: raw_y.clamp(0.0, (sh - h).max(0.0)),
            w,
            h,
        }
    }
}

/// Dark-translucent UI palette. Override fields for a different look; `Theme::default` matches Kestrel Range's
/// quiet HUD palette.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub background: Rgba,
    pub border: Rgba,
    pub title_text: Rgba,
    pub body_text: Rgba,
    pub accent: Rgba,
    pub highlight: Rgba,
    pub bar_fill: Rgba,
    pub bar_track: Rgba,
    pub radius: f32,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            background: rgba(8, 12, 16, 170),
            border: rgba(160, 190, 200, 70),
            title_text: rgba(150, 205, 215, 230),
            body_text: rgba(225, 232, 236, 215),
            accent: rgba(150, 205, 215, 225),
            highlight: rgba(150, 205, 215, 55),
            bar_fill: rgba(150, 205, 215, 210),
            bar_track: rgba(60, 60, 60, 120),
            radius: 4.0,
        }
    }
}

/// Draw a rounded translucent panel with a subtle border and an optional header bar. Returns the inner content
/// rect (after padding and after removing the header strip if a title was given).
pub fn panel(draw: &mut Draw, font: &Font, rect: Rect, title: Option<&str>, theme: &Theme) -> Rect {
    let r = clean_rect(rect);
    if r.w <= 0.0 || r.h <= 0.0 {
        return r;
    }
    let clip = clip_rect(r.x, r.y, r.w, r.h);
    let radius = finite_non_negative(theme.radius, 0.0).min(r.w * 0.5).min(r.h * 0.5);
    draw.rounded_rect(r.x, r.y, r.w, r.h, radius, theme.background, clip);
    draw.rounded_rect_outline(r.x, r.y, r.w, r.h, radius, 1.0, theme.border, clip);
    let mut inner = r.inset(8.0);
    if let Some(title) = title {
        let header_h = 24.0_f32.min(inner.h);
        let header = inner.split_top(header_h);
        let pad = 4.0_f32.min(header.w * 0.25);
        let max_w = (header.w - pad * 2.0).max(0.0);
        if max_w > 0.0 && !title.is_empty() {
            let text = clip_to_width(font, title, 14.0, max_w);
            let base_y = header.y + header.h * 0.5 + 14.0 * 0.35;
            draw.text(font, &text, (header.x + pad, base_y), 14.0, theme.title_text, clip);
        }
        if inner.h > 0.0 {
            let sep_y = inner.y;
            draw.line((r.x + 6.0, sep_y), (r.x + r.w - 6.0, sep_y), 1.0, theme.border, clip);
        }
    }
    inner
}

/// Draw a rounded progress-bar track and its filled portion. `fraction` is clamped to `[0, 1]` (NaN draws an
/// empty bar). Degenerate rects draw nothing.
pub fn progress_bar(draw: &mut Draw, rect: Rect, fraction: f32, fill: Rgba, track: Rgba, clip: [u32; 4]) {
    let r = clean_rect(rect);
    if r.w <= 0.0 || r.h <= 0.0 {
        return;
    }
    let frac = if fraction.is_nan() { 0.0 } else { fraction.clamp(0.0, 1.0) };
    let radius = (r.h * 0.5).min(r.w * 0.5).max(0.0);
    draw.rounded_rect(r.x, r.y, r.w, r.h, radius, track, clip);
    let fill_w = r.w * frac;
    if fill_w > 0.0 {
        let fill_radius = (fill_w * 0.5).min(r.h * 0.5).max(0.0);
        draw.rounded_rect(r.x, r.y, fill_w, r.h, fill_radius, fill, clip);
    }
}

/// Draw a key/value list with a highlighted selection band, clipped to `rect`. `selected` is a row index; an
/// out-of-range index simply highlights nothing. Empty lists still draw their background panel.
pub fn list_rows(
    draw: &mut Draw,
    font: &Font,
    rect: Rect,
    items: &[(&str, &str)],
    selected: Option<usize>,
    row_h: f32,
    text_px: f32,
    theme: &Theme,
) {
    let r = clean_rect(rect);
    if r.w <= 0.0 || r.h <= 0.0 {
        return;
    }
    let clip = clip_rect(r.x, r.y, r.w, r.h);
    let radius = finite_non_negative(theme.radius, 0.0).min(r.w * 0.5).min(r.h * 0.5);
    draw.rounded_rect(r.x, r.y, r.w, r.h, radius, theme.background, clip);
    let row_h = finite_non_negative(row_h, 0.0);
    if row_h <= 0.0 {
        return;
    }
    let text_px = if text_px.is_finite() && text_px > 0.0 {
        text_px
    } else {
        12.0
    };
    let pad = 6.0_f32.min(r.w * 0.25);
    for (i, (label, value)) in items.iter().enumerate() {
        let ry = r.y + i as f32 * row_h;
        if ry >= r.y + r.h {
            break;
        }
        let visible_h = row_h.min(r.y + r.h - ry);
        if visible_h <= 0.0 {
            break;
        }
        let is_selected = selected == Some(i);
        if is_selected {
            let band_x = r.x + 2.0_f32.min(r.w * 0.25);
            let band_w = (r.w - band_x + r.x).max(0.0);
            draw.rect(band_x, ry, band_w, visible_h, theme.highlight, clip);
            let cy = ry + visible_h * 0.5;
            draw.line((band_x + 3.0, cy), (band_x + 9.0, cy), 2.0, theme.accent, clip);
        }
        let baseline_y = ry + (visible_h * 0.5 + text_px * 0.35).min(visible_h);
        let text_w = (r.w - pad * 2.0).max(0.0);
        let value_str = clip_to_width(font, value, text_px, text_w);
        let value_w = if value.is_empty() { 0.0 } else { font.measure(&value_str, text_px) };
        let gap = if value.is_empty() { 0.0 } else { 8.0 };
        let label_max = (text_w - value_w - gap).max(0.0);
        let indent = if is_selected { 8.0 } else { 0.0 };
        if label_max > indent {
            let label_str = clip_to_width(font, label, text_px, label_max - indent);
            draw.text(font, &label_str, (r.x + pad + indent, baseline_y), text_px, theme.body_text, clip);
        }
        if !value.is_empty() && text_w > 0.0 {
            let vx = align_x(font, &value_str, text_px, r.x + pad, text_w, HAlign::Right);
            draw.text(font, &value_str, (vx, baseline_y), text_px, theme.accent, clip);
        }
    }
}

/// Draw a single left-aligned label and right-aligned value inside `rect`.
pub fn stat_row(draw: &mut Draw, font: &Font, rect: Rect, label: &str, value: &str, text_px: f32, theme: &Theme) {
    let r = clean_rect(rect);
    if r.w <= 0.0 || r.h <= 0.0 {
        return;
    }
    let text_px = if text_px.is_finite() && text_px > 0.0 {
        text_px
    } else {
        12.0
    };
    let clip = clip_rect(r.x, r.y, r.w, r.h);
    let baseline = r.y + r.h * 0.5 + text_px * 0.35;
    let value_str = clip_to_width(font, value, text_px, r.w);
    let value_w = if value.is_empty() { 0.0 } else { font.measure(&value_str, text_px) };
    let gap = if value.is_empty() { 0.0 } else { 8.0 };
    let label_max = (r.w - value_w - gap).max(0.0);
    if label_max > 0.0 {
        let label_str = clip_to_width(font, label, text_px, label_max);
        draw.text(font, &label_str, (r.x, baseline), text_px, theme.body_text, clip);
    }
    if !value.is_empty() {
        let vx = align_x(font, &value_str, text_px, r.x, r.w, HAlign::Right);
        draw.text(font, &value_str, (vx, baseline), text_px, theme.accent, clip);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::NO_CLIP;
    use crate::font::build_atlas;

    fn assert_valid(d: &Draw) {
        let list = &d.list;
        assert!(!list.commands.is_empty(), "expected draw commands");
        assert!(!list.vertices.is_empty(), "expected vertices");
        assert!(!list.indices.is_empty(), "expected indices");
        assert_eq!(list.indices.len() % 3, 0);
        for v in &list.vertices {
            assert!(v.pos[0].is_finite() && v.pos[1].is_finite(), "non-finite vertex {:?}", v.pos);
            assert!(v.uv[0].is_finite() && v.uv[1].is_finite(), "non-finite uv {:?}", v.uv);
        }
        for &i in &list.indices {
            assert!((i as usize) < list.vertices.len(), "index {i} out of bounds");
        }
        let mut total = 0u32;
        for c in &list.commands {
            assert!(c.index_count > 0);
            assert_eq!(c.index_count % 3, 0);
            assert!((c.index_start + c.index_count) as usize <= list.indices.len());
            total += c.index_count;
        }
        assert_eq!(total as usize, list.indices.len());
    }

    #[test]
    fn rect_inset_and_splits_partition_the_rect() {
        let r = Rect::new(10.0, 20.0, 100.0, 80.0);
        let inner = r.inset(5.0);
        assert_eq!(inner, Rect::new(15.0, 25.0, 90.0, 70.0));
        // Insetting by more than half the size collapses to zero without inverting.
        let collapsed = r.inset(500.0);
        assert_eq!(collapsed, Rect::new(60.0, 60.0, 0.0, 0.0));

        let mut m = r;
        let top = m.split_top(10.0);
        assert_eq!(top, Rect::new(10.0, 20.0, 100.0, 10.0));
        let bottom = m.split_bottom(20.0);
        assert_eq!(bottom, Rect::new(10.0, 80.0, 100.0, 20.0));
        let left = m.split_left(30.0);
        assert_eq!(left, Rect::new(10.0, 30.0, 30.0, 50.0));
        let right = m.split_right(15.0);
        assert_eq!(right, Rect::new(95.0, 30.0, 15.0, 50.0));
        assert_eq!(m, Rect::new(40.0, 30.0, 55.0, 50.0));
    }

    #[test]
    fn all_nine_anchors_stay_inside_screen_and_at_expected_corners() {
        let anchors = [
            Anchor::TopLeft,
            Anchor::TopCenter,
            Anchor::TopRight,
            Anchor::CenterLeft,
            Anchor::Center,
            Anchor::CenterRight,
            Anchor::BottomLeft,
            Anchor::BottomCenter,
            Anchor::BottomRight,
        ];
        let (sw, sh, margin) = (640.0, 480.0, 10.0);
        let r = Rect::new(0.0, 0.0, 100.0, 50.0);
        for a in anchors {
            let p = r.anchor_in(sw, sh, a, margin);
            assert!(p.x >= 0.0 && p.y >= 0.0, "{a:?} left/top out of bounds: {p:?}");
            assert!(p.x + p.w <= sw + 1e-3 && p.y + p.h <= sh + 1e-3, "{a:?} right/bottom out of bounds: {p:?}");
            assert!((p.w - 100.0).abs() < 1e-4 && (p.h - 50.0).abs() < 1e-4);
        }
        assert_eq!(r.anchor_in(sw, sh, Anchor::TopLeft, margin), Rect::new(10.0, 10.0, 100.0, 50.0));
        assert_eq!(r.anchor_in(sw, sh, Anchor::BottomRight, margin), Rect::new(530.0, 420.0, 100.0, 50.0));
        assert_eq!(r.anchor_in(sw, sh, Anchor::Center, margin), Rect::new(270.0, 215.0, 100.0, 50.0));
        // Oversized rects are shrunk and stay inside the screen.
        let big = Rect::new(0.0, 0.0, 2000.0, 2000.0).anchor_in(sw, sh, Anchor::Center, margin);
        assert!(big.x >= 0.0 && big.y >= 0.0 && big.x + big.w <= sw && big.y + big.h <= sh);
    }

    #[test]
    fn panel_draws_valid_frame_and_returns_inner_rect() {
        let font = build_atlas();
        let theme = Theme::default();
        let outer = Rect::new(20.0, 30.0, 320.0, 200.0);
        let mut d = Draw::default();
        let inner = panel(&mut d, &font, outer, Some("INVENTORY"), &theme);
        assert_valid(&d);
        assert!(inner.x >= outer.x && inner.y >= outer.y);
        assert!(inner.x + inner.w <= outer.x + outer.w + 1e-3);
        assert!(inner.y + inner.h <= outer.y + outer.h + 1e-3);
        // The header strip is removed from the returned content rect.
        assert!(inner.y > outer.y + 8.0);

        let mut d2 = Draw::default();
        let plain = panel(&mut d2, &font, outer, None, &theme);
        assert_valid(&d2);
        assert!((plain.y - (outer.y + 8.0)).abs() < 1e-3);
    }

    #[test]
    fn progress_bar_clamps_fraction_and_handles_nan() {
        let theme = Theme::default();
        let rect = Rect::new(40.0, 60.0, 200.0, 12.0);
        for fraction in [-0.5_f32, 0.0, 0.5, 1.5, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut d = Draw::default();
            progress_bar(&mut d, rect, fraction, theme.bar_fill, theme.bar_track, NO_CLIP);
            assert_valid(&d);
            for v in &d.list.vertices {
                assert!(v.pos[0] >= rect.x - 1.0 && v.pos[0] <= rect.x + rect.w + 1.0);
                assert!(v.pos[1] >= rect.y - 1.0 && v.pos[1] <= rect.y + rect.h + 1.0);
            }
        }
        // A zero-width or NaN rect draws nothing and does not panic.
        let mut empty = Draw::default();
        progress_bar(&mut empty, Rect::new(0.0, 0.0, 0.0, 12.0), 0.5, theme.bar_fill, theme.bar_track, NO_CLIP);
        progress_bar(&mut empty, Rect::new(f32::NAN, 0.0, 10.0, f32::NAN), 0.5, theme.bar_fill, theme.bar_track, NO_CLIP);
        assert!(empty.list.commands.is_empty());
    }

    #[test]
    fn list_rows_handles_empty_and_out_of_bounds_selection() {
        let font = build_atlas();
        let theme = Theme::default();
        let rect = Rect::new(40.0, 60.0, 300.0, 120.0);

        let mut empty = Draw::default();
        list_rows(&mut empty, &font, rect, &[], Some(0), 22.0, 14.0, &theme);
        assert_valid(&empty);

        let items = [("Health Kit", "x3"), ("Rifle Ammo", "120")];
        let mut none = Draw::default();
        list_rows(&mut none, &font, rect, &items, None, 22.0, 14.0, &theme);
        assert_valid(&none);

        let mut selected = Draw::default();
        list_rows(&mut selected, &font, rect, &items, Some(0), 22.0, 14.0, &theme);
        assert_valid(&selected);
        assert!(selected.list.vertices.len() > none.list.vertices.len(), "selection band should add geometry");

        let mut out_of_bounds = Draw::default();
        list_rows(&mut out_of_bounds, &font, rect, &items, Some(99), 22.0, 14.0, &theme);
        assert_valid(&out_of_bounds);
        assert_eq!(out_of_bounds.list.vertices.len(), none.list.vertices.len());
    }

    #[test]
    fn stat_row_draws_label_and_value_validly() {
        let font = build_atlas();
        let theme = Theme::default();
        let mut d = Draw::default();
        stat_row(&mut d, &font, Rect::new(10.0, 10.0, 240.0, 20.0), "Distance", "1.25 km", 14.0, &theme);
        assert_valid(&d);
        // A row too small for the label still draws the value without panicking.
        let mut tight = Draw::default();
        stat_row(&mut tight, &font, Rect::new(10.0, 10.0, 24.0, 20.0), "Distance", "1.25 km", 14.0, &theme);
        assert_valid(&tight);
    }
}
