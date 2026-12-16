//! Masonry, architectural and ceramic PBR presets on the unit torus.

use super::super::kit::{mixc, sstep, Field, Pbr};
use super::super::TextureSet;
use super::{clampf, pack};
use crate::noise::{hash2f, pfbm2xy, pnoise2xy, pworley2xy_off};

/// Flemish-bond brickwork: alternating full stretchers and short headers in running courses, kiln-fired
/// terracotta-to-clinker hue variation, recessed pale lime mortar and chipped arrises.
pub fn flemish_brick(size: usize, seed: u32) -> TextureSet {
    let n = size.max(8);
    let nf = n as f32;
    let rows = 10i32;
    let units = 12i32; // 4 blocks of (header 1 + stretcher 2) per tile
    let t_rows = rows as f32;
    let t_units = units as f32;
    let mut pbr = Pbr::new(n);
    pbr.normal_strength = 2.7;
    pbr.cavity_gain = 4.0;
    pbr.cavity_radius = 3;
    let mut height = Vec::with_capacity(n * n);
    let mut albedo = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let clinker = [0.26f32, 0.11, 0.08];
    let terracotta = [0.56, 0.26, 0.15];
    let burnt = [0.66, 0.36, 0.20];
    let mortar_col = [0.56, 0.52, 0.44];
    for y in 0..n {
        let v = (y as f32 + 0.5) / nf;
        let vc = v * t_rows + 0.37;
        let row = vc.floor() as i32;
        let fv = vc - row as f32;
        let rm = row.rem_euclid(rows);
        let shift = 0.5 + 1.5 * (rm & 1) as f32;
        for x in 0..n {
            let u = (x as f32 + 0.5) / nf;
            let uc = u * t_units + shift;
            let period = uc.rem_euclid(3.0);
            let block = (uc / 3.0).floor() as i32;
            let is_header = period < 1.0;
            // Distance (in units) to the nearest vertical joint at period = 0 or 1.
            let du_units = if is_header {
                period.min(1.0 - period)
            } else {
                (period - 1.0).min(3.0 - period)
            };
            let dv = fv.min(1.0 - fv) / t_rows;
            let du = du_units / t_units;
            let chip = 0.0016 * pnoise2xy(u * 46.0, v * 46.0, 46, 46, seed ^ 0x0101)
                + 0.0008 * pnoise2xy(u * 96.0, v * 96.0, 96, 96, seed ^ 0x0202);
            let d = (du.min(dv) + chip).max(0.0);
            let stone = sstep(0.0022, 0.0062, d);
            let bevel = sstep(0.0035, 0.014, d);
            let cell = block.rem_euclid(4) * 2 + is_header as i32;
            let id = hash2f(cell, rm, seed ^ 0x1111);
            let id2 = hash2f(cell, rm, seed ^ 0x2222);
            let grain = pnoise2xy(u * 56.0, v * 56.0, 56, 56, seed ^ 0x3333);
            let mottle = pfbm2xy(u * 6.0, v * 6.0, 6, 6, seed ^ 0x4444, 2, 0.5);
            let mort_n = pnoise2xy(u * 44.0, v * 44.0, 44, 44, seed ^ 0x5555);
            let fire = clampf(0.55 * id + 0.30 * id2 + 0.22 * (mottle * 0.5 + 0.5), 0.0, 1.0);
            let base = if fire < 0.42 {
                mixc(clinker, terracotta, fire / 0.42)
            } else {
                mixc(terracotta, burnt, (fire - 0.42) / 0.58)
            };
            let shade = 0.84 + 0.20 * (grain * 0.5 + 0.5) + 0.10 * (mottle * 0.5 + 0.5) - 0.10 * (1.0 - bevel);
            let mut bc = [
                clampf(base[0] * shade, 0.08, 0.74),
                clampf(base[1] * shade, 0.05, 0.56),
                clampf(base[2] * shade, 0.04, 0.40),
            ];
            // Chipped / spalled corners show paler fired clay.
            let chip_patch = sstep(0.62, 0.80, 0.5 * (mottle * 0.5 + 0.5) + 0.35 * (grain * 0.5 + 0.5) + 0.25 * (1.0 - bevel))
                * (1.0 - bevel * 0.5);
            bc = mixc(bc, [0.68, 0.48, 0.32], chip_patch * 0.45);
            let mk = 0.88 + 0.24 * (mort_n * 0.5 + 0.5);
            let mc = [
                clampf(mortar_col[0] * mk, 0.20, 0.72),
                clampf(mortar_col[1] * mk, 0.18, 0.68),
                clampf(mortar_col[2] * mk, 0.15, 0.62),
            ];
            albedo.push(mixc(mc, bc, stone));
            let brick_h = 0.60
                + 0.05 * (id - 0.5)
                + 0.14 * bevel
                + 0.035 * grain
                + 0.025 * mottle
                - 0.035 * chip_patch;
            let mort_h = 0.24 + 0.03 * mort_n;
            height.push(mort_h + (brick_h - mort_h) * stone);
            let r_brick = (0.74 + 0.10 * id2 + 0.04 * (grain * 0.5 + 0.5) + 0.03 * chip_patch)
                .clamp(0.72, 0.88);
            rough.push(0.94 + (r_brick - 0.94) * stone);
            let ao_s = 0.88 + 0.12 * bevel;
            ao.push((0.58 + (ao_s - 0.58) * stone) * (1.0 - 0.10 * chip_patch * stone));
        }
    }
    pbr.height = Field { n, d: height };
    pbr.albedo = albedo;
    pbr.rough = Field { n, d: rough };
    pbr.ao = Field { n, d: ao };
    pack(pbr)
}

