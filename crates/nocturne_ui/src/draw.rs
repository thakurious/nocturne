//! Immediate-mode 2D drawing into a `nocturne_render::UiDrawList`: shape primitives (thin lines, rounded rectangles,
//! arcs, text) with a cheap vertex-alpha antialiasing feather (no MSAA, no shader change needed: the Solid quad's
//! outer ring fades alpha 1 -> 0 across ~1 output pixel). Coordinates are OUTPUT pixels, +Y down, matching
//! `UiVertex` (docs/nocturne_render README section on `UiDrawList`).
//!
//! The vertex/index/command output is a `UiDrawList`, ready for the renderer's UI pass.

use crate::font::Font;
use nocturne_render::{UiCmd, UiDrawList, UiTexture, UiVertex};

pub type Rgba = [u8; 4];
pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Rgba {
    [r, g, b, a]
}

/// Default antialiasing feather width, output pixels.
pub const AA: f32 = 1.0;

pub struct Draw {
    pub list: UiDrawList,
}

impl Default for Draw {
    fn default() -> Self {
        Self { list: UiDrawList::default() }
    }
}

impl Draw {
    pub fn clear(&mut self) {
        self.list.clear();
    }

    fn vtx(pos: (f32, f32), uv: (f32, f32), color: Rgba) -> UiVertex {
        UiVertex { pos: [pos.0, pos.1], uv: [uv.0, uv.1], color }
    }

    fn push_indices(&mut self, texture: UiTexture, clip: [u32; 4], idx: &[u32]) {
        let start = self.list.indices.len() as u32;
        self.list.indices.extend_from_slice(idx);
        if let Some(last) = self.list.commands.last_mut() {
            if last.texture == texture && last.clip == clip && last.index_start + last.index_count == start {
                last.index_count += idx.len() as u32;
                return;
            }
        }
        self.list.commands.push(UiCmd { index_start: start, index_count: idx.len() as u32, clip, texture });
    }

    fn push_tris(&mut self, texture: UiTexture, clip: [u32; 4], verts: &[UiVertex], idx: &[u32]) {
        let base = self.list.vertices.len() as u32;
        self.list.vertices.extend_from_slice(verts);
        let shifted: Vec<u32> = idx.iter().map(|i| i + base).collect();
        self.push_indices(texture, clip, &shifted);
    }

    /// Screen-edge vignette: a ring from an inner ellipse (alpha 0) out to the screen border, where alpha rises
    /// smoothly towards the corners. Per-vertex alpha, so there is no visible edge anywhere.
    pub fn vignette(&mut self, w: f32, h: f32, color: Rgba, inner: f32, clip: [u32; 4]) {
        const N: usize = 64;
        let (cx, cy) = (w * 0.5, h * 0.5);
        let mut verts = Vec::with_capacity(N * 2);
        let mut idx = Vec::with_capacity(N * 6);
        for i in 0..N {
            let a = i as f32 / N as f32 * std::f32::consts::TAU;
            let (dx, dy) = (a.cos(), a.sin());
            // Where this direction leaves the screen, and where it crosses the inner ellipse.
            let t_out = (cx / dx.abs().max(1e-4)).min(cy / dy.abs().max(1e-4));
            let t_in = inner / ((dx / cx).powi(2) + (dy / cy).powi(2)).sqrt();
            let k = ((t_out / t_in - 1.0) / 0.75).clamp(0.0, 1.0);
            let alpha = (color[3] as f32 * k * k * (3.0 - 2.0 * k)) as u8;
            verts.push(Self::vtx((cx + dx * t_in.min(t_out), cy + dy * t_in.min(t_out)), (0.0, 0.0), [color[0], color[1], color[2], 0]));
            verts.push(Self::vtx((cx + dx * t_out, cy + dy * t_out), (0.0, 0.0), [color[0], color[1], color[2], alpha]));
            let (a0, b0, a1, b1) = ((i * 2) as u32, (i * 2 + 1) as u32, ((i + 1) % N * 2) as u32, ((i + 1) % N * 2 + 1) as u32);
            idx.extend_from_slice(&[a0, b0, b1, a0, b1, a1]);
        }
        self.push_tris(UiTexture::Solid, clip, &verts, &idx);
    }

