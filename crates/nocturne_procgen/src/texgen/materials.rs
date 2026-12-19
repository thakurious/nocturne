//! Studio-grade procedural PBR material presets synthesized on the unit torus (100% tileable).
//!
//! Recipes are adapted from the MIT-licensed procedural studies in `gokayfem/glsl-studies` (24 presets
//! across masonry, natural ground/stone/bark, metals and fabric, including dry stone wall, slate shingles,
//! lime plaster, tongue-and-groove boards, cobblestones, sand-cast iron, woven selvedge, refrozen granular
//! crust, Flemish brick, clay roof tiles, concrete, asphalt/wet asphalt, granite, bark, sand ripples,
//! cracked mud, brushed aluminium, copper patina, rusted steel, pebbled leather, chainmail and glazed tiles)
//! and built on top of [`crate::texgen::kit`] + [`super::TextureSet`]. Submodules group masonry (`masonry.rs`),
//! natural (`natural.rs`), metals (`metals.rs`) and fabric (`fabric.rs`) recipes; this file owns the shared
//! packing, preset enum and weathering pipeline.
//!
//! Conventions follow `texgen/mod.rs`: `+V` points down the image (weathering runs toward `+V`), albedo is
//! sRGB-encoded, normals are OpenGL-style (`+Y` up) derived from the ORM height field, and ORM packs
//! `R = AO`, `G = roughness`, `B = metallic`, `A = height`.

use super::kit::{self, mixc, sstep, Field, Pbr};
use super::TextureSet;
use crate::noise::{hash2f, pfbm2xy, pnoise2xy, pworley2xy_off};

mod fabric;
mod masonry;
mod metals;
mod natural;

pub use fabric::{chainmail, stitched_leather};
pub use masonry::{
    board_concrete, clay_roof_tiles, flemish_brick, glazed_ceramic_tiles, terracotta_stucco,
};
pub use metals::{brushed_aluminum, copper_patina, rusted_steel};
pub use natural::{
    asphalt, cracked_mud, granite_rock, sand_ripples, tree_bark, wet_asphalt,
};

const TAU: f32 = std::f32::consts::TAU;

#[inline]
pub(super) fn clampf(x: f32, lo: f32, hi: f32) -> f32 {
    x.max(lo).min(hi)
}

