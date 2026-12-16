//! Fabric and armour PBR presets on the unit torus: stitched leather and riveted chainmail.

use super::super::kit::{mixc, sstep, Field, Pbr};
use super::super::TextureSet;
use super::{clampf, pack};
use crate::noise::{hash2f, pnoise2xy, pworley2xy_off};

/// Pebbled grain leather with natural pores, crease patina, a subtle raised stitched seam across the
/// middle and a warm satin sheen (`roughness 0.42-0.65`).
pub fn stitched_leather(size: usize, seed: u32, base_srgb: [f32; 3]) -> TextureSet {
    let n = size.max(8);
    let nf = n as f32;
    let cells = 24i32;
    let rows = 24i32;
    let stitches = 22i32;
    let t_stitches = stitches as f32;
    let mut pbr = Pbr::new(n);
    pbr.normal_strength = 2.25;
    pbr.cavity_gain = 3.6;
    pbr.cavity_radius = 2;
    let mut height = Vec::with_capacity(n * n);
    let mut albedo = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let base = [
        clampf(base_srgb[0], 0.06, 0.80),
        clampf(base_srgb[1], 0.06, 0.80),
        clampf(base_srgb[2], 0.06, 0.80),
    ];
    let thread_col = [0.68f32, 0.58, 0.42];
    let crease_col = [0.10f32, 0.065, 0.040];
    for y in 0..n {
        let v = (y as f32 + 0.5) / nf;
        for x in 0..n {
            let u = (x as f32 + 0.5) / nf;
            let w1 = pnoise2xy(u * 7.0, v * 7.0, 7, 7, seed ^ 0x0101);
            let w2 = pnoise2xy(u * 7.0 + 3.9, v * 7.0 + 1.3, 7, 7, seed ^ 0x0202);
            let (f1, f2, cid, _ox, _oy) = pworley2xy_off(
                (u + 0.007 * w1) * cells as f32,
                (v + 0.007 * w2) * rows as f32,
                cells,
                rows,
                seed ^ 0x0303,
            );
            let pebble = (1.0 - (f1 / 0.80).clamp(0.0, 1.0).powi(2)).max(0.0).sqrt();
            let crease = 1.0 - sstep(0.0, 0.19, (f2 - f1).max(0.0));
            let pore_n = 0.5 + 0.5 * pnoise2xy(u * 72.0, v * 72.0, 72, 72, seed ^ 0x0404);
            let pore = sstep(0.72, 0.90, pore_n) * sstep(0.35, 0.75, pebble) * 0.85;
            let fine = pnoise2xy(u * 64.0, v * 64.0, 64, 64, seed ^ 0x0505);
            let undul = pnoise2xy(u * 3.0, v * 3.0, 3, 3, seed ^ 0x0606);
            let wear_n = 0.5 + 0.5 * pnoise2xy(u * 5.0, v * 5.0, 5, 5, seed ^ 0x0707);
            let wear = sstep(0.45, 0.85, pebble * 0.62 + wear_n * 0.38);
            // Horizontal stitched seam band across v = 0.5 with slanted raised thread dashes.
            let seam_d = (v - 0.5).abs();
            let seam_groove = 1.0 - sstep(0.010, 0.030, seam_d + 0.004 * w1);
            let su = (u * t_stitches + 0.37).fract();
            let col_i = ((u * t_stitches + 0.37).floor() as i32).rem_euclid(stitches);
            let jit = hash2f(col_i, 9, seed ^ 0x0808) - 0.5;
            let du = (su - 0.5) / t_stitches;
            let dv = v - 0.5 + 0.0018 * jit;
            let along = du * 0.78 + dv * 0.63;
            let across = -du * 0.63 + dv * 0.78;
            let along_m = 1.0 - sstep(0.0125, 0.0170, along.abs());
            let across_m = 1.0 - sstep(0.0024, 0.0038, across.abs());
            let stitch = (along_m * across_m).clamp(0.0, 1.0);
            let thread_twist = 0.5 + 0.5 * pnoise2xy(u * 96.0, v * 96.0, 96, 96, seed ^ 0x0909);
            let h = 0.47
                + 0.11 * pebble
                + 0.055 * undul
                + 0.018 * fine
                - 0.060 * crease
                - 0.040 * pore
                - 0.060 * seam_groove * (1.0 - stitch)
                + 0.070 * stitch * (0.85 + 0.15 * thread_twist);
            height.push(h);
            let mut col = [
                base[0] * (0.72 + 0.42 * pebble + 0.08 * undul),
                base[1] * (0.72 + 0.42 * pebble + 0.08 * undul),
                base[2] * (0.72 + 0.42 * pebble + 0.08 * undul),
            ];
            col = [col[0] * (0.94 + 0.14 * wear_n), col[1] * (0.94 + 0.14 * wear_n), col[2] * (0.94 + 0.12 * wear_n)];
            let cidh = hash2f(cid as i32, 5, seed ^ 0x0A0A);
            let var = 0.92 + 0.16 * cidh;
            col = [col[0] * var, col[1] * var, col[2] * var];
            col = mixc(col, crease_col, clampf(crease * 0.46 + pore * 0.62, 0.0, 0.8));
            col = mixc(col, base, seam_groove * 0.30);
            let thread_c = [
                thread_col[0] * (0.82 + 0.24 * thread_twist),
                thread_col[1] * (0.82 + 0.24 * thread_twist),
                thread_col[2] * (0.82 + 0.22 * thread_twist),
            ];
            col = mixc(col, thread_c, stitch * 0.92);
            albedo.push([
                clampf(col[0], 0.025, 0.88),
                clampf(col[1], 0.025, 0.88),
                clampf(col[2], 0.025, 0.88),
            ]);
            let r_leather = (0.58 - 0.15 * wear + 0.07 * crease + 0.04 * pore + 0.03 * (fine * 0.5 + 0.5))
                .clamp(0.42, 0.65);
            rough.push((r_leather + (0.55 - r_leather) * stitch).clamp(0.40, 0.66));
            let ao_v = (0.80 + 0.20 * pebble) * (1.0 - 0.22 * crease) * (1.0 - 0.25 * pore)
                * (1.0 - 0.25 * seam_groove * (1.0 - stitch))
                * (1.0 + 0.08 * stitch);
            ao.push(clampf(ao_v, 0.32, 1.0));
        }
    }
    pbr.height = Field { n, d: height };
    pbr.albedo = albedo;
    pbr.rough = Field { n, d: rough };
    pbr.ao = Field { n, d: ao };
    pack(pbr)
}

