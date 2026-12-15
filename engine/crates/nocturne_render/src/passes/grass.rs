//! GPU toroidal multi-blade fine grass tuft-card pass (wave 5 W5-9f).
//!
//! Follows the Blueprint Bin guide `grass-rendering--brunosimon-folio-2025`: a persistent static instance
//! buffer of `grid_n * grid_n` jittered XZ anchors is generated once (rebuilt only when `grid_n` or
//! `radius_m` changes), and the vertex shader wraps every anchor around the camera XZ centre with a
//! floor-based toroidal period `S = 2 * radius_m`. Camera movement therefore costs one small uniform write
//! and never uploads or reallocates vertices.
//!
//! Each anchor instance is 4 intersecting curved cards (a 6-vertex, 4-triangle 2-segment curved quad per
//! card: `48` indices / `16` triangles per tussock): 3 star-crossed upright curved cards + 1 ground-sealing
//! angled card. Each card samples a procedural 4-layer `256 x 256` RGBA8 fine grass tuft texture array
//! generated once inside [`GrassPass::new`] with a 4-px RGB colour bleed and coverage-preserving mip chain
//! (9 mip levels) so every card paints 20-26 razor-fine overlapping curved blades with zero corn-leaf
//! ribbons, zero naked ground and zero hard quad outlines. The shader breaks grid rows with a continuous
//! world-space position warp, culls behind-camera / off-screen tussocks in the vertex stage, and adapts
//! card count and width by distance. It reads ground height / density / card size and linear base / tip
//! colour / wind bend from the small `GrassPatchData` textures (re-uploaded only when `revision` or the patch
//! identity changes), lights with the same globals and shadow map as `forward.wgsl`, and writes exact TAA
//! velocity into the velocity target alongside the HDR colour and reverse-Z depth.

use super::*;
use crate::shader;
use crate::targets::{DEPTH_FORMAT, HDR_FORMAT, VELOCITY_FORMAT};
use crate::types::GrassPatchData;
use bytemuck::{Pod, Zeroable};
use nocturne_core::Rng;

/// Persistent anchor stride: `[anchor_x, anchor_z, rand_h, rand_yaw]`.
const ANCHOR_STRIDE: u64 = 16;
const ANCHOR_ATTRS: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![0 => Float32x4];

/// Number of intersecting cards drawn per tussock anchor.
pub const CARDS_PER_TUSSOCK: u32 = 4;
/// Vertices per 2-segment curved card: `0=bot-L, 1=bot-R, 2=mid-L, 3=mid-R, 4=top-L, 5=top-R`.
pub const VERTS_PER_CARD: u32 = 6;
/// Two-segment curved quad triangulation, repeated for all 4 cards (48 indices / 16 triangles per tussock).
const CARD_LOCAL_INDICES: [u16; 12] = [0, 1, 3, 0, 3, 2, 2, 3, 5, 2, 5, 4];

const fn build_card_indices() -> [u16; 48] {
    let mut out = [0u16; 48];
    let mut c = 0usize;
    while c < CARDS_PER_TUSSOCK as usize {
        let base = (c * VERTS_PER_CARD as usize) as u16;
        let mut k = 0usize;
        while k < CARD_LOCAL_INDICES.len() {
            out[c * CARD_LOCAL_INDICES.len() + k] = base + CARD_LOCAL_INDICES[k];
            k += 1;
        }
        c += 1;
    }
    out
}
/// 4 cards x 4 triangles = 16 triangles (48 indices) per tussock instance.
const CARD_INDICES: [u16; 48] = build_card_indices();

/// Procedural grass tuft texture array dimensions.
pub const TUFT_TEX_SIZE: u32 = 256;
pub const TUFT_LAYERS: u32 = 4;
pub const TUFT_MIP_LEVELS: u32 = 9;
/// Coverage reference cutoff shared with `grass.wgsl` and the mip coverage preservation.
pub const TUFT_ALPHA_CUTOFF: f32 = 0.42;
/// Hard transparent side margins: every opaque texel stays inside `[TUFT_X_MIN, TUFT_X_MAX]`.
const TUFT_X_MIN: usize = 10;
const TUFT_X_MAX: usize = 245;
/// Blade taper exponent shared by all botanical fountain-fan blades (thick base -> razor-fine tip).
const TUFT_TAPER_POW: f32 = 0.80;

/// The exact toroidal wrap used by `grass.wgsl`: floor-based modulo so negative coordinates wrap correctly.
/// Anchors are stored in `[-S/2, S/2)` around the origin; moving `center` keeps them world-locked until the
/// moving half-open window boundary crosses one, when it jumps by `S`.
pub fn wrap_toroidal(anchor: [f32; 2], center: [f32; 2], side: f32) -> [f32; 2] {
    if !side.is_finite() || side <= 0.0 {
        return anchor;
    }
    let rel = [anchor[0] - center[0] + 0.5 * side, anchor[1] - center[1] + 0.5 * side];
    [
        center[0] + (rel[0] - (rel[0] / side).floor() * side) - 0.5 * side,
        center[1] + (rel[1] - (rel[1] / side).floor() * side) - 0.5 * side,
    ]
}

/// Generate the persistent jittered anchor buffer for a `grid_n x grid_n` toroidal grid of side `2 * radius`.
/// Cell origin is `(-S/2 + i * d0, -S/2 + j * d0)` with independent jitter in `[0, d0)` per axis, plus
/// independent height and yaw randoms. Deterministic: same grid / radius gives the same anchors every run.
pub fn build_anchors(grid_n: u32, radius_m: f32) -> Vec<[f32; 4]> {
    let n = grid_n.clamp(32, 320);
    let side = 2.0 * radius_m;
    let d0 = side / n as f32;
    let mut rng = Rng::new(0x9E37_79B9_51A7_2025);
    let mut anchors = Vec::with_capacity((n * n) as usize);
    for j in 0..n {
        for i in 0..n {
            let ax = -0.5 * side + i as f32 * d0 + rng.f32() * d0;
            let az = -0.5 * side + j as f32 * d0 + rng.f32() * d0;
            let rand_h = rng.f32();
            let rand_yaw = rng.f32();
            anchors.push([ax, az, rand_h, rand_yaw]);
        }
    }
    anchors
}

// ---------------------------------------------------------------------------------------------------------------
// Procedural 4-layer fine grass tuft texture array (256 x 256 RGBA8, 9 mips)
// ---------------------------------------------------------------------------------------------------------------

#[inline]
fn composite_pixel(buf: &mut [[f32; 4]], x: usize, y: usize, src: [f32; 4]) {
    let cov = src[3];
    if cov <= 0.0 {
        return;
    }
    let p = &mut buf[y * TUFT_TEX_SIZE as usize + x];
    let out_a = cov + p[3] * (1.0 - cov);
    if out_a > 1e-6 {
        let w = cov / out_a;
        for k in 0..3 {
            p[k] = p[k] * (1.0 - w) + src[k] * w;
        }
        p[3] = out_a;
    }
}

