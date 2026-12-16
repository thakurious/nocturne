//! Natural ground, stone, bark and asphalt PBR presets on the unit torus.

use super::super::kit::{mixc, sstep, Field, Pbr};
use super::super::TextureSet;
use super::{clampf, pack};
use crate::noise::{hash2f, pnoise2xy, pworley2xy_off};

/// Dark bituminous asphalt road surface: angular mineral aggregate stones embedded in binder, fine
/// sand grit, subtle undulation and occasional hairline sealed tar cracks.
pub fn asphalt(size: usize, seed: u32) -> TextureSet {
    let n = size.max(8);
    let nf = n as f32;
    let cells = 42i32;
    let t_cells = cells as f32;
    let mut pbr = Pbr::new(n);
    pbr.normal_strength = 2.4;
    pbr.cavity_gain = 3.6;
    pbr.cavity_radius = 2;
    let mut height = Vec::with_capacity(n * n);
    let mut albedo = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let binder = [0.115f32, 0.118, 0.125];
    let tar_col = [0.045, 0.045, 0.050];
    let stone_grey = [0.31f32, 0.31, 0.32];
    let stone_quartz = [0.46, 0.45, 0.42];
    let stone_warm = [0.37, 0.33, 0.28];
    let stone_dark = [0.20f32, 0.20, 0.22];
    for y in 0..n {
        let v = (y as f32 + 0.5) / nf;
        for x in 0..n {
            let u = (x as f32 + 0.5) / nf;
            let w1 = pnoise2xy(u * 9.0, v * 9.0, 9, 9, seed ^ 0x0101);
            let w2 = pnoise2xy(u * 9.0 + 4.1, v * 9.0 + 1.7, 9, 9, seed ^ 0x0202);
            let (f1, _f2, sid, _ox, _oy) =
                pworley2xy_off((u + 0.006 * w1) * t_cells, (v + 0.006 * w2) * t_cells, cells, cells, seed ^ 0x0303);
            let stone_core = 1.0 - sstep(0.17, 0.44, f1);
            let visible = sstep(0.12, 0.36, hash2f((sid * 97.0) as i32, 7, seed ^ 0x0404));
            let stone = stone_core * visible;
            // Aggregates rise as rounded crowns out of the binder.
            let dome = (1.0 - (f1 / 0.48).clamp(0.0, 1.0).powi(2)).max(0.0).sqrt();
            let low = pnoise2xy(u * 2.0, v * 2.0, 2, 2, seed ^ 0x0505);
            let fine = pnoise2xy(u * 72.0, v * 72.0, 72, 72, seed ^ 0x0606);
            let sand = pnoise2xy(u * 144.0, v * 144.0, 144, 144, seed ^ 0x0707);
            // Occasional sealed tar hairline crack: narrow band along a warped periodic zero-set.
            let cz = pnoise2xy(u * 4.0, v * 4.0, 4, 4, seed ^ 0x0808)
                + 0.55 * pnoise2xy(u * 9.0, v * 9.0, 9, 9, seed ^ 0x0909);
            let gate = sstep(0.50, 0.72, 0.5 + 0.5 * pnoise2xy(u * 3.0, v * 3.0, 3, 3, seed ^ 0x0A0A));
            let crack = (1.0 - sstep(0.0, 0.038, cz.abs())) * gate;
            let crack_ridge = sstep(0.020, 0.055, cz.abs()) * (1.0 - sstep(0.05, 0.085, cz.abs())) * gate;
            let h = 0.42
                + 0.045 * low
                + 0.14 * stone * (0.45 + 0.55 * dome)
                + 0.018 * fine
                + 0.010 * sand
                - 0.030 * crack
                + 0.012 * crack_ridge;
            height.push(h);
            let tone = hash2f((sid * 97.0) as i32, 13, seed ^ 0x0B0B);
            let base_stone = if tone < 0.34 {
                mixc(stone_dark, stone_grey, tone / 0.34)
            } else if tone < 0.68 {
                mixc(stone_grey, stone_warm, (tone - 0.34) / 0.34)
            } else {
                mixc(stone_warm, stone_quartz, (tone - 0.68) / 0.32)
            };
            let shade = 0.80 + 0.26 * dome + 0.10 * fine + 0.06 * sand;
            let sc = [
                clampf(base_stone[0] * shade, 0.10, 0.72),
                clampf(base_stone[1] * shade, 0.10, 0.72),
                clampf(base_stone[2] * shade, 0.10, 0.72),
            ];
            let bk = 0.86 + 0.18 * (fine * 0.5 + 0.5) + 0.10 * (sand * 0.5 + 0.5);
            let bc = [
                clampf(binder[0] * bk, 0.045, 0.28),
                clampf(binder[1] * bk, 0.045, 0.28),
                clampf(binder[2] * bk, 0.045, 0.30),
            ];
            let mut col = mixc(bc, sc, stone);
            // A few pale sand grains on top of the binder.
            let grain = sstep(0.72, 0.92, 0.5 + 0.5 * sand);
            col = mixc(col, [0.44, 0.42, 0.38], grain * 0.26 * (1.0 - stone * 0.5));
            col = mixc(col, tar_col, crack * 0.92);
            albedo.push([
                clampf(col[0], 0.025, 0.72),
                clampf(col[1], 0.025, 0.72),
                clampf(col[2], 0.025, 0.72),
            ]);
            let r_base = 0.86 + 0.06 * (fine * 0.5 + 0.5);
            let r_stone = (0.72 + 0.10 * tone + 0.04 * (fine * 0.5 + 0.5)).clamp(0.68, 0.86);
            let r = r_base + (r_stone - r_base) * stone;
            rough.push((r + (0.56 - r) * crack).clamp(0.52, 0.94));
            let ao_s = 0.88 + 0.12 * dome;
            ao.push(clampf((0.82 + (ao_s - 0.82) * stone) * (1.0 - 0.22 * crack), 0.40, 1.0));
        }
    }
    pbr.height = Field { n, d: height };
    pbr.albedo = albedo;
    pbr.rough = Field { n, d: rough };
    pbr.ao = Field { n, d: ao };
    pack(pbr)
}

