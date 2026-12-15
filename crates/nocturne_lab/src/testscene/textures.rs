//! Procedural PBR texture sets for the test scene: tileable value-noise based albedo / normal / ORM.
//! Normal maps are real (derived from a height field, +Y up = toward image top). ORM = occlusion, roughness, metallic, height.

use nocturne_core::{TextureData, TextureKind};

pub struct PbrSet {
    pub albedo: TextureData,
    pub normal: TextureData,
    pub orm: TextureData,
}

#[derive(Clone, Copy)]
pub enum Pattern {
    /// Fractal value noise.
    Noise { scale: u32 },
    /// Checkerboard with `cells` per side and a slight bevel.
    Checker { cells: u32 },
    /// Running-bond bricks with mortar lines.
    Bricks { cols: u32, rows: u32 },
    /// Brushed metal streaks.
    Brushed,
    /// Flat (for the roughness x metallic sphere grid).
    Flat,
}

fn hash2(x: u32, y: u32, seed: u32) -> f32 {
    let mut h = x.wrapping_mul(0x8da6b343) ^ y.wrapping_mul(0xd8163841) ^ seed.wrapping_mul(0xcb1ab31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x85ebca6b);
    h ^= h >> 16;
    (h & 0xffffff) as f32 / 16777216.0
}

/// Tileable value noise with `period` lattice cells across the unit square.
fn vnoise(u: f32, v: f32, period: u32, seed: u32) -> f32 {
    let (x, y) = (u * period as f32, v * period as f32);
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let (ix, iy) = (x0 as i32, y0 as i32);
    let p = period as i32;
    let at = |dx: i32, dy: i32| hash2((ix + dx).rem_euclid(p) as u32, (iy + dy).rem_euclid(p) as u32, seed);
    let a = at(0, 0) * (1.0 - sx) + at(1, 0) * sx;
    let b = at(0, 1) * (1.0 - sx) + at(1, 1) * sx;
    a * (1.0 - sy) + b * sy
}