    /// Fill a convex polygon (points in order, any winding) with a soft `feather`-pixel outer ring. One flat
    /// colour. This is the workhorse every other shape below is built from (rects, rounded rects, lines-as-thin-
    /// quads, circle/arc pie slices all reduce to "fill a convex polygon").
    pub fn fill_convex(&mut self, pts: &[(f32, f32)], color: Rgba, clip: [u32; 4], feather: f32) {
        let n = pts.len();
        if n < 3 {
            return;
        }
        let cx = pts.iter().map(|p| p.0).sum::<f32>() / n as f32;
        let cy = pts.iter().map(|p| p.1).sum::<f32>() / n as f32;
        let outer: Vec<(f32, f32)> = pts
            .iter()
            .map(|&(x, y)| {
                let (dx, dy) = (x - cx, y - cy);
                let len = (dx * dx + dy * dy).sqrt().max(1e-5);
                (x + dx / len * feather, y + dy / len * feather)
            })
            .collect();
        let inner_color = color;
        let outer_color = [color[0], color[1], color[2], 0];
        // Inner fan (fully opaque).
        let mut iv = Vec::with_capacity(n + 1);
        iv.push(Self::vtx((cx, cy), (0.0, 0.0), inner_color));
        for &p in pts {
            iv.push(Self::vtx(p, (0.0, 0.0), inner_color));
        }
        let mut idx = Vec::with_capacity(n * 3);
        for i in 0..n {
            let a = 1 + i as u32;
            let b = 1 + ((i + 1) % n) as u32;
            idx.extend_from_slice(&[0, a, b]);
        }
        self.push_tris(UiTexture::Solid, clip, &iv, &idx);
        if feather <= 0.0 {
            return;
        }
        // Feather ring: one quad per edge, inner = opaque, outer = transparent.
        let mut rv = Vec::with_capacity(n * 2);
        for i in 0..n {
            rv.push(Self::vtx(pts[i], (0.0, 0.0), inner_color));
            rv.push(Self::vtx(outer[i], (0.0, 0.0), outer_color));
        }
        let mut ridx = Vec::with_capacity(n * 6);
        for i in 0..n {
            let (a0, a1) = (2 * i as u32, 2 * i as u32 + 1);
            let j = (i + 1) % n;
            let (b0, b1) = (2 * j as u32, 2 * j as u32 + 1);
            ridx.extend_from_slice(&[a0, b0, b1, b1, a1, a0]);
        }
        self.push_tris(UiTexture::Solid, clip, &rv, &ridx);
    }

    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Rgba, clip: [u32; 4]) {
        self.fill_convex(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)], color, clip, AA);
    }

    /// A thin line from `a` to `b`, `thickness` pixels wide, soft-AA edges.
    pub fn line(&mut self, a: (f32, f32), b: (f32, f32), thickness: f32, color: Rgba, clip: [u32; 4]) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1e-4 {
            return;
        }
        let (nx, ny) = (-dy / len * thickness * 0.5, dx / len * thickness * 0.5);
        self.fill_convex(&[(a.0 + nx, a.1 + ny), (b.0 + nx, b.1 + ny), (b.0 - nx, b.1 - ny), (a.0 - nx, a.1 - ny)], color, clip, AA * 0.75);
    }

    pub fn polyline(&mut self, pts: &[(f32, f32)], thickness: f32, color: Rgba, clip: [u32; 4]) {
        for w in pts.windows(2) {
            self.line(w[0], w[1], thickness, color, clip);
        }
    }

    /// A filled circular arc pie-slice swept from `a0` to `a1` radians (0 = +x axis, clockwise since +y is down).
    pub fn arc_pie(&mut self, cx: f32, cy: f32, r: f32, a0: f32, a1: f32, color: Rgba, clip: [u32; 4]) {
        let n = (((a1 - a0).abs() / 0.25).ceil() as usize).clamp(3, 64);
        let mut pts = Vec::with_capacity(n + 2);
        pts.push((cx, cy));
        for i in 0..=n {
            let t = a0 + (a1 - a0) * i as f32 / n as f32;
            pts.push((cx + r * t.cos(), cy + r * t.sin()));
        }
        self.fill_convex(&pts, color, clip, AA);
    }

    /// A stroked arc (ring segment), `thickness` pixels wide: an un-ring (gauges, loading rings, health arcs).
    pub fn arc_stroke(&mut self, cx: f32, cy: f32, r: f32, a0: f32, a1: f32, thickness: f32, color: Rgba, clip: [u32; 4]) {
        let n = (((a1 - a0).abs() / 0.2).ceil() as usize).clamp(2, 96);
        let pts: Vec<(f32, f32)> = (0..=n)
            .map(|i| {
                let t = a0 + (a1 - a0) * i as f32 / n as f32;
                (cx + r * t.cos(), cy + r * t.sin())
            })
            .collect();
        self.polyline(&pts, thickness, color, clip);
    }

    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, color: Rgba, clip: [u32; 4]) {
        self.arc_pie(cx, cy, r, 0.0, std::f32::consts::TAU, color, clip);
    }

    /// A rounded rectangle, filled, built as one convex boundary polygon (corners traced with arcs) so it shares
    /// the same soft feather as every other shape.
    pub fn rounded_rect(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, color: Rgba, clip: [u32; 4]) {
        let r = radius.min(w * 0.5).min(h * 0.5).max(0.0);
        if r < 0.5 {
            self.rect(x, y, w, h, color, clip);
            return;
        }
        let corners = [(x + w - r, y + r, -90.0f32, 0.0f32), (x + w - r, y + h - r, 0.0, 90.0), (x + r, y + h - r, 90.0, 180.0), (x + r, y + r, 180.0, 270.0)];
        let mut pts = Vec::new();
        for (ccx, ccy, a0, a1) in corners {
            let n = 6;
            for i in 0..=n {
                let t = (a0 + (a1 - a0) * i as f32 / n as f32).to_radians();
                pts.push((ccx + r * t.cos(), ccy + r * t.sin()));
            }
        }
        self.fill_convex(&pts, color, clip, AA);
    }

    /// Outline-only rounded rectangle (panel borders): four line segments plus corner arc strokes.
    pub fn rounded_rect_outline(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, thickness: f32, color: Rgba, clip: [u32; 4]) {
        let r = radius.min(w * 0.5).min(h * 0.5).max(0.0);
        if r < 0.5 {
            self.polyline(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h), (x, y)], thickness, color, clip);
            return;
        }
        self.line((x + r, y), (x + w - r, y), thickness, color, clip);
        self.line((x + w, y + r), (x + w, y + h - r), thickness, color, clip);
        self.line((x + w - r, y + h), (x + r, y + h), thickness, color, clip);
        self.line((x, y + h - r), (x, y + r), thickness, color, clip);
        self.arc_stroke(x + w - r, y + r, r, -90f32.to_radians(), 0.0, thickness, color, clip);
        self.arc_stroke(x + w - r, y + h - r, r, 0.0, 90f32.to_radians(), thickness, color, clip);
        self.arc_stroke(x + r, y + h - r, r, 90f32.to_radians(), 180f32.to_radians(), thickness, color, clip);
        self.arc_stroke(x + r, y + r, r, 180f32.to_radians(), 270f32.to_radians(), thickness, color, clip);
    }

    /// One glyph quad, SDF-sampled from the font atlas.
    fn glyph_quad(&mut self, font: &Font, c: char, pen: (f32, f32), size_px: f32, color: Rgba, clip: [u32; 4]) {
        let gm = font.glyph(c);
        if gm.atlas_w == 0 {
            return;
        }
        let scale = size_px;
        let x0 = pen.0 + gm.bearing_x * scale;
        let y0 = pen.1 - gm.bearing_y * scale;
        let w = gm.atlas_w as f32 / font.px_per_em * scale;
        let h = gm.atlas_h as f32 / font.px_per_em * scale;
        let u0 = gm.atlas_x as f32 / font.atlas_w as f32;
        let v0 = gm.atlas_y as f32 / font.atlas_h as f32;
        let u1 = (gm.atlas_x + gm.atlas_w) as f32 / font.atlas_w as f32;
        let v1 = (gm.atlas_y + gm.atlas_h) as f32 / font.atlas_h as f32;
        let verts = [Self::vtx((x0, y0), (u0, v0), color), Self::vtx((x0 + w, y0), (u1, v0), color), Self::vtx((x0 + w, y0 + h), (u1, v1), color), Self::vtx((x0, y0 + h), (u0, v1), color)];
        self.push_tris(UiTexture::FontAtlas, clip, &verts, &[0, 1, 2, 2, 3, 0]);
    }

    /// Draw `text` with its baseline-left at `pos`. Returns the advanced width (pixels).
    pub fn text(&mut self, font: &Font, text: &str, pos: (f32, f32), size_px: f32, color: Rgba, clip: [u32; 4]) -> f32 {
        let mut x = pos.0;
        let mut prev: Option<char> = None;
        for c in text.chars() {
            if let Some(p) = prev {
                x += font.kern(p, c) * size_px;
            }
            self.glyph_quad(font, c, (x, pos.1), size_px, color, clip);
            x += font.glyph(c).advance * size_px;
            prev = Some(c);
        }
        x - pos.0
    }
}

