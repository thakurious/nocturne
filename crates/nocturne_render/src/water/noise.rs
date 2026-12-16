//! Deterministic tileable noise texture for foam. RGB are three uncorrelated value-noise/fbm fields
//! (lace breakup); alpha is a tileable cellular (Worley F2-F1) bubble-rim field, bright along bubble walls
//! and dark inside cells.

/// 256 x 256 RGBA8 tileable foam noise: channels 0..2 broad/fine fbm, channel 3 cellular bubble rims.
pub fn build_foam_noise(n: u32, seed: u32) -> Vec<u8> {
    let n = n.max(8) as usize;
    let cells = 16usize;
    let mut out = vec![0u8; n * n * 4];
    let lattice = |channel_seed: u32| -> Vec<f32> {
        let mut v = vec![0f32; cells * cells];
        let mut s = seed ^ channel_seed.wrapping_mul(0x9e37_79b9) | 1;
        for x in v.iter_mut() {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            *x = (s >> 8) as f32 / 16_777_216.0;
        }
        v
    };
    let sample = |lat: &[f32], x: f32, y: f32| -> f32 {
        let fx = x.floor();
        let fy = y.floor();
        let tx = x - fx;
        let ty = y - fy;
        let u = tx * tx * (3.0 - 2.0 * tx);
        let v = ty * ty * (3.0 - 2.0 * ty);
        let at = |i: i32, j: i32| lat[(j.rem_euclid(cells as i32) as usize) * cells + i.rem_euclid(cells as i32) as usize];
        let (ix, iy) = (fx as i32, fy as i32);
        let a = at(ix, iy) + (at(ix + 1, iy) - at(ix, iy)) * u;
        let b = at(ix, iy + 1) + (at(ix + 1, iy + 1) - at(ix, iy + 1)) * u;
        a + (b - a) * v
    };
    for c in 0..3 {
        let lat = lattice(c as u32 + 1);
        let period = cells as f32;
        let octave2 = lattice(c as u32 + 17);
        for y in 0..n {
            for x in 0..n {
                let u = x as f32 / n as f32;
                let v = y as f32 / n as f32;
                // Two octaves; both wrap because the lattice wraps at `cells`.
                let a = sample(&lat, u * period, v * period);
                let b = sample(&octave2, u * period * 2.0, v * period * 2.0);
                let val = (a * 0.65 + b * 0.35).clamp(0.0, 1.0);
                out[(y * n + x) * 4 + c] = (val * 255.0 + 0.5) as u8;
            }
        }
    }
    // Tileable cellular field: one jittered feature point per cell, wrapped on the 16 x 16 cell torus.
    let hash_point = |ix: i32, iy: i32| -> (f32, f32) {
        let mut h = (ix.rem_euclid(cells as i32) as u32).wrapping_mul(0x9e37_79b1)
            ^ (iy.rem_euclid(cells as i32) as u32).wrapping_mul(0x85eb_ca77)
            ^ seed.wrapping_mul(0xc2b2_ae3d);
        h ^= h >> 16;
        h = h.wrapping_mul(0x7feb_352d);
        h ^= h >> 15;
        h = h.wrapping_mul(0x846c_a68b);
        h ^= h >> 16;
        let a = (h & 0xffff) as f32 / 65535.0;
        let b = ((h >> 16) & 0xffff) as f32 / 65535.0;
        // Keep feature points away from cell edges so neighbouring cells stay distinct after wrapping.
        (0.15 + 0.70 * a, 0.15 + 0.70 * b)
    };
    for y in 0..n {
        for x in 0..n {
            let px = (x as f32 + 0.5) / n as f32 * cells as f32;
            let py = (y as f32 + 0.5) / n as f32 * cells as f32;
            let cx = px.floor() as i32;
            let cy = py.floor() as i32;
            let mut f1 = f32::INFINITY;
            let mut f2 = f32::INFINITY;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let ix = cx + dx;
                    let iy = cy + dy;
                    let (jx, jy) = hash_point(ix, iy);
                    let fx = ix as f32 + jx;
                    let fy = iy as f32 + jy;
                    let d = ((px - fx) * (px - fx) + (py - fy) * (py - fy)).sqrt();
                    if d < f1 {
                        f2 = f1;
                        f1 = d;
                    } else if d < f2 {
                        f2 = d;
                    }
                }
            }
            // Bright foam film along bubble walls (F2 - F1 small), dark cell interiors.
            let edge = (f2 - f1).clamp(0.0, 1.0);
            let rim = 1.0 - smoothstep(0.0, 0.65, edge);
            out[(y * n + x) * 4 + 3] = (rim * 255.0 + 0.5) as u8;
        }
    }
    out
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