/// Rain-slick asphalt with shallow puddle basins: glossy low-roughness water pools (`0.08-0.18`) carrying
/// a subtle iridescent oil-film hint over damp aggregate crowns (`roughness 0.62-0.78`).
pub fn wet_asphalt(size: usize, seed: u32) -> TextureSet {
    let n = size.max(8);
    let nf = n as f32;
    let cells = 42i32;
    let t_cells = cells as f32;
    let mut pbr = Pbr::new(n);
    pbr.normal_strength = 2.0;
    pbr.cavity_gain = 3.2;
    pbr.cavity_radius = 2;
    let mut height = Vec::with_capacity(n * n);
    let mut albedo = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let binder = [0.100f32, 0.105, 0.115];
    let stone_grey = [0.30f32, 0.31, 0.32];
    let stone_quartz = [0.46, 0.46, 0.44];
    let stone_warm = [0.36, 0.32, 0.27];
    let stone_dark = [0.18f32, 0.19, 0.21];
    let puddle_deep = [0.048, 0.058, 0.078];
    let puddle_sheen_a = [0.060, 0.090, 0.130];
    let puddle_sheen_b = [0.100, 0.075, 0.120];
    for y in 0..n {
        let v = (y as f32 + 0.5) / nf;
        for x in 0..n {
            let u = (x as f32 + 0.5) / nf;
            let w1 = pnoise2xy(u * 9.0, v * 9.0, 9, 9, seed ^ 0x0101);
            let w2 = pnoise2xy(u * 9.0 + 4.1, v * 9.0 + 1.7, 9, 9, seed ^ 0x0202);
            let (f1, _f2, sid, _ox, _oy) =
                pworley2xy_off((u + 0.006 * w1) * t_cells, (v + 0.006 * w2) * t_cells, cells, cells, seed ^ 0x0303);
            let visible = sstep(0.12, 0.36, hash2f((sid * 97.0) as i32, 7, seed ^ 0x0404));
            let stone = (1.0 - sstep(0.17, 0.44, f1)) * visible;
            let dome = (1.0 - (f1 / 0.48).clamp(0.0, 1.0).powi(2)).max(0.0).sqrt();
            let low = pnoise2xy(u * 2.0, v * 2.0, 2, 2, seed ^ 0x0505);
            let low2 = pnoise2xy(u * 4.0, v * 4.0, 4, 4, seed ^ 0x0606);
            let fine = pnoise2xy(u * 72.0, v * 72.0, 72, 72, seed ^ 0x0707);
            let sand = pnoise2xy(u * 144.0, v * 144.0, 144, 144, seed ^ 0x0808);
            // Puddle basin field: low-frequency basin fills with smooth margin; crowns stay damp.
            let basin = 0.62 * (low * 0.5 + 0.5) + 0.38 * (low2 * 0.5 + 0.5) + 0.06 * (fine * 0.5 + 0.5);
            let puddle = sstep(0.50, 0.60, basin);
            let ripple = pnoise2xy(u * 14.0, v * 14.0, 14, 14, seed ^ 0x0909);
            let irid_n = pnoise2xy(u * 5.0, v * 5.0, 5, 5, seed ^ 0x0A0A);
            let irid = sstep(0.52, 0.78, 0.5 + 0.5 * irid_n) * puddle;
            let ground_h = 0.43
                + 0.040 * low
                + 0.13 * stone * (0.45 + 0.55 * dome)
                + 0.015 * fine
                + 0.008 * sand;
            let water_h = 0.425 + 0.010 * ripple + 0.004 * low;
            let h = ground_h + (water_h - ground_h) * puddle;
            height.push(h);
            let tone = hash2f((sid * 97.0) as i32, 13, seed ^ 0x0B0B);
            let base_stone = if tone < 0.34 {
                mixc(stone_dark, stone_grey, tone / 0.34)
            } else if tone < 0.68 {
                mixc(stone_grey, stone_warm, (tone - 0.34) / 0.34)
            } else {
                mixc(stone_warm, stone_quartz, (tone - 0.68) / 0.32)
            };
            let shade = 0.80 + 0.26 * dome + 0.10 * fine + 0.06 * sand;
            let sc = [
                clampf(base_stone[0] * shade, 0.08, 0.58),
                clampf(base_stone[1] * shade, 0.08, 0.58),
                clampf(base_stone[2] * shade, 0.08, 0.58),
            ];
            let bk = 0.86 + 0.18 * (fine * 0.5 + 0.5) + 0.10 * (sand * 0.5 + 0.5);
            let bc = [
                clampf(binder[0] * bk, 0.035, 0.22),
                clampf(binder[1] * bk, 0.035, 0.22),
                clampf(binder[2] * bk, 0.035, 0.24),
            ];
            let mut crown = mixc(bc, sc, stone);
            let grain = sstep(0.72, 0.92, 0.5 + 0.5 * sand);
            crown = mixc(crown, [0.44, 0.43, 0.40], grain * 0.28 * (1.0 - stone * 0.5));
            // Wet darkening on the crowns.
            crown = [crown[0] * 0.90, crown[1] * 0.92, crown[2] * 0.95];
            // Puddle water: deep blue-grey with a subtle thin-film oil sheen tint.
            let sheen = mixc(puddle_sheen_a, puddle_sheen_b, 0.5 + 0.5 * irid_n);
            let mut pool = mixc(puddle_deep, sheen, 0.50 * irid + 0.24 * (ripple * 0.5 + 0.5));
            pool = mixc(pool, [0.065, 0.085, 0.115], 0.25 * puddle);
            let col = mixc(crown, pool, puddle);
            albedo.push([
                clampf(col[0], 0.025, 0.58),
                clampf(col[1], 0.025, 0.58),
                clampf(col[2], 0.025, 0.58),
            ]);
            let r_crown = (0.62
                + 0.12 * (low * 0.5 + 0.5)
                + 0.04 * (fine * 0.5 + 0.5)
                + 0.02 * stone * dome)
                .clamp(0.62, 0.78);
            let r_pool = (0.08 + 0.08 * (ripple * 0.5 + 0.5) + 0.02 * irid).clamp(0.08, 0.18);
            rough.push(r_crown + (r_pool - r_crown) * puddle);
            let ao_crown = (0.86 + 0.14 * stone * dome) * (0.92 + 0.08 * (low * 0.5 + 0.5));
            let ao_pool = 0.95 + 0.05 * (ripple * 0.5 + 0.5);
            ao.push(clampf(ao_crown + (ao_pool - ao_crown) * puddle, 0.40, 1.0));
        }
    }
    pbr.height = Field { n, d: height };
    pbr.albedo = albedo;
    pbr.rough = Field { n, d: rough };
    pbr.ao = Field { n, d: ao };
    pack(pbr)
}