/// Rasterise one slender curved quadratic Bézier blade into `buf`. `width_*` are full widths in pixels;
/// channels are straight-alpha RGB data (R = shade, G = normalized height `0..1`, B = straw accent) + A.
#[allow(clippy::too_many_arguments)]
fn paint_blade(
    buf: &mut [[f32; 4]],
    p0: [f32; 2],
    p1: [f32; 2],
    p2: [f32; 2],
    width_base: f32,
    width_tip: f32,
    taper_pow: f32,
    base_shade: f32,
    straw: f32,
) {
    const STEPS: usize = 22;
    const AA: f32 = 1.5;
    let mut pts = [(0.0f32, 0.0f32, 0.0f32, 0.0f32); STEPS + 1];
    for (i, pt) in pts.iter_mut().enumerate() {
        let t = i as f32 / STEPS as f32;
        let omt = 1.0 - t;
        let x = omt * omt * p0[0] + 2.0 * omt * t * p1[0] + t * t * p2[0];
        let y = omt * omt * p0[1] + 2.0 * omt * t * p1[1] + t * t * p2[1];
        let w = width_base + (width_tip - width_base) * t.powf(taper_pow);
        *pt = (x, y, t, 0.5 * w.max(1.0));
    }
    let (mut min_x, mut max_x, mut min_y, mut max_y) = (f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY);
    for &(x, y, _, _) in &pts {
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    let pad = 0.5 * width_base.max(width_tip).max(1.0) + AA + 1.0;
    let x0 = ((min_x - pad).floor() as i32).clamp(TUFT_X_MIN as i32, TUFT_X_MAX as i32) as usize;
    let x1 = ((max_x + pad).ceil() as i32).clamp(TUFT_X_MIN as i32, TUFT_X_MAX as i32) as usize;
    let y0 = ((min_y - pad).floor() as i32).clamp(0, 255) as usize;
    let y1 = ((max_y + pad).ceil() as i32).clamp(0, 255) as usize;
    if x0 > x1 || y0 > y1 {
        return;
    }
    let bw = x1 - x0 + 1;
    let bh = y1 - y0 + 1;
    let mut best_cov = vec![0.0f32; bw * bh];
    let mut best_t = vec![0.0f32; bw * bh];
    let mut best_shade = vec![0.0f32; bw * bh];
    for i in 0..STEPS {
        let (ax, ay, ta, ha) = pts[i];
        let (bx, by, tb, hb) = pts[i + 1];
        let ex = bx - ax;
        let ey = by - ay;
        let seg_len2 = (ex * ex + ey * ey).max(1e-6);
        let seg_pad = ha.max(hb) + AA + 0.75;
        let sx0 = ((ax.min(bx) - seg_pad).floor() as i32).clamp(x0 as i32, x1 as i32);
        let sx1 = ((ax.max(bx) + seg_pad).ceil() as i32).clamp(x0 as i32, x1 as i32);
        let sy0 = ((ay.min(by) - seg_pad).floor() as i32).clamp(y0 as i32, y1 as i32);
        let sy1 = ((ay.max(by) + seg_pad).ceil() as i32).clamp(y0 as i32, y1 as i32);
        for py in sy0..=sy1 {
            for px in sx0..=sx1 {
                let fx = px as f32 + 0.5 - ax;
                let fy = py as f32 + 0.5 - ay;
                let u = ((fx * ex + fy * ey) / seg_len2).clamp(0.0, 1.0);
                let qx = ax + ex * u - (px as f32 + 0.5);
                let qy = ay + ey * u - (py as f32 + 0.5);
                let dist = (qx * qx + qy * qy).sqrt();
                let t = ta + (tb - ta) * u;
                let hw = ha + (hb - ha) * u;
                let cov = ((hw - dist) / AA + 0.5).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let idx = (py as usize - y0) * bw + (px as usize - x0);
                    if cov > best_cov[idx] {
                        best_cov[idx] = cov;
                        best_t[idx] = t;
                        let radial = (dist / hw.max(0.25)).clamp(0.0, 1.0);
                        let rib = 1.0 - radial;
                        let root_ao = 0.70 + 0.30 * t;
                        // Subtle bright centre rib (+15%) and darker blade edges (-15%) so every curving
                        // blade reads crisply against the tuft behind it.
                        let profile = 0.85 + 0.30 * rib;
                        best_shade[idx] = (base_shade * root_ao * profile).clamp(0.22, 1.0);
                    }
                }
            }
        }
    }
    for ly in 0..bh {
        for lx in 0..bw {
            let idx = ly * bw + lx;
            let cov = best_cov[idx];
            if cov <= 0.001 {
                continue;
            }
            let gx = x0 + lx;
            if !(TUFT_X_MIN..=TUFT_X_MAX).contains(&gx) {
                continue;
            }
            let gy = y0 + ly;
            let src = [best_shade[idx], best_t[idx], straw, cov];
            composite_pixel(buf, gx, gy, src);
        }
    }
}

/// Rasterise a small broad clover/sedge leaflet (or seed-head spikelet) as an anti-aliased rotated ellipse.
#[allow(clippy::too_many_arguments)]
fn paint_ellipse(
    buf: &mut [[f32; 4]],
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    angle: f32,
    base_shade: f32,
    straw: f32,
    g_height: f32,
) {
    const AA: f32 = 1.5;
    let ca = angle.cos();
    let sa = angle.sin();
    let rmax = rx.max(ry) + AA + 1.0;
    let x0 = ((cx - rmax).floor() as i32).clamp(TUFT_X_MIN as i32, TUFT_X_MAX as i32) as usize;
    let x1 = ((cx + rmax).ceil() as i32).clamp(TUFT_X_MIN as i32, TUFT_X_MAX as i32) as usize;
    let y0 = ((cy - rmax).floor() as i32).clamp(0, 255) as usize;
    let y1 = ((cy + rmax).ceil() as i32).clamp(0, 255) as usize;
    if x0 > x1 || y0 > y1 {
        return;
    }
    let inv_rx = 1.0 / rx.max(0.5);
    let inv_ry = 1.0 / ry.max(0.5);
    let min_r = rx.min(ry).max(0.5);
    for py in y0..=y1 {
        for px in x0..=x1 {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let lx = dx * ca + dy * sa;
            let ly = -dx * sa + dy * ca;
            let d = ((lx * inv_rx).powi(2) + (ly * inv_ry).powi(2)).sqrt();
            let cov = ((1.0 - d) * min_r / AA + 0.5).clamp(0.0, 1.0);
            if cov <= 0.001 {
                continue;
            }
            let rib = (1.0 - d).clamp(0.0, 1.0);
            let shade = (base_shade * (0.92 + 0.20 * rib)).clamp(0.25, 1.0);
            let g = (g_height + 0.10 * rib).clamp(0.0, 1.0);
            composite_pixel(buf, px, py, [shade, g, straw, cov]);
        }
    }
}

/// Paint one tapered botanical blade with the shared fountain-fan taper.
#[allow(clippy::too_many_arguments)]
fn paint_fan_blade(
    buf: &mut [[f32; 4]],
    p0: [f32; 2],
    p1: [f32; 2],
    p2: [f32; 2],
    width_base: f32,
    width_tip: f32,
    shade: f32,
    straw: f32,
) {
    paint_blade(buf, p0, p1, p2, width_base, width_tip, TUFT_TAPER_POW, shade, straw);
}

/// Low centre root nest: 8-10 short dark-shaded baby shoots radiating at +-45..75 degrees from the root
/// crown (`y = 170..255`) so the clump base is thick, dark and grounded while staying dome-shaped.
fn paint_root_nest(
    buf: &mut [[f32; 4]],
    rng: &mut Rng,
    count: usize,
    shade_lo: f32,
    shade_hi: f32,
    reach_lo: f32,
    reach_hi: f32,
) {
    for i in 0..count {
        let side = if i % 2 == 0 { -1.0 } else { 1.0 };
        let rx = (128.0 + rng.range(-13.0, 13.0) + side * rng.range(2.0, 10.0)).clamp(94.0, 162.0);
        let ry = 252.0 + rng.range(0.0, 8.0);
        let tip_y = rng.range(160.0, 222.0);
        let tip_x = (rx + side * rng.range(reach_lo, reach_hi)).clamp(16.0, 240.0);
        let p0 = [rx, ry];
        let p1 = [rx + (tip_x - rx) * rng.range(0.34, 0.52), ry + (tip_y - ry) * rng.range(0.40, 0.60)];
        let p2 = [tip_x, tip_y];
        paint_fan_blade(
            buf,
            p0,
            p1,
            p2,
            rng.range(7.2, 7.5),
            rng.range(1.0, 1.2),
            rng.range(shade_lo, shade_hi),
            0.0,
        );
    }
}

