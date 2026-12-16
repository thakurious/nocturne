//! Text layout helpers built on `font::Font`: measure, align, wrap, clip. Keeps UI rows and labels on a grid
//! instead of hand-positioning every call site.

use crate::font::Font;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HAlign {
    Left,
    Center,
    Right,
}

/// x of the left edge of `text` (set at `size_px`) so that it is aligned within `[x, x+w]`.
pub fn align_x(font: &Font, text: &str, size_px: f32, x: f32, w: f32, align: HAlign) -> f32 {
    let tw = font.measure(text, size_px);
    match align {
        HAlign::Left => x,
        HAlign::Center => x + (w - tw) * 0.5,
        HAlign::Right => x + w - tw,
    }
}

/// Greedy word wrap to `max_w` pixels at `size_px`. Words longer than `max_w` are placed on their own line
/// (not hyphenated: this is a HUD, not a document layout engine).
pub fn wrap(font: &Font, text: &str, size_px: f32, max_w: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut cur = String::new();
        for word in paragraph.split(' ') {
            let candidate = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
            if font.measure(&candidate, size_px) <= max_w || cur.is_empty() {
                cur = candidate;
            } else {
                lines.push(cur);
                cur = word.to_string();
            }
        }
        lines.push(cur);
    }
    lines
}

/// Truncate `text` to fit `max_w` pixels, appending an ellipsis-ish ".." if it was cut.
pub fn clip_to_width(font: &Font, text: &str, size_px: f32, max_w: f32) -> String {
    if font.measure(text, size_px) <= max_w {
        return text.to_string();
    }
    let ell = "..";
    let ell_w = font.measure(ell, size_px);
    let mut out = String::new();
    for c in text.chars() {
        let candidate = format!("{out}{c}");
        if font.measure(&candidate, size_px) + ell_w > max_w {
            break;
        }
        out = candidate;
    }
    format!("{out}{ell}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::build_atlas;

    #[test]
    fn wrap_splits_long_text() {
        let f = build_atlas();
        let lines = wrap(&f, "the quick brown fox jumps over the lazy dog", 16.0, 120.0);
        assert!(lines.len() > 1);
        for l in &lines {
            // Every line except possibly a single long word should fit.
            assert!(f.measure(l, 16.0) <= 120.0 + 1.0 || !l.contains(' '));
        }
    }

    #[test]
    fn align_center_is_symmetric() {
        let f = build_atlas();
        let x = align_x(&f, "HP", 16.0, 0.0, 200.0, HAlign::Center);
        let w = f.measure("HP", 16.0);
        assert!((x - (200.0 - w) * 0.5).abs() < 0.01);
    }

    #[test]
    fn clip_adds_ellipsis_when_cut() {
        let f = build_atlas();
        let s = clip_to_width(&f, "a very long status line indeed", 16.0, 60.0);
        assert!(s.ends_with(".."));
        assert!(f.measure(&s, 16.0) <= 60.0 + 1.0);
    }

    #[test]
    fn wrap_handles_empty_single_long_word_and_multiline() {
        let f = build_atlas();
        assert_eq!(wrap(&f, "", 16.0, 100.0), vec![String::new()]);
        let word = "supercalifragilisticexpialidocious";
        let lines = wrap(&f, word, 16.0, 20.0);
        assert_eq!(lines, vec![word.to_string()]);
        let multi = wrap(&f, "first line\nsecond line", 16.0, 500.0);
        assert_eq!(multi, vec!["first line".to_string(), "second line".to_string()]);
        let blank = wrap(&f, "a\n\nb", 16.0, 500.0);
        assert_eq!(blank.len(), 3);
        assert_eq!(blank[1], "");
    }

    #[test]
    fn clip_to_width_handles_empty_fitting_and_tiny_widths() {
        let f = build_atlas();
        assert_eq!(clip_to_width(&f, "", 16.0, 100.0), "");
        assert_eq!(clip_to_width(&f, "OK", 16.0, 500.0), "OK");
        for max_w in [0.0, 1.0, 5.0, 20.0, 40.0, 80.0] {
            let out = clip_to_width(&f, "a very long status line indeed", 16.0, max_w);
            assert!(f.measure(&out, 16.0).is_finite());
            assert!(out.is_empty() || out.ends_with("..") || max_w >= f.measure("a very long status line indeed", 16.0));
        }
    }

    #[test]
    fn align_x_matches_left_right_edges() {
        let f = build_atlas();
        let w = f.measure("TEST", 16.0);
        assert_eq!(align_x(&f, "TEST", 16.0, 10.0, 200.0, HAlign::Left), 10.0);
        assert!((align_x(&f, "TEST", 16.0, 10.0, 200.0, HAlign::Right) - (210.0 - w)).abs() < 0.01);
        let c = align_x(&f, "TEST", 16.0, 10.0, 200.0, HAlign::Center);
        assert!((c - (10.0 + (200.0 - w) * 0.5)).abs() < 0.01);
    }
}