/// Curved Mediterranean clay barrel/mission roof tiles: convex cover shells beside shallow pans, overlapping
/// courses with drip lips near the eave, warm sun-baked terracotta with soot and lichen weathering.
pub fn clay_roof_tiles(size: usize, seed: u32) -> TextureSet {
    let n = size.max(8);
    let nf = n as f32;
    let cols = 8i32;
    let rows = 6i32;
    let t_cols = cols as f32;
    let t_rows = rows as f32;
    let mut pbr = Pbr::new(n);
    pbr.normal_strength = 3.0;
    pbr.cavity_gain = 4.0;
    pbr.cavity_radius = 3;
    let mut height = Vec::with_capacity(n * n);
    let mut albedo = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let fired_dark = [0.33f32, 0.12, 0.075];
    let sun_clay = [0.64, 0.29, 0.15];
    let pale_clay = [0.72, 0.43, 0.24];
    let soot_col = [0.11, 0.075, 0.055];
    let lichen_col = [0.46, 0.49, 0.39];
    for y in 0..n {
        let v = (y as f32 + 0.5) / nf;
        let vc = v * t_rows + 0.37;
        let row = vc.floor() as i32;
        let fv = vc - row as f32;
        let rm = row.rem_euclid(rows);
        for x in 0..n {
            let u = (x as f32 + 0.5) / nf;
            let uc = u * t_cols + 0.5;
            let col = uc.floor() as i32;
            let fx = uc - col as f32;
            let cm = col.rem_euclid(cols);
            let id = hash2f(cm, rm, seed ^ 0x1111);
            let id2 = hash2f(cm, rm, seed ^ 0x2222);
            let chip = 0.04 * pnoise2xy(u * 48.0, v * 48.0, 48, 48, seed ^ 0x0101)
                + 0.015 * pnoise2xy(u * 96.0, v * 96.0, 96, 96, seed ^ 0x0202);
            // One cover shell (convex barrel) + concave pan per tile module.
            let (x_prof, cover) = if fx < 0.65 {
                let t = fx / 0.65;
                let tube = (1.0 - (2.0 * t - 1.0).powi(2)).max(0.0).sqrt();
                (0.18 + 0.52 * tube, true)
            } else {
                let t = (fx - 0.65) / 0.35;
                (0.15 + 0.10 * (std::f32::consts::PI * t).sin(), false)
            };
            // Overlapping sawtooth courses along +V, with a rolled drip lip at the exposed lower edge.
            let prof_v = 0.30 + 0.46 * fv.powf(0.92) + 0.05 * (id2 - 0.5);
            let lip = (-((fv - 0.93) / 0.045).powi(2)).exp() * 0.075;
            let side_groove = (1.0 - sstep(0.0, 0.035, fx.min(1.0 - fx))) * 0.06;
            let fine = pnoise2xy(u * 72.0, v * 72.0, 72, 72, seed ^ 0x0303);
            let h = x_prof + prof_v + lip - side_groove + 0.035 * (id - 0.5) + chip + 0.018 * fine;
            height.push(h);
            let firing = clampf(0.45 * id + 0.30 * id2 + 0.25 * (fv * 0.7 + 0.3), 0.0, 1.0);
            let mut base = if firing < 0.55 {
                mixc(fired_dark, sun_clay, firing / 0.55)
            } else {
                mixc(sun_clay, pale_clay, (firing - 0.55) / 0.45)
            };
            let wash = 0.5 + 0.5 * pfbm2xy(u * 5.0, v * 5.0, 5, 5, seed ^ 0x0404, 3, 0.5);
            let damp = (1.0 - sstep(0.20, 0.55, x_prof)) * 0.55 + (1.0 - sstep(0.0, 0.35, fv)) * 0.35;
            let soot = sstep(0.46, 0.78, wash * 0.62 + damp * 0.38 + 0.10 * (id - 0.5));
            let lichen_gate = 0.5 + 0.5 * pnoise2xy(u * 3.0, v * 3.0, 3, 3, seed ^ 0x0505);
            let lichen_tex = 0.5 + 0.5 * pnoise2xy(u * 36.0, v * 36.0, 36, 36, seed ^ 0x0606);
            let lichen = sstep(0.70, 0.86, lichen_gate * 0.62 + lichen_tex * 0.38) * 0.55;
            let shade = 0.86 + 0.22 * (fine * 0.5 + 0.5) + 0.10 * (wash - 0.5);
            base = [base[0] * shade, base[1] * shade, base[2] * shade];
            base = mixc(base, soot_col, soot * 0.62);
            base = mixc(base, lichen_col, lichen * (1.0 - soot * 0.5));
            // Exposed lip edges catch dry lighter clay.
            base = mixc(base, [0.76, 0.54, 0.34], sstep(0.60, 0.92, fv) * 0.14 * (1.0 - soot));
            albedo.push([
                clampf(base[0], 0.05, 0.78),
                clampf(base[1], 0.04, 0.58),
                clampf(base[2], 0.03, 0.42),
            ]);
            let r_tile = (0.72 + 0.12 * id + 0.08 * soot + 0.05 * lichen + 0.03 * (fine * 0.5 + 0.5))
                .clamp(0.70, 0.92);
            rough.push(r_tile);
            let ao_v = 0.50 + 0.50 * sstep(0.0, 0.32, fv);
            let ao_x = if cover { 0.92 + 0.08 * sstep(0.15, 0.45, x_prof) } else { 0.62 };
            ao.push(clampf(ao_v * ao_x * (1.0 - 0.22 * soot), 0.35, 1.0));
        }
    }
    pbr.height = Field { n, d: height };
    pbr.albedo = albedo;
    pbr.rough = Field { n, d: rough };
    pbr.ao = Field { n, d: ao };
    pack(pbr)
}