/// Outer fountain-wing blades: roots spring from the lower-centre crown (`x = 92..118` left / `138..164`
/// right) and arch dramatically outward and downward to droop over the soil (`x = 14..55` / `200..242`).
#[allow(clippy::too_many_arguments)]
fn paint_outer_wing(
    buf: &mut [[f32; 4]],
    rng: &mut Rng,
    side: f32,
    count: usize,
    tip_y_lo: f32,
    tip_y_hi: f32,
    ctrl_y_lo: f32,
    ctrl_y_hi: f32,
    shade_lo: f32,
    shade_hi: f32,
    width_lo: f32,
    width_hi: f32,
    straw_chance: f32,
) {
    for _ in 0..count {
        let rx = (128.0 + side * rng.range(10.0, 36.0)).clamp(92.0, 164.0);
        let ry = 258.0 + rng.range(0.0, 8.0);
        let tip_x = if side < 0.0 { rng.range(14.0, 55.0) } else { rng.range(200.0, 242.0) };
        let tip_y = rng.range(tip_y_lo, tip_y_hi);
        let p0 = [rx, ry];
        let p1 = [(rx + side * rng.range(24.0, 56.0)).clamp(14.0, 242.0), rng.range(ctrl_y_lo, ctrl_y_hi)];
        let p2 = [tip_x, tip_y];
        let shade = rng.range(shade_lo, shade_hi);
        let straw = if rng.chance(straw_chance) { rng.range(0.35, 0.72) } else { 0.0 };
        paint_fan_blade(buf, p0, p1, p2, rng.range(width_lo, width_hi), rng.range(1.0, 1.2), shade, straw);
    }
}

/// Mid blades: curve moderately outward (`lean = +-30..75 px`) to wildly varied heights (`y = 45..145`)
/// with clear airy transparent gaps between the individual curving blades.
#[allow(clippy::too_many_arguments)]
fn paint_mid_blade(
    buf: &mut [[f32; 4]],
    rng: &mut Rng,
    side: f32,
    tip_y_lo: f32,
    tip_y_hi: f32,
    lean_lo: f32,
    lean_hi: f32,
    shade_lo: f32,
    shade_hi: f32,
    width_lo: f32,
    width_hi: f32,
    straw_chance: f32,
) {
    // Roots sit on the same side of the crown as the lean so every mid blade fans cleanly outward.
    let rx = (128.0 + side * rng.range(4.0, 32.0)).clamp(94.0, 162.0);
    let ry = 258.0 + rng.range(0.0, 8.0);
    let tip_y = rng.range(tip_y_lo, tip_y_hi);
    // High blades arch further outward across the upper-mid dome; low blades sweep wide too.
    let lean = side * if tip_y < 64.0 {
        rng.range(lean_lo.max(46.0), lean_hi.max(80.0))
    } else {
        rng.range(lean_lo.max(38.0), lean_hi.max(84.0))
    };
    // Keep the upper-top outer corner quarters clear (dome silhouette, not a square block).
    let (min_tip_x, max_tip_x) = if tip_y < 64.0 { (68.0, 188.0) } else { (16.0, 240.0) };
    let tip_x = (rx + lean).clamp(min_tip_x, max_tip_x);
    let p0 = [rx, ry];
    let p1 = [
        (rx + lean * rng.range(0.58, 0.86) + side * rng.range(2.0, 10.0)).clamp(16.0, 240.0),
        ry + (tip_y - ry) * rng.range(0.40, 0.58),
    ];
    let p2 = [tip_x, tip_y];
    let shade = rng.range(shade_lo, shade_hi);
    let straw = if rng.chance(straw_chance) { rng.range(0.35, 0.72) } else { 0.0 };
    paint_fan_blade(buf, p0, p1, p2, rng.range(width_lo, width_hi), rng.range(1.0, 1.2), shade, straw);
}

/// Inner/tall accent blades rising gracefully from the centre crown to `y = 12..65` with curved tips.
#[allow(clippy::too_many_arguments)]
fn paint_accent_blade(
    buf: &mut [[f32; 4]],
    rng: &mut Rng,
    tip_y_lo: f32,
    tip_y_hi: f32,
    shade_lo: f32,
    shade_hi: f32,
    width_lo: f32,
    width_hi: f32,
    straw_chance: f32,
) {
    let rx = (128.0 + rng.range(-18.0, 18.0)).clamp(108.0, 148.0);
    let ry = 258.0 + rng.range(0.0, 8.0);
    let tip_y = rng.range(tip_y_lo, tip_y_hi);
    let lean = rng.range(-14.0, 14.0);
    let tip_x = (rx + lean).clamp(90.0, 166.0);
    let curve = rng.range(-7.0, 7.0);
    let p0 = [rx, ry];
    let p1 = [
        (rx + lean * 0.35 + curve).clamp(88.0, 168.0),
        ry + (tip_y - ry) * rng.range(0.44, 0.60),
    ];
    let p2 = [tip_x, tip_y];
    let shade = rng.range(shade_lo, shade_hi);
    let straw = if rng.chance(straw_chance) { rng.range(0.35, 0.75) } else { 0.0 };
    paint_fan_blade(buf, p0, p1, p2, rng.range(width_lo, width_hi), rng.range(1.0, 1.2), shade, straw);
}

/// Slender curving grass seed-head stalk with fine golden spikelets along its upper 28%.
fn paint_seed_stalk(buf: &mut [[f32; 4]], rng: &mut Rng) {
    let rx = (128.0 + rng.range(-18.0, 18.0)).clamp(108.0, 148.0);
    let ry = 258.0 + rng.range(0.0, 6.0);
    let tip_y = rng.range(10.0, 34.0);
    let lean = rng.range(-14.0, 14.0);
    let tip_x = (rx + lean).clamp(96.0, 160.0);
    let p0 = [rx, ry];
    let p1 = [
        (rx + lean * 0.40 + rng.range(-6.0, 6.0)).clamp(92.0, 164.0),
        ry + (tip_y - ry) * rng.range(0.44, 0.60),
    ];
    let p2 = [tip_x, tip_y];
    paint_fan_blade(buf, p0, p1, p2, rng.range(2.2, 2.8), 1.0, rng.range(0.76, 0.92), 0.35);
    let spikelets = 6usize;
    for k in 0..spikelets {
        let t = 0.72 + 0.27 * (k as f32 / (spikelets - 1) as f32);
        let omt = 1.0 - t;
        let sx = omt * omt * p0[0] + 2.0 * omt * t * p1[0] + t * t * p2[0];
        let sy = omt * omt * p0[1] + 2.0 * omt * t * p1[1] + t * t * p2[1];
        let side = if k % 2 == 0 { -1.0 } else { 1.0 };
        let ex = (sx + side * rng.range(1.6, 3.2)).clamp(96.0, 160.0);
        let ey = sy.clamp(8.0, 250.0);
        paint_ellipse(
            buf,
            ex,
            ey,
            rng.range(1.4, 2.2),
            rng.range(3.0, 4.6),
            side * rng.range(0.22, 0.55),
            rng.range(0.82, 1.0),
            rng.range(0.75, 1.0),
            (0.78 + 0.22 * t).clamp(0.0, 1.0),
        );
    }
}