/// Pack a [`Pbr`] and clamp the ORM channels to the library's physically plausible ranges while keeping every
/// normal map unit-length with `z > 0.5`.
pub(super) fn pack(pbr: Pbr) -> TextureSet {
    let mut set = pbr.finish();
    for px in set.orm.pixels.chunks_exact_mut(4) {
        px[0] = px[0].clamp(64, 255); // AO 0.25..1.0
        px[1] = px[1].clamp(14, 250); // roughness 0.055..0.98 (wet/glazed surfaces go very smooth)
    }
    for px in set.normal.pixels.chunks_exact_mut(4) {
        let mut x = px[0] as f32 / 127.5 - 1.0;
        let mut y = px[1] as f32 / 127.5 - 1.0;
        let z = (px[2] as f32 / 127.5 - 1.0).max(0.55);
        let r = (x * x + y * y).sqrt();
        let max_r = (1.0 - z * z).max(0.0).sqrt();
        if r > max_r {
            let s = max_r / r.max(1e-6);
            x *= s;
            y *= s;
        }
        let l = (x * x + y * y + z * z).sqrt().max(1e-6);
        x /= l;
        y /= l;
        let z = z / l;
        px[0] = ((x * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        px[1] = ((y * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        px[2] = ((z * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        px[3] = 255;
    }
    set
}

/// Irregular coursed limestone/granite field wall with wavy periodic mortar beds, staggered chipped flags,
/// beveled stone faces, rock cleavage relief and recessed dark mortar joints.
pub fn dry_stone_wall(size: usize, seed: u32) -> TextureSet {
    let n = size.max(8);
    let nf = n as f32;
    let rows = 7i32;
    let phase = 0.37f32;
    let t_rows = rows as f32;
    let mut pbr = Pbr::new(n);
    pbr.normal_strength = 2.6;
    pbr.cavity_gain = 4.2;
    pbr.cavity_radius = 3;
    let mut height = Vec::with_capacity(n * n);
    let mut albedo = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let warm = [0.66f32, 0.58, 0.47];
    let cool = [0.44, 0.47, 0.51];
    let mortar = [0.50f32, 0.47, 0.41];
    for y in 0..n {
        let v = (y as f32 + 0.5) / nf;
        for x in 0..n {
            let u = (x as f32 + 0.5) / nf;
            let bed = |r: i32| -> f32 {
                let rm = r.rem_euclid(rows);
                let a = hash2f(rm, 11, seed);
                let b = hash2f(rm, 23, seed);
                (phase + r as f32) / t_rows
                    + 0.011 * (TAU * (u * 2.0 + a)).sin()
                    + 0.006 * (TAU * (u * 4.0 + b)).sin()
            };
            let mut row = (v * t_rows - phase).floor() as i32;
            if v < bed(row) {
                row -= 1;
            } else if v >= bed(row + 1) {
                row += 1;
            }
            let rm = row.rem_euclid(rows);
            let low = bed(row);
            let high = bed(row + 1);
            let cols = if hash2f(rm, 31, seed) > 0.45 { 5 } else { 4 };
            let cols_f = cols as f32;
            let off = hash2f(rm, 43, seed);
            let uc = u * cols_f + off;
            let bnd = |c: i32| -> f32 {
                let cm = c.rem_euclid(cols);
                c as f32 + 0.22 + 0.56 * hash2f(cm, rm * 37 + 5, seed ^ 0x5A17)
            };
            let mut col = uc.floor() as i32;
            if uc < bnd(col) {
                col -= 1;
            } else if uc >= bnd(col + 1) {
                col += 1;
            }
            let cm = col.rem_euclid(cols);
            let left = bnd(col);
            let right = bnd(col + 1);
            let du = ((uc - left).min(right - uc)).max(0.0) / cols_f;
            let dv = ((v - low).min(high - v)).max(0.0);
            let chip = -0.0045 * pnoise2xy(u * 32.0, v * 32.0, 32, 32, seed ^ 0x77)
                + 0.0025 * pnoise2xy(u * 64.0, v * 64.0, 64, 64, seed ^ 0x88);
            let d = du.min(dv) + chip;
            let stone = sstep(0.003, 0.013, d);
            let bevel = sstep(0.007, 0.046, d);
            let id = hash2f(cm, rm, seed ^ 0x1234);
            let id2 = hash2f(cm, rm, seed ^ 0x5678);
            let rock = pfbm2xy(u * 8.0, v * 8.0, 8, 8, seed ^ 0x0ABC, 3, 0.5);
            let cleave = pnoise2xy(u * 12.0, v * 36.0, 12, 36, seed ^ 0x0DEF);
            let grain = pnoise2xy(u * 48.0, v * 48.0, 48, 48, seed ^ 0x0101);
            let mort_n = pnoise2xy(u * 40.0, v * 40.0, 40, 40, seed ^ 0x0202);
            let stone_h = 0.56
                + 0.12 * id
                + 0.20 * bevel
                + 0.09 * rock
                + 0.035 * cleave
                + 0.02 * grain;
            let mort_h = 0.20 + 0.035 * mort_n;
            let h = mort_h + (stone_h - mort_h) * stone;
            height.push(h);
            let hue = clampf(0.58 * id + 0.27 * id2 + 0.18 * (rock * 0.5 + 0.5), 0.0, 1.0);
            let base = mixc(warm, cool, hue);
            let shade = 0.86 + 0.20 * (rock * 0.5 + 0.5) + 0.10 * (grain * 0.5 + 0.5);
            let mineral = 0.5 + 0.5 * pnoise2xy(u * 4.0, v * 4.0, 4, 4, seed ^ 0x0303);
            let tint = mixc([1.05, 1.0, 0.92], [0.96, 0.99, 1.05], mineral);
            let edge_k = 0.92 + 0.08 * bevel;
            let sc = [
                clampf(base[0] * shade * tint[0] * edge_k, 0.06, 0.82),
                clampf(base[1] * shade * tint[1] * edge_k, 0.06, 0.82),
                clampf(base[2] * shade * tint[2] * edge_k, 0.06, 0.82),
            ];
            let mk = 0.86 + 0.24 * (mort_n * 0.5 + 0.5);
            let mc = [
                clampf(mortar[0] * mk, 0.18, 0.68),
                clampf(mortar[1] * mk, 0.17, 0.64),
                clampf(mortar[2] * mk, 0.15, 0.58),
            ];
            albedo.push(mixc(mc, sc, stone));
            let r_stone = (0.78 + 0.12 * id + 0.04 * (rock * 0.5 + 0.5)).clamp(0.78, 0.95);
            let r_mort = 0.94;
            rough.push(r_mort + (r_stone - r_mort) * stone);
            let ao_stone = 0.88 + 0.12 * bevel;
            ao.push(0.62 + (ao_stone - 0.62) * stone);
        }
    }
    pbr.height = Field { n, d: height };
    pbr.albedo = albedo;
    pbr.rough = Field { n, d: rough };
    pbr.ao = Field { n, d: ao };
    pack(pbr)
}

/// Double-lapped blue-grey slate shingles: staggered courses with hand-nibbled edges, a sawtooth overlap
/// profile, lap-shadow AO beneath each exposed lower edge, vertical cleavage grain and iron-oxide blooms.
pub fn slate_shingles(size: usize, seed: u32) -> TextureSet {
    let n = size.max(8);
    let nf = n as f32;
    let rows = 8i32;
    let cols = 6i32;
    let t_rows = rows as f32;
    let t_cols = cols as f32;
    let mut pbr = Pbr::new(n);
    pbr.normal_strength = 3.1;
    pbr.cavity_gain = 4.0;
    pbr.cavity_radius = 3;
    let mut height = Vec::with_capacity(n * n);
    let mut albedo = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let slate_dark = [0.14f32, 0.17, 0.21];
    let slate_light = [0.27f32, 0.30, 0.35];
    let rust_col = [0.30f32, 0.22, 0.14];
    let lichen_col = [0.27f32, 0.29, 0.20];
    let joint_col = [0.075f32, 0.09, 0.105];
    for y in 0..n {
        let v = (y as f32 + 0.5) / nf;
        let vc = v * t_rows + 0.43;
        let row = vc.floor() as i32;
        let fv = vc - row as f32;
        let rm = row.rem_euclid(rows);
        let stagger = 0.5 * (rm & 1) as f32;
        for x in 0..n {
            let u = (x as f32 + 0.5) / nf;
            let uc = u * t_cols + stagger + 0.37;
            let col = uc.floor() as i32;
            let fu = uc - col as f32;
            let cm = col.rem_euclid(cols);
            let id = hash2f(cm, rm, seed ^ 0x1111);
            let id2 = hash2f(cm, rm, seed ^ 0x2222);
            let grain = pfbm2xy(u * 64.0, v * 8.0, 64, 8, seed ^ 0x3333, 3, 0.5);
            let grain01 = grain * 0.5 + 0.5;
            let fol = pnoise2xy(u * 8.0, v * 24.0, 8, 24, seed ^ 0x4444);
            // Hand-nibbled lower corners and side edges in local tile coordinates.
            let su = fu.min(1.0 - fu);
            let sb = 1.0 - fv;
            let nib = 0.055
                + 0.075 * (0.5 + 0.5 * pnoise2xy(u * t_cols * 6.0, v * t_rows * 2.0, (cols * 6) as i32, (rows * 2) as i32, seed ^ 0x5555));
            let corner = su * 1.15 + sb * 0.55;
            let corner_clip = sstep(0.0, 0.10, corner - nib * 0.35);
            let side_mask = sstep(0.012, 0.065, su);
            let tile_mask = side_mask * corner_clip;
            // Sawtooth overlap: each course rises toward its exposed lower edge, then steps down sharply.
            let tilt = 0.055 * (fu - 0.5) * (id - 0.5);
            let prof = 0.26 + 0.58 * fv.powf(0.92) + 0.06 * (id2 - 0.5) + tilt;
            let cleave = 0.05 * grain + 0.025 * fol;
            let mut h = prof + cleave;
            h -= (1.0 - tile_mask) * 0.19;
            height.push(h);
            let hue = clampf(0.55 * id + 0.30 * id2 + 0.15 * grain01, 0.0, 1.0);
            let base = mixc(slate_dark, slate_light, hue);
            let shade = 0.86 + 0.26 * grain01 + 0.10 * (fol * 0.5 + 0.5);
            let bloom = pfbm2xy(u * 4.0, v * 4.0, 4, 4, seed ^ 0x6666, 3, 0.5) * 0.5 + 0.5;
            let seam = pfbm2xy(u * 10.0, v * 10.0, 10, 10, seed ^ 0x7777, 2, 0.5) * 0.5 + 0.5;
            let rust = sstep(0.60, 0.78, bloom * 0.62 + id2 * 0.20 + grain01 * 0.12 + seam * 0.12);
            let lichen = sstep(0.68, 0.82, seam * 0.55 + bloom * 0.35 + (1.0 - grain01) * 0.14) * 0.55;
            let mut col_out = [
                clampf(base[0] * shade, 0.04, 0.55),
                clampf(base[1] * shade, 0.04, 0.55),
                clampf(base[2] * shade, 0.04, 0.55),
            ];
            col_out = mixc(col_out, rust_col, rust * 0.78);
            col_out = mixc(col_out, lichen_col, lichen * (1.0 - rust * 0.5));
            col_out = mixc(joint_col, col_out, 0.35 + 0.65 * tile_mask);
            albedo.push(col_out);
            let r_slate = (0.56 + 0.19 * id + 0.10 * bloom + 0.04 * grain01).clamp(0.56, 0.84);
            let r_joint = 0.84;
            rough.push(r_joint + (r_slate - r_joint) * tile_mask);
            let lap_ao = 0.56 + 0.44 * sstep(0.0, 0.30, fv);
            let side_ao = 0.50 + 0.50 * side_mask;
            ao.push(lap_ao * side_ao);
        }
    }
    pbr.height = Field { n, d: height };
    pbr.albedo = albedo;
    pbr.rough = Field { n, d: rough };
    pbr.ao = Field { n, d: ao };
    pack(pbr)
}

/// Aged warm cream-ochre limewash plaster: soft curved hand-trowel relief, subtle mineral dappling, delicate
/// hairline shrinkage cracks and faint periodic dampness near the bottom of the tile.
pub fn aged_lime_plaster(size: usize, seed: u32) -> TextureSet {
    let n = size.max(8);
    let nf = n as f32;
    let mut pbr = Pbr::new(n);
    pbr.normal_strength = 0.95;
    pbr.cavity_gain = 2.4;
    pbr.cavity_radius = 4;
    let mut height = Vec::with_capacity(n * n);
    let mut albedo = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let (_f1, edge, _id) = kit::cells_warped(n, 6, seed ^ 0x0C0C, 3, 0.35);
    let cream = [0.79f32, 0.75, 0.64];
    let ochre = [0.72f32, 0.66, 0.51];
    let pale = [0.83f32, 0.80, 0.71];
    let crack_col = [0.49f32, 0.44, 0.35];
    let damp_col = [0.60f32, 0.57, 0.48];
    for y in 0..n {
        let v = (y as f32 + 0.5) / nf;
        for x in 0..n {
            let u = (x as f32 + 0.5) / nf;
            let i = y * n + x;
            let low = pnoise2xy(u * 2.0, v * 2.0, 2, 2, seed ^ 0x0101);
            let mid = pnoise2xy(u * 5.0, v * 5.0, 5, 5, seed ^ 0x0202);
            let n1 = pnoise2xy(u * 3.0, v * 3.0, 3, 3, seed ^ 0x0303);
            let trowel = pnoise2xy(u * 5.0 + 0.25 * n1, v * 8.0, 5, 8, seed ^ 0x0404);
            let fine = pnoise2xy(u * 32.0, v * 32.0, 32, 32, seed ^ 0x0505);
            let grit = pnoise2xy(u * 96.0, v * 96.0, 96, 96, seed ^ 0x0606);
            let e = edge.d[i];
            let crack_raw = 1.0 - sstep(0.0, 0.030, e);
            let g1 = 0.5 + 0.5 * pnoise2xy(u * 2.0, v * 2.0, 2, 2, seed ^ 0x0707);
            let g2 = 0.5 + 0.5 * pnoise2xy(u * 5.0, v * 5.0, 5, 5, seed ^ 0x0808);
            let gate = 0.55 * g1 + 0.45 * g2;
            let crack = crack_raw * sstep(0.57, 0.72, gate);
            let h = 0.52
                + 0.11 * trowel
                + 0.065 * low
                + 0.03 * mid
                + 0.012 * fine
                + 0.008 * grit
                - 0.09 * crack;
            height.push(h);
            let t1 = clampf(0.5 + 0.45 * mid + 0.25 * low, 0.0, 1.0);
            let mut base = if t1 < 0.5 {
                mixc(ochre, cream, t1 * 2.0)
            } else {
                mixc(cream, pale, (t1 - 0.5) * 2.0)
            };
            let mott = 0.94 + 0.07 * (fine * 0.5 + 0.5) + 0.06 * (trowel * 0.5 + 0.5);
            base[0] *= mott;
            base[1] *= mott;
            base[2] *= mott;
            let damp = (0.5 + 0.5 * (TAU * (v - 0.86)).cos()).powf(4.0) * (0.65 + 0.35 * (mid * 0.5 + 0.5));
            base = mixc(base, damp_col, 0.16 * damp);
            base = mixc(base, crack_col, 0.42 * crack);
            albedo.push([
                clampf(base[0], 0.40, 0.84),
                clampf(base[1], 0.38, 0.84),
                clampf(base[2], 0.32, 0.84),
            ]);
            let r = (0.82 + 0.11 * (mid * 0.5 + 0.5) + 0.04 * fine + 0.02 * crack).clamp(0.82, 0.96);
            rough.push(r);
            ao.push((0.94 - 0.28 * crack) * (0.96 + 0.04 * (low * 0.5 + 0.5)));
        }
    }
    pbr.height = Field { n, d: height };
    pbr.albedo = albedo;
    pbr.rough = Field { n, d: rough };
    pbr.ao = Field { n, d: ao };
    pack(pbr)
}

/// Jointed oak/cedar timber planks running along `U` with horizontal seams stacked in `V` (matching the
/// cottage beams and plank floor), V-groove joints, warped cathedral growth rings, knots and fibrous relief.
pub fn timber_planks(size: usize, seed: u32) -> TextureSet {
    let n = size.max(8);
    let nf = n as f32;
    let rows = 6i32;
    let runs = 1i32;
    let t_rows = rows as f32;
    let t_runs = runs as f32;
    let mut pbr = Pbr::new(n);
    pbr.normal_strength = 2.4;
    pbr.cavity_gain = 4.0;
    pbr.cavity_radius = 3;
    let mut height = Vec::with_capacity(n * n);
    let mut albedo = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let oak_dark = [0.44f32, 0.31, 0.19];
    let cedar = [0.60f32, 0.44, 0.27];
    let knot_col = [0.25f32, 0.17, 0.10];
    let groove_col = [0.25f32, 0.18, 0.11];
    for y in 0..n {
        let v = (y as f32 + 0.5) / nf;
        let vc = v * t_rows + 0.37;
        let row = vc.floor() as i32;
        let fv = vc - row as f32;
        let rm = row.rem_euclid(rows);
        let off = 0.19 + 0.62 * hash2f(rm, 3, seed);
        for x in 0..n {
            let u = (x as f32 + 0.5) / nf;
            let uc = u * t_runs + off;
            let col = uc.floor() as i32;
            let fu = uc - col as f32;
            let cm = col.rem_euclid(runs);
            let id = hash2f(cm * 17 + rm, 41, seed ^ 0x1111);
            let id2 = hash2f(cm * 17 + rm, 43, seed ^ 0x2222);
            let dv = (fv.min(1.0 - fv)) / t_rows;
            let du = (fu.min(1.0 - fu)) / t_runs;
            let seam_v = 1.0 - sstep(0.0015, 0.0070, dv);
            let seam_u = 1.0 - sstep(0.0010, 0.0040, du);
            let groove = seam_v.max(seam_u);
            let low = pnoise2xy(u * 2.0, v * 2.0, 2, 2, seed ^ 0x3333);
            let warp = pnoise2xy(u * 5.0, v * 9.0, 5, 9, seed ^ 0x4444);
            let fiber = pnoise2xy(u * 8.0, v * 96.0, 8, 96, seed ^ 0x5555);
            let fine = pnoise2xy(u * 16.0, v * 176.0, 16, 176, seed ^ 0x6666);
            let has_knot = hash2f(cm * 13 + rm, 71, seed ^ 0x7777) > 0.42;
            let knot_fu = 0.22 + 0.56 * hash2f(cm * 13 + rm, 73, seed ^ 0x8888);
            let knot_fv = 0.32 + 0.36 * hash2f(cm * 13 + rm, 79, seed ^ 0x9999);
            let kdx = (fu - knot_fu) / t_runs;
            let kdy = (fv - knot_fv) / t_rows;
            let kdist = ((kdx / 0.024).powi(2) + (kdy / 0.020).powi(2)).sqrt();
            let knot = if has_knot {
                (1.0 - sstep(0.35, 1.0, kdist)) * (0.55 + 0.45 * id2)
            } else {
                0.0
            };
            let swirl = if has_knot { 0.85 * (-kdist * kdist * 0.9).exp() } else { 0.0 };
            let ring_phase = fv * 3.0 + 0.52 * low + 0.22 * warp + swirl;
            let ring = 0.5 + 0.5 * (TAU * ring_phase).cos();
            let latewood = ring.powi(3);
            let h = 0.52
                + 0.035 * (id - 0.5)
                + 0.075 * ring
                + 0.045 * fiber
                + 0.018 * fine
                - 0.05 * knot
                + 0.02 * swirl
                - 0.22 * groove;
            height.push(h);
            let base = mixc(oak_dark, cedar, clampf(id * 0.85 + 0.1 * (fiber * 0.5 + 0.5), 0.0, 1.0));
            let shade = 0.94
                + 0.20 * (fiber * 0.5 + 0.5)
                + 0.12 * (ring - 0.5)
                - 0.08 * latewood
                - 0.18 * knot;
            let mut col_out = [
                clampf(base[0] * shade, 0.14, 0.64),
                clampf(base[1] * shade, 0.10, 0.48),
                clampf(base[2] * shade, 0.07, 0.32),
            ];
            col_out = mixc(col_out, knot_col, clampf(knot * 0.75, 0.0, 1.0));
            col_out = mixc(groove_col, col_out, 1.0 - groove * 0.62);
            albedo.push(col_out);
            let r_wood = (0.66
                + 0.13 * id
                + 0.08 * (fiber * 0.5 + 0.5)
                + 0.04 * (ring - 0.5)
                - 0.05 * knot)
                .clamp(0.62, 0.88);
            rough.push(r_wood + (0.86 - r_wood) * groove);
            let ao_wood = 0.94 + 0.06 * (1.0 - latewood);
            let ao_knot = (1.0 - 0.18 * knot).max(0.78);
            ao.push((ao_wood * ao_knot) * (1.0 - groove) + 0.58 * groove);
        }
    }
    pbr.height = Field { n, d: height };
    pbr.albedo = albedo;
    pbr.rough = Field { n, d: rough };
    pbr.ao = Field { n, d: ao };
    pack(pbr)
}

/// Rounded worn cobblestone setts (10 x 8 organic warped Worley cells) with smooth domed crowns, warm/cool
/// stone variety, dark damp earthy joints and mossy crevice hints.
pub fn cobblestones(size: usize, seed: u32) -> TextureSet {
    let n = size.max(8);
    let nf = n as f32;
    let cols = 10i32;
    let rows = 8i32;
    let t_cols = cols as f32;
    let t_rows = rows as f32;
    let mut pbr = Pbr::new(n);
    pbr.normal_strength = 2.3;
    pbr.cavity_gain = 4.2;
    pbr.cavity_radius = 3;
    let mut height = Vec::with_capacity(n * n);
    let mut albedo = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let warm = [0.47f32, 0.40, 0.32];
    let cool = [0.34f32, 0.37, 0.40];
    let grey = [0.40f32, 0.37, 0.33];
    let earth = [0.12f32, 0.11, 0.09];
    let moss = [0.19f32, 0.24, 0.11];
    for y in 0..n {
        let v = (y as f32 + 0.5) / nf;
        for x in 0..n {
            let u = (x as f32 + 0.5) / nf;
            let w1 = pnoise2xy(u * 6.0, v * 6.0, 6, 6, seed ^ 0x0101);
            let w2 = pnoise2xy(u * 6.0 + 7.3, v * 6.0 + 3.1, 6, 6, seed ^ 0x0202);
            let uu = u + 0.012 * w1;
            let vv = v + 0.012 * w2;
            let (f1, f2, id, ox, oy) =
                pworley2xy_off(uu * t_cols, vv * t_rows, cols, rows, seed ^ 0x0303);
            let chip = 0.06 * pnoise2xy(u * 40.0, v * 40.0, 40, 40, seed ^ 0x0404);
            let ed = f2 - f1 + chip;
            let stone = sstep(0.07, 0.28, ed);
            let dome = (1.0 - (f1 / 0.80).clamp(0.0, 1.0).powi(2)).max(0.0).sqrt();
            let grain = pfbm2xy(u * 32.0, v * 32.0, 32, 32, seed ^ 0x0505, 2, 0.5);
            let fine = pnoise2xy(u * 96.0, v * 96.0, 96, 96, seed ^ 0x0606);
            let earth_n = pnoise2xy(u * 24.0, v * 24.0, 24, 24, seed ^ 0x0707);
            let moss_patch = pnoise2xy(u * 8.0, v * 8.0, 8, 8, seed ^ 0x0808) * 0.5 + 0.5;
            let h = 0.12
                + 0.03 * earth_n
                + stone * (0.18 + 0.42 * dome + 0.05 * id + 0.025 * grain + 0.035 * (ox * (id - 0.5) + oy * (0.5 - id)) + 0.015 * fine);
            height.push(h);
            let tcol = clampf(id * 0.7 + 0.25 * (w1 * 0.5 + 0.5), 0.0, 1.0);
            let mut sc = mixc(warm, cool, sstep(0.32, 0.72, tcol));
            sc = mixc(sc, grey, 0.18);
            let shade = (0.76 + 0.24 * dome) * (0.88 + 0.24 * (grain * 0.5 + 0.5)) * (0.94 + 0.12 * fine);
            let sc = [
                clampf(sc[0] * shade, 0.08, 0.48),
                clampf(sc[1] * shade, 0.08, 0.48),
                clampf(sc[2] * shade, 0.08, 0.48),
            ];
            let moss_t = sstep(0.42, 0.72, moss_patch) * 0.55;
            let jc = mixc(earth, moss, moss_t);
            let jc = [
                clampf(jc[0] * (0.85 + 0.30 * (earth_n * 0.5 + 0.5)), 0.04, 0.40),
                clampf(jc[1] * (0.85 + 0.30 * (earth_n * 0.5 + 0.5)), 0.04, 0.40),
                clampf(jc[2] * (0.85 + 0.30 * (earth_n * 0.5 + 0.5)), 0.04, 0.40),
            ];
            albedo.push(mixc(jc, sc, stone));
            let r_stone = (0.58 + 0.10 * id + 0.08 * (1.0 - dome) + 0.04 * (grain * 0.5 + 0.5))
                .clamp(0.58, 0.74);
            let r_joint = 0.92;
            rough.push(r_joint + (r_stone - r_joint) * stone);
            let ao_stone = 0.86 + 0.14 * dome;
            ao.push(0.36 + (ao_stone - 0.36) * stone);
        }
    }
    pbr.height = Field { n, d: height };
    pbr.albedo = albedo;
    pbr.rough = Field { n, d: rough };
    pbr.ao = Field { n, d: ao };
    pack(pbr)
}

/// Dark hammered wrought/cast iron with shallow hammer dimples, sand-cast micro-stipple normals, high metallic
/// clean facets and sparse dark-amber oxidized pits that dull roughness and metalness.
pub fn forged_iron(size: usize, seed: u32) -> TextureSet {
    let n = size.max(8);
    let nf = n as f32;
    let hammer = 9i32;
    let t_hammer = hammer as f32;
    let mut pbr = Pbr::new(n);
    pbr.normal_strength = 1.7;
    pbr.cavity_gain = 3.6;
    pbr.cavity_radius = 3;
    let mut height = Vec::with_capacity(n * n);
    let mut albedo = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    let mut metal = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let iron_dark = [0.13f32, 0.14, 0.16];
    let iron_light = [0.24f32, 0.25, 0.27];
    let oxide_dark = [0.20f32, 0.11, 0.055];
    let oxide_amber = [0.34f32, 0.19, 0.08];
    for y in 0..n {
        let v = (y as f32 + 0.5) / nf;
        for x in 0..n {
            let u = (x as f32 + 0.5) / nf;
            let wp = pnoise2xy(u * 4.0, v * 4.0, 4, 4, seed ^ 0x0101);
            let wq = pnoise2xy(u * 4.0 + 3.7, v * 4.0 + 8.2, 4, 4, seed ^ 0x0202);
            let hu = u * t_hammer + 0.12 * wp;
            let hv = v * t_hammer + 0.12 * wq;
            let (f1, _f2, hid, _hx, _hy) = pworley2xy_off(hu, hv, hammer, hammer, seed ^ 0x0303);
            let dimple = (-(f1 / 0.42) * (f1 / 0.42) * 2.0).exp();
            let stipple = pfbm2xy(u * 80.0, v * 80.0, 80, 80, seed ^ 0x0404, 2, 0.5);
            let stipple01 = stipple * 0.5 + 0.5;
            let fine = pnoise2xy(u * 160.0, v * 160.0, 160, 160, seed ^ 0x0505);
            let patch = pfbm2xy(u * 5.0, v * 5.0, 5, 5, seed ^ 0x0606, 3, 0.5) * 0.5 + 0.5;
            let rust = sstep(
                0.63,
                0.79,
                patch * 0.78 + dimple * 0.12 + (stipple01 - 0.5) * 0.10 + hid * 0.08,
            );
            let rust_fine = 0.5 + 0.5 * pnoise2xy(u * 64.0, v * 64.0, 64, 64, seed ^ 0x0707);
            let pit = sstep(0.55, 0.85, 1.0 - 0.5 * stipple01 - 0.3 * rust_fine);
            let h = 0.52
                - 0.085 * dimple
                + 0.020 * stipple
                + 0.008 * fine
                - 0.10 * rust
                - 0.04 * rust * pit;
            height.push(h);
            let facet = clampf(0.45 * hid + 0.40 * (wp * 0.5 + 0.5) + 0.15 * stipple01, 0.0, 1.0);
            let base = mixc(iron_dark, iron_light, facet);
            let shade = 0.90 + 0.20 * stipple01 - 0.14 * dimple + 0.06 * fine;
            let clean = [
                clampf(base[0] * shade, 0.10, 0.30),
                clampf(base[1] * shade, 0.10, 0.30),
                clampf(base[2] * shade, 0.10, 0.30),
            ];
            let oxide = mixc(oxide_dark, oxide_amber, rust_fine);
            let oxide = [
                oxide[0] * (0.82 + 0.36 * rust_fine),
                oxide[1] * (0.82 + 0.36 * rust_fine),
                oxide[2] * (0.82 + 0.36 * rust_fine),
            ];
            let col_out = mixc(clean, oxide, rust * 0.92);
            albedo.push([
                clampf(col_out[0], 0.05, 0.55),
                clampf(col_out[1], 0.05, 0.55),
                clampf(col_out[2], 0.05, 0.55),
            ]);
            let r_clean = (0.34 + 0.20 * facet * 0.9 + 0.05 * stipple01 + 0.04 * dimple).clamp(0.34, 0.58);
            let r_rust = (0.62 + 0.06 * rust_fine).clamp(0.56, 0.68);
            rough.push(r_clean + (r_rust - r_clean) * rust);
            let m_clean = (0.82 + 0.12 * facet - 0.04 * dimple).clamp(0.82, 0.94);
            let m_rust = (0.15 + 0.20 * rust_fine).clamp(0.15, 0.35);
            metal.push(m_clean + (m_rust - m_clean) * rust);
            let a = 1.0 - 0.16 * dimple - 0.26 * rust * (0.55 + 0.45 * rust_fine);
            ao.push(clampf(a, 0.45, 1.0));
        }
    }
    pbr.height = Field { n, d: height };
    pbr.albedo = albedo;
    pbr.rough = Field { n, d: rough };
    pbr.metal = Field { n, d: metal };
    pbr.ao = Field { n, d: ao };
    pack(pbr)
}

/// Crisp 2/2 twill woven cloth with periodic over/under warp and weft threads, rounded yarn cross-sections,
/// micro-twist relief and dye variation modulated around `base_srgb`.
pub fn woven_cloth(size: usize, seed: u32, base_srgb: [f32; 3]) -> TextureSet {
    let n = size.max(8);
    let nf = n as f32;
    let threads = 24i32;
    let t_threads = threads as f32;
    let mut pbr = Pbr::new(n);
    pbr.normal_strength = 2.1;
    pbr.cavity_gain = 4.0;
    pbr.cavity_radius = 2;
    let mut height = Vec::with_capacity(n * n);
    let mut albedo = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let base = [
        clampf(base_srgb[0], 0.05, 0.85),
        clampf(base_srgb[1], 0.05, 0.85),
        clampf(base_srgb[2], 0.05, 0.85),
    ];
    for y in 0..n {
        let v = (y as f32 + 0.5) / nf;
        let gv = v * t_threads;
        let j = gv.floor() as i32;
        let fv = gv - j as f32;
        let jm = j.rem_euclid(threads);
        for x in 0..n {
            let u = (x as f32 + 0.5) / nf;
            let gu = u * t_threads;
            let i = gu.floor() as i32;
            let fu = gu - i as f32;
            let im = i.rem_euclid(threads);
            let le = (i + j).rem_euclid(4);
            // Smoothly undulating over/under states: 2/2 twill where (i + j) mod 4 < 2 is warp on top.
            let warp_top = 0.5 + 0.5 * (TAU * ((le as f32) + fv) / 4.0).cos();
            let weft_top = 0.5 - 0.5 * (TAU * ((le as f32) + fu) / 4.0).cos();
            let wx = (1.0 - ((fu - 0.5) / 0.46).powi(2)).max(0.0).sqrt();
            let wy = (1.0 - ((fv - 0.5) / 0.46).powi(2)).max(0.0).sqrt();
            let warp_h = wx * (0.32 + 0.51 * warp_top);
            let weft_h = wy * (0.32 + 0.51 * weft_top);
            let top_warp = sstep(-0.012, 0.012, warp_h - weft_h);
            let twist_w = (TAU * (fv * 3.0 + fu * 2.0 + (im % 4) as f32 * 0.25)).sin();
            let twist_f = (TAU * (fu * 3.0 + fv * 2.0 + (jm % 4) as f32 * 0.25)).sin();
            let twist = twist_w * top_warp + twist_f * (1.0 - top_warp);
            let fuzz = pnoise2xy(u * 96.0, v * 96.0, 96, 96, seed ^ 0x1010);
            let h = warp_h.max(weft_h) + 0.022 * twist * (0.4 + 0.6 * wx.max(wy)) + 0.010 * fuzz;
            height.push(h);
            let dye = pnoise2xy(u * 3.0, v * 3.0, 3, 3, seed ^ 0x2020) * 0.5 + 0.5;
            let weave_tint = 0.93 + 0.05 * (fv - 0.5) * (top_warp - 0.5) * 2.0;
            let t_on = (0.93 + 0.16 * (h / 0.82).clamp(0.0, 1.0)) * (0.96 + 0.08 * twist);
            let occ = (0.60 + 0.40 * (h / 0.82).clamp(0.0, 1.0)).clamp(0.55, 1.0);
            let mut rgb = [0.0f32; 3];
            for k in 0..3 {
                let mut c = base[k] * (0.92 + 0.18 * dye) * weave_tint * t_on;
                c *= 0.88 + 0.12 * occ;
                rgb[k] = clampf(c, 0.025, 0.90);
            }
            // Warp and weft carry slightly different dye absorption.
            let warp_bias = top_warp * 0.96 + (1.0 - top_warp) * 1.03;
            rgb = [clampf(rgb[0] * warp_bias, 0.025, 0.90), clampf(rgb[1] * warp_bias, 0.025, 0.90), clampf(rgb[2] * warp_bias, 0.025, 0.90)];
            albedo.push(rgb);
            let r = (0.84 + 0.10 * dye + 0.04 * (1.0 - occ)).clamp(0.82, 0.96);
            rough.push(r);
            ao.push(0.58 + 0.42 * occ);
        }
    }
    pbr.height = Field { n, d: height };
    pbr.albedo = albedo;
    pbr.rough = Field { n, d: rough };
    pbr.ao = Field { n, d: ao };
    pack(pbr)
}

/// Wind-sculpted sastrugi snow drift ripples with fine granular frost crystal micro-facets, cool blue-tinted
/// valleys and clean cool-white snow albedo.
pub fn granular_snow_ice(size: usize, seed: u32) -> TextureSet {
    let n = size.max(8);
    let nf = n as f32;
    let grains = 72i32;
    let t_grains = grains as f32;
    let mut pbr = Pbr::new(n);
    pbr.normal_strength = 2.0;
    pbr.cavity_gain = 2.8;
    pbr.cavity_radius = 3;
    let mut height = Vec::with_capacity(n * n);
    let mut albedo = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let valley_col = [0.74f32, 0.79, 0.84];
    let crest_col = [0.85f32, 0.86, 0.86];
    let ice_col = [0.77f32, 0.82, 0.86];
    for y in 0..n {
        let v = (y as f32 + 0.5) / nf;
        for x in 0..n {
            let u = (x as f32 + 0.5) / nf;
            let low = pnoise2xy(u * 2.0, v * 2.0, 2, 2, seed ^ 0x0101);
            let s1 = pnoise2xy(u * 3.0 + 0.15 * low, v * 7.0, 3, 7, seed ^ 0x0202);
            let r = (1.0 - (s1 * 1.45).abs().min(1.0)).max(0.0);
            let crest = r * r;
            let roll = pnoise2xy(u * 2.0, v * 4.0, 2, 4, seed ^ 0x0303) * 0.5 + 0.5;
            let rills = pnoise2xy(u * 5.0, v * 11.0, 5, 11, seed ^ 0x0404) * 0.5 + 0.5;
            let drift = (0.50 * crest + 0.34 * roll + 0.16 * rills).clamp(0.0, 1.0);
            let (f1, _f2, gid, _gx, _gy) =
                pworley2xy_off(u * t_grains, v * t_grains, grains, grains, seed ^ 0x0505);
            let grain = (1.0 - (f1 * 1.8).min(1.0) * (f1 * 1.8).min(1.0)).max(0.0);
            let fine = pnoise2xy(u * 128.0, v * 128.0, 128, 128, seed ^ 0x0606);
            let ice_patch = sstep(
                0.60,
                0.78,
                pnoise2xy(u * 4.0, v * 4.0, 4, 4, seed ^ 0x0707) * 0.5 + 0.5,
            );
            let h = 0.42
                + 0.30 * drift
                + 0.040 * grain * (1.0 - 0.45 * ice_patch)
                + 0.018 * fine
                + 0.012 * (gid - 0.5)
                - 0.015 * ice_patch;
            height.push(h);
            let base = mixc(valley_col, crest_col, sstep(0.18, 0.78, drift));
            let base = mixc(base, ice_col, ice_patch * 0.30);
            let sparkle = 0.96 + 0.06 * (gid * 0.5 + 0.5) + 0.03 * fine + 0.02 * grain;
            let rgb = [
                clampf(base[0] * sparkle, 0.62, 0.86),
                clampf(base[1] * sparkle, 0.66, 0.87),
                clampf(base[2] * sparkle, 0.70, 0.89),
            ];
            // Cool tinted valleys between drifts.
            let cool = (1.0 - drift) * 0.10;
            albedo.push([
                clampf(rgb[0] * (1.0 - cool), 0.60, 0.86),
                clampf(rgb[1], 0.64, 0.87),
                clampf(rgb[2] * (1.0 + cool * 0.15), 0.68, 0.89),
            ]);
            let r_snow = (0.50 + 0.10 * drift + 0.06 * (gid - 0.5) + 0.04 * (fine * 0.5 + 0.5))
                .clamp(0.34, 0.64);
            let r_ice = (0.30 + 0.08 * (gid * 0.5 + 0.5) + 0.04 * (fine * 0.5 + 0.5)).clamp(0.30, 0.42);
            rough.push(r_snow + (r_ice - r_snow) * ice_patch);
            let a = 0.76 + 0.24 * drift + 0.05 * grain;
            ao.push(clampf(a, 0.60, 1.0));
        }
    }
    pbr.height = Field { n, d: height };
    pbr.albedo = albedo;
    pbr.rough = Field { n, d: rough };
    pbr.ao = Field { n, d: ao };
    pack(pbr)
}

/// Convenient preset selector for the built-in material library.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaterialPreset {
    DryStoneWall,
    SlateShingles,
    AgedLimePlaster,
    TimberPlanks,
    Cobblestones,
    ForgedIron,
    WovenCloth,
    GranularSnowIce,
    FlemishBrick,
    ClayRoofTiles,
    TerracottaStucco,
    BoardConcrete,
    Asphalt,
    WetAsphalt,
    GraniteRock,
    TreeBark,
    SandRipples,
    CrackedMud,
    BrushedAluminum,
    CopperPatina,
    RustedSteel,
    StitchedLeather,
    Chainmail,
    GlazedCeramicTiles,
}

impl MaterialPreset {
    /// Every built-in preset, in a stable order for iteration/tests.
    pub const ALL: [MaterialPreset; 24] = [
        MaterialPreset::DryStoneWall,
        MaterialPreset::SlateShingles,
        MaterialPreset::AgedLimePlaster,
        MaterialPreset::TimberPlanks,
        MaterialPreset::Cobblestones,
        MaterialPreset::ForgedIron,
        MaterialPreset::WovenCloth,
        MaterialPreset::GranularSnowIce,
        MaterialPreset::FlemishBrick,
        MaterialPreset::ClayRoofTiles,
        MaterialPreset::TerracottaStucco,
        MaterialPreset::BoardConcrete,
        MaterialPreset::Asphalt,
        MaterialPreset::WetAsphalt,
        MaterialPreset::GraniteRock,
        MaterialPreset::TreeBark,
        MaterialPreset::SandRipples,
        MaterialPreset::CrackedMud,
        MaterialPreset::BrushedAluminum,
        MaterialPreset::CopperPatina,
        MaterialPreset::RustedSteel,
        MaterialPreset::StitchedLeather,
        MaterialPreset::Chainmail,
        MaterialPreset::GlazedCeramicTiles,
    ];

    /// Human-readable preset name.
    pub fn name(self) -> &'static str {
        match self {
            MaterialPreset::DryStoneWall => "dry_stone_wall",
            MaterialPreset::SlateShingles => "slate_shingles",
            MaterialPreset::AgedLimePlaster => "aged_lime_plaster",
            MaterialPreset::TimberPlanks => "timber_planks",
            MaterialPreset::Cobblestones => "cobblestones",
            MaterialPreset::ForgedIron => "forged_iron",
            MaterialPreset::WovenCloth => "woven_cloth",
            MaterialPreset::GranularSnowIce => "granular_snow_ice",
            MaterialPreset::FlemishBrick => "flemish_brick",
            MaterialPreset::ClayRoofTiles => "clay_roof_tiles",
            MaterialPreset::TerracottaStucco => "terracotta_stucco",
            MaterialPreset::BoardConcrete => "board_concrete",
            MaterialPreset::Asphalt => "asphalt",
            MaterialPreset::WetAsphalt => "wet_asphalt",
            MaterialPreset::GraniteRock => "granite_rock",
            MaterialPreset::TreeBark => "tree_bark",
            MaterialPreset::SandRipples => "sand_ripples",
            MaterialPreset::CrackedMud => "cracked_mud",
            MaterialPreset::BrushedAluminum => "brushed_aluminum",
            MaterialPreset::CopperPatina => "copper_patina",
            MaterialPreset::RustedSteel => "rusted_steel",
            MaterialPreset::StitchedLeather => "stitched_leather",
            MaterialPreset::Chainmail => "chainmail",
            MaterialPreset::GlazedCeramicTiles => "glazed_ceramic_tiles",
        }
    }

    /// Whether this preset's primary surface is metallic.
    pub fn is_metal(self) -> bool {
        matches!(
            self,
            MaterialPreset::ForgedIron
                | MaterialPreset::BrushedAluminum
                | MaterialPreset::CopperPatina
                | MaterialPreset::RustedSteel
                | MaterialPreset::Chainmail
        )
    }

    /// Synthesize this preset on the unit torus.
    pub fn generate(self, size: usize, seed: u32) -> TextureSet {
        match self {
            MaterialPreset::DryStoneWall => dry_stone_wall(size, seed),
            MaterialPreset::SlateShingles => slate_shingles(size, seed),
            MaterialPreset::AgedLimePlaster => aged_lime_plaster(size, seed),
            MaterialPreset::TimberPlanks => timber_planks(size, seed),
            MaterialPreset::Cobblestones => cobblestones(size, seed),
            MaterialPreset::ForgedIron => forged_iron(size, seed),
            MaterialPreset::WovenCloth => woven_cloth(size, seed, [0.55, 0.47, 0.35]),
            MaterialPreset::GranularSnowIce => granular_snow_ice(size, seed),
            MaterialPreset::FlemishBrick => flemish_brick(size, seed),
            MaterialPreset::ClayRoofTiles => clay_roof_tiles(size, seed),
            MaterialPreset::TerracottaStucco => terracotta_stucco(size, seed),
            MaterialPreset::BoardConcrete => board_concrete(size, seed),
            MaterialPreset::Asphalt => asphalt(size, seed),
            MaterialPreset::WetAsphalt => wet_asphalt(size, seed),
            MaterialPreset::GraniteRock => granite_rock(size, seed),
            MaterialPreset::TreeBark => tree_bark(size, seed),
            MaterialPreset::SandRipples => sand_ripples(size, seed),
            MaterialPreset::CrackedMud => cracked_mud(size, seed),
            MaterialPreset::BrushedAluminum => brushed_aluminum(size, seed),
            MaterialPreset::CopperPatina => copper_patina(size, seed),
            MaterialPreset::RustedSteel => rusted_steel(size, seed),
            MaterialPreset::StitchedLeather => stitched_leather(size, seed, [0.42, 0.27, 0.16]),
            MaterialPreset::Chainmail => chainmail(size, seed),
            MaterialPreset::GlazedCeramicTiles => glazed_ceramic_tiles(size, seed, [0.42, 0.62, 0.55]),
        }
    }
}

/// Layer cavity-hugging moss/lichen and downward (`+V`) rain/water staining onto any tileable [`TextureSet`].
///
/// Reads the ORM height (`A`) and AO (`R`) to bias moss into low, occluded crevices; adds faint gravity streaks
/// running toward `+V`, raises roughness in mossy patches and slightly lowers it in damp streaks. Both layers are
/// periodic and deterministic from `seed`; `(0.0, 0.0)` is an exact no-op.
pub fn apply_weathering(set: &mut TextureSet, moss_amount: f32, stain_amount: f32, seed: u32) {
    let moss_amount = moss_amount.clamp(0.0, 1.0);
    let stain_amount = stain_amount.clamp(0.0, 1.0);
    if moss_amount <= 0.0 && stain_amount <= 0.0 {
        return;
    }
    let n = set.orm.width as usize;
    if n == 0 || set.orm.height as usize != n {
        return;
    }
    let mut height = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    for i in 0..n * n {
        height.push(set.orm.pixels[i * 4 + 3] as f32 / 255.0);
        ao.push(set.orm.pixels[i * 4] as f32 / 255.0);
        rough.push(set.orm.pixels[i * 4 + 1] as f32 / 255.0);
    }
    // --- cavity-hugging moss / lichen -------------------------------------------------------------
    if moss_amount > 0.0 {
        let p1 = kit::fbm(n, 5, seed ^ 0x4D4F5353, 4);
        let p2 = kit::fbm(n, 13, seed ^ 0x4C494348, 3);
        let fine = kit::fbm(n, 28, seed ^ 0x4C494348, 2);
        let mut raw = Vec::with_capacity(n * n);
        for i in 0..n * n {
            let cav = (1.0 - height[i]) * 0.55 + (1.0 - ao[i]) * 0.45;
            let patch = p1.d[i] * 0.55 + p2.d[i] * 0.25;
            raw.push(patch + cav * 0.55);
        }
        let field = Field { n, d: raw };
        let frac = (moss_amount * 0.62).clamp(0.0, 0.85);
        let th = field.coverage_threshold(frac);
        let dark_moss = [0.20f32, 0.27, 0.12];
        let pale_lichen = [0.43f32, 0.50, 0.28];
        for i in 0..n * n {
            let m = sstep(th, th + 0.085, field.d[i]);
            if m <= 0.0 {
                continue;
            }
            let fm = sstep(0.30, 0.72, fine.d[i]);
            let mc = mixc(dark_moss, pale_lichen, fm * 0.65);
            let k = m * 0.82;
            let a = i * 4;
            let r0 = set.albedo.pixels[a] as f32 / 255.0;
            let g0 = set.albedo.pixels[a + 1] as f32 / 255.0;
            let b0 = set.albedo.pixels[a + 2] as f32 / 255.0;
            set.albedo.pixels[a] = ((r0 + (mc[0] - r0) * k).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            set.albedo.pixels[a + 1] = ((g0 + (mc[1] - g0) * k).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            set.albedo.pixels[a + 2] = ((b0 + (mc[2] - b0) * k).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            let rnew = (rough[i] + m * (0.10 + 0.08 * (1.0 - rough[i]))).min(0.98);
            set.orm.pixels[a + 1] = (rnew.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            rough[i] = rnew;
        }
    }
    // --- downward (+V) water staining -------------------------------------------------------------
    if stain_amount > 0.0 {
        let src = Field::from_fn(n, |u, v| {
            let n1 = pnoise2xy(u * 28.0, v * 3.0, 28, 3, seed ^ 0x53545231);
            let n2 = pnoise2xy(u * 9.0, v * 2.0, 9, 2, seed ^ 0x53545232);
            (0.55 * n1 + 0.45 * n2).max(0.0).powi(2)
        });
        let sink = Field::from_fn(n, |u, v| {
            let n3 = pnoise2xy(u * 12.0, v * 4.0, 12, 4, seed ^ 0x53545233);
            0.0025 + 0.010 * (n3 * 0.5 + 0.5)
        });
        let streaks = kit::streak(&src, &sink, 0.982);
        let maxv = streaks.d.iter().copied().fold(0.0f32, f32::max).max(1e-5);
        let wash = Field::from_fn(n, |u, v| {
            let w = pnoise2xy(u * 5.0, v * 2.0, 5, 2, seed ^ 0x53545234);
            w.max(0.0).powf(1.4)
        });
        let maxw = wash.d.iter().copied().fold(0.0f32, f32::max).max(1e-5);
        for i in 0..n * n {
            let st = (streaks.d[i] / maxv).clamp(0.0, 1.0).powf(0.75);
            let ws = (wash.d[i] / maxw).clamp(0.0, 1.0);
            let mask = (0.70 * st + 0.30 * ws) * stain_amount;
            if mask <= 0.001 {
                continue;
            }
            let a = i * 4;
            let damp_keep = 1.0 - 0.42 * mask;
            let r0 = set.albedo.pixels[a] as f32 / 255.0;
            let g0 = set.albedo.pixels[a + 1] as f32 / 255.0;
            let b0 = set.albedo.pixels[a + 2] as f32 / 255.0;
            let tint_r = damp_keep * 0.99 + 0.02 * mask;
            let tint_g = damp_keep * 0.985 + 0.025 * mask;
            let tint_b = damp_keep * 0.97 + 0.035 * mask;
            set.albedo.pixels[a] = ((r0 * tint_r).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            set.albedo.pixels[a + 1] = ((g0 * tint_g).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            set.albedo.pixels[a + 2] = ((b0 * tint_b).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            let rnew = (rough[i] - 0.10 * mask).max(0.20);
            set.orm.pixels[a + 1] = (rnew.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            rough[i] = rnew;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nocturne_core::TextureKind;

    fn pixel_sum(t: &nocturne_core::TextureData) -> u64 {
        t.pixels.iter().map(|&b| b as u64).sum()
    }

    #[test]
    fn all_presets_valid_pbr_and_deterministic() {
        let n = 128usize;
        for preset in MaterialPreset::ALL {
            let a = preset.generate(n, 0xC0FFEE);
            let b = preset.generate(n, 0xC0FFEE);
            for (name, x, y) in [
                ("albedo", &a.albedo, &b.albedo),
                ("normal", &a.normal, &b.normal),
                ("orm", &a.orm, &b.orm),
            ] {
                assert_eq!(x.width as usize, n, "{} {name} width", preset.name());
                assert_eq!(x.height as usize, n, "{} {name} height", preset.name());
                assert_eq!(x.pixels.len(), n * n * 4, "{} {name} len", preset.name());
                assert_eq!(x.pixels, y.pixels, "{} {name} deterministic", preset.name());
            }
            assert_eq!(a.albedo.kind, TextureKind::Srgb, "{} albedo kind", preset.name());
            assert_eq!(a.normal.kind, TextureKind::Linear, "{} normal kind", preset.name());
            assert_eq!(a.orm.kind, TextureKind::Linear, "{} orm kind", preset.name());
            assert_ne!(pixel_sum(&a.albedo), 0, "{} albedo not empty", preset.name());

            // Albedo mean and variance: not solid, not crushed black, not clipped white.
            let mut sum = 0.0f32;
            let mut sum2 = 0.0f32;
            for px in a.albedo.pixels.chunks_exact(4) {
                let luma = (0.2126 * px[0] as f32 + 0.7152 * px[1] as f32 + 0.0722 * px[2] as f32) / 255.0;
                sum += luma;
                sum2 += luma * luma;
            }
            let cnt = (n * n) as f32;
            let mean = sum / cnt;
            let var = (sum2 / cnt - mean * mean).max(0.0);
            assert!(var.sqrt() > 0.008, "{} albedo std too flat: {var}", preset.name());
            assert!(
                (0.08..0.86).contains(&mean),
                "{} albedo mean out of plausible range: {mean}",
                preset.name()
            );

            // Height variance.
            let mut hs = 0.0f32;
            let mut hs2 = 0.0f32;
            for px in a.orm.pixels.chunks_exact(4) {
                let h = px[3] as f32 / 255.0;
                hs += h;
                hs2 += h * h;
            }
            let hmean = hs / cnt;
            let hvar = (hs2 / cnt - hmean * hmean).max(0.0);
            assert!(hvar.sqrt() > 0.025, "{} height too flat: {hvar}", preset.name());

            // Normals: unit-ish, z > 0.5 everywhere, mean near flat (128,128,255).
            let mut nx = 0.0f32;
            let mut ny = 0.0f32;
            let mut nz = 0.0f32;
            for px in a.normal.pixels.chunks_exact(4) {
                assert!(px[2] > 128, "{} normal z <= 128: {}", preset.name(), px[2]);
                let x = px[0] as f32 / 127.5 - 1.0;
                let y = px[1] as f32 / 127.5 - 1.0;
                let z = px[2] as f32 / 127.5 - 1.0;
                let len = (x * x + y * y + z * z).sqrt();
                assert!((len - 1.0).abs() < 0.08, "{} normal not unit: {len}", preset.name());
                nx += x;
                ny += y;
                nz += z;
            }
            assert!((nx / cnt).abs() < 0.08, "{} mean normal x off: {}", preset.name(), nx / cnt);
            assert!((ny / cnt).abs() < 0.08, "{} mean normal y off: {}", preset.name(), ny / cnt);
            assert!(nz / cnt > 0.80, "{} mean normal z too shallow: {}", preset.name(), nz / cnt);

            // Metallic: metal presets read metallic (some show bare metal alongside oxide/patina);
            // every dielectric stays essentially non-metal.
            let mut ms = 0.0f32;
            let mut mmax = 0.0f32;
            for px in a.orm.pixels.chunks_exact(4) {
                let m = px[2] as f32 / 255.0;
                ms += m;
                mmax = mmax.max(m);
            }
            let mmean = ms / cnt;
            match preset {
                MaterialPreset::ForgedIron => {
                    assert!(mmean > 0.5, "forged_iron mean metallic too low: {mmean}");
                    assert!(mmax > 0.85, "forged_iron max metallic too low: {mmax}");
                }
                MaterialPreset::BrushedAluminum => {
                    assert!(mmean > 0.80, "brushed_aluminum mean metallic too low: {mmean}");
                }
                MaterialPreset::CopperPatina => {
                    assert!(mmax > 0.85, "copper_patina should keep clean copper metallic: {mmax}");
                    assert!(mmean > 0.25, "copper_patina patina coverage too high: {mmean}");
                }
                MaterialPreset::RustedSteel => {
                    assert!(mmax > 0.78, "rusted_steel should keep bare steel metallic: {mmax}");
                    assert!(mmean > 0.25, "rusted_steel rust coverage too high: {mmean}");
                }
                MaterialPreset::Chainmail => {
                    assert!(mmean > 0.35, "chainmail ring coverage too low: {mmean}");
                    assert!(mmax > 0.80, "chainmail rings not metallic: {mmax}");
                }
                _ => {
                    assert!(!preset.is_metal(), "{} missing metallic expectations", preset.name());
                    assert!(mmean < 0.05, "{} should be non-metal, got {mmean}", preset.name());
                }
            }

            // Roughness stays inside sane ORM bounds.
            for px in a.orm.pixels.chunks_exact(4) {
                let r = px[1] as f32 / 255.0;
                assert!((0.05..=0.98).contains(&r), "{} roughness out of range: {r}", preset.name());
                assert!(px[0] >= 60, "{} AO out of range: {}", preset.name(), px[0]);
            }
        }
    }

    #[test]
    fn material_specific_pbr_checks() {
        // Wet asphalt: glossy puddle basins (roughness ~0.08-0.18) over damp crowns (~0.62-0.78).
        let wet = wet_asphalt(160, 0x51EE);
        let mut rvals: Vec<f32> = wet.orm.pixels.chunks_exact(4).map(|p| p[1] as f32 / 255.0).collect();
        rvals.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let n = rvals.len();
        let low_mean: f32 = rvals[..n / 12].iter().sum::<f32>() / (n / 12) as f32;
        let high_mean: f32 = rvals[n - n / 4..].iter().sum::<f32>() / (n / 4) as f32;
        assert!(low_mean < 0.20, "wet_asphalt puddles not glossy enough: {low_mean}");
        assert!(low_mean >= 0.07, "wet_asphalt puddles suspiciously smooth: {low_mean}");
        assert!(high_mean > 0.62, "wet_asphalt damp crowns too smooth: {high_mean}");
        assert!(high_mean <= 0.80, "wet_asphalt damp crowns too rough: {high_mean}");
        let wet_m: f32 = wet.orm.pixels.chunks_exact(4).map(|p| p[2] as f32 / 255.0).sum::<f32>() / n as f32;
        assert!(wet_m < 0.01, "wet_asphalt must be dielectric, got {wet_m}");

        // Brushed aluminium: satin roughness range + high metallic.
        let alu = brushed_aluminum(128, 0x51EE);
        let alu_r: Vec<f32> = alu.orm.pixels.chunks_exact(4).map(|p| p[1] as f32 / 255.0).collect();
        let alu_rmin = alu_r.iter().copied().fold(f32::MAX, f32::min);
        let alu_rmax = alu_r.iter().copied().fold(0.0f32, f32::max);
        assert!((0.20..=0.26).contains(&alu_rmin), "brushed_aluminum min roughness {alu_rmin}");
        assert!((0.34..=0.42).contains(&alu_rmax), "brushed_aluminum max roughness {alu_rmax}");
        let alu_m: f32 = alu.orm.pixels.chunks_exact(4).map(|p| p[2] as f32 / 255.0).sum::<f32>()
            / (128 * 128) as f32;
        assert!(alu_m > 0.85, "brushed_aluminum metallic {alu_m}");

        // Glazed ceramic tiles: glossy glaze vs matte grout, dielectric.
        let tile = glazed_ceramic_tiles(128, 0x51EE, [0.42, 0.62, 0.55]);
        let mut tr: Vec<f32> = tile.orm.pixels.chunks_exact(4).map(|p| p[1] as f32 / 255.0).collect();
        tr.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let tn = tr.len();
        let glaze_mean: f32 = tr[..tn * 3 / 4].iter().sum::<f32>() / (tn * 3 / 4) as f32;
        let grout_max = tr[tn - 1];
        assert!(glaze_mean < 0.30, "glazed tiles glaze roughness too high: {glaze_mean}");
        assert!(grout_max > 0.80, "glazed tiles grout roughness too low: {grout_max}");

        // Copper patina: a meaningful share of clean metallic copper survives.
        let cu = copper_patina(128, 0x51EE);
        let cu_m: f32 = cu.orm.pixels.chunks_exact(4).map(|p| p[2] as f32 / 255.0).sum::<f32>()
            / (128 * 128) as f32;
        assert!((0.30..=0.75).contains(&cu_m), "copper_patina metallic balance off: {cu_m}");

        // Rusted steel: both bare steel and rust coexist, pitting lowers AO somewhere.
        let rs = rusted_steel(128, 0x51EE);
        let rs_m: f32 = rs.orm.pixels.chunks_exact(4).map(|p| p[2] as f32 / 255.0).sum::<f32>()
            / (128 * 128) as f32;
        assert!((0.30..=0.72).contains(&rs_m), "rusted_steel metallic balance off: {rs_m}");
        assert!(rs.orm.pixels.chunks_exact(4).any(|p| p[0] < 170), "rusted_steel should have pitted AO");
    }

    #[test]
    fn all_presets_tile_seamlessly() {
        let n = 128usize;
        for preset in MaterialPreset::ALL {
            let set = preset.generate(n, 0x51EE);
            let mut border_col_l = 0.0f32;
            let mut border_row_v = 0.0f32;
            let mut inner_col_l = 0.0f32;
            let mut inner_row_v = 0.0f32;
            let mut border_h_x = 0.0f32;
            let mut border_h_y = 0.0f32;
            let mut inner_h_x = 0.0f32;
            let mut inner_h_y = 0.0f32;
            let luma = |x: usize, y: usize| -> f32 {
                let i = (y * n + x) * 4;
                let p = &set.albedo.pixels[i..i + 4];
                (0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32) / 255.0
            };
            let hgt = |x: usize, y: usize| -> f32 {
                set.orm.pixels[(y * n + x) * 4 + 3] as f32 / 255.0
            };
            for k in 0..n {
                border_col_l += (luma(0, k) - luma(n - 1, k)).abs();
                border_row_v += (luma(k, 0) - luma(k, n - 1)).abs();
                border_h_x += (hgt(0, k) - hgt(n - 1, k)).abs();
                border_h_y += (hgt(k, 0) - hgt(k, n - 1)).abs();
                for col in (n / 8..n - n / 8).step_by(7) {
                    inner_col_l += (luma(col, k) - luma(col + 1, k)).abs();
                    inner_h_x += (hgt(col, k) - hgt(col + 1, k)).abs();
                }
                for row in (n / 8..n - n / 8).step_by(7) {
                    inner_row_v += (luma(k, row) - luma(k, row + 1)).abs();
                    inner_h_y += (hgt(k, row) - hgt(k, row + 1)).abs();
                }
            }
            let samples_inner = (n * ((n - n / 4) / 7)) as f32;
            let border_col_l = border_col_l / n as f32;
            let border_row_v = border_row_v / n as f32;
            let inner_col_l = inner_col_l / samples_inner;
            let inner_row_v = inner_row_v / samples_inner;
            let border_h_x = border_h_x / n as f32;
            let border_h_y = border_h_y / n as f32;
            let inner_h_x = inner_h_x / samples_inner;
            let inner_h_y = inner_h_y / samples_inner;
            let ok = |b: f32, i: f32| b <= i * 2.4 + 0.018;
            assert!(ok(border_col_l, inner_col_l), "{} albedo U seam: {border_col_l} vs {inner_col_l}", preset.name());
            assert!(ok(border_row_v, inner_row_v), "{} albedo V seam: {border_row_v} vs {inner_row_v}", preset.name());
            assert!(ok(border_h_x, inner_h_x), "{} height U seam: {border_h_x} vs {inner_h_x}", preset.name());
            assert!(ok(border_h_y, inner_h_y), "{} height V seam: {border_h_y} vs {inner_h_y}", preset.name());
        }
    }

    #[test]
    fn apply_weathering_modifies_cavities_deterministically() {
        let base = cobblestones(96, 777);

        // Zero amounts are an exact no-op.
        let mut noop = base.clone();
        apply_weathering(&mut noop, 0.0, 0.0, 999);
        assert_eq!(noop.albedo.pixels, base.albedo.pixels);
        assert_eq!(noop.normal.pixels, base.normal.pixels);
        assert_eq!(noop.orm.pixels, base.orm.pixels);

        // Whole-pipeline determinism and preserved metadata.
        let mut a = base.clone();
        let mut b = base.clone();
        apply_weathering(&mut a, 0.4, 0.25, 4242);
        apply_weathering(&mut b, 0.4, 0.25, 4242);
        assert_eq!(a.albedo.pixels, b.albedo.pixels);
        assert_eq!(a.normal.pixels, b.normal.pixels);
        assert_eq!(a.orm.pixels, b.orm.pixels);
        assert_eq!(a.albedo.width, base.albedo.width);
        assert_eq!(a.albedo.height, base.albedo.height);
        assert_eq!(a.albedo.kind, base.albedo.kind);
        assert_eq!(a.normal.kind, base.normal.kind);
        assert_eq!(a.orm.kind, base.orm.kind);
        assert_ne!(a.albedo.pixels, base.albedo.pixels, "weathering should change albedo");

        // Moss-only pass greys/roughens into low cavities (greener, rougher, lower heights).
        let mut moss = base.clone();
        apply_weathering(&mut moss, 0.5, 0.0, 4242);
        let cnt = (96 * 96) as f32;
        let mean_h: f32 = base.orm.pixels.chunks_exact(4).map(|p| p[3] as f32 / 255.0).sum::<f32>() / cnt;
        let mean_ao: f32 = base.orm.pixels.chunks_exact(4).map(|p| p[0] as f32 / 255.0).sum::<f32>() / cnt;
        let mut changed = 0usize;
        let mut green_shift = 0.0f32;
        let mut rough_shift = 0.0f32;
        let mut h_sel = 0.0f32;
        let mut ao_sel = 0.0f32;
        for i in 0..96 * 96 {
            let a0 = &base.albedo.pixels[i * 4..i * 4 + 4];
            let a1 = &moss.albedo.pixels[i * 4..i * 4 + 4];
            if a0 != a1 {
                changed += 1;
                let green0 = a0[1] as f32 - 0.5 * (a0[0] as f32 + a0[2] as f32);
                let green1 = a1[1] as f32 - 0.5 * (a1[0] as f32 + a1[2] as f32);
                green_shift += green1 - green0;
                let r0 = base.orm.pixels[i * 4 + 1] as f32 / 255.0;
                let r1 = moss.orm.pixels[i * 4 + 1] as f32 / 255.0;
                rough_shift += r1 - r0;
                h_sel += base.orm.pixels[i * 4 + 3] as f32 / 255.0;
                ao_sel += base.orm.pixels[i * 4] as f32 / 255.0;
            }
        }
        assert!(changed > 40, "moss should affect a meaningful area, changed {changed}");
        let cf = changed as f32;
        assert!(green_shift / cf > 1.0, "moss should shift pixels greener: {}", green_shift / cf);
        assert!(rough_shift / cf > 0.02, "moss should raise roughness: {}", rough_shift / cf);
        assert!(h_sel / cf < mean_h + 0.02, "moss should prefer low cavities: {} vs {mean_h}", h_sel / cf);
        assert!(ao_sel / cf < mean_ao + 0.03, "moss should prefer occluded cavities: {} vs {mean_ao}", ao_sel / cf);
    }

    #[test]
    fn presets_512_generate_under_budget() {
        let mut worst = 0.0f64;
        let mut total = 0.0f64;
        let mut report = String::new();
        let mut over = Vec::new();
        for preset in MaterialPreset::ALL {
            let t = std::time::Instant::now();
            let _set = preset.generate(512, 9001);
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            worst = worst.max(ms);
            total += ms;
            report.push_str(&format!("{}={:.1}ms ", preset.name(), ms));
            if ms >= 150.0 {
                over.push(format!("{} took {:.1} ms at 512x512", preset.name(), ms));
            }
        }
        let avg = total / MaterialPreset::ALL.len() as f64;
        eprintln!("[materials 512x512] {report}worst={worst:.1}ms avg={avg:.1}ms");
        assert!(over.is_empty(), "{over:?}");
    }

    #[test]
    fn contact_sheets_for_visual_audit() {
        // Write 6x4 contact sheets of all 24 presets' albedo and normal maps when scratch output is available.
        let out_dir = std::env::var_os("NOCTURNE_TEST_OUT")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("nocturne-tests").join("materials_contact_sheets"));
        if let Err(e) = std::fs::create_dir_all(&out_dir) {
            eprintln!("contact sheet skipped: {e}");
            return;
        }
        let tile = 128usize;
        let sheet_w = 6 * tile;
        let sheet_h = 4 * tile;
        let mut albedo_sheet = vec![0u8; sheet_w * sheet_h * 3];
        let mut normal_sheet = vec![0u8; sheet_w * sheet_h * 3];
        for (idx, preset) in MaterialPreset::ALL.iter().enumerate() {
            let set = preset.generate(tile, 0xC0FFEE);
            let cx = (idx % 6) * tile;
            let cy = (idx / 6) * tile;
            for ty in 0..tile {
                for tx in 0..tile {
                    let src = (ty * tile + tx) * 4;
                    let dst = ((cy + ty) * sheet_w + (cx + tx)) * 3;
                    albedo_sheet[dst] = set.albedo.pixels[src];
                    albedo_sheet[dst + 1] = set.albedo.pixels[src + 1];
                    albedo_sheet[dst + 2] = set.albedo.pixels[src + 2];
                    normal_sheet[dst] = set.normal.pixels[src];
                    normal_sheet[dst + 1] = set.normal.pixels[src + 1];
                    normal_sheet[dst + 2] = set.normal.pixels[src + 2];
                }
            }
        }
        let write_png = |path: &std::path::Path, data: &[u8]| -> std::io::Result<()> {
            let file = std::fs::File::create(path)?;
            let mut enc = png::Encoder::new(std::io::BufWriter::new(file), sheet_w as u32, sheet_h as u32);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header()?;
            writer.write_image_data(data)?;
            Ok(())
        };
        if let Err(e) = write_png(&out_dir.join("materials_albedo_24.png"), &albedo_sheet)
            .and_then(|_| write_png(&out_dir.join("materials_normal_24.png"), &normal_sheet))
        {
            eprintln!("contact sheet write failed: {e}");
        }
    }
}