/// Weathered terracotta stucco: sun-washed ochre/clay lime render with soft trowel relief, vertical rain
/// wash streaking, pale lime bloom, fine aggregate grit and hairline settlement cracks.
pub fn terracotta_stucco(size: usize, seed: u32) -> TextureSet {
    let n = size.max(8);
    let nf = n as f32;
    let mut pbr = Pbr::new(n);
    pbr.normal_strength = 1.15;
    pbr.cavity_gain = 2.6;
    pbr.cavity_radius = 4;
    let mut height = Vec::with_capacity(n * n);
    let mut albedo = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let clay = [0.60f32, 0.35, 0.25];
    let ochre = [0.72, 0.56, 0.38];
    let lime = [0.80, 0.72, 0.58];
    let wash_col = [0.44, 0.30, 0.23];
    for y in 0..n {
        let v = (y as f32 + 0.5) / nf;
        for x in 0..n {
            let u = (x as f32 + 0.5) / nf;
            let low = pnoise2xy(u * 2.0, v * 2.0, 2, 2, seed ^ 0x0101);
            let mid = pnoise2xy(u * 5.0, v * 5.0, 5, 5, seed ^ 0x0202);
            let fine = pnoise2xy(u * 26.0, v * 26.0, 26, 26, seed ^ 0x0303);
            let grit = pnoise2xy(u * 96.0, v * 96.0, 96, 96, seed ^ 0x0404);
            let trowel = pnoise2xy(u * 6.0 + 0.3 * low, v * 9.0, 6, 9, seed ^ 0x0505);
            let wash = pnoise2xy(u * 16.0, v * 2.0, 16, 2, seed ^ 0x0606);
            let wash2 = pnoise2xy(u * 7.0, v * 3.0, 7, 3, seed ^ 0x0707);
            let wash_m = sstep(0.10, 0.72, wash * 0.62 + wash2 * 0.38);
            let patch = 0.5 + 0.5 * pnoise2xy(u * 3.0, v * 3.0, 3, 3, seed ^ 0x0808);
            // Sparse settlement fissure: zero-crossing band of a periodic low noise.
            let fz = pnoise2xy(u * 4.0, v * 5.0, 4, 5, seed ^ 0x0909)
                + 0.45 * pnoise2xy(u * 9.0, v * 11.0, 9, 11, seed ^ 0x0A0A);
            let fissure = (1.0 - sstep(0.0, 0.045, fz.abs())) * sstep(0.55, 0.75, patch);
            let pit = sstep(0.60, 0.86, 0.5 + 0.5 * pnoise2xy(u * 110.0, v * 110.0, 110, 110, seed ^ 0x0B0B));
            let h = 0.52
                + 0.095 * trowel
                + 0.050 * low
                + 0.025 * mid
                + 0.012 * fine
                + 0.008 * grit
                - 0.035 * wash_m * (wash * 0.5 + 0.5)
                - 0.020 * pit
                - 0.070 * fissure;
            height.push(h);
            let t = clampf(0.26 * low + 0.34 * mid + 0.26 * patch + 0.14 * (fine * 0.5 + 0.5), 0.0, 1.0);
            let mut base = if t < 0.45 {
                mixc(clay, ochre, t / 0.45)
            } else {
                mixc(ochre, lime, (t - 0.45) / 0.55)
            };
            let mott = 0.92 + 0.10 * (fine * 0.5 + 0.5) + 0.08 * (trowel * 0.5 + 0.5) - 0.06 * pit;
            base = [base[0] * mott, base[1] * mott, base[2] * mott];
            base = mixc(base, wash_col, wash_m * 0.24);
            let salt = sstep(0.56, 0.82, patch * 0.55 + (1.0 - wash_m) * 0.25 + (fine * 0.5 + 0.5) * 0.20) * 0.32;
            base = mixc(base, [0.84, 0.78, 0.66], salt);
            base = mixc(base, [0.28, 0.20, 0.15], fissure * 0.62);
            albedo.push([
                clampf(base[0], 0.18, 0.84),
                clampf(base[1], 0.14, 0.80),
                clampf(base[2], 0.11, 0.72),
            ]);
            let r = (0.84 + 0.09 * (mid * 0.5 + 0.5) + 0.03 * fine - 0.08 * wash_m + 0.03 * salt + 0.02 * fissure)
                .clamp(0.76, 0.96);
            rough.push(r);
            ao.push(clampf((0.95 - 0.26 * fissure) * (0.95 + 0.05 * (low * 0.5 + 0.5)) * (1.0 - 0.08 * pit), 0.45, 1.0));
        }
    }
    pbr.height = Field { n, d: height };
    pbr.albedo = albedo;
    pbr.rough = Field { n, d: rough };
    pbr.ao = Field { n, d: ao };
    pack(pbr)
}