/// A tiny dark three-leaflet clover nestled low in the root crown (layer 1 ground-cover tussock).
fn paint_clover_cluster(buf: &mut [[f32; 4]], rng: &mut Rng) {
    let cx = (128.0 + rng.range(-30.0, 30.0)).clamp(100.0, 156.0);
    let cy = rng.range(196.0, 236.0);
    let stem_side = if rng.chance(0.5) { -1.0 } else { 1.0 };
    let stem_tip = [
        (cx + stem_side * rng.range(3.0, 10.0)).clamp(96.0, 160.0),
        (cy - rng.range(6.0, 14.0)).clamp(178.0, 238.0),
    ];
    let p1 = [0.5 * (cx + stem_tip[0]), 0.5 * (cy + stem_tip[1])];
    paint_fan_blade(buf, [cx, 256.0], p1, stem_tip, 2.2, 1.2, 0.42, 0.0);
    for leaf in 0..3 {
        let ang = -1.57 + leaf as f32 * 2.094 + rng.range(-0.18, 0.18);
        let dist = rng.range(3.6, 6.2);
        let lx = (stem_tip[0] + ang.cos() * dist).clamp(96.0, 160.0);
        let ly = (stem_tip[1] + ang.sin() * dist * 0.8).clamp(172.0, 244.0);
        paint_ellipse(
            buf,
            lx,
            ly,
            rng.range(5.4, 7.6),
            rng.range(3.8, 5.2),
            ang,
            rng.range(0.34, 0.52),
            0.0,
            rng.range(0.10, 0.22),
        );
    }
}

/// Generate one procedural `256 x 256` RGBA8 tuft layer (straight-alpha, pre-colour-bleed, level 0).
/// Every layer is a true botanical fountain-fan tuft: all roots cluster in the lower-centre crown
/// (`x in 88..168`), outer blades arch dramatically outward over the soil, and the upper 60% stays airy
/// with clean transparent gaps between crisp separated curved blades.
fn build_tuft_layer(layer: usize) -> Vec<u8> {
    let n = TUFT_TEX_SIZE as usize;
    let mut buf = vec![[0.0f32; 4]; n * n];
    let mut rng = Rng::new(0x4755_4654_0000_0001u64.wrapping_add(layer as u64 * 0x9E37_79B9_7F4A_7C15));
    match layer {
        0 => {
            // Layer 0 - Classic Arching Meadow Fescue Fountain: 22 crisp separated arching blades
            // (8 dramatic outer wings + 11 mid blades + 3 tall centre accents) over a 10-shoot root nest.
            paint_root_nest(&mut buf, &mut rng, 10, 0.25, 0.46, 38.0, 64.0);
            for side in [-1.0f32, 1.0] {
                paint_outer_wing(&mut buf, &mut rng, side, 2, 142.0, 204.0, 94.0, 134.0, 0.36, 0.54, 7.0, 7.5, 0.05);
            }
            for i in 0..5 {
                let side = if i % 2 == 0 { -1.0 } else { 1.0 };
                let (lo, hi) = if i < 2 { (42.0, 82.0) } else { (92.0, 140.0) };
                paint_mid_blade(&mut buf, &mut rng, side, lo, hi, 42.0, 82.0, 0.34, 0.52, 7.0, 7.5, 0.06);
            }
            for side in [-1.0f32, 1.0] {
                paint_outer_wing(&mut buf, &mut rng, side, 2, 140.0, 206.0, 92.0, 138.0, 0.72, 0.98, 7.0, 7.5, 0.07);
            }
            for i in 0..10 {
                let side = if i % 2 == 0 { 1.0 } else { -1.0 };
                let (lo, hi) = if i < 5 { (42.0, 84.0) } else { (90.0, 140.0) };
                paint_mid_blade(&mut buf, &mut rng, side, lo, hi, 44.0, 82.0, 0.66, 0.92, 7.0, 7.5, 0.08);
            }
            paint_accent_blade(&mut buf, &mut rng, 22.0, 56.0, 0.48, 0.62, 6.2, 7.0, 0.05);
            for k in 0..2 {
                let (lo, hi) = if k == 0 { (12.0, 30.0) } else { (32.0, 62.0) };
                paint_accent_blade(&mut buf, &mut rng, lo, hi, 0.78, 1.0, 6.4, 7.4, 0.06);
            }
        }
        1 => {
            // Layer 1 - Wide Low-Splaying Lush Ground-Cover Tussock: 22 sweeping low-arching blades
            // plus tiny dark clover leaflets nestled low in the crown, sealing soil in a rounded dome.
            paint_root_nest(&mut buf, &mut rng, 10, 0.26, 0.48, 38.0, 62.0);
            for _ in 0..6 {
                paint_clover_cluster(&mut buf, &mut rng);
            }
            for side in [-1.0f32, 1.0] {
                paint_outer_wing(&mut buf, &mut rng, side, 2, 148.0, 210.0, 116.0, 160.0, 0.36, 0.54, 6.8, 7.5, 0.04);
            }
            for i in 0..4 {
                let side = if i % 2 == 0 { -1.0 } else { 1.0 };
                let (lo, hi) = if i == 0 { (58.0, 94.0) } else { (104.0, 152.0) };
                paint_mid_blade(&mut buf, &mut rng, side, lo, hi, 44.0, 84.0, 0.34, 0.52, 7.0, 7.5, 0.05);
            }
            for side in [-1.0f32, 1.0] {
                paint_outer_wing(&mut buf, &mut rng, side, 3, 146.0, 216.0, 114.0, 166.0, 0.68, 0.96, 7.0, 7.5, 0.07);
            }
            for i in 0..10 {
                let side = if i % 2 == 0 { 1.0 } else { -1.0 };
                let (lo, hi) = if i < 4 { (58.0, 98.0) } else { (104.0, 152.0) };
                paint_mid_blade(&mut buf, &mut rng, side, lo, hi, 44.0, 84.0, 0.66, 0.94, 7.0, 7.5, 0.08);
            }
            for k in 0..4 {
                let (lo, hi) = match k {
                    0 => (32.0, 50.0),
                    1 => (52.0, 68.0),
                    2 => (70.0, 88.0),
                    _ => (44.0, 72.0),
                };
                paint_accent_blade(&mut buf, &mut rng, lo, hi, 0.76, 0.98, 6.6, 7.4, 0.05);
            }
        }
        2 => {
            // Layer 2 - Woodland Forest Sedge: 20 graceful broader-base woodland blades with deep
            // shadow contrast matching the Western Sword Ferns beside them, over a 10-shoot root nest.
            paint_root_nest(&mut buf, &mut rng, 10, 0.24, 0.42, 40.0, 66.0);
            for side in [-1.0f32, 1.0] {
                paint_outer_wing(&mut buf, &mut rng, side, 2, 142.0, 204.0, 92.0, 132.0, 0.28, 0.44, 7.2, 7.5, 0.04);
            }
            for i in 0..5 {
                let side = if i % 2 == 0 { -1.0 } else { 1.0 };
                let (lo, hi) = if i < 2 { (46.0, 86.0) } else { (94.0, 140.0) };
                paint_mid_blade(&mut buf, &mut rng, side, lo, hi, 44.0, 84.0, 0.28, 0.45, 7.2, 7.5, 0.04);
            }
            for side in [-1.0f32, 1.0] {
                paint_outer_wing(&mut buf, &mut rng, side, 2, 140.0, 206.0, 92.0, 136.0, 0.68, 0.96, 7.2, 7.5, 0.05);
            }
            for i in 0..8 {
                let side = if i % 2 == 0 { 1.0 } else { -1.0 };
                let (lo, hi) = if i < 4 { (46.0, 88.0) } else { (94.0, 142.0) };
                paint_mid_blade(&mut buf, &mut rng, side, lo, hi, 44.0, 84.0, 0.62, 0.90, 7.2, 7.5, 0.05);
            }
            paint_accent_blade(&mut buf, &mut rng, 20.0, 54.0, 0.44, 0.60, 6.2, 7.2, 0.04);
            for k in 0..3 {
                let (lo, hi) = if k == 0 { (12.0, 32.0) } else { (34.0, 62.0) };
                paint_accent_blade(&mut buf, &mut rng, lo, hi, 0.74, 0.98, 6.6, 7.5, 0.04);
            }
        }
        _ => {
            // Layer 3 - Wild Meadow Tuft with 3 Slender Curving Seed Heads rising above an airy
            // arching crown (22 arching blades + 3 delicate golden seed-head stalks).
            paint_root_nest(&mut buf, &mut rng, 10, 0.26, 0.48, 38.0, 62.0);
            for side in [-1.0f32, 1.0] {
                paint_outer_wing(&mut buf, &mut rng, side, 2, 142.0, 204.0, 94.0, 134.0, 0.36, 0.56, 6.8, 7.5, 0.05);
            }
            for i in 0..5 {
                let side = if i % 2 == 0 { -1.0 } else { 1.0 };
                let (lo, hi) = if i < 2 { (44.0, 84.0) } else { (96.0, 140.0) };
                paint_mid_blade(&mut buf, &mut rng, side, lo, hi, 42.0, 82.0, 0.34, 0.52, 7.0, 7.5, 0.06);
            }
            for side in [-1.0f32, 1.0] {
                paint_outer_wing(&mut buf, &mut rng, side, 2, 140.0, 206.0, 92.0, 138.0, 0.70, 0.98, 7.0, 7.5, 0.07);
            }
            for i in 0..9 {
                let side = if i % 2 == 0 { 1.0 } else { -1.0 };
                let (lo, hi) = if i < 5 { (46.0, 88.0) } else { (92.0, 140.0) };
                paint_mid_blade(&mut buf, &mut rng, side, lo, hi, 44.0, 82.0, 0.66, 0.94, 7.0, 7.5, 0.08);
            }
            paint_accent_blade(&mut buf, &mut rng, 20.0, 56.0, 0.46, 0.60, 6.0, 6.8, 0.05);
            for k in 0..2 {
                let (lo, hi) = if k == 0 { (14.0, 32.0) } else { (34.0, 62.0) };
                paint_accent_blade(&mut buf, &mut rng, lo, hi, 0.78, 1.0, 6.4, 7.4, 0.06);
            }
            for _ in 0..3 {
                paint_seed_stalk(&mut buf, &mut rng);
            }
        }
    }
    finalize_tuft_layer(buf)
}