/// Fractured boulder/cliff granite: interlocking quartz, feldspar and mica crystals, multi-scale
/// stratified cleavage planes, hairline fracture crevices and crevice AO.
pub fn granite_rock(size: usize, seed: u32) -> TextureSet {
    let n = size.max(8);
    let nf = n as f32;
    let cells = 32i32;
    let t_cells = cells as f32;
    let mut pbr = Pbr::new(n);
    pbr.normal_strength = 3.0;
    pbr.cavity_gain = 4.0;
    pbr.cavity_radius = 3;
    let mut height = Vec::with_capacity(n * n);
    let mut albedo = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let quartz = [0.70f32, 0.68, 0.64];
    let feldspar = [0.66, 0.54, 0.48];
    let grey = [0.36, 0.37, 0.39];
    let mica = [0.13, 0.13, 0.15];
    let crack_col = [0.11, 0.10, 0.095];
    for y in 0..n {
        let v = (y as f32 + 0.5) / nf;
        for x in 0..n {
            let u = (x as f32 + 0.5) / nf;
            let w = pnoise2xy(u * 5.0, v * 5.0, 5, 5, seed ^ 0x0101);
            let (f1, f2, cid, _ox, _oy) = pworley2xy_off(
                (u + 0.012 * w) * t_cells,
                (v + 0.006 * w) * t_cells,
                cells,
                cells,
                seed ^ 0x0303,
            );
            let grain_edge = 1.0 - sstep(0.02, 0.18, f2 - f1);
            let dome = (1.0 - (f1 / 0.74).clamp(0.0, 1.0).powi(2)).max(0.0).sqrt();
            let rock = pnoise2xy(u * 5.0, v * 5.0, 5, 5, seed ^ 0x0404);
            let rock01 = rock * 0.5 + 0.5;
            // Stratified cleavage planes: anisotropic band + warped hairline fractures.
            let strat_a = pnoise2xy(u * 8.0, v * 28.0, 8, 28, seed ^ 0x0505);
            let strata = (0.5 + 0.5 * (strat_a * 0.70 + rock * 0.30)).powf(1.3);
            let fz = pnoise2xy(u * 4.0 + 0.45 * w, v * 5.0 + 0.25 * w, 4, 5, seed ^ 0x0707)
                + 0.45 * strat_a;
            let crevice_gate = sstep(0.48, 0.70, rock01);
            let frac = (1.0 - sstep(0.0, 0.040, fz.abs())) * crevice_gate;
            let fz2 = pnoise2xy(u * 9.0 + 0.30 * w, v * 8.0, 9, 8, seed ^ 0x0909);
            let frac2 = (1.0 - sstep(0.0, 0.032, fz2.abs())) * sstep(0.50, 0.78, rock01);
            let micro = pnoise2xy(u * 96.0, v * 96.0, 96, 96, seed ^ 0x0C0C);
            let h = 0.48
                + 0.13 * rock
                + 0.075 * (strata - 0.5)
                + 0.040 * dome * (0.3 + 0.7 * hash2f(cid as i32, 1, seed))
                + 0.018 * micro
                - 0.018 * grain_edge
                - 0.11 * frac
                - 0.055 * frac2;
            height.push(h);
            let cidh = hash2f(cid as i32, 5, seed ^ 0x1111);
            let cid2 = hash2f(cid as i32, 7, seed ^ 0x1112);
            let crystal = if cidh < 0.26 {
                mixc(quartz, [0.80, 0.78, 0.74], cid2)
            } else if cidh < 0.46 {
                mixc(feldspar, [0.73, 0.62, 0.56], cid2)
            } else if cidh < 0.68 {
                mixc(grey, [0.46, 0.47, 0.48], cid2)
            } else if cidh < 0.86 {
                mixc(grey, mica, (cidh - 0.68) / 0.18)
            } else {
                mixc(mica, [0.24, 0.24, 0.26], (cidh - 0.86) / 0.14)
            };
            let shade = 0.72 + 0.34 * rock01 + 0.22 * (strata - 0.5) + 0.12 * micro - 0.16 * grain_edge;
            let mut col = [
                clampf(crystal[0] * shade, 0.05, 0.80),
                clampf(crystal[1] * shade, 0.05, 0.80),
                clampf(crystal[2] * shade, 0.05, 0.80),
            ];
            col = mixc(col, crack_col, clampf(frac * 0.90 + frac2 * 0.74, 0.0, 0.95));
            // Lichen/iron-stain patch variation.
            let stain = sstep(0.58, 0.80, 0.5 + 0.5 * pnoise2xy(u * 4.0, v * 4.0, 4, 4, seed ^ 0x1212));
            col = mixc(col, [0.44, 0.36, 0.26], stain * 0.20);
            albedo.push(col);
            let r_crystal = if cidh < 0.26 { 0.63 } else if cidh < 0.46 { 0.72 } else { 0.80 };
            let r = (r_crystal + 0.10 * rock01 + 0.05 * (micro * 0.5 + 0.5) + 0.09 * frac + 0.05 * frac2)
                .clamp(0.60, 0.93);
            rough.push(r);
            let ao_v = (0.92 + 0.08 * dome) * (1.0 - 0.38 * frac - 0.20 * frac2) * (1.0 - 0.08 * grain_edge);
            ao.push(clampf(ao_v, 0.38, 1.0));
        }
    }
    pbr.height = Field { n, d: height };
    pbr.albedo = albedo;
    pbr.rough = Field { n, d: rough };
    pbr.ao = Field { n, d: ao };
    pack(pbr)
}

