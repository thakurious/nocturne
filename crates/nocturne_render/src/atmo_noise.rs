//! Tileable procedural noise for the atmosphere: cirrus (sky.rs) and cumulus shape/detail/weather (clouds.rs).
//! OWNER: atmosphere engineer. From-scratch (no noise crate): own value-noise / Worley implementations,
//! periodic so every texture wraps with no seam when sampled with a repeat sampler.
//! Generated once in code at startup (nocturne_core::Rng is for gameplay determinism; this is pure visual texture
//! synthesis, seeded locally so captures stay bit-identical run to run).

/// 32-bit integer hash (murmur-style finalizer), used to seed a per-lattice-point PRNG.
fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846ca68b);
    x ^= x >> 16;
    x
}
fn hash2(x: i32, y: i32, seed: u32) -> u32 {
    hash((x as u32).wrapping_mul(0x8da6b343) ^ (y as u32).wrapping_mul(0xd8163841) ^ seed)
}
fn hash3(x: i32, y: i32, z: i32, seed: u32) -> u32 {
    hash((x as u32).wrapping_mul(0x8da6b343) ^ (y as u32).wrapping_mul(0xd8163841) ^ (z as u32).wrapping_mul(0xcb1ab31f) ^ seed)
}
fn unit(h: u32) -> f32 {
    (h >> 8) as f32 / 16777216.0
}