/// Force clean left/right borders, dilate RGB 4 px into transparent texels (zero dark halos), and encode
/// straight-alpha RGBA8.
fn finalize_tuft_layer(mut buf: Vec<[f32; 4]>) -> Vec<u8> {
    let n = TUFT_TEX_SIZE as usize;
    for y in 0..n {
        for x in 0..TUFT_X_MIN {
            buf[y * n + x][3] = 0.0;
        }
        for x in (TUFT_X_MAX + 1)..n {
            buf[y * n + x][3] = 0.0;
        }
    }
    // 4-pixel neighbour RGB dilation onto A == 0 texels (alpha untouched).
    let mut known: Vec<bool> = buf.iter().map(|p| p[3] > 0.01).collect();
    for _ in 0..4 {
        let mut updates: Vec<(usize, [f32; 3])> = Vec::new();
        for y in 0..n {
            for x in 0..n {
                let i = y * n + x;
                if known[i] {
                    continue;
                }
                let mut acc = [0.0f32; 3];
                let mut cnt = 0.0f32;
                for dy in -1i32..=1 {
                    for dx in -1i32..=1 {
                        if dx == 0 && dy == 0 {
                            continue;
                        }
                        let nx = x as i32 + dx;
                        let ny = y as i32 + dy;
                        if nx < 0 || ny < 0 || nx >= n as i32 || ny >= n as i32 {
                            continue;
                        }
                        let j = ny as usize * n + nx as usize;
                        if known[j] {
                            acc[0] += buf[j][0];
                            acc[1] += buf[j][1];
                            acc[2] += buf[j][2];
                            cnt += 1.0;
                        }
                    }
                }
                if cnt > 0.0 {
                    updates.push((i, [acc[0] / cnt, acc[1] / cnt, acc[2] / cnt]));
                }
            }
        }
        if updates.is_empty() {
            break;
        }
        for (i, rgb) in updates {
            buf[i][0] = rgb[0];
            buf[i][1] = rgb[1];
            buf[i][2] = rgb[2];
            known[i] = true;
        }
    }
    let mut mean = [0.0f32; 3];
    let mut wsum = 0.0f32;
    for p in &buf {
        if p[3] > 0.01 {
            let a = p[3];
            for k in 0..3 {
                mean[k] += p[k] * a;
            }
            wsum += a;
        }
    }
    if wsum > 0.0 {
        for m in &mut mean {
            *m /= wsum;
        }
    } else {
        mean = [0.5, 0.1, 0.0];
    }
    let mut out = Vec::with_capacity(n * n * 4);
    for (i, p) in buf.iter().enumerate() {
        let rgb = if known[i] { [p[0], p[1], p[2]] } else { mean };
        for v in rgb {
            out.push((v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
        }
        out.push((p[3].clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
    }
    out
}

/// Fraction of texels whose alpha passes `cutoff` (`alpha / 255 >= cutoff`).
pub fn tuft_coverage(px: &[u8], cutoff: f32) -> f32 {
    let n = px.len() / 4;
    if n == 0 {
        return 0.0;
    }
    let passing = px.chunks_exact(4).filter(|p| p[3] as f32 / 255.0 >= cutoff).count();
    passing as f32 / n as f32
}

/// Build the full 9-level mip chain for one tuft layer with alpha-weighted RGB downsampling and
/// coverage-preserving alpha scaling at `TUFT_ALPHA_CUTOFF`.
fn build_tuft_mips(base: Vec<u8>) -> Vec<Vec<u8>> {
    let target = tuft_coverage(&base, TUFT_ALPHA_CUTOFF);
    let mut levels = vec![base];
    let (mut w, mut h) = (TUFT_TEX_SIZE, TUFT_TEX_SIZE);
    while w > 1 || h > 1 {
        let prev = levels.last().expect("previous mip level");
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut out = vec![0u8; (nw * nh * 4) as usize];
        for y in 0..nh as usize {
            for x in 0..nw as usize {
                let mut rgb_w = [0.0f32; 3];
                let mut rgb_plain = [0.0f32; 3];
                let mut a_sum = 0.0f32;
                for (dx, dy) in [(0usize, 0usize), (1, 0), (0, 1), (1, 1)] {
                    let sx = (x * 2 + dx).min(w as usize - 1);
                    let sy = (y * 2 + dy).min(h as usize - 1);
                    let i = (sy * w as usize + sx) * 4;
                    let a = prev[i + 3] as f32 / 255.0;
                    a_sum += a;
                    for k in 0..3 {
                        let c = prev[i + k] as f32;
                        rgb_w[k] += c * a;
                        rgb_plain[k] += c;
                    }
                }
                let o = (y * nw as usize + x) * 4;
                if a_sum > 1e-4 {
                    for k in 0..3 {
                        out[o + k] = (rgb_w[k] / a_sum + 0.5).clamp(0.0, 255.0) as u8;
                    }
                } else {
                    for k in 0..3 {
                        out[o + k] = (rgb_plain[k] * 0.25 + 0.5).clamp(0.0, 255.0) as u8;
                    }
                }
                out[o + 3] = (a_sum * 0.25 * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
            }
        }
        crate::resources::preserve_alpha_coverage(&mut out, target, TUFT_ALPHA_CUTOFF);
        levels.push(out);
        w = nw;
        h = nh;
    }
    levels
}

fn build_tuft_texture_data() -> Vec<Vec<Vec<u8>>> {
    (0..TUFT_LAYERS as usize).map(|layer| build_tuft_mips(build_tuft_layer(layer))).collect()
}

/// 512 x 512 2 x 2 RGBA contact sheet of the four generated tuft layers (layer 0 top-left, 1 top-right,
/// 2 bottom-left, 3 bottom-right) for visual inspection in tests and lab tools.
pub fn debug_tuft_contact_sheet() -> nocturne_core::TextureData {
    let n = TUFT_TEX_SIZE as usize;
    let side = n * 2;
    let mut pixels = vec![0u8; side * side * 4];
    for layer in 0..TUFT_LAYERS as usize {
        let src = build_tuft_layer(layer);
        let ox = (layer % 2) * n;
        let oy = (layer / 2) * n;
        for y in 0..n {
            let dst = ((oy + y) * side + ox) * 4;
            let row = y * n * 4;
            pixels[dst..dst + n * 4].copy_from_slice(&src[row..row + n * 4]);
        }
    }
    nocturne_core::TextureData {
        width: side as u32,
        height: side as u32,
        kind: nocturne_core::TextureKind::Linear,
        pixels,
    }
}

fn create_tuft_texture(device: &wgpu::Device) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("grass tuft array"),
        size: wgpu::Extent3d { width: TUFT_TEX_SIZE, height: TUFT_TEX_SIZE, depth_or_array_layers: TUFT_LAYERS },
        mip_level_count: TUFT_MIP_LEVELS,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2Array),
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor {
        label: Some("grass tuft array view"),
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    (tex, view)
}

fn upload_tuft_mips(queue: &wgpu::Queue, tex: &wgpu::Texture, layers: &[Vec<Vec<u8>>]) {
    for (layer_idx, mips) in layers.iter().enumerate() {
        let mut size = TUFT_TEX_SIZE;
        for (mip_idx, data) in mips.iter().enumerate() {
            let row = size as usize * 4;
            let aligned = row.next_multiple_of(256);
            let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(aligned as u32), rows_per_image: Some(size) };
            let copy = wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: mip_idx as u32,
                origin: wgpu::Origin3d { x: 0, y: 0, z: layer_idx as u32 },
                aspect: wgpu::TextureAspect::All,
            };
            let extent = wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 };
            if aligned == row {
                queue.write_texture(copy, data, layout, extent);
            } else {
                let mut padded = vec![0u8; aligned * size as usize];
                for y in 0..size as usize {
                    padded[y * aligned..y * aligned + row].copy_from_slice(&data[y * row..(y + 1) * row]);
                }
                queue.write_texture(copy, &padded, layout, extent);
            }
            size = (size / 2).max(1);
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
struct GrassUniforms {
    center_radius: [f32; 4], // xy centre XZ, z radius, w side S = 2 * radius
    map: [f32; 4],           // xy patch origin XZ, z span_m, w 1 / span_m
    params: [f32; 4],        // x cell size, y 1 / side, zw camera forward XZ
}

struct PatchTextures {
    map_size: u32,
    height_density: wgpu::Texture,
    height_view: wgpu::TextureView,
    color_wind: wgpu::Texture,
    color_view: wgpu::TextureView,
    tip_color: wgpu::Texture,
    tip_view: wgpu::TextureView,
}

pub struct GrassPass {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform_buf: wgpu::Buffer,
    index_buf: wgpu::Buffer,
    tuft_tex: wgpu::Texture,
    tuft_view: wgpu::TextureView,
    tuft_pending: Option<Vec<Vec<Vec<u8>>>>,
    anchors: Option<wgpu::Buffer>,
    anchor_grid_n: u32,
    anchor_radius: f32,
    patch: Option<PatchTextures>,
    patch_bg: Option<wgpu::BindGroup>,
    patch_key: Option<(u32, u64, usize)>,
    last_uniform: Option<GrassUniforms>,
    /// Diagnostics (used by tests): times the static anchor buffer was rebuilt / patch textures uploaded / draws recorded.
    pub anchor_rebuilds: u64,
    pub patch_uploads: u64,
    pub draws: u64,
}

fn patch_texture(device: &wgpu::Device, label: &str, size: u32, format: wgpu::TextureFormat) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&Default::default());
    (texture, view)
}

/// Upload `size` x `size` RGBA texels, padding rows to the 256-byte staging alignment `write_texture` requires.
fn upload_patch_rows(queue: &wgpu::Queue, tex: &wgpu::Texture, size: u32, bytes_per_texel: usize, data: &[u8]) {
    let row = size as usize * bytes_per_texel;
    let aligned = row.next_multiple_of(256);
    let layout = |bpr: usize| wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bpr as u32), rows_per_image: Some(size) };
    let extent = wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 };
    if aligned == row {
        queue.write_texture(tex.as_image_copy(), data, layout(row), extent);
    } else {
        let mut padded = vec![0u8; aligned * size as usize];
        for y in 0..size as usize {
            padded[y * aligned..y * aligned + row].copy_from_slice(&data[y * row..(y + 1) * row]);
        }
        queue.write_texture(tex.as_image_copy(), &padded, layout(aligned), extent);
    }
}