/// Furrowed tree bark: vertically running oak/pine ridges and deep dark fissures, broken horizontal
/// lenticel cracks, fine fibrous grain and pale grey-green lichen flecks.
pub fn tree_bark(size: usize, seed: u32) -> TextureSet {
    let n = size.max(8);
    let nf = n as f32;
    let mut pbr = Pbr::new(n);
    pbr.normal_strength = 3.2;
    pbr.cavity_gain = 4.2;
    pbr.cavity_radius = 3;
    let mut height = Vec::with_capacity(n * n);
    let mut albedo = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let bark_dark = [0.10f32, 0.075, 0.055];
    let bark_mid = [0.24, 0.175, 0.12];
    let bark_light = [0.33, 0.25, 0.175];
    let fissure_col = [0.050, 0.040, 0.032];
    let lichen_col = [0.52, 0.55, 0.44];
    for y in 0..n {
        let v = (y as f32 + 0.5) / nf;
        for x in 0..n {
            let u = (x as f32 + 0.5) / nf;
            let warp_u = 0.055 * pnoise2xy(u * 3.0, v * 2.0, 3, 2, seed ^ 0x0101)
                + 0.025 * pnoise2xy(u * 6.0, v * 4.0, 6, 4, seed ^ 0x0202);
            let warp_v = 0.05 * pnoise2xy(u * 2.0, v * 3.0, 2, 3, seed ^ 0x0303);
            let ridge_ph = (u + warp_u) * 11.0 + 0.42 * pnoise2xy(u * 3.0, (v + warp_v) * 2.0, 3, 2, seed ^ 0x0404);
            let ridge = (0.5 + 0.5 * (std::f32::consts::TAU * ridge_ph).cos()).powf(0.88);
            let ridge2_ph = (u - 0.5 * warp_u) * 23.0 + 0.4 * pnoise2xy(u * 5.0, v * 4.0, 5, 4, seed ^ 0x0505);
            let ridge2 = (0.5 + 0.5 * (std::f32::consts::TAU * ridge2_ph).cos()).powf(0.8);
            let breakup = pnoise2xy(u * 5.0, v * 7.0, 5, 7, seed ^ 0x0606);
            let ridge_break = 0.74 + 0.26 * (0.5 + 0.5 * pnoise2xy(u * 16.0, v * 7.0, 16, 7, seed ^ 0x0D0D));
            let ridge = ridge * ridge_break;
            let fissure_gate = 0.62 + 0.38 * (0.5 + 0.5 * pnoise2xy(u * 7.0, v * 5.0, 7, 5, seed ^ 0x0E0E));
            let fissure = (1.0 - sstep(0.03, 0.26, ridge * (0.82 + 0.18 * ridge2))) * fissure_gate;
            // Horizontal lenticel cracks: thin dashes elongated along U.
            let lent_n = pnoise2xy(u * 7.0, v * 42.0, 7, 42, seed ^ 0x0707);
            let lent_gate = sstep(0.55, 0.78, 0.5 + 0.5 * pnoise2xy(u * 4.0, v * 5.0, 4, 5, seed ^ 0x0808));
            let lenticel = (1.0 - sstep(0.0, 0.075, lent_n.abs())) * lent_gate;
            let fiber = pnoise2xy(u * 44.0, v * 12.0, 44, 12, seed ^ 0x0909);
            let fine = pnoise2xy(u * 96.0, v * 64.0, 96, 64, seed ^ 0x0A0A);
            let h = 0.28
                + 0.40 * ridge
                + 0.13 * ridge2 * (0.4 + 0.6 * ridge)
                + 0.055 * breakup
                + 0.035 * fiber
                + 0.015 * fine
                - 0.16 * fissure
                - 0.055 * lenticel;
            height.push(h);
            let ridge_shade = clampf(0.10 + 0.90 * ridge, 0.0, 1.0);
            let mut col = if ridge_shade < 0.55 {
                mixc(bark_dark, bark_mid, ridge_shade / 0.55)
            } else {
                mixc(bark_mid, bark_light, (ridge_shade - 0.55) / 0.45)
            };
            let shade = 0.80 + 0.24 * (fiber * 0.5 + 0.5) + 0.12 * fine + 0.14 * breakup;
            col = [col[0] * shade, col[1] * shade, col[2] * shade];
            col = mixc(col, fissure_col, clampf(fissure * 0.82 + lenticel * 0.68, 0.0, 0.94));
            let lichen_gate = 0.5 + 0.5 * pnoise2xy(u * 4.0, v * 4.0, 4, 4, seed ^ 0x0B0B);
            let lichen_fine = 0.5 + 0.5 * pnoise2xy(u * 32.0, v * 32.0, 32, 32, seed ^ 0x0C0C);
            let lichen = sstep(0.72, 0.88, lichen_gate * 0.65 + lichen_fine * 0.35) * (1.0 - fissure * 0.5) * 0.50;
            col = mixc(col, lichen_col, lichen);
            albedo.push([
                clampf(col[0], 0.035, 0.68),
                clampf(col[1], 0.030, 0.68),
                clampf(col[2], 0.025, 0.62),
            ]);
            let r = (0.86 + 0.06 * (fiber * 0.5 + 0.5) + 0.04 * lichen + 0.04 * fissure - 0.04 * ridge)
                .clamp(0.80, 0.97);
            rough.push(r);
            let ao_v = (0.45 + 0.55 * ridge_shade) * (1.0 - 0.30 * fissure) * (1.0 - 0.18 * lenticel);
            ao.push(clampf(ao_v, 0.32, 1.0));
        }
    }
    pbr.height = Field { n, d: height };
    pbr.albedo = albedo;
    pbr.rough = Field { n, d: rough };
    pbr.ao = Field { n, d: ao };
    pack(pbr)
}