fn smooth(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Periodic 2D value noise: lattice value hashed per-cell (wrapped by `period`), smooth-interpolated.
fn value_noise_2d(x: f32, y: f32, period: i32, seed: u32) -> f32 {
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let wrap = |v: i32| v.rem_euclid(period.max(1));
    let v = |ix: i32, iy: i32| unit(hash2(wrap(ix), wrap(iy), seed));
    let v00 = v(x0, y0);
    let v10 = v(x0 + 1, y0);
    let v01 = v(x0, y0 + 1);
    let v11 = v(x0 + 1, y0 + 1);
    let sx = smooth(fx);
    let sy = smooth(fy);
    let a = v00 + (v10 - v00) * sx;
    let b = v01 + (v11 - v01) * sx;
    a + (b - a) * sy
}

fn value_noise_3d(x: f32, y: f32, z: f32, period: i32, seed: u32) -> f32 {
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let z0 = z.floor() as i32;
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let fz = z - z0 as f32;
    let wrap = |v: i32| v.rem_euclid(period.max(1));
    let v = |ix: i32, iy: i32, iz: i32| unit(hash3(wrap(ix), wrap(iy), wrap(iz), seed));
    let (sx, sy, sz) = (smooth(fx), smooth(fy), smooth(fz));
    let c000 = v(x0, y0, z0);
    let c100 = v(x0 + 1, y0, z0);
    let c010 = v(x0, y0 + 1, z0);
    let c110 = v(x0 + 1, y0 + 1, z0);
    let c001 = v(x0, y0, z0 + 1);
    let c101 = v(x0 + 1, y0, z0 + 1);
    let c011 = v(x0, y0 + 1, z0 + 1);
    let c111 = v(x0 + 1, y0 + 1, z0 + 1);
    let x00 = c000 + (c100 - c000) * sx;
    let x10 = c010 + (c110 - c010) * sx;
    let x01 = c001 + (c101 - c001) * sx;
    let x11 = c011 + (c111 - c011) * sx;
    let y0i = x00 + (x10 - x00) * sy;
    let y1i = x01 + (x11 - x01) * sy;
    y0i + (y1i - y0i) * sz
}

/// fBM of [`value_noise_2d`]: each octave's period doubles (stays exactly periodic in the base period).
pub fn fbm2d(x: f32, y: f32, base_period: i32, octaves: u32, seed: u32) -> f32 {
    let mut sum = 0.0;
    let mut amp = 0.5;
    let mut freq = 1.0;
    let mut norm = 0.0;
    for o in 0..octaves {
        sum += value_noise_2d(x * freq, y * freq, base_period * (1 << o).max(1), seed.wrapping_add(o * 101)) * amp;
        norm += amp;
        amp *= 0.5;
        freq *= 2.0;
    }
    sum / norm.max(1e-5)
}
pub fn fbm3d(x: f32, y: f32, z: f32, base_period: i32, octaves: u32, seed: u32) -> f32 {
    let mut sum = 0.0;
    let mut amp = 0.5;
    let mut freq = 1.0;
    let mut norm = 0.0;
    for o in 0..octaves {
        sum += value_noise_3d(x * freq, y * freq, z * freq, base_period * (1 << o).max(1), seed.wrapping_add(o * 101)) * amp;
        norm += amp;
        amp *= 0.5;
        freq *= 2.0;
    }
    sum / norm.max(1e-5)
}

/// Periodic 3D Worley (cellular) noise: `freq` feature points per axis inside the unit-period cube. Returns
/// `1 - nearest_distance` clamped to [0,1] (so cells read as billows once inverted again by the caller, per
/// the "w = 1 - worley(p*fN)" recipe in the research brief).
pub fn worley3d(x: f32, y: f32, z: f32, freq: i32, seed: u32) -> f32 {
    let px = x * freq as f32;
    let py = y * freq as f32;
    let pz = z * freq as f32;
    let cx = px.floor() as i32;
    let cy = py.floor() as i32;
    let cz = pz.floor() as i32;
    let mut best = 10.0f32;
    for dz in -1..=1 {
        for dy in -1..=1 {
            for dx in -1..=1 {
                let ix = cx + dx;
                let iy = cy + dy;
                let iz = cz + dz;
                let wx = ix.rem_euclid(freq.max(1));
                let wy = iy.rem_euclid(freq.max(1));
                let wz = iz.rem_euclid(freq.max(1));
                let h = hash3(wx, wy, wz, seed);
                let jitter = |shift: u32| unit(h.rotate_left(shift));
                let fx = ix as f32 + jitter(0);
                let fy = iy as f32 + jitter(11);
                let fz = iz as f32 + jitter(22);
                let d = (px - fx).powi(2) + (py - fy).powi(2) + (pz - fz).powi(2);
                best = best.min(d);
            }
        }
    }
    (1.0 - best.sqrt().min(1.0)).clamp(0.0, 1.0)
}
pub fn worley2d(x: f32, y: f32, freq: i32, seed: u32) -> f32 {
    let px = x * freq as f32;
    let py = y * freq as f32;
    let cx = px.floor() as i32;
    let cy = py.floor() as i32;
    let mut best = 10.0f32;
    for dy in -1..=1 {
        for dx in -1..=1 {
            let ix = cx + dx;
            let iy = cy + dy;
            let wx = ix.rem_euclid(freq.max(1));
            let wy = iy.rem_euclid(freq.max(1));
            let h = hash2(wx, wy, seed);
            let jitter = |shift: u32| unit(h.rotate_left(shift));
            let fx = ix as f32 + jitter(0);
            let fy = iy as f32 + jitter(13);
            let d = (px - fx).powi(2) + (py - fy).powi(2);
            best = best.min(d);
        }
    }
    (1.0 - best.sqrt().min(1.0)).clamp(0.0, 1.0)
}

fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// 2D cirrus noise (3.3.9): R = streaky (anisotropic fbm stretched along +X), G = wispy (domain-warped fbm),
/// B = round (isotropic fbm), A = 255. `size`x`size` `Rgba8Unorm`, tiles seamlessly.
pub fn build_cirrus_rgba8(size: u32, seed: u64) -> Vec<u8> {
    let s = seed as u32;
    let n = size as i32;
    let mut out = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let u = x as f32 / size as f32;
            let v = y as f32 / size as f32;
            // Streaky: stretch the x axis 1:8 so features elongate along the wind direction.
            let streaky = fbm2d(u * n as f32 / 8.0, v * n as f32, 6, 4, s ^ 0x5151);
            // Wispy: warp the sample point by a second, lower-frequency fbm before reading a third.
            let warp_x = fbm2d(u * n as f32 * 0.5, v * n as f32 * 0.5, 6, 2, s ^ 0x2222) - 0.5;
            let warp_y = fbm2d(u * n as f32 * 0.5 + 50.0, v * n as f32 * 0.5 + 50.0, 6, 2, s ^ 0x3333) - 0.5;
            let wispy = fbm2d(u * n as f32 + warp_x * 6.0, v * n as f32 + warp_y * 6.0, 6, 4, s ^ 0x4444);
            // Round: isotropic fbm, thresholded toward discrete puffs.
            let round_raw = fbm2d(u * n as f32, v * n as f32, 6, 4, s ^ 0x6666);
            let round = (round_raw * 1.6 - 0.3).clamp(0.0, 1.0);
            let i = ((y * size + x) * 4) as usize;
            out[i] = to_u8(streaky);
            out[i + 1] = to_u8(wispy);
            out[i + 2] = to_u8(round);
            out[i + 3] = 255;
        }
    }
    out
}

/// 3D cumulus shape noise (3.3.2): R = Perlin-Worley composite, G/B/A = Worley fbm at increasing frequency.
/// `size`^3 `Rgba8Unorm`, tiles seamlessly on all three axes.
pub fn build_shape_rgba8(size: u32, seed: u64) -> Vec<u8> {
    let s = seed as u32;
    let n = size;
    let mut out = vec![0u8; (n * n * n * 4) as usize];
    for z in 0..n {
        for y in 0..n {
            for x in 0..n {
                let u = x as f32 / n as f32;
                let v = y as f32 / n as f32;
                let w = z as f32 / n as f32;
                let perlin = fbm3d(u, v, w, 4, 4, s ^ 0x1001);
                let w1 = worley3d(u, v, w, 4, s ^ 0x1002);
                let w2 = worley3d(u, v, w, 8, s ^ 0x1003);
                let w3 = worley3d(u, v, w, 16, s ^ 0x1004);
                let worley_fbm = (w1 * 0.625 + w2 * 0.25 + w3 * 0.125).clamp(0.0, 1.0);
                // Perlin-Worley (S6/S22): dilate Perlin with the inverted Worley term; negated form avoids
                // black blotches where Worley would otherwise exceed Perlin outright.
                let pw = ((perlin - (1.0 - worley_fbm)) / worley_fbm.max(0.08)).clamp(0.0, 1.0);
                let i = (((z * n + y) * n + x) * 4) as usize;
                out[i] = to_u8(pw);
                out[i + 1] = to_u8(w1);
                out[i + 2] = to_u8(w2);
                out[i + 3] = to_u8(w3);
            }
        }
    }
    out
}