/// Round-to-nearest IEEE 754 binary16 conversion for the filterable grass height/density map.
fn f32_to_f16(x: f32) -> u16 {
    let bits = x.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let mut exp = (((bits >> 23) & 0xFF) as i32) - 127 + 15;
    let mut mant = bits & 0x007F_FFFF;
    if exp <= 0 {
        if exp < -10 {
            return sign;
        }
        mant |= 0x0080_0000;
        let shift = (14 - exp) as u32;
        let half = 1u32 << (shift - 1);
        let m = (mant + half) >> shift;
        return sign | m as u16;
    }
    if exp >= 31 {
        return sign | 0x7C00;
    }
    mant += 0x1000;
    if mant >= 0x0080_0000 {
        mant = 0;
        exp += 1;
        if exp >= 31 {
            return sign | 0x7C00;
        }
    }
    sign | ((exp as u16) << 10) | ((mant >> 13) as u16)
}

fn make_bgl(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let vf = wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT;
    let tex = |binding, filterable| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vf,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    let samp = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vf,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("bgl grass patch (group 3)"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: vf,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            },
            // Rgba16Float is hardware-filterable (f32 -> f16 keeps height within a few cm; roots embed 5 cm).
            tex(1, true),
            tex(2, true),
            tex(3, true),
            // Procedural 4-layer fine grass tuft array + samplers (tuft + patch).
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: vf,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2Array,
                    multisampled: false,
                },
                count: None,
            },
            samp(5),
            samp(6),
        ],
    })
}