fn fbm(u: f32, v: f32, base: u32, octaves: u32, seed: u32) -> f32 {
    let (mut sum, mut amp, mut norm) = (0.0, 0.5, 0.0);
    for o in 0..octaves {
        sum += amp * vnoise(u, v, base << o, seed + o);
        norm += amp;
        amp *= 0.5;
    }
    sum / norm
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Height in 0..1 and a pattern "mask" in 0..1 used to mix the two palette colours.
fn pattern_height(p: Pattern, u: f32, v: f32, seed: u32) -> (f32, f32) {
    match p {
        Pattern::Noise { scale } => {
            let n = fbm(u, v, scale, 5, seed);
            (n, n)
        }
        Pattern::Checker { cells } => {
            let (cx, cy) = (u * cells as f32, v * cells as f32);
            let check = ((cx.floor() as i32 + cy.floor() as i32) & 1) as f32;
            let (fx, fy) = (cx - cx.floor(), cy - cy.floor());
            let edge = smooth(0.0, 0.06, fx.min(1.0 - fx).min(fy.min(1.0 - fy)));
            let n = fbm(u, v, 16, 3, seed) * 0.15;
            (edge * 0.8 + n, check)
        }
        Pattern::Bricks { cols, rows } => {
            let r = (v * rows as f32).floor();
            let off = if (r as i32) & 1 == 0 { 0.0 } else { 0.5 };
            let cx = u * cols as f32 + off;
            let cy = v * rows as f32;
            let (fx, fy) = (cx - cx.floor(), cy - cy.floor());
            let mortar = smooth(0.0, 0.07, fx.min(1.0 - fx).min(fy.min(1.0 - fy)));
            let id = hash2(cx.floor() as u32 % cols.max(1), r as u32, seed);
            let n = fbm(u, v, 24, 3, seed + 9) * 0.25;
            (mortar * 0.7 + n * mortar + 0.05, id)
        }
        Pattern::Brushed => {
            let n = vnoise(u, v, 2, seed) * 0.2 + vnoise(u * 1.0, v, 128, seed + 3) * 0.8;
            (n, n)
        }
        Pattern::Flat => (0.5, 0.5),
    }
}

pub fn make_set(size: u32, pattern: Pattern, c0: [f32; 3], c1: [f32; 3], roughness: f32, metallic: f32, bump: f32, seed: u32) -> PbrSet {
    let n = size;
    let mut heights = vec![0.0f32; (n * n) as usize];
    let mut masks = vec![0.0f32; (n * n) as usize];
    for y in 0..n {
        for x in 0..n {
            let (h, m) = pattern_height(pattern, (x as f32 + 0.5) / n as f32, (y as f32 + 0.5) / n as f32, seed);
            heights[(y * n + x) as usize] = h;
            masks[(y * n + x) as usize] = m;
        }
    }
    let hh = |x: i32, y: i32| heights[((y.rem_euclid(n as i32)) as u32 * n + x.rem_euclid(n as i32) as u32) as usize];
    let mut albedo = TextureData::new(n, n, TextureKind::Srgb);
    let mut normal = TextureData::new(n, n, TextureKind::Linear);
    let mut orm = TextureData::new(n, n, TextureKind::Linear);
    let enc = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    let to_srgb = |c: f32| enc(if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 });
    for y in 0..n as i32 {
        for x in 0..n as i32 {
            let h = hh(x, y);
            let m = masks[(y as u32 * n + x as u32) as usize];
            let grain = 0.85 + 0.3 * h;
            let col = [0, 1, 2].map(|k| (c0[k] + (c1[k] - c0[k]) * m) * grain);
            albedo.put(x as u32, y as u32, [to_srgb(col[0]), to_srgb(col[1]), to_srgb(col[2]), 255]);
            // Tangent-space normal, +Y toward the image top (rows decrease upward).
            let dx = hh(x + 1, y) - hh(x - 1, y);
            let dy_up = hh(x, y - 1) - hh(x, y + 1);
            let nv = glam::Vec3::new(-dx * bump, -dy_up * bump, 1.0).normalize();
            normal.put(x as u32, y as u32, [enc(nv.x * 0.5 + 0.5), enc(nv.y * 0.5 + 0.5), enc(nv.z * 0.5 + 0.5), 255]);
            let ao = 0.55 + 0.45 * h;
            let rough = (roughness + (h - 0.5) * 0.2).clamp(0.04, 1.0);
            orm.put(x as u32, y as u32, [enc(ao), enc(rough), enc(metallic), enc(h)]);
        }
    }
    if matches!(pattern, Pattern::Flat) {
        // Pure factor texture: AO 1, roughness 1, metallic 1, height 0.5 so MaterialDesc factors drive the look.
        orm = TextureData::solid(n, n, TextureKind::Linear, [255, 255, 255, 128]);
        normal = TextureData::solid(n, n, TextureKind::Linear, [128, 128, 255, 255]);
    }
    PbrSet { albedo, normal, orm }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn noise_is_tileable() {
        for k in 0..16 {
            let v = k as f32 / 16.0;
            assert!((vnoise(0.0, v, 8, 1) - vnoise(1.0, v, 8, 1)).abs() < 1e-5);
            assert!((vnoise(v, 0.0, 8, 1) - vnoise(v, 1.0, 8, 1)).abs() < 1e-5);
        }
    }
    #[test]
    fn normals_are_unit_and_point_up_in_tangent_space() {
        let s = make_set(32, Pattern::Bricks { cols: 4, rows: 8 }, [0.5; 3], [0.7; 3], 0.8, 0.0, 4.0, 1);
        for px in s.normal.pixels.chunks_exact(4) {
            let v = glam::Vec3::new(px[0] as f32 / 127.5 - 1.0, px[1] as f32 / 127.5 - 1.0, px[2] as f32 / 127.5 - 1.0);
            assert!((v.length() - 1.0).abs() < 0.03 && v.z > 0.0);
        }
    }
}
