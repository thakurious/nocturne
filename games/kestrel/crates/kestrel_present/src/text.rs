//! Thin re-export shim: text measurement, alignment, wrapping and clipping now live in `nocturne_ui::text`.
pub use nocturne_ui::text::*;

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
}