impl GrassPass {
    pub fn new(device: &wgpu::Device, layouts: &BindLayouts) -> Self {
        let module = shader::module(device, "grass.wgsl", shader::NO_DEFINES);
        let bgl = make_bgl(device);
        let pipeline_layout = layouts.pipeline_layout(device, "grass", true, true, false, Some(&bgl));
        let vertex_buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: ANCHOR_STRIDE,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &ANCHOR_ATTRS,
        })];
        let targets = [color_target(HDR_FORMAT, None), color_target(VELOCITY_FORMAT, None)];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("grass"),
            layout: Some(&pipeline_layout),
            vertex: mesh_vertex_state(&module, &vertex_buffers),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: wgpu::FrontFace::Ccw,
                // Two-sided intersecting cards: no back-face culling so every crossed card stays visible.
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(depth_state(DEPTH_FORMAT, true, wgpu::CompareFunction::Greater)),
            multisample: Default::default(),
            fragment: Some(fragment_state(&module, "fs_main", &targets)),
            multiview_mask: None,
            cache: None,
        });
        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("grass uniforms"),
            size: std::mem::size_of::<GrassUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("grass tuft sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 4,
            ..Default::default()
        });
        use wgpu::util::DeviceExt;
        let index_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("grass card indices"),
            contents: bytemuck::cast_slice(&CARD_INDICES),
            usage: wgpu::BufferUsages::INDEX,
        });
        let (tuft_tex, tuft_view) = create_tuft_texture(device);
        let tuft_pending = Some(build_tuft_texture_data());
        Self {
            pipeline,
            bgl,
            sampler,
            uniform_buf,
            index_buf,
            tuft_tex,
            tuft_view,
            tuft_pending,
            anchors: None,
            anchor_grid_n: 0,
            anchor_radius: 0.0,
            patch: None,
            patch_bg: None,
            patch_key: None,
            last_uniform: None,
            anchor_rebuilds: 0,
            patch_uploads: 0,
            draws: 0,
        }
    }

    fn ensure_anchors(&mut self, device: &wgpu::Device, grid_n: u32, radius_m: f32) {
        let rebuild = self.anchors.is_none() || self.anchor_grid_n != grid_n || (self.anchor_radius - radius_m).abs() > 1e-5;
        if !rebuild {
            return;
        }
        let anchors = build_anchors(grid_n, radius_m);
        use wgpu::util::DeviceExt;
        self.anchors = Some(device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("grass anchors"),
            contents: bytemuck::cast_slice(&anchors),
            usage: wgpu::BufferUsages::VERTEX,
        }));
        self.anchor_grid_n = grid_n;
        self.anchor_radius = radius_m;
        self.anchor_rebuilds += 1;
    }

    /// Upload the three grass data textures only when the patch identity / size / revision changed.
    fn ensure_patch(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, patch: &GrassPatchData, ptr_key: usize) -> bool {
        let size = patch.map_size;
        if size == 0 || !size.is_power_of_two() || size > 2048 || !patch.span_m.is_finite() || patch.span_m <= 0.0 {
            return false;
        }
        let n = (size as usize).saturating_mul(size as usize);
        if patch.height_density.len() < n || patch.color_wind.len() < n || patch.tip_color.len() < n {
            return false;
        }
        let key = (size, patch.revision, ptr_key);
        if self.patch_key == Some(key) && self.patch_bg.is_some() {
            return true;
        }
        let need_alloc = self.patch.as_ref().map_or(true, |p| p.map_size != size);
        if need_alloc {
            let (hd_t, hd_v) = patch_texture(device, "grass height_density", size, wgpu::TextureFormat::Rgba16Float);
            let (cw_t, cw_v) = patch_texture(device, "grass color_wind", size, wgpu::TextureFormat::Rgba8Unorm);
            let (tip_t, tip_v) = patch_texture(device, "grass tip_color", size, wgpu::TextureFormat::Rgba8Unorm);
            self.patch = Some(PatchTextures {
                map_size: size,
                height_density: hd_t,
                height_view: hd_v,
                color_wind: cw_t,
                color_view: cw_v,
                tip_color: tip_t,
                tip_view: tip_v,
            });
        }
        let p = self.patch.as_ref().expect("patch textures allocated above");
        let mut hd16: Vec<u16> = Vec::with_capacity(n * 4);
        for t in &patch.height_density[..n] {
            hd16.push(f32_to_f16(t[0]));
            hd16.push(f32_to_f16(t[1]));
            hd16.push(f32_to_f16(t[2]));
            hd16.push(f32_to_f16(t[3]));
        }
        upload_patch_rows(queue, &p.height_density, size, 8, bytemuck::cast_slice(&hd16));
        upload_patch_rows(queue, &p.color_wind, size, 4, bytemuck::cast_slice(&patch.color_wind[..n]));
        upload_patch_rows(queue, &p.tip_color, size, 4, bytemuck::cast_slice(&patch.tip_color[..n]));
        if need_alloc || self.patch_bg.is_none() {
            self.patch_bg = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("grass patch (group 3)"),
                layout: &self.bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.uniform_buf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&p.height_view) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&p.color_view) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&p.tip_view) },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&self.tuft_view) },
                    wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                ],
            }));
        }
        self.patch_key = Some(key);
        self.patch_uploads += 1;
        true
    }

    /// Draw the grass field into the current HDR colour + reverse-Z depth + velocity targets.
    /// `grass_lighting_bg` is group 1 with binding 10 (`prepass_depth`) pointing at `targets.depth_copy`, so the
    /// live depth attachment written by this pass is never sampled in the same render pass.
    pub fn record(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder, grass_lighting_bg: &wgpu::BindGroup) {
        let Some(grass) = ctx.frame.grass else { return };
        if !grass.radius_m.is_finite() || grass.radius_m <= 0.0 {
            return;
        }
        let Some(patch) = grass.patch.as_deref() else { return };
        let radius_m = grass.radius_m;
        let grid_n = grass.grid_n.clamp(32, 320);
        self.ensure_anchors(ctx.device, grid_n, radius_m);
        if let Some(data) = self.tuft_pending.take() {
            upload_tuft_mips(ctx.queue, &self.tuft_tex, &data);
        }
        let ptr_key = std::sync::Arc::as_ptr(grass.patch.as_ref().expect("patch present")) as usize;
        if !self.ensure_patch(ctx.device, ctx.queue, patch, ptr_key) {
            return;
        }
        let center = if grass.center_xz[0].is_finite() && grass.center_xz[1].is_finite() { grass.center_xz } else { [0.0, 0.0] };
        // Precompute per-vertex constants on the CPU: cell size, 1 / toroidal side and the normalised camera
        // forward XZ used by the fast behind-camera cull (saves a divide + normalise on every vertex).
        let fwd = ctx.frame.camera.forward();
        let fwd_len = (fwd.x * fwd.x + fwd.z * fwd.z).sqrt();
        let (fwd_x, fwd_z) = if fwd_len > 1e-5 { (fwd.x / fwd_len, fwd.z / fwd_len) } else { (0.0, -1.0) };
        let side = 2.0 * radius_m;
        let uniforms = GrassUniforms {
            center_radius: [center[0], center[1], radius_m, side],
            map: [patch.origin_xz[0], patch.origin_xz[1], patch.span_m, 1.0 / patch.span_m],
            params: [side / grid_n as f32, 1.0 / side, fwd_x, fwd_z],
        };
        // Zero GPU uploads on frames where the centre and patch window did not change.
        if self.last_uniform != Some(uniforms) {
            ctx.queue.write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&uniforms));
            self.last_uniform = Some(uniforms);
        }

        // Refresh depth_copy so group 1's prepass_depth binding is legal while this pass writes live depth.
        let rs = ctx.targets.render_size;
        let extent = wgpu::Extent3d { width: rs.0, height: rs.1, depth_or_array_layers: 1 };
        enc.copy_texture_to_texture(ctx.targets.depth.texture.as_image_copy(), ctx.targets.depth_copy.texture.as_image_copy(), extent);

        let bg = self.patch_bg.as_ref().expect("patch bind group built above");
        let anchors = self.anchors.as_ref().expect("anchors built above");
        let tussock_count = grid_n * grid_n;
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("grass"),
            color_attachments: &[
                Some(wgpu::RenderPassColorAttachment {
                    view: &ctx.targets.hdr[0].view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                }),
                Some(wgpu::RenderPassColorAttachment {
                    view: &ctx.targets.velocity.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                }),
            ],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &ctx.targets.depth.view,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, ctx.frame_bg, &[]);
        pass.set_bind_group(1, grass_lighting_bg, &[]);
        pass.set_bind_group(3, bg, &[]);
        pass.set_vertex_buffer(0, anchors.slice(..));
        pass.set_index_buffer(self.index_buf.slice(..), wgpu::IndexFormat::Uint16);
        pass.draw_indexed(0..CARD_INDICES.len() as u32, 0, 0..tussock_count);
        drop(pass);
        ctx.counters.draw_calls += 1;
        ctx.counters.triangles += (CARD_INDICES.len() as u64 / 3) * tussock_count as u64;
        ctx.counters.instances += tussock_count as u64;
        self.draws += 1;
    }
}