pub const NO_CLIP: [u32; 4] = [0, 0, u32::MAX, u32::MAX];
pub fn clip_rect(x: f32, y: f32, w: f32, h: f32) -> [u32; 4] {
    [x.max(0.0) as u32, y.max(0.0) as u32, w.max(0.0) as u32, h.max(0.0) as u32]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::build_atlas;

    fn assert_valid(d: &Draw) {
        let list = &d.list;
        assert!(!list.commands.is_empty(), "expected at least one draw command");
        assert!(!list.vertices.is_empty(), "expected at least one vertex");
        assert!(!list.indices.is_empty(), "expected at least one index");
        assert_eq!(list.indices.len() % 3, 0, "indices must form complete triangles");
        for v in &list.vertices {
            assert!(v.pos[0].is_finite() && v.pos[1].is_finite(), "non-finite vertex position {:?}", v.pos);
            assert!(v.uv[0].is_finite() && v.uv[1].is_finite(), "non-finite vertex uv {:?}", v.uv);
        }
        for &i in &list.indices {
            assert!((i as usize) < list.vertices.len(), "index {i} out of bounds for {} vertices", list.vertices.len());
        }
        let mut total = 0u32;
        for c in &list.commands {
            assert!(c.index_count > 0, "empty command");
            assert_eq!(c.index_count % 3, 0, "command span must be whole triangles");
            assert!((c.index_start + c.index_count) as usize <= list.indices.len(), "command out of range");
            total += c.index_count;
        }
        assert_eq!(total as usize, list.indices.len(), "commands must cover every index");
        assert!(list.indices.len() / 3 > 0, "expected a non-zero triangle count");
    }

    #[test]
    fn rect_and_rounded_rect_produce_valid_buffers() {
        let mut d = Draw::default();
        d.rect(10.0, 12.0, 80.0, 30.0, rgba(200, 100, 50, 255), NO_CLIP);
        d.rounded_rect(20.0, 50.0, 120.0, 40.0, 8.0, rgba(40, 60, 80, 180), clip_rect(0.0, 0.0, 640.0, 480.0));
        assert_valid(&d);
    }

    #[test]
    fn rounded_rect_outline_and_fill_convex_are_valid() {
        let mut d = Draw::default();
        d.rounded_rect_outline(5.0, 5.0, 100.0, 60.0, 6.0, 1.0, rgba(255, 255, 255, 120), NO_CLIP);
        d.fill_convex(&[(100.0, 100.0), (150.0, 100.0), (125.0, 130.0)], rgba(90, 200, 90, 255), NO_CLIP, 1.0);
        assert_valid(&d);
    }

    #[test]
    fn line_polyline_and_circle_are_valid() {
        let mut d = Draw::default();
        d.line((0.0, 0.0), (64.0, 32.0), 2.0, rgba(255, 255, 255, 255), NO_CLIP);
        d.polyline(&[(10.0, 40.0), (30.0, 20.0), (50.0, 42.0)], 1.5, rgba(120, 200, 220, 200), NO_CLIP);
        d.circle(64.0, 64.0, 12.0, rgba(220, 80, 80, 255), NO_CLIP);
        assert_valid(&d);
    }

    #[test]
    fn arcs_produce_valid_geometry() {
        let mut d = Draw::default();
        d.arc_pie(40.0, 40.0, 20.0, 0.0, 1.5, rgba(200, 180, 60, 255), NO_CLIP);
        d.arc_stroke(80.0, 80.0, 18.0, -std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2, 2.5, rgba(150, 205, 215, 220), NO_CLIP);
        // A zero-length line must be ignored rather than emit degenerate geometry.
        d.line((5.0, 5.0), (5.0, 5.0), 2.0, rgba(255, 255, 255, 255), NO_CLIP);
        assert_valid(&d);
    }

    #[test]
    fn vignette_produces_valid_ring() {
        let mut d = Draw::default();
        d.vignette(1280.0, 800.0, rgba(60, 6, 4, 150), 0.8, NO_CLIP);
        assert_valid(&d);
    }

    #[test]
    fn text_produces_font_atlas_commands_and_advances() {
        let font = build_atlas();
        let mut d = Draw::default();
        let advance = d.text(&font, "KESTREL 123", (12.0, 24.0), 16.0, rgba(225, 232, 236, 215), NO_CLIP);
        assert!(advance > 0.0 && advance.is_finite());
        assert!(d.list.commands.iter().all(|c| c.texture == UiTexture::FontAtlas));
        assert_valid(&d);
        // Text with no glyphs (empty string) draws nothing and returns zero advance.
        let mut empty = Draw::default();
        assert_eq!(empty.text(&font, "", (0.0, 0.0), 16.0, rgba(255, 255, 255, 255), NO_CLIP), 0.0);
        assert!(empty.list.commands.is_empty());
    }
}