/// Wind-sculpted sand ripples: asymmetric sinuous crests (gentle stoss slope, sharp lee drop), finer
/// cross-ripples, warm mineral sand variation and fine sparkling quartz grain micro-facets.
pub fn sand_ripples(size: usize, seed: u32) -> TextureSet {
    let n = size.max(8);
    let nf = n as f32;
    let mut pbr = Pbr::new(n);
    pbr.normal_strength = 2.5;
    pbr.cavity_gain = 3.2;
    pbr.cavity_radius = 3;
    let mut height = Vec::with_capacity(n * n);
    let mut albedo = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let trough_col = [0.58f32, 0.48, 0.34];
    let crest_col = [0.82, 0.72, 0.53];
    let dark_grain = [0.36, 0.28, 0.20];
    let quartz_speck = [0.94, 0.92, 0.84];
    for y in 0..n {
        let v = (y as f32 + 0.5) / nf;
        for x in 0..n {
            let u = (x as f32 + 0.5) / nf;
            let warp1 = pnoise2xy(u * 2.0, v * 2.0, 2, 2, seed ^ 0x0101);
            let warp2 = pnoise2xy(u * 4.0, v * 4.0, 4, 4, seed ^ 0x0202);
            let cross = pnoise2xy(u * 5.0, v * 9.0, 5, 9, seed ^ 0x0303);
            let phase = v * 7.0 + 0.55 * warp1 + 0.22 * warp2 + 0.10 * cross;
            let t = phase.rem_euclid(1.0);
            // Wind ripple: rises slowly along t, steep lee drop at t -> 1.
            let crest = t.powf(1.75);
            let fine_ripple_ph = phase * 2.0 + 0.35 * pnoise2xy(u * 7.0, v * 7.0, 7, 7, seed ^ 0x0404);
            let fine_ripple = (0.5 + 0.5 * (std::f32::consts::TAU * fine_ripple_ph).cos()).powf(1.6);
            let snd = pnoise2xy(u * 2.0, v * 3.0, 2, 3, seed ^ 0x0505);
            let fine = pnoise2xy(u * 64.0, v * 64.0, 64, 64, seed ^ 0x0606);
            let grain = pnoise2xy(u * 172.0, v * 172.0, 172, 172, seed ^ 0x0707);
            let speck = sstep(0.72, 0.94, 0.5 + 0.5 * pnoise2xy(u * 220.0, v * 220.0, 220, 220, seed ^ 0x0808));
            let h = 0.34
                + 0.40 * crest
                + 0.075 * fine_ripple * (0.4 + 0.6 * crest)
                + 0.045 * snd
                + 0.020 * fine
                + 0.010 * grain
                + 0.012 * speck;
            height.push(h);
            let t01 = clampf(crest, 0.0, 1.0);
            let mut col = mixc(trough_col, crest_col, sstep(0.08, 0.85, t01));
            col = mixc(col, [0.72, 0.61, 0.44], 0.30 * fine_ripple);
            let shade = 0.92 + 0.12 * (snd * 0.5 + 0.5) + 0.08 * fine;
            col = [col[0] * shade, col[1] * shade, col[2] * shade];
            let dg = sstep(0.56, 0.82, 0.5 + 0.5 * grain) * (1.0 - speck) * 0.32;
            col = mixc(col, dark_grain, dg);
            col = mixc(col, quartz_speck, speck * 0.85);
            albedo.push([
                clampf(col[0], 0.20, 0.88),
                clampf(col[1], 0.16, 0.84),
                clampf(col[2], 0.11, 0.76),
            ]);
            let r = (0.80
                - 0.06 * t01
                + 0.05 * (fine * 0.5 + 0.5)
                - 0.10 * speck
                + 0.04 * dg)
                .clamp(0.64, 0.90);
            rough.push(r);
            let ao_v = (0.74 + 0.26 * t01) * (0.96 + 0.04 * (snd * 0.5 + 0.5));
            ao.push(clampf(ao_v, 0.50, 1.0));
        }
    }
    pbr.height = Field { n, d: height };
    pbr.albedo = albedo;
    pbr.rough = Field { n, d: rough };
    pbr.ao = Field { n, d: ao };
    pack(pbr)
}