/// Serialise GPU tests in the crate's unit-test binary (Mesa crashes with concurrent devices).
#[cfg(test)]
pub(crate) static GPU_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4
    }

    #[test]
    fn toroidal_wrap_matches_blueprint_bin_fixture() {
        // brunosimon/folio-2025 fixture: S = 40, centre (-2, 3), anchor (19, -19) -> (-21, 21).
        assert!(close(wrap_toroidal([19.0, -19.0], [-2.0, 3.0], 40.0), [-21.0, 21.0]), "{:?}", wrap_toroidal([19.0, -19.0], [-2.0, 3.0], 40.0));
        // Centre zero: +20 and -20 both map to -20 (half-open [-S/2, S/2)).
        assert!(close(wrap_toroidal([20.0, 20.0], [0.0, 0.0], 40.0), [-20.0, -20.0]));
        assert!(close(wrap_toroidal([-20.0, -20.0], [0.0, 0.0], 40.0), [-20.0, -20.0]));
        // -21 wraps across negative coordinates to +19 (floor-based modulo, not signed remainder).
        assert!(close(wrap_toroidal([-21.0, -21.0], [0.0, 0.0], 40.0), [19.0, 19.0]));
        // Interior anchors are unchanged at centre zero.
        assert!(close(wrap_toroidal([5.0, -7.0], [0.0, 0.0], 40.0), [5.0, -7.0]));
    }

    #[test]
    fn anchor_grid_is_deterministic_and_inside_the_torus() {
        let a = build_anchors(64, 20.0);
        assert_eq!(a.len(), 64 * 64);
        assert_eq!(a, build_anchors(64, 20.0));
        for p in &a {
            assert!(p[0] >= -20.0 && p[0] < 20.0 && p[1] >= -20.0 && p[1] < 20.0, "{p:?}");
            assert!(p[2] >= 0.0 && p[2] <= 1.0 && p[3] >= 0.0 && p[3] <= 1.0);
        }
    }

    #[test]
    fn four_card_tussock_index_layout_matches_curved_quads() {
        // 4 cards x 6 vertices x 4 triangles = 24 vertices, 48 indices / 16 triangles per tussock.
        assert_eq!(CARDS_PER_TUSSOCK, 4);
        assert_eq!(VERTS_PER_CARD, 6);
        assert_eq!(CARD_INDICES.len(), 48);
        const LOCAL: [u16; 12] = [0, 1, 3, 0, 3, 2, 2, 3, 5, 2, 5, 4];
        for c in 0..4usize {
            let base = (c * 6) as u16;
            for k in 0..12usize {
                let idx = CARD_INDICES[c * 12 + k];
                assert!(idx >= base && idx < base + 6, "card {c} index {idx} escaped its 6-vertex block");
            }
            let local: Vec<u16> = (0..12).map(|k| CARD_INDICES[c * 12 + k] - base).collect();
            assert_eq!(local, LOCAL.to_vec(), "card {c} strip pattern changed");
        }
        let mut used = [false; 24];
        for &idx in &CARD_INDICES {
            used[idx as usize] = true;
        }
        assert!(used.iter().all(|&u| u), "not every tussock vertex is referenced");
        assert_eq!(CARD_INDICES.len() / 3, 16);
    }

    #[test]
    fn procedural_tuft_layers_have_fine_coverage_clean_edges_and_preserved_mips() {
        let n = TUFT_TEX_SIZE as usize;
        let layers: Vec<Vec<u8>> = (0..TUFT_LAYERS as usize).map(build_tuft_layer).collect();
        for layer in 0..TUFT_LAYERS as usize {
            let base = &layers[layer];
            assert_eq!(base.len(), n * n * 4, "layer {layer} byte length");
            let cov = tuft_coverage(base, TUFT_ALPHA_CUTOFF);
            assert!(cov > 0.18 && cov < 0.55, "layer {layer} opaque coverage {cov:.3} outside 18..55%");
            // Left/right edges u = 0 and u = 255 must be cleanly transparent (< 1% opaque total).
            let mut edge_total = 0usize;
            let mut edge_opaque = 0usize;
            for y in 0..n {
                for x in [0usize, n - 1] {
                    edge_total += 1;
                    let a = base[(y * n + x) * 4 + 3];
                    if a as f32 / 255.0 > TUFT_ALPHA_CUTOFF {
                        edge_opaque += 1;
                    }
                }
            }
            let edge_frac = edge_opaque as f32 / edge_total as f32;
            assert!(edge_frac < 0.01, "layer {layer} edge opaque fraction {edge_frac:.3} shows a quad border");
            // Rounded fountain-dome silhouette: upper-top outer corners (top 25% x outer 25% both sides)
            // must stay < 5% opaque (proves a dome, not a rectangular brush block).
            let q = n / 4;
            let mut corner_total = 0usize;
            let mut corner_opaque = 0usize;
            for y in 0..q {
                for x in (0..q).chain((n - q)..n) {
                    corner_total += 1;
                    let a = base[(y * n + x) * 4 + 3];
                    if a as f32 / 255.0 > TUFT_ALPHA_CUTOFF {
                        corner_opaque += 1;
                    }
                }
            }
            let corner_frac = corner_opaque as f32 / corner_total as f32;
            assert!(corner_frac < 0.05, "layer {layer} upper-outer corner opaque fraction {corner_frac:.3} looks square");
            // RGB colour bleed: transparent edge texels must not be black (no dark halos under bilinear filtering).
            let edge_rgb: f32 = (0..n)
                .map(|y| {
                    let i = (y * n) * 4;
                    base[i] as f32 + base[i + 1] as f32 + base[i + 2] as f32
                })
                .sum::<f32>()
                / n as f32;
            assert!(edge_rgb > 60.0, "layer {layer} transparent border RGB looks black ({edge_rgb:.1})");
            // Full 9-level mip chain with coverage preservation: mip 4 must stay within +/-0.12 of mip 0.
            let mips = build_tuft_mips(base.clone());
            assert_eq!(mips.len(), TUFT_MIP_LEVELS as usize);
            let sizes: Vec<usize> = mips.iter().map(|m| (m.len() / 4) as f64).map(|c| c.sqrt() as usize).collect();
            assert_eq!(sizes, vec![256, 128, 64, 32, 16, 8, 4, 2, 1]);
            let cov4 = tuft_coverage(&mips[4], TUFT_ALPHA_CUTOFF);
            assert!(
                (cov4 - cov).abs() <= 0.12,
                "layer {layer} mip 4 coverage {cov4:.3} drifted from mip 0 {cov:.3}"
            );
        }
    }

    #[test]
    fn tuft_contact_sheet_is_512_2x2_rgba() {
        let sheet = debug_tuft_contact_sheet();
        assert_eq!(sheet.width, 512);
        assert_eq!(sheet.height, 512);
        assert_eq!(sheet.pixels.len(), 512 * 512 * 4);
        let opaque = sheet.pixels.chunks_exact(4).filter(|p| p[3] > 107).count();
        let cov = opaque as f32 / (512.0 * 512.0);
        assert!(cov > 0.18 && cov < 0.55, "contact sheet opaque coverage {cov:.3} outside 18..55%");
    }
}
