//! Thin re-export shim: the SDF glyph atlas builder and metrics now live in `nocturne_ui::font`.
pub use nocturne_ui::font::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_full_ascii_range() {
        let f = build_atlas();
        for c in FIRST_CHAR..=LAST_CHAR {
            assert!(f.glyphs.contains_key(&char::from_u32(c).unwrap()), "missing glyph {c}");
        }
    }

    #[test]
    fn digits_are_tabular() {
        let f = build_atlas();
        let w0 = f.glyph('0').advance;
        for d in '1'..='9' {
            assert_eq!(f.glyph(d).advance, w0, "digit {d} advance differs from '0'");
        }
    }

    #[test]
    fn atlas_has_nonzero_coverage_for_visible_glyphs() {
        let f = build_atlas();
        let gm = f.glyph('A');
        let mut any = false;
        for y in 0..gm.atlas_h {
            for x in 0..gm.atlas_w {
                let idx = ((gm.atlas_y + y) * f.atlas_w + (gm.atlas_x + x)) as usize;
                if f.atlas[idx] > 200 {
                    any = true;
                }
            }
        }
        assert!(any, "'A' has no strongly-covered (inside-stroke) texels");
    }

    #[test]
    fn space_is_blank() {
        let f = build_atlas();
        let gm = f.glyph(' ');
        for y in 0..gm.atlas_h {
            for x in 0..gm.atlas_w {
                let idx = ((gm.atlas_y + y) * f.atlas_w + (gm.atlas_x + x)) as usize;
                assert!(f.atlas[idx] < 10);
            }
        }
    }

    #[test]
    fn measure_is_monotonic_in_length() {
        let f = build_atlas();
        assert!(f.measure("HELLO", 16.0) > f.measure("HI", 16.0));
    }
}