/// Board-formed architectural concrete: horizontal timber formwork grain imprint, fine board seams,
/// recessed tie-rod dimples on a regular grid, sparse bug-hole pores and chalky efflorescence blooms.
pub fn board_concrete(size: usize, seed: u32) -> TextureSet {
    let n = size.max(8);
    let nf = n as f32;
    let rows = 6i32;
    let t_rows = rows as f32;
    let mut pbr = Pbr::new(n);
    pbr.normal_strength = 2.0;
    pbr.cavity_gain = 3.4;
    pbr.cavity_radius = 3;
    let mut height = Vec::with_capacity(n * n);
    let mut albedo = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let conc_dark = [0.42f32, 0.43, 0.43];
    let conc_light = [0.65, 0.64, 0.61];
    let seam_col = [0.31, 0.31, 0.30];
    let efflo_col = [0.78, 0.77, 0.73];
    for y in 0..n {
        let v = (y as f32 + 0.5) / nf;
        let vc = v * t_rows + 0.37;
        let row = vc.floor() as i32;
        let fv = vc - row as f32;
        let rm = row.rem_euclid(rows);
        let dv = fv.min(1.0 - fv) / t_rows;
        for x in 0..n {
            let u = (x as f32 + 0.5) / nf;
            let id = hash2f(rm, 17, seed ^ 0x0101);
            let grain_board = pnoise2xy(u * 3.0 + 0.2 * id, v * 56.0, 3, 56, seed ^ 0x0202);
            let grain_fine = pnoise2xy(u * 8.0, v * 128.0, 8, 128, seed ^ 0x0303);
            let board_warp = pnoise2xy(u * 4.0, v * 24.0, 4, 24, seed ^ 0x0404);
            let cloud = pfbm2xy(u * 4.0, v * 4.0, 4, 4, seed ^ 0x0505, 3, 0.5);
            let cloud01 = cloud * 0.5 + 0.5;
            let fine = pnoise2xy(u * 64.0, v * 64.0, 64, 64, seed ^ 0x0606);
            let pores = sstep(0.63, 0.82, 0.5 + 0.5 * pnoise2xy(u * 96.0, v * 96.0, 96, 96, seed ^ 0x0707));
            let seam = 1.0 - sstep(0.0008, 0.0028, dv);
            let seam_soft = 1.0 - sstep(0.002, 0.007, dv);
            // Tie-rod dimples on a 2 x 2 grid with a slight offset.
            let tu = (u * 2.0 + 0.25).fract() - 0.5;
            let tv = (v * 2.0 + 0.25).fract() - 0.5;
            let td = (tu * tu + tv * tv).sqrt();
            let dimple = 1.0 - sstep(0.030, 0.075, td);
            let dimple_ring = sstep(0.055, 0.082, td) * (1.0 - sstep(0.075, 0.10, td));
            let h = 0.52
                + 0.040 * grain_board
                + 0.018 * grain_fine
                + 0.022 * board_warp
                + 0.020 * cloud
                + 0.010 * fine
                - 0.030 * pores
                - 0.045 * dimple
                + 0.012 * dimple_ring
                - 0.050 * seam
                - 0.014 * seam_soft;
            height.push(h);
            let t = clampf(0.45 + 0.35 * cloud + 0.18 * grain_board + 0.12 * (id - 0.5) + 0.08 * fine, 0.0, 1.0);
            let mut base = mixc(conc_dark, conc_light, t);
            let efflo = sstep(0.58, 0.82, cloud01 * 0.68 + (0.5 + 0.5 * pnoise2xy(u * 12.0, v * 12.0, 12, 12, seed ^ 0x0808)) * 0.32) * 0.42;
            base = mixc(base, efflo_col, efflo);
            base = mixc(base, seam_col, seam * 0.45 + seam_soft * 0.12);
            base = mixc(base, [0.24, 0.24, 0.23], pores * 0.48);
            base = mixc(base, [0.28, 0.27, 0.25], dimple * 0.55);
            // Faint rust halo around the tie cones.
            base = mixc(base, [0.50, 0.36, 0.26], dimple_ring * 0.28);
            albedo.push([
                clampf(base[0], 0.20, 0.82),
                clampf(base[1], 0.20, 0.82),
                clampf(base[2], 0.19, 0.80),
            ]);
            let r = (0.82 + 0.06 * cloud + 0.04 * (fine * 0.5 + 0.5) + 0.06 * efflo + 0.05 * seam + 0.04 * pores)
                .clamp(0.76, 0.96);
            rough.push(r);
            ao.push(clampf(0.96 * (1.0 - 0.28 * dimple) * (1.0 - 0.24 * seam) * (1.0 - 0.16 * pores), 0.45, 1.0));
        }
    }
    pbr.height = Field { n, d: height };
    pbr.albedo = albedo;
    pbr.rough = Field { n, d: rough };
    pbr.ao = Field { n, d: ao };
    pack(pbr)
}