/// Dried cracked mud: polygonal desiccation plates with subtly domed centres, curled-up pale rims,
/// deep narrow dry fissures and secondary hairlines across an earthy clay crust.
pub fn cracked_mud(size: usize, seed: u32) -> TextureSet {
    let n = size.max(8);
    let nf = n as f32;
    let cols = 6i32;
    let rows = 5i32;
    let mut pbr = Pbr::new(n);
    pbr.normal_strength = 3.0;
    pbr.cavity_gain = 4.2;
    pbr.cavity_radius = 3;
    let mut height = Vec::with_capacity(n * n);
    let mut albedo = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let clay_dark = [0.47f32, 0.35, 0.23];
    let clay_light = [0.68, 0.56, 0.40];
    let rim_col = [0.74, 0.63, 0.47];
    let fissure_col = [0.18, 0.13, 0.085];
    for y in 0..n {
        let v = (y as f32 + 0.5) / nf;
        for x in 0..n {
            let u = (x as f32 + 0.5) / nf;
            let w1 = pnoise2xy(u * 3.0, v * 3.0, 3, 3, seed ^ 0x0101);
            let w2 = pnoise2xy(u * 3.0 + 4.7, v * 3.0 + 1.9, 3, 3, seed ^ 0x0202);
            let (f1, f2, cid, _ox, _oy) = pworley2xy_off(
                (u + 0.055 * w1) * cols as f32,
                (v + 0.055 * w2) * rows as f32,
                cols,
                rows,
                seed ^ 0x0303,
            );
            let ed = (f2 - f1).max(0.0);
            let chip = 0.05 * pnoise2xy(u * 32.0, v * 32.0, 32, 32, seed ^ 0x0404);
            let ed_c = (ed + chip).max(0.0);
            let plate = sstep(0.012, 0.14, ed_c);
            let rim = sstep(0.055, 0.17, ed_c) * (1.0 - sstep(0.17, 0.42, ed_c));
            let dome = (1.0 - (f1 / 0.86).clamp(0.0, 1.0).powi(2)).max(0.0).sqrt();
            // Secondary hairline desiccation network.
            let (g1, g2, _gid, _gox, _goy) =
                pworley2xy_off((u + 0.02 * w1) * 15.0, (v + 0.02 * w2) * 13.0, 15, 13, seed ^ 0x0505);
            let hairline = (1.0 - sstep(0.012, 0.045, (g2 - g1).max(0.0))) * sstep(0.35, 0.62, ed_c + 0.1);
            let fine = pnoise2xy(u * 56.0, v * 56.0, 56, 56, seed ^ 0x0606);
            let grit = pnoise2xy(u * 112.0, v * 112.0, 112, 112, seed ^ 0x0707);
            let h = 0.18
                + 0.36 * plate
                + 0.15 * rim
                + 0.07 * dome * plate
                + 0.045 * (cid - 0.5) * plate
                + 0.030 * fine
                + 0.012 * grit
                - 0.035 * hairline;
            height.push(h);
            let id = hash2f(cid as i32, 3, seed ^ 0x0808);
            let t = clampf(0.35 * id + 0.30 * (fine * 0.5 + 0.5) + 0.22 * edge_fade(ed_c) + 0.13 * (w1 * 0.5 + 0.5), 0.0, 1.0);
            let mut col = mixc(clay_dark, clay_light, t);
            col = mixc(col, rim_col, clampf(rim * 0.55 + (1.0 - plate) * 0.12, 0.0, 0.75));
            let shade = 0.88 + 0.16 * (fine * 0.5 + 0.5) + 0.08 * grit;
            col = [col[0] * shade, col[1] * shade, col[2] * shade];
            let crack_w = clampf((1.0 - plate) * 0.92 + hairline * 0.48, 0.0, 0.95);
            col = mixc(col, fissure_col, crack_w);
            albedo.push([
                clampf(col[0], 0.08, 0.78),
                clampf(col[1], 0.06, 0.68),
                clampf(col[2], 0.04, 0.54),
            ]);
            let r = (0.87 + 0.05 * (fine * 0.5 + 0.5) + 0.04 * rim + 0.03 * (1.0 - plate)).clamp(0.84, 0.96);
            rough.push(r);
            let ao_v = (0.44 + 0.56 * plate) * (0.88 + 0.12 * rim) * (1.0 - 0.18 * hairline);
            ao.push(clampf(ao_v, 0.32, 1.0));
        }
    }
    pbr.height = Field { n, d: height };
    pbr.albedo = albedo;
    pbr.rough = Field { n, d: rough };
    pbr.ao = Field { n, d: ao };
    pack(pbr)
}

#[inline]
fn edge_fade(ed: f32) -> f32 {
    sstep(0.05, 0.55, ed)
}