/// 3D detail noise (3.3.2): RGB = three Worley octaves (erodes the shape's edges), A spare (255).
pub fn build_detail_rgba8(size: u32, seed: u64) -> Vec<u8> {
    let s = seed as u32;
    let n = size;
    let mut out = vec![0u8; (n * n * n * 4) as usize];
    for z in 0..n {
        for y in 0..n {
            for x in 0..n {
                let u = x as f32 / n as f32;
                let v = y as f32 / n as f32;
                let w = z as f32 / n as f32;
                let d1 = worley3d(u, v, w, 3, s ^ 0x2001);
                let d2 = worley3d(u, v, w, 6, s ^ 0x2002);
                let d3 = worley3d(u, v, w, 12, s ^ 0x2003);
                let i = (((z * n + y) * n + x) * 4) as usize;
                out[i] = to_u8(d1);
                out[i + 1] = to_u8(d2);
                out[i + 2] = to_u8(d3);
                out[i + 3] = 255;
            }
        }
    }
    out
}

/// 2D weather/coverage noise (3.3.4), `R8Unorm`-worthy but stored `Rgba8Unorm` for binding simplicity: a
/// raw [0,1] coverage field (coverage itself is applied dynamically in the shader via
/// `remap(noise, 1-coverage, 1, 0, 1)` so this texture never needs regenerating when `Environment.cloud_coverage`
/// changes). R = low-frequency Perlin-style gate, G = higher-frequency Perlin-Worley-style footprint detail.
pub fn build_weather_rgba8(size: u32, seed: u64) -> Vec<u8> {
    let s = seed as u32;
    let n = size as i32;
    let mut out = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let u = x as f32 / size as f32;
            let v = y as f32 / size as f32;
            let gate = fbm2d(u * n as f32 / 10.0, v * n as f32 / 10.0, 6, 3, s ^ 0x7001);
            let detail = (fbm2d(u * n as f32 / 3.0, v * n as f32 / 3.0, 6, 4, s ^ 0x7002) * 0.5 + worley2d(u, v, 10, s ^ 0x7003) * 0.5).clamp(0.0, 1.0);
            let combined = (gate * 0.7 + detail * 0.3).clamp(0.0, 1.0);
            let i = ((y * size + x) * 4) as usize;
            out[i] = to_u8(combined);
            out[i + 1] = to_u8(detail);
            out[i + 2] = 0;
            out[i + 3] = 255;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_noise_is_periodic() {
        let period = 6;
        let a = value_noise_2d(0.37, 2.9, period, 7);
        let b = value_noise_2d(0.37 + period as f32, 2.9, period, 7);
        assert!((a - b).abs() < 1e-4, "{a} vs {b}");
        let c = value_noise_3d(0.1, 0.2, 0.3, period, 7);
        let d = value_noise_3d(0.1, 0.2 + period as f32 * 2.0, 0.3, period, 7);
        assert!((c - d).abs() < 1e-4, "{c} vs {d}");
    }

    #[test]
    fn worley_is_periodic_and_bounded() {
        let freq = 5;
        let a = worley3d(0.42, 0.11, 0.9, freq, 3);
        let b = worley3d(0.42 + 1.0, 0.11, 0.9, freq, 3);
        assert!((a - b).abs() < 1e-4);
        for _ in 0..50 {
            assert!((0.0..=1.0).contains(&a));
        }
    }

    #[test]
    fn cirrus_texture_is_well_formed_and_not_degenerate() {
        let data = build_cirrus_rgba8(64, 1234);
        assert_eq!(data.len(), 64 * 64 * 4);
        let mut min_r = 255u8;
        let mut max_r = 0u8;
        for px in data.chunks(4) {
            min_r = min_r.min(px[0]);
            max_r = max_r.max(px[0]);
            assert_eq!(px[3], 255);
        }
        assert!(max_r > min_r + 20, "cirrus R channel should have real contrast: min {min_r} max {max_r}");
    }

    #[test]
    fn shape_and_detail_textures_have_correct_size_and_variance() {
        let n = 16u32;
        let shape = build_shape_rgba8(n, 55);
        assert_eq!(shape.len(), (n * n * n * 4) as usize);
        let (mut lo, mut hi) = (255u8, 0u8);
        for px in shape.chunks(4) {
            lo = lo.min(px[0]);
            hi = hi.max(px[0]);
        }
        assert!(hi > lo + 10, "shape R channel should vary: lo {lo} hi {hi}");
        let detail = build_detail_rgba8(n, 55);
        assert_eq!(detail.len(), (n * n * n * 4) as usize);
        let weather = build_weather_rgba8(32, 9);
        assert_eq!(weather.len(), 32 * 32 * 4);
    }
}