/// Glazed celadon ceramic tiles: running-bond square tiles with glossy glaze (low roughness, glaze
/// pooling at edges), delicate craquelure micro-cracks across the glaze and matte recessed grout lines.
pub fn glazed_ceramic_tiles(size: usize, seed: u32, base_srgb: [f32; 3]) -> TextureSet {
    let n = size.max(8);
    let nf = n as f32;
    let cols = 5i32;
    let rows = 5i32;
    let t_cols = cols as f32;
    let t_rows = rows as f32;
    let mut pbr = Pbr::new(n);
    pbr.normal_strength = 1.7;
    pbr.cavity_gain = 3.4;
    pbr.cavity_radius = 2;
    let mut height = Vec::with_capacity(n * n);
    let mut albedo = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let base = [
        clampf(base_srgb[0], 0.08, 0.80),
        clampf(base_srgb[1], 0.08, 0.80),
        clampf(base_srgb[2], 0.08, 0.80),
    ];
    let grout_col = [0.52f32, 0.50, 0.46];
    for y in 0..n {
        let v = (y as f32 + 0.5) / nf;
        let vc = v * t_rows + 0.37;
        let row = vc.floor() as i32;
        let fv = vc - row as f32;
        let rm = row.rem_euclid(rows);
        let stagger = 0.5 * (rm & 1) as f32;
        for x in 0..n {
            let u = (x as f32 + 0.5) / nf;
            let uc = u * t_cols + stagger + 0.31;
            let col = uc.floor() as i32;
            let fu = uc - col as f32;
            let cm = col.rem_euclid(cols);
            let id = hash2f(cm, rm, seed ^ 0x1111);
            let id2 = hash2f(cm, rm, seed ^ 0x2222);
            let du = fu.min(1.0 - fu) / t_cols;
            let dv = fv.min(1.0 - fv) / t_rows;
            let d = du.min(dv);
            let grout = 1.0 - sstep(0.0015, 0.0045, d);
            let bevel = sstep(0.002, 0.014, d);
            let pool = 1.0 - sstep(0.010, 0.045, d);
            let fine = pnoise2xy(u * 48.0, v * 48.0, 48, 48, seed ^ 0x0303);
            let glaze_n = pnoise2xy(u * 9.0, v * 9.0, 9, 9, seed ^ 0x0404);
            // Craquelure network: thin Voronoi edges, warped, only inside the glaze.
            let w1 = 0.055 * pnoise2xy(u * 6.0, v * 6.0, 6, 6, seed ^ 0x0505);
            let w2 = 0.055 * pnoise2xy(u * 6.0, v * 6.0, 6, 6, seed ^ 0x0606);
            let (f1, f2, _cid, _ox, _oy) =
                pworley2xy_off((u + w1) * 14.0, (v + w2) * 14.0, cols * 3, rows * 3, seed ^ 0x0707);
            let cell_edge = f2 - f1;
            let crackle_gate = sstep(0.34, 0.62, 0.5 + 0.5 * pnoise2xy(u * 3.0, v * 3.0, 3, 3, seed ^ 0x0808));
            let crackle = (1.0 - sstep(0.012, 0.048, cell_edge)) * crackle_gate * (1.0 - grout);
            let oval = (1.0 - (f1 / 0.82).clamp(0.0, 1.0).powi(2)).sqrt();
            let h = 0.27
                + 0.03 * (fine * 0.5 + 0.5)
                + 0.02 * glaze_n
                + (0.31
                    + 0.10 * bevel
                    + 0.035 * (id - 0.5)
                    + 0.020 * glaze_n
                    + 0.012 * fine
                    + 0.012 * oval
                    - 0.018 * pool
                    - 0.012 * crackle)
                    * (1.0 - grout);
            height.push(h);
            let mut tile = [
                base[0] * (0.93 + 0.10 * id + 0.05 * glaze_n),
                base[1] * (0.93 + 0.10 * id2 + 0.05 * glaze_n),
                base[2] * (0.93 + 0.10 * (id * 0.5 + id2 * 0.5) + 0.05 * glaze_n),
            ];
            // Glaze pooling deepens/darkens colour slightly near tile edges, crackle lines stain darker.
            let pk = 1.0 - 0.16 * pool + 0.03 * (fine * 0.5 + 0.5);
            tile = [tile[0] * pk, tile[1] * pk, tile[2] * pk];
            let crack_tint = [
                tile[0] * 0.72 + 0.06,
                tile[1] * 0.70 + 0.05,
                tile[2] * 0.68 + 0.04,
            ];
            tile = mixc(tile, crack_tint, crackle * 0.55);
            let gk = 0.84 + 0.22 * (fine * 0.5 + 0.5);
            let gc = [
                clampf(grout_col[0] * gk, 0.24, 0.72),
                clampf(grout_col[1] * gk, 0.23, 0.70),
                clampf(grout_col[2] * gk, 0.21, 0.66),
            ];
            let col_out = mixc(gc, tile, 1.0 - grout);
            albedo.push([
                clampf(col_out[0], 0.04, 0.88),
                clampf(col_out[1], 0.04, 0.88),
                clampf(col_out[2], 0.04, 0.88),
            ]);
            let r_tile = (0.20
                + 0.03 * (id - 0.5)
                + 0.035 * pool
                + 0.02 * (glaze_n * 0.5 + 0.5)
                + 0.04 * crackle)
                .clamp(0.14, 0.24);
            rough.push(0.88 + (r_tile - 0.88) * (1.0 - grout));
            let ao_tile = 0.94 + 0.06 * bevel - 0.05 * crackle;
            ao.push((0.56 + (ao_tile - 0.56) * (1.0 - grout)).clamp(0.40, 1.0));
        }
    }
    pbr.height = Field { n, d: height };
    pbr.albedo = albedo;
    pbr.rough = Field { n, d: rough };
    pbr.ao = Field { n, d: ao };
    pack(pbr)
}