/// Interlocking 4-in-1 riveted chainmail: staggered rings of alternating stretch and lean, rounded wire
/// relief, small peened rivets, dark suede backing through the gaps and gleaming steel (`metallic ~0.88`
/// on rings, `0.0` in the gaps).
pub fn chainmail(size: usize, seed: u32) -> TextureSet {
    let n = size.max(8);
    let nf = n as f32;
    let cols = 9i32;
    let rows = 9i32;
    let t_cols = cols as f32;
    let t_rows = rows as f32;
    let mut pbr = Pbr::new(n);
    pbr.normal_strength = 2.7;
    pbr.cavity_gain = 3.8;
    pbr.cavity_radius = 2;
    let mut height = Vec::with_capacity(n * n);
    let mut albedo = Vec::with_capacity(n * n);
    let mut rough = Vec::with_capacity(n * n);
    let mut metal = Vec::with_capacity(n * n);
    let mut ao = Vec::with_capacity(n * n);
    let backing = [0.060f32, 0.055, 0.050];
    let steel_dark = [0.30f32, 0.32, 0.35];
    let steel_light = [0.57, 0.59, 0.62];
    let ring_r = 0.520f32;
    let wire_w = 0.132f32;
    // Rivet point on the ring centreline at a fixed angle.
    let riv_x = ring_r * 0.71f32;
    let riv_y = ring_r * 0.70f32;
    for y in 0..n {
        let v = (y as f32 + 0.5) / nf;
        let vv = v * t_rows;
        let row_f = vv.floor();
        let base_row = row_f as i32;
        for x in 0..n {
            let u = (x as f32 + 0.5) / nf;
            let uu = u * t_cols;
            let fine = pnoise2xy(u * 72.0, v * 72.0, 72, 72, seed ^ 0x0101);
            // Best (top-most) ring wire at this pixel across 3 neighbouring rows x 2 columns.
            let mut best_h = 0.0f32;
            let mut best_d = 1.0f32;
            let mut best_id = 0.0f32;
            let mut best_rivet = 0.0f32;
            for dr in -1..=1 {
                let row = base_row + dr;
                let rm = row.rem_euclid(rows);
                let off = 0.5 * (rm & 1) as f32;
                let xs = uu - off;
                let col0 = xs.floor() as i32;
                for dc in 0..=1 {
                    let col = col0 + dc;
                    let cm = col.rem_euclid(cols);
                    let par = (rm + cm) & 1;
                    let cu = col as f32 + off + 0.5;
                    let cv = row as f32 + 0.5;
                    let dx = uu - cu;
                    let dy = vv - cv;
                    // Alternating slightly oval lean gives the interlocked 4-in-1 read.
                    let sx = 1.0 + 0.13 * (par as f32 - 0.5) * 2.0 * 0.5;
                    let sy = 1.0 - 0.13 * (par as f32 - 0.5) * 2.0 * 0.5;
                    let ex = dx / sx;
                    let ey = dy / sy;
                    let rr = (ex * ex + ey * ey).sqrt();
                    let q = (rr - ring_r).abs();
                    if q > wire_w * 1.15 {
                        continue;
                    }
                    let tube = (1.0 - (q / wire_w).clamp(0.0, 1.0).powi(2)).max(0.0).sqrt();
                    let parity_lift = 0.075 * par as f32;
                    let h_ring = 0.30 + 0.42 * tube + parity_lift;
                    // Rounded peened rivet head on the upper-left quadrant of each link.
                    let dir = if par == 0 { 1.0 } else { -1.0 };
                    let rdx = dx - dir * riv_x;
                    let rdy = dy - riv_y * dir;
                    let rd = (rdx * rdx + rdy * rdy).sqrt();
                    let rivet = 1.0 - sstep(0.070, 0.115, rd);
                    let h_val = h_ring + 0.085 * rivet;
                    if h_val > best_h {
                        best_h = h_val;
                        best_d = q / wire_w;
                        best_id = hash2f(cm, rm, seed ^ 0x0202);
                        best_rivet = rivet;
                    }
                }
            }
            let ring_m = sstep(0.0001, 0.0015, best_h);
            let h = 0.28 + 0.05 * fine + best_h.max(0.0);
            height.push(h);
            let crown = if best_h > 0.31 {
                ((best_h - 0.30) / 0.42).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let mut col = [
                backing[0] * (0.85 + 0.30 * (fine * 0.5 + 0.5)),
                backing[1] * (0.85 + 0.30 * (fine * 0.5 + 0.5)),
                backing[2] * (0.85 + 0.30 * (fine * 0.5 + 0.5)),
            ];
            if ring_m > 0.0 {
                let metal_t = clampf(0.28 + 0.44 * crown + 0.22 * best_id + 0.06 * fine, 0.0, 1.0);
                let mut steel = mixc(steel_dark, steel_light, metal_t);
                // Darker oiled/burnished rim at the wire edge and around the rivet seat.
                let edge = sstep(0.52, 0.98, best_d);
                steel = [steel[0] * (1.0 - 0.30 * edge), steel[1] * (1.0 - 0.30 * edge), steel[2] * (1.0 - 0.30 * edge)];
                steel = mixc(steel, [0.72, 0.74, 0.77], best_rivet * 0.30);
                col = mixc(col, steel, ring_m);
            }
            albedo.push([
                clampf(col[0], 0.03, 0.86),
                clampf(col[1], 0.03, 0.86),
                clampf(col[2], 0.03, 0.88),
            ]);
            let r_ring = (0.31 + 0.10 * (1.0 - crown) + 0.05 * best_id + 0.03 * (fine * 0.5 + 0.5)).clamp(0.26, 0.48);
            let r_bak = 0.88 + 0.05 * (fine * 0.5 + 0.5);
            rough.push(r_bak + (r_ring - r_bak) * ring_m);
            let m_bak = 0.0;
            let m_ring = (0.88 + 0.04 * best_id - 0.05 * best_d).clamp(0.80, 0.94);
            metal.push(m_bak + (m_ring - m_bak) * ring_m);
            let ao_ring = 0.72 + 0.28 * crown - 0.10 * best_d;
            let ao_bak = 0.42 + 0.08 * (fine * 0.5 + 0.5);
            ao.push(clampf(ao_bak + (ao_ring - ao_bak) * ring_m, 0.30, 1.0));
        }
    }
    pbr.height = Field { n, d: height };
    pbr.albedo = albedo;
    pbr.rough = Field { n, d: rough };
    pbr.metal = Field { n, d: metal };
    pbr.ao = Field { n, d: ao };
    pack(pbr)
}
