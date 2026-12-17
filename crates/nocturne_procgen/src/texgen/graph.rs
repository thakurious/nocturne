//! Composable data-driven material blueprint graph.
//!
//! Every `MaterialBlueprint` is a small pure-data recipe of one `PatternLayer` plus zero or more
//! `WearLayer` passes. `synthesize_material` evaluates the recipe directly over the unit torus, so
//! every output set (albedo, normal, ORM, optional emissive mask) tiles seamlessly and is deterministic
//! from the blueprint seed. The generator is theme agnostic: sci-fi hull plates, neon signage,
//! gothic carved stone, wet asphalt and wood all run through the same evaluator.

use nocturne_core::{TextureData, TextureKind};
use std::f32::consts::TAU;

/// Dashed lane marking painted into an `AsphaltTarmac` tile.
#[derive(Clone, Debug, PartialEq)]
pub struct LaneStripe {
    /// Stripe width as a fraction of the tile width (0.01..0.4).
    pub width: f32,
    /// Dash period as a fraction of the tile height (the dash occupies the first 55%).
    pub dash_len: f32,
    /// Linear stripe colour.
    pub color: [f32; 3],
}

impl Default for LaneStripe {
    fn default() -> Self {
        Self {
            width: 0.08,
            dash_len: 0.25,
            color: [0.82, 0.78, 0.55],
        }
    }
}

/// Composable pattern generator applied to the unit torus.
#[derive(Clone, Debug, PartialEq)]
pub enum PatternLayer {
    /// Sci-fi hull plates, brutalist concrete panels, glass curtain-wall frames.
    PanelGrid {
        cols: u32,
        rows: u32,
        bevel: f32,
        seam_depth: f32,
        jitter: f32,
    },
    /// Ashlar stone, gothic block courses, brickwork.
    MasonryBond {
        courses: u32,
        bricks_per_course: u32,
        mortar_width: f32,
        running_offset: f32,
        relief: f32,
    },
    /// Flagstones, cobbles, alien scales; wrapped F1/F2 Voronoi cells.
    VoronoiCells {
        cells: u32,
        mortar_width: f32,
        edge_bevel: f32,
    },
    /// Illuminated skyscraper office / apartment window grid with lit and dark rooms.
    EmissiveWindowGrid {
        cols: u32,
        rows: u32,
        mullion_w: f32,
        lit_ratio: f32,
        warm_color: [f32; 3],
        cool_color: [f32; 3],
        neon_accent: [f32; 3],
    },
    /// High-contrast cyberpunk neon signage panel.
    NeonSignage {
        bars: u32,
        glyphs: u32,
        primary_rgb: [f32; 3],
        secondary_rgb: [f32; 3],
        frame_metal: bool,
    },
    /// Wood, brushed metal or carbon weave with anisotropic fibres.
    FibrousGrain {
        scale_x: f32,
        scale_y: f32,
        warp: f32,
    },
    /// Rain-slicked asphalt with aggregate, tar cracks and optional lane stripe.
    AsphaltTarmac {
        aggregate_scale: f32,
        crack_density: f32,
        lane_stripe: Option<LaneStripe>,
        wet_puddle_bias: f32,
    },
    /// Cathedral / citadel carved stone with pointed arch motifs and fluting.
    OrnateStoneRelief {
        arch_motifs: u32,
        fluting: u32,
        relief_depth: f32,
    },
    /// Weathered brutalist precast concrete panels: crisp expansion joints, form-bolt tie-rod
    /// dimples, vertical rain-runoff grime streaks (with rust hints), coarse pitted micro-grain
    /// and a strong wet-runoff vs dry porous roughness contrast.
    WeatheredConcrete {
        panel_cols: u32,
        panel_rows: u32,
        joint_depth: f32,
        grime: f32,
        bolts: bool,
    },
    /// Industrial cladding / brushed or corrugated steel: riveted panel seams, directional brushed
    /// wear and subtle rust edge patina. `ribs > 0` adds vertical corrugation pleats.
    IndustrialSteel {
        ribs: u32,
        panel_cols: u32,
        panel_rows: u32,
        riveted: bool,
    },
}

/// Post-pattern weathering pass.
#[derive(Clone, Debug, PartialEq)]
pub enum WearLayer {
    EdgeWear {
        strength: f32,
        exposed_metallic: bool,
    },
    CavityGrime {
        strength: f32,
        color: [f32; 3],
    },
    VerticalStreaks {
        density: f32,
        color: [f32; 3],
    },
    MicroRoughness {
        amplitude: f32,
    },
}

/// Complete data description of one procedural PBR material.
#[derive(Clone, Debug, PartialEq)]
pub struct MaterialBlueprint {
    pub name: String,
    pub base_color: [f32; 3],
    pub roughness: f32,
    pub metallic: f32,
    pub emissive_strength: f32,
    pub pattern: PatternLayer,
    pub wear: Vec<WearLayer>,
    pub seed: u32,
}

/// Synthesized tileable PBR texture set plus emissive metadata for HDR bloom.
#[derive(Clone, Debug)]
pub struct MaterialTextureSet {
    pub albedo: TextureData,
    pub normal: TextureData,
    pub orm: TextureData,
    pub emissive_rgb: [f32; 3],
    /// Optional RGB emissive mask (Linear) for glowing windows and neon panels.
    pub emissive_mask: Option<TextureData>,
    pub emissive_intensity: f32,
}

impl MaterialTextureSet {
    /// Convert the PBR maps into the crate's shared `TextureSet` contract.
    pub fn to_texture_set(&self) -> super::TextureSet {
        super::TextureSet {
            albedo: self.albedo.clone(),
            normal: self.normal.clone(),
            orm: self.orm.clone(),
        }
    }
}

#[inline]
fn hash_u32(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x27d4_eb2d)
        ^ (y as u32).wrapping_mul(0x1656_67b1)
        ^ seed.wrapping_mul(0x9e37_79b9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^= h >> 15;
    (h >> 8) as f32 * (1.0 / 16_777_216.0)
}

#[inline]
fn sstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// Tileable value noise with integer lattice periods.
fn vnoise(u: f32, v: f32, px: u32, py: u32, seed: u32) -> f32 {
    let px = px.max(1);
    let py = py.max(1);
    let x = u * px as f32;
    let y = v * py as f32;
    let x0 = x.floor();
    let y0 = y.floor();
    let tx = x - x0;
    let ty = y - y0;
    let tx = tx * tx * (3.0 - 2.0 * tx);
    let ty = ty * ty * (3.0 - 2.0 * ty);
    let xi = (x0 as i32).rem_euclid(px as i32);
    let yi = (y0 as i32).rem_euclid(py as i32);
    let x1 = (xi + 1).rem_euclid(px as i32);
    let y1 = (yi + 1).rem_euclid(py as i32);
    let a = hash_u32(xi, yi, seed);
    let b = hash_u32(x1, yi, seed);
    let c = hash_u32(xi, y1, seed);
    let d = hash_u32(x1, y1, seed);
    let top = a + (b - a) * tx;
    let bot = c + (d - c) * tx;
    top + (bot - top) * ty
}

fn fbm_p(u: f32, v: f32, px: u32, py: u32, seed: u32, octaves: u32) -> f32 {
    let mut sum = 0.0;
    let mut amp = 0.5;
    let mut norm = 0.0;
    let mut x = px.max(1);
    let mut y = py.max(1);
    for o in 0..octaves.max(1) {
        sum += amp * vnoise(u, v, x, y, seed.wrapping_add(o * 0x9e37));
        norm += amp;
        amp *= 0.5;
        x = (x * 2).min(512);
        y = (y * 2).min(512);
    }
    sum / norm.max(1e-6)
}

struct Sample {
    albedo: [f32; 3],
    height: f32,
    rough: f32,
    metal: f32,
    ao: f32,
    emissive: [f32; 3],
}

#[inline]
fn seg_dist(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let wx = px - ax;
    let wy = py - ay;
    let t = ((wx * vx + wy * vy) / (vx * vx + vy * vy).max(1e-8)).clamp(0.0, 1.0);
    let dx = wx - vx * t;
    let dy = wy - vy * t;
    (dx * dx + dy * dy).sqrt()
}

#[inline]
fn rect_mask(x: f32, y: f32, x0: f32, x1: f32, y0: f32, y1: f32, aa: f32) -> f32 {
    sstep(x0, x0 + aa, x)
        * (1.0 - sstep(x1 - aa, x1, x))
        * sstep(y0, y0 + aa, y)
        * (1.0 - sstep(y1 - aa, y1, y))
}

/// Neon glass tube masks `(core, halo)` from a distance field (UV units).
#[inline]
fn neon_tube(d: f32, hw: f32, aa: f32, halo_r: f32) -> (f32, f32) {
    let core = 1.0 - sstep(hw, hw + aa * 1.6, d);
    let halo = 1.0 - sstep(hw * 0.5, hw + halo_r, d);
    (core, halo)
}

/// Stroke bitmasks for the stylized katakana/kanji-inspired geometric neon glyphs.
const NEON_GLYPHS: [u16; 14] = [
    (1 << 0) | (1 << 3) | (1 << 4) | (1 << 5) | (1 << 2),
    (1 << 3) | (1 << 4) | (1 << 5) | (1 << 1),
    (1 << 0) | (1 << 1) | (1 << 4) | (1 << 11),
    (1 << 8) | (1 << 9) | (1 << 0) | (1 << 2),
    (1 << 10) | (1 << 4) | (1 << 0),
    (1 << 10) | (1 << 1) | (1 << 11),
    (1 << 12) | (1 << 1) | (1 << 4),
    (1 << 0) | (1 << 6) | (1 << 8),
    (1 << 9) | (1 << 7) | (1 << 1),
    (1 << 3) | (1 << 5) | (1 << 1) | (1 << 2),
    (1 << 10) | (1 << 8),
    (1 << 11) | (1 << 4) | (1 << 0),
    (1 << 6) | (1 << 7) | (1 << 4) | (1 << 0),
    (1 << 12) | (1 << 2) | (1 << 5),
];

/// Minimum distance to the strokes of one neon calligraphy glyph (cell local coords, roughly -1..1).
fn neon_glyph_dist(bits: u16, x: f32, y: f32) -> f32 {
    let mut d = 1.0e4f32;
    if bits & (1 << 0) != 0 { d = d.min(seg_dist(x, y, -0.75, 0.64, 0.75, 0.64)); }
    if bits & (1 << 1) != 0 { d = d.min(seg_dist(x, y, -0.68, 0.06, 0.68, 0.06)); }
    if bits & (1 << 2) != 0 { d = d.min(seg_dist(x, y, -0.75, -0.62, 0.75, -0.62)); }
    if bits & (1 << 3) != 0 { d = d.min(seg_dist(x, y, -0.54, 0.66, -0.54, -0.66)); }
    if bits & (1 << 4) != 0 { d = d.min(seg_dist(x, y, 0.0, 0.78, 0.0, -0.78)); }
    if bits & (1 << 5) != 0 { d = d.min(seg_dist(x, y, 0.54, 0.66, 0.54, -0.66)); }
    if bits & (1 << 6) != 0 { d = d.min(seg_dist(x, y, 0.68, 0.60, 0.12, 0.02)); }
    if bits & (1 << 7) != 0 { d = d.min(seg_dist(x, y, -0.68, 0.60, -0.12, 0.02)); }
    if bits & (1 << 8) != 0 { d = d.min(seg_dist(x, y, 0.62, 0.74, -0.62, -0.74)); }
    if bits & (1 << 9) != 0 { d = d.min(seg_dist(x, y, -0.62, 0.74, 0.62, -0.74)); }
    if bits & (1 << 10) != 0 {
        let qx = x.abs() - 0.42;
        let qy = y.abs() - 0.50;
        let sd = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0);
        d = d.min(sd.abs());
    }
    if bits & (1 << 11) != 0 {
        d = d.min(seg_dist(x, y, 0.50, 0.66, 0.50, -0.10));
        d = d.min(seg_dist(x, y, 0.50, -0.10, 0.12, -0.56));
        d = d.min(seg_dist(x, y, 0.12, -0.56, -0.50, -0.56));
    }
    if bits & (1 << 12) != 0 {
        d = d.min(seg_dist(x, y, -0.52, 0.58, 0.50, 0.58));
        d = d.min(seg_dist(x, y, -0.52, 0.58, -0.52, -0.42));
    }
    if bits & (1 << 13) != 0 {
        d = d.min(seg_dist(x, y, -0.15, 0.30, 0.35, 0.10));
    }
    d
}

/// Authentic glowing cyberpunk neon signage: dark wet anodized metal housing, double-line glowing
/// neon border, corner tech brackets, stylized geometric calligraphy glyphs, sci-fi chevrons and
/// cyber-eye / noodle-bowl emblems. Colors are accumulated additively in saturated hues (never
/// mixing toward white) so the sign reads as vivid electric neon instead of a pale UI panel.
#[allow(clippy::too_many_arguments)]
fn eval_neon_signage(
    bars: u32,
    glyphs: u32,
    primary: [f32; 3],
    secondary: [f32; 3],
    frame_metal: bool,
    u: f32,
    v: f32,
    seed: u32,
) -> Sample {
    let border = u.min(1.0 - u).min(v.min(1.0 - v));
    let aa = 0.0030f32;

    // ---- Housing: deep dark wet anodized metal with directional brushed wear ----
    let brush = vnoise(u, v, 40, 4, seed ^ 0x11a3) * 0.55
        + vnoise(u, v, 96, 8, seed ^ 0x22b4) * 0.45;
    let grime_n = fbm_p(u, v, 6, 6, seed ^ 0x33c5, 2);
    let housing_tone = (0.80 + 0.32 * (brush - 0.5) + 0.14 * (grime_n - 0.5)).clamp(0.55, 1.25);
    let mut base = [0.036 * housing_tone, 0.040 * housing_tone, 0.048 * housing_tone];
    let mut h = 0.24f32;
    let mut rough = 0.55f32;
    let mut metal = 0.82f32;
    let mut ao = 1.0f32;

    // Raised outer housing bezel, glossy dark inner acrylic backing panel, recessed reveal groove.
    let bezel = 1.0 - sstep(0.020, 0.024, border);
    let panel_in = sstep(0.088, 0.094, border);
    let reveal = 1.0 - sstep(0.002, 0.006, (border - 0.030).abs());
    base = mix3(base, [0.028, 0.032, 0.040], panel_in * 0.85);
    base = mix3(base, [0.006, 0.007, 0.010], reveal * 0.85);
    h = h * (1.0 - panel_in) + 0.31 * panel_in;
    h -= reveal * 0.10;
    rough = rough * (1.0 - panel_in) + 0.24 * panel_in;
    metal = metal * (1.0 - panel_in) + 0.52 * panel_in;
    if bezel > 0.001 {
        let (bc, bm, br) = if frame_metal {
            ([0.075, 0.082, 0.098], 0.90, 0.30)
        } else {
            ([0.045, 0.050, 0.065], 0.45, 0.46)
        };
        base = mix3(base, bc, bezel);
        metal = metal * (1.0 - bezel) + bm * bezel;
        rough = rough * (1.0 - bezel) + br * bezel;
        h = h.max(0.58 * bezel + h * (1.0 - bezel));
        ao *= 1.0 - 0.16 * bezel;
    }

    let mut core_p = 0.0f32;
    let mut halo_p = 0.0f32;
    let mut core_s = 0.0f32;
    let mut halo_s = 0.0f32;

    // ---- Double-line glowing neon border frame ----
    let (c, hl) = neon_tube((border - 0.052).abs(), 0.0065, aa, 0.030);
    core_p = core_p.max(c);
    halo_p = halo_p.max(hl);
    let (c, hl) = neon_tube((border - 0.078).abs(), 0.0030, aa, 0.018);
    core_s = core_s.max(c);
    halo_s = halo_s.max(hl);

    // ---- Corner tech brackets & mid-edge tech ticks ----
    let cx = u.min(1.0 - u);
    let cy = v.min(1.0 - v);
    let b_in = 0.112f32;
    let arm = 0.080f32;
    let bw = 0.006f32;
    let bracket = rect_mask(cx, cy, b_in, b_in + arm, b_in, b_in + bw, aa)
        + rect_mask(cx, cy, b_in, b_in + bw, b_in, b_in + arm, aa)
        + rect_mask(cx, cy, b_in + 0.036, b_in + 0.062, b_in + 0.036, b_in + 0.062, aa);
    core_s = core_s.max(bracket.clamp(0.0, 1.0));
    halo_s = halo_s.max(bracket.clamp(0.0, 1.0) * 0.55);
    let ticks = rect_mask(u, v, 0.465, 0.535, 0.101, 0.109, aa)
        + rect_mask(u, v, 0.465, 0.535, 0.891, 0.899, aa)
        + rect_mask(u, v, 0.101, 0.109, 0.465, 0.535, aa)
        + rect_mask(u, v, 0.891, 0.899, 0.465, 0.535, aa);
    core_s = core_s.max(ticks.clamp(0.0, 1.0));

    // ---- Emblem zone (top): cyber-eye / ramen bowl / chevron stack ----
    match bars % 3 {
        0 => {
            // Cyber-eye: almond ring, iris ring, pupil and scanning slit.
            let ex = (u - 0.5) / 0.205;
            let ey = (v - 0.750) / 0.112;
            let rr = (ex * ex + ey * ey).sqrt();
            let eye = 1.0 - sstep(0.10, 0.20, (rr - 1.0).abs());
            core_p = core_p.max(eye);
            halo_p = halo_p.max((1.0 - sstep(0.12, 0.55, (rr - 1.0).abs())) * 0.8);
            let iris = 1.0 - sstep(0.07, 0.15, (rr - 0.42).abs());
            core_s = core_s.max(iris);
            halo_s = halo_s.max((1.0 - sstep(0.10, 0.50, (rr - 0.42).abs())) * 0.7);
            let pupil = 1.0 - sstep(0.14, 0.22, rr);
            core_p = core_p.max(pupil);
            let slit = rect_mask(u, v, 0.355, 0.645, 0.746, 0.754, aa) * (1.0 - sstep(0.85, 1.0, rr));
            core_s = core_s.max(slit);
        }
        1 => {
            // Ramen bowl: rim bar, semicircular bowl, foot, steam wisps and chopsticks.
            core_p = core_p.max(rect_mask(u, v, 0.315, 0.685, 0.728, 0.742, aa));
            let bx = (u - 0.5) / 0.175;
            let by = (v - 0.730) / 0.125;
            if by < 0.0 {
                let r = (bx * bx + by * by).sqrt();
                let bowl = 1.0 - sstep(0.07, 0.16, (r - 1.0).abs());
                core_p = core_p.max(bowl);
                halo_p = halo_p.max((1.0 - sstep(0.12, 0.50, (r - 1.0).abs())) * 0.8);
            }
            core_s = core_s.max(rect_mask(u, v, 0.43, 0.57, 0.595, 0.608, aa));
            for k in 0..3i32 {
                let xk = 0.405 + k as f32 * 0.095;
                let wob = (v * TAU * 2.6 + k as f32 * 1.9 + (seed & 255) as f32 * 0.02).sin() * 0.016;
                let band = rect_mask(u, v, xk + wob - 0.005, xk + wob + 0.005, 0.775, 0.885, aa);
                core_s = core_s.max(band);
            }
            let d1 = seg_dist(u, v, 0.585, 0.790, 0.800, 0.865);
            let d2 = seg_dist(u, v, 0.575, 0.775, 0.790, 0.850);
            let (c, hl) = neon_tube(d1.min(d2), 0.0045, aa, 0.022);
            core_s = core_s.max(c);
            halo_s = halo_s.max(hl);
        }
        _ => {
            // Sci-fi chevron stack + diamond core.
            for k in 0..3i32 {
                let yc = 0.840 - k as f32 * 0.075;
                let d1 = seg_dist(u, v, 0.34, yc + 0.045, 0.50, yc - 0.030);
                let d2 = seg_dist(u, v, 0.50, yc - 0.030, 0.66, yc + 0.045);
                let (c, hl) = neon_tube(d1.min(d2), 0.0075, aa, 0.028);
                if k % 2 == 0 {
                    core_p = core_p.max(c);
                    halo_p = halo_p.max(hl);
                } else {
                    core_s = core_s.max(c);
                    halo_s = halo_s.max(hl);
                }
            }
            let diamond = ((u - 0.5).abs() / 0.075 + (v - 0.655).abs() / 0.045 - 1.0).abs();
            let dm = 1.0 - sstep(0.12, 0.26, diamond);
            core_s = core_s.max(dm);
        }
    }

    // Neon divider under the emblem.
    let divider = rect_mask(u, v, 0.22, 0.78, 0.620, 0.6255, aa);
    core_p = core_p.max(divider * 0.88);
    halo_p = halo_p.max(rect_mask(u, v, 0.21, 0.79, 0.612, 0.634, aa) * 0.5);

    // ---- 2x2 grid of stylized geometric calligraphy glyphs (no bar charts!) ----
    let n_glyph = glyphs.clamp(2, 12) as usize;
    let cell_s = 0.112f32;
    let centers_x = [0.325f32, 0.675f32];
    let centers_y = [0.505f32, 0.315f32];
    for gy in 0..2i32 {
        for gx in 0..2i32 {
            let cx_g = centers_x[gx as usize];
            let cy_g = centers_y[gy as usize];
            if (u - cx_g).abs() < cell_s * 1.05 && (v - cy_g).abs() < cell_s * 1.05 {
                let lx = (u - cx_g) / cell_s;
                let ly = (v - cy_g) / cell_s;
                if lx.abs() < 1.04 && ly.abs() < 1.04 {
                    let gi = hash_u32(
                        gx + ((seed & 15) as i32) * 7,
                        gy + (((seed >> 4) & 15) as i32) * 5,
                        seed ^ 0x600d,
                    );
                    let mask_idx = ((gi * 13.999) as usize).min(NEON_GLYPHS.len() - 1);
                    let bits = NEON_GLYPHS[(mask_idx + n_glyph * 3 + gx as usize * 2 + gy as usize) % NEON_GLYPHS.len()];
                    let d = neon_glyph_dist(bits, lx, ly) * cell_s;
                    let (c, hl) = neon_tube(d, 0.090 * cell_s, aa, 0.050);
                    let use_sec = (gx + gy + n_glyph as i32) % 5 == 0;
                    if use_sec {
                        core_s = core_s.max(c);
                        halo_s = halo_s.max(hl);
                    } else {
                        core_p = core_p.max(c);
                        halo_p = halo_p.max(hl);
                    }
                }
            }
        }
    }

    // ---- Secondary micro-subtext line along the bottom frame ----
    let micro_u = (u - 0.20) / 0.60;
    if (0.0..1.0).contains(&micro_u) && (0.140..0.190).contains(&v) {
        let mi = (micro_u * 7.0).floor() as i32;
        let lu = micro_u * 7.0 - mi as f32;
        let mh = hash_u32(mi, 19, seed ^ 0xabc1);
        let ly = (v - 0.145) / 0.036;
        let mut md = seg_dist(lu, ly, 0.15, 0.5, 0.85, 0.5);
        if mh > 0.35 {
            md = md.min(seg_dist(lu, ly, 0.5, 0.12, 0.5, 0.88));
        }
        if mh > 0.62 {
            md = md.min(seg_dist(lu, ly, 0.24, 0.15, 0.76, 0.85));
        }
        let d = md * 0.036;
        let (c, hl) = neon_tube(d, 0.0034, aa, 0.018);
        core_s = core_s.max(c * 0.9);
        halo_s = halo_s.max(hl * 0.8);
    }

    // ---- Composite: colored spill on the housing, crisp saturated neon tubes, glow mask ----
    let spill_p = (core_p * 0.06 + halo_p * 0.20).clamp(0.0, 0.55);
    let spill_s = (core_s * 0.06 + halo_s * 0.20).clamp(0.0, 0.55);
    for k in 0..3 {
        base[k] = (base[k] + primary[k] * spill_p + secondary[k] * spill_s
            + primary[k] * core_p + secondary[k] * core_s)
            .clamp(0.0, 1.0);
    }
    // Tiny hot center only along the tube cores (keeps hue saturation, avoids pale clipping).
    let hot = core_p.max(core_s) * 0.045;
    for k in 0..3 {
        base[k] = (base[k] + (1.0 - base[k]) * hot).clamp(0.0, 1.0);
    }
    let tube_any = core_p.max(core_s);
    let halo_any = halo_p.max(halo_s);
    h = (h + tube_any * 0.24 + halo_any * 0.04).clamp(0.0, 1.0);
    rough = (rough * (1.0 - tube_any * 0.85) + 0.10 * tube_any * 0.85).clamp(0.05, 1.0);
    metal *= 1.0 - 0.80 * tube_any;
    let glow = [
        (primary[0] * (core_p * 1.25 + halo_p * 0.30)
            + secondary[0] * (core_s * 1.25 + halo_s * 0.30))
            .clamp(0.0, 1.8),
        (primary[1] * (core_p * 1.25 + halo_p * 0.30)
            + secondary[1] * (core_s * 1.25 + halo_s * 0.30))
            .clamp(0.0, 1.8),
        (primary[2] * (core_p * 1.25 + halo_p * 0.30)
            + secondary[2] * (core_s * 1.25 + halo_s * 0.30))
            .clamp(0.0, 1.8),
    ];
    let micro = (vnoise(u, v, 180, 180, seed ^ 0x77) - 0.5) * 0.016;
    Sample {
        albedo: [
            (base[0] + micro).clamp(0.0, 1.0),
            (base[1] + micro).clamp(0.0, 1.0),
            (base[2] + micro).clamp(0.0, 1.0),
        ],
        height: h.clamp(0.0, 1.0),
        rough: rough.clamp(0.05, 1.0),
        metal: metal.clamp(0.0, 1.0),
        ao: ao.clamp(0.0, 1.0),
        emissive: glow,
    }
}

fn eval_pattern(p: &PatternLayer, u: f32, v: f32, seed: u32) -> Sample {
    let sample = match p {
        PatternLayer::PanelGrid {
            cols,
            rows,
            bevel,
            seam_depth,
            jitter,
        } => {
            let c = (*cols).max(1);
            let r = (*rows).max(1);
            let fx = u * c as f32;
            let fy = v * r as f32;
            let cx = fx.floor() as i32;
            let cy = fy.floor() as i32;
            let lx = fx - cx as f32;
            let ly = fy - cy as f32;
            let wx = cx.rem_euclid(c as i32);
            let wy = cy.rem_euclid(r as i32);
            let id = hash_u32(wx, wy, seed);
            let id2 = hash_u32(wx, wy, seed ^ 0x51a7);
            let edge = lx.min(1.0 - lx).min(ly.min(1.0 - ly));
            let bev = (*bevel).clamp(0.002, 0.45);
            let seam = 1.0 - sstep(0.0, bev, edge);
            let round = sstep(0.0, bev * 1.8, edge);
            let grain = vnoise(u, v, 48, 48, seed ^ 0x77) * 0.08
                + vnoise(u, v, 8, 8, seed ^ 0x88) * 0.12;
            let h = (0.56 + (id - 0.5) * (*jitter).clamp(0.0, 0.4) * 0.3 + 0.18 * round
                - seam * (*seam_depth).clamp(0.0, 0.8)
                + (grain - 0.05) * 0.08)
                .clamp(0.0, 1.0);
            let tint = 0.78 + 0.20 * id + 0.10 * id2;
            let base = [
                0.56 * tint * (1.0 - 0.55 * seam) * (1.0 + grain * 0.4),
                0.59 * tint * (1.0 - 0.55 * seam) * (1.0 + grain * 0.4),
                0.64 * tint * (1.0 - 0.55 * seam) * (1.0 + grain * 0.4),
            ];
            Sample {
                albedo: base,
                height: h,
                rough: (0.62 + 0.20 * id + 0.20 * seam).clamp(0.0, 1.0),
                metal: 0.25 * sstep(0.55, 0.9, id) * (1.0 - seam),
                ao: 1.0 - 0.35 * seam,
                emissive: [0.0; 3],
            }
        }
        PatternLayer::MasonryBond {
            courses,
            bricks_per_course,
            mortar_width,
            running_offset,
            relief,
        } => {
            let cr = (*courses).max(1) as f32;
            let bp = (*bricks_per_course).max(1) as i32;
            let ry = v * cr;
            let row = ry.floor() as i32;
            let fy = ry - row as f32;
            let rowm = row.rem_euclid(cr as i32);
            let bx = u * bp as f32 + row as f32 * *running_offset;
            let col = bx.floor() as i32;
            let fx = bx - col as f32;
            let colm = col.rem_euclid(bp);
            let mw = (*mortar_width).clamp(0.002, 0.35);
            let d = fx.min(1.0 - fx).min(fy.min(1.0 - fy));
            let mortar = 1.0 - sstep(mw * 0.40, mw * 0.92, d);
            let bevel = sstep(mw * 0.45, mw * 1.55, d);
            let id = hash_u32(colm, rowm, seed);
            let id2 = hash_u32(colm, rowm, seed ^ 0x3141);
            let chip = vnoise(u, v, 32, 32, seed ^ 0x99) * 0.06;
            let h = (0.36 + (0.38 + 0.14 * id) * bevel + chip * 0.3
                + (*relief).clamp(0.0, 1.0) * 0.20 * bevel * (1.0 - mortar))
                .clamp(0.0, 1.0);
            // Correlated stone tint: brightness comes from `id`, with only a subtle warm/cool
            // shift from `id2` so coursed masonry never reads as pastel multi-coloured blocks.
            let warm = (id2 - 0.5) * 0.55;
            let stone = [
                (0.66 + 0.13 * id + chip + 0.04 * warm).clamp(0.0, 1.0),
                (0.61 + 0.12 * id + chip).clamp(0.0, 1.0),
                (0.53 + 0.10 * id + chip - 0.03 * warm).clamp(0.0, 1.0),
            ];
            // Warm weathered sandstone mortar (~#726858 after base_color tint) so stone blocks read
            // as carved ashlar masonry via subtle normal/height relief rather than dark outlines.
            let mortar_c = [0.56, 0.525, 0.465];
            Sample {
                albedo: mix3(mortar_c, stone, sstep(0.10, 0.72, bevel)),
                height: h,
                rough: 0.80 + 0.10 * mortar - 0.10 * id,
                metal: 0.0,
                ao: 0.88 + 0.12 * bevel,
                emissive: [0.0; 3],
            }
        }
        PatternLayer::VoronoiCells {
            cells,
            mortar_width,
            edge_bevel,
        } => {
            let c = (*cells).max(1) as i32;
            let cf = c as f32;
            let x = u * cf;
            let y = v * cf;
            let cx = x.floor() as i32;
            let cy = y.floor() as i32;
            let fx = x - cx as f32;
            let fy = y - cy as f32;
            let mut f1 = 10.0f32;
            let mut f2 = 10.0f32;
            let mut cid = 0.0f32;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let nx = cx + dx;
                    let ny = cy + dy;
                    let wx = nx.rem_euclid(c);
                    let wy = ny.rem_euclid(c);
                    let px = dx as f32 + 0.12 + 0.76 * hash_u32(wx, wy, seed);
                    let py = dy as f32 + 0.12 + 0.76 * hash_u32(wx, wy, seed ^ 0x4a7b);
                    let ddx = fx - px;
                    let ddy = fy - py;
                    let dist = (ddx * ddx + ddy * ddy).sqrt();
                    if dist < f1 {
                        f2 = f1;
                        f1 = dist;
                        cid = hash_u32(wx, wy, seed ^ 0x1f3d);
                    } else if dist < f2 {
                        f2 = dist;
                    }
                }
            }
            let edge = (f2 - f1).max(0.0);
            let mw = (*mortar_width).clamp(0.005, 0.45);
            let mortar = 1.0 - sstep(mw * 0.35, mw, edge);
            let bevel = sstep(mw * 0.3, mw + (*edge_bevel).clamp(0.01, 0.5), edge);
            let grain = vnoise(u, v, 40, 40, seed ^ 0x55) * 0.08;
            let h = (0.28 + 0.46 * bevel + 0.14 * cid + grain * 0.4).clamp(0.0, 1.0);
            // Warm weathered grey-ochre limestone so shadowed cobbles stay warm instead of blue-teal.
            let stone = [
                0.535 + 0.19 * cid + grain,
                0.475 + 0.165 * cid + grain,
                0.375 + 0.135 * cid + grain,
            ];
            Sample {
                albedo: mix3([0.315, 0.27, 0.205], stone, sstep(0.05, 0.82, bevel)),
                height: h,
                rough: 0.72 + 0.16 * mortar + 0.08 * cid,
                metal: 0.0,
                ao: 0.68 + 0.32 * bevel,
                emissive: [0.0; 3],
            }
        }
        PatternLayer::EmissiveWindowGrid {
            cols,
            rows,
            mullion_w,
            lit_ratio,
            warm_color,
            cool_color,
            neon_accent,
        } => {
            let c = (*cols).max(1);
            let r = (*rows).max(1);
            let fx = u * c as f32;
            let fy = v * r as f32;
            let cx = fx.floor() as i32;
            let cy = fy.floor() as i32;
            let lx = fx - cx as f32;
            let ly = fy - cy as f32;
            let wx = cx.rem_euclid(c as i32);
            let wy = cy.rem_euclid(r as i32);
            let edge = lx.min(1.0 - lx).min(ly.min(1.0 - ly));
            let mw = (*mullion_w).clamp(0.015, 0.4);
            let frame = 1.0 - sstep(mw * 0.5, mw, edge);
            let hsh = hash_u32(wx, wy, seed);
            let hsh2 = hash_u32(wx, wy, seed ^ 0x73a1);
            // Per-floor occupancy variation: some floors are almost dark, others have clusters of
            // working offices, so towers read as brooding mega-structures with selective lit rooms.
            let floor_bias = hash_u32(0, wy, seed ^ 0x51a7);
            let per_room = hash_u32(wx, wy, seed ^ 0x7f31);
            let lit = (!(floor_bias < 0.16) && hsh < (*lit_ratio).clamp(0.0, 1.0))
                || (floor_bias > 0.90 && per_room < 0.55);
            let accent = hsh2 > 0.90;
            let mut room = if hsh2 < 0.48 {
                *warm_color
            } else {
                *cool_color
            };
            if accent {
                room = mix3(room, *neon_accent, if hsh > 0.55 { 0.55 } else { 0.28 });
            }
            // Window interior gradient, ceiling light strip, Venetian blinds and furniture silhouette.
            let sx = ((lx - mw) / (1.0 - 2.0 * mw).max(0.05)).clamp(0.0, 1.0);
            let sy = ((ly - mw) / (1.0 - 2.0 * mw).max(0.05)).clamp(0.0, 1.0);
            let ceiling_glow = 0.58 + 0.42 * sstep(0.55, 0.96, sy);
            let edge_vignette = (0.72 + 0.28 * (1.0 - (sx * 2.0 - 1.0).powi(2)))
                * (0.65 + 0.35 * (1.0 - (sy * 2.0 - 1.0).powi(2) * 0.65));
            let blinds = if hsh > 0.36 {
                let drop = 0.30 + 0.45 * hsh2;
                if sy > drop {
                    0.52 + 0.18 * ((sy * 22.0 + hsh2 * 5.0) * std::f32::consts::PI).sin().abs()
                } else {
                    1.0
                }
            } else {
                1.0
            };
            let furniture = if (sx - 0.32).abs() < 0.18 && sy < 0.42 {
                0.56
            } else if (sx - 0.74).abs() < 0.12 && sy < 0.34 {
                0.62
            } else {
                1.0
            };
            let shade = (ceiling_glow * edge_vignette * blinds * furniture).clamp(0.12, 1.0);
            // Dark reflective blue-charcoal architectural glass base with subtle sky reflection variation.
            let refl = 0.85 + 0.30 * (1.0 - sy) + 0.08 * hsh2;
            let glass_dark = [0.04 * refl, 0.06 * refl, 0.09 * refl];
            let col = mix3(
                glass_dark,
                [room[0] * shade * 0.78, room[1] * shade * 0.78, room[2] * shade * 0.78],
                if lit { 0.82 } else { 0.035 },
            );
            let metal_frame = [0.025, 0.030, 0.038];
            let albedo = mix3(col, metal_frame, frame);
            let h = 0.14 + 0.12 * (1.0 - sy) + 0.62 * frame;
            let emis = if lit && frame < 0.5 {
                let lvl = 0.52 + 0.38 * hsh2;
                [
                    room[0] * shade * lvl,
                    room[1] * shade * lvl,
                    room[2] * shade * lvl,
                ]
            } else {
                [0.0; 3]
            };
            Sample {
                albedo,
                height: h,
                rough: if frame > 0.5 { 0.34 } else { 0.06 + 0.04 * (1.0 - sy) },
                metal: if frame > 0.5 { 0.88 } else { 0.35 },
                ao: 1.0 - 0.32 * frame,
                emissive: emis,
            }
        }
        PatternLayer::NeonSignage {
            bars,
            glyphs,
            primary_rgb,
            secondary_rgb,
            frame_metal,
        } => eval_neon_signage(*bars, *glyphs, *primary_rgb, *secondary_rgb, *frame_metal, u, v, seed),
        PatternLayer::WeatheredConcrete {
            panel_cols,
            panel_rows,
            joint_depth,
            grime,
            bolts,
        } => {
            // Brutalist precast concrete panels: razor-sharp recessed expansion joints, tie-rod
            // form-bolt dimples, rain-runoff grime streaks dripping from horizontal seams, rust
            // hints, pitted micro-grain and a wet-vs-dry roughness split.
            let cols = (*panel_cols).max(1) as f32;
            let rows = (*panel_rows).max(1) as f32;
            let cols_i = (*panel_cols).max(1) as i32;
            let rows_i = (*panel_rows).max(1) as i32;
            let fx = u * cols;
            let fy = v * rows;
            let cx = fx.floor() as i32;
            let cy = fy.floor() as i32;
            let lx = fx - cx as f32;
            let ly = fy - cy as f32;
            let wx = cx.rem_euclid(cols_i);
            let wy = cy.rem_euclid(rows_i);
            let pid = hash_u32(wx, wy, seed ^ 0x0c0c);
            let pid2 = hash_u32(wx, wy, seed ^ 0x2f1b);
            let jd = (*joint_depth).clamp(0.0, 1.0);
            let gm = (*grime).clamp(0.0, 1.0);
            let edge_x = lx.min(1.0 - lx);
            let edge_y = ly.min(1.0 - ly);
            let jx = 1.0 - sstep(0.0055, 0.016, edge_x);
            let jy = 1.0 - sstep(0.0055, 0.016, edge_y);
            let seam = jx.max(jy);
            let chamfer = sstep(0.016, 0.070, edge_x.min(edge_y));
            let mott = fbm_p(u, v, 8, 8, seed ^ 0x1a2b, 3);
            let fine = fbm_p(u, v, 64, 64, seed ^ 0x3c4d, 3);
            let pit_n = vnoise(u, v, 256, 256, seed ^ 0x5e6f) * 0.55
                + vnoise(u, v, 128, 128, seed ^ 0x7a8b) * 0.45;
            let pit = 1.0 - sstep(0.14, 0.26, pit_n);
            // Tie-rod form-bolt dimples inset near the four panel corners.
            let mut bolt = 0.0f32;
            let mut bolt_rim = 0.0f32;
            if *bolts {
                let bx = lx - if lx < 0.5 { 0.16 } else { 0.84 };
                let by = ly - if ly < 0.5 { 0.16 } else { 0.84 };
                let bd = (bx * bx + by * by).sqrt();
                let r = 0.028;
                bolt = 1.0 - sstep(r * 0.52, r * 1.06, bd);
                bolt_rim = sstep(r * 1.08, r * 1.32, bd) * (1.0 - sstep(r * 1.32, r * 1.95, bd));
            }
            // Heavy vertical rain-runoff grime streaks dripping from horizontal joints toward +V.
            let n_sc = 18i32;
            let sx_f = u * n_sc as f32;
            let sci = sx_f.floor() as i32;
            let lu = sx_f - sci as f32 - 0.5;
            let cw = sci.rem_euclid(n_sc);
            let hs = hash_u32(cw, 3, seed ^ 0x7711);
            let hs2 = hash_u32(cw, 7, seed ^ 0x8822);
            let active = hs < 0.34 + 0.42 * gm;
            let width = 0.09 + 0.24 * hs2;
            let wobble = 0.06 * (fy * TAU * 0.5 + hs * 9.0).sin();
            let core_s = 1.0 - sstep(width * 0.32, width, (lu + wobble).abs());
            let run = 0.38 + 0.62 * hash_u32(cw, wy, seed ^ 0x9933);
            let fade = 1.0 - sstep(run * 0.22, run, ly);
            let streak = if active { core_s * fade * (0.55 + 0.45 * gm) } else { 0.0 };
            let seam_wash = (1.0 - sstep(0.0, 0.16, ly)) * gm;
            let grime_m = (streak * 0.92 + seam_wash * 0.42).clamp(0.0, 1.0);
            let rust = if hs2 > 0.74 { streak * 0.55 } else { 0.0 };
            // Wet runoff streaks vs porous dry concrete (palette tuning calibrates ORM to 0.26..0.86).
            let wet = (streak * 0.96 + seam * 0.80).clamp(0.0, 1.0);
            let base_tone = 0.54 + 0.10 * (pid - 0.5) + 0.09 * (mott - 0.5)
                + 0.07 * (fine - 0.5) - 0.16 * pit
                + 0.035 * (pid2 - 0.5);
            let mut col = [base_tone, base_tone * 1.015, base_tone * 1.06];
            col = mix3(col, [base_tone * 1.20, base_tone * 1.22, base_tone * 1.26], chamfer * 0.20 * (1.0 - seam));
            col = mix3(col, [0.045, 0.050, 0.060], seam * (0.78 + 0.16 * jd));
            col = mix3(col, [0.035, 0.040, 0.050], bolt * 0.92);
            col = mix3(col, [base_tone * 1.25, base_tone * 1.27, base_tone * 1.32], bolt_rim * 0.32);
            col = mix3(col, [0.065, 0.080, 0.098], grime_m * 0.80);
            if rust > 0.001 {
                col = mix3(col, [0.44, 0.20, 0.085], rust * 0.48);
            }
            col = mix3(col, [0.17, 0.18, 0.20], pit * 0.42);
            let mut h = 0.62 + 0.11 * (mott - 0.5) + 0.08 * (pid - 0.5) + 0.10 * (fine - 0.5);
            h -= seam * 0.36 * jd;
            h += chamfer * (1.0 - seam) * 0.06;
            h -= pit * 0.10;
            h -= bolt * 0.16;
            h += bolt_rim * 0.035;
            h -= streak * 0.02;
            let h = h.clamp(0.0, 1.0);
            let dry_rough = (0.90 + 0.08 * (fine - 0.5) + 0.07 * pit).clamp(0.0, 1.0);
            let rough = (dry_rough * (1.0 - wet)).clamp(0.0, 1.0);
            let ao = (1.0 - 0.55 * seam - 0.35 * bolt - 0.16 * pit - 0.10 * streak).clamp(0.0, 1.0);
            Sample {
                albedo: col,
                height: h,
                rough,
                metal: 0.0,
                ao,
                emissive: [0.0; 3],
            }
        }
        PatternLayer::IndustrialSteel {
            ribs,
            panel_cols,
            panel_rows,
            riveted,
        } => {
            let cols = (*panel_cols).max(1) as f32;
            let rows = (*panel_rows).max(1) as f32;
            let cols_i = (*panel_cols).max(1) as i32;
            let rows_i = (*panel_rows).max(1) as i32;
            let fx = u * cols;
            let fy = v * rows;
            let cx = fx.floor() as i32;
            let cy = fy.floor() as i32;
            let lx = fx - cx as f32;
            let ly = fy - cy as f32;
            let wx = cx.rem_euclid(cols_i);
            let wy = cy.rem_euclid(rows_i);
            let pid = hash_u32(wx, wy, seed ^ 0x517e);
            let pid2 = hash_u32(wx, wy, seed ^ 0x2b4d);
            let edge_x = lx.min(1.0 - lx);
            let edge_y = ly.min(1.0 - ly);
            let edge = edge_x.min(edge_y);
            let jx = 1.0 - sstep(0.006, 0.015, edge_x);
            let jy = 1.0 - sstep(0.006, 0.015, edge_y);
            let seam = jx.max(jy);
            let rib_count = (*ribs) as f32;
            let wave = if rib_count > 0.5 { (u * rib_count * TAU).sin() } else { 0.0 };
            let rib_h = wave * 0.5 + 0.5;
            let has_ribs = if rib_count > 0.5 { 1.0 } else { 0.0 };
            let brush = vnoise(u, v, 48, 3, seed ^ 0x1111) * 0.55
                + vnoise(u, v, 128, 6, seed ^ 0x2222) * 0.45;
            let wear = fbm_p(u, v, 6, 12, seed ^ 0x3333, 3);
            // Riveted panel seams: circular raised rivets inset from the panel edges.
            let mut riv = 0.0f32;
            let mut riv_ring = 0.0f32;
            if *riveted {
                let r = 0.0062f32;
                if edge_x < edge_y {
                    let ex = if lx < 0.5 { 0.085 } else { 0.915 };
                    let dx = (lx - ex) / cols;
                    let cyy = ((ly * 4.0).floor() + 0.5) / 4.0;
                    let dy = (ly - cyy) / rows;
                    let d = (dx * dx + dy * dy).sqrt();
                    riv = 1.0 - sstep(r * 0.70, r * 1.08, d);
                    riv_ring = sstep(r * 1.05, r * 1.25, d) * (1.0 - sstep(r * 1.25, r * 1.85, d));
                } else {
                    let ey = if ly < 0.5 { 0.085 } else { 0.915 };
                    let dy = (ly - ey) / rows;
                    let cxx = ((lx * 4.0).floor() + 0.5) / 4.0;
                    let dx = (lx - cxx) / cols;
                    let d = (dx * dx + dy * dy).sqrt();
                    riv = 1.0 - sstep(r * 0.70, r * 1.08, d);
                    riv_ring = sstep(r * 1.05, r * 1.25, d) * (1.0 - sstep(r * 1.25, r * 1.85, d));
                }
            }
            // Subtle rust edge patina + occasional drip stains.
            let rust_n = fbm_p(u, v, 5, 5, seed ^ 0x5544, 3);
            let edge_prox = 1.0 - sstep(0.03, 0.17, edge);
            let rust = sstep(0.52, 0.78, rust_n) * (0.28 + 0.72 * edge_prox) * 0.62;
            let n_sc = 16i32;
            let sx_f = u * n_sc as f32;
            let sci = sx_f.floor() as i32;
            let lu = sx_f - sci as f32 - 0.5;
            let cw = sci.rem_euclid(n_sc);
            let hs = hash_u32(cw, 5, seed ^ 0x6a11);
            let hs2 = hash_u32(cw, 9, seed ^ 0x7b22);
            let streak = if hs < 0.40 {
                let core = 1.0 - sstep(0.07, 0.18, lu.abs());
                let fade = 1.0 - sstep(0.35 + 0.5 * hs2, 0.95, ly);
                core * fade
            } else {
                0.0
            };
            let tone = 0.68 + 0.12 * (pid - 0.5) + 0.10 * (brush - 0.5) + 0.08 * (wear - 0.5)
                - 0.20 * seam + 0.05 * (pid2 - 0.5)
                + 0.12 * (rib_h - 0.5) * has_ribs;
            let mut col = [tone * 0.93, tone * 0.97, tone * 1.05];
            col = mix3(col, [0.13, 0.14, 0.16], seam * 0.85);
            col = mix3(col, [tone * 1.18, tone * 1.23, tone * 1.30], riv * 0.40 + riv_ring * 0.12);
            col = mix3(col, [0.42, 0.22, 0.11], (rust * 0.52 + streak * 0.28).clamp(0.0, 0.8));
            let mut h = 0.48 + 0.24 * rib_h * has_ribs + 0.24 * (1.0 - has_ribs) * 0.5
                + 0.10 * (brush - 0.5) + 0.08 * (wear - 0.5) - seam * 0.26
                + riv * 0.15 - riv_ring * 0.035 - streak * 0.01;
            let h = h.clamp(0.0, 1.0);
            let rough = (0.55 + 0.20 * (wear - 0.5) - 0.12 * (brush - 0.5) + 0.24 * rust
                + 0.12 * streak + 0.22 * seam)
                .clamp(0.05, 1.0);
            let metal = (0.94 - 0.60 * rust - 0.20 * seam - 0.10 * streak).clamp(0.0, 1.0);
            let ao = (1.0 - 0.48 * seam - 0.24 * riv_ring - 0.14 * rust - 0.08 * streak).clamp(0.0, 1.0);
            Sample {
                albedo: col,
                height: h,
                rough,
                metal,
                ao,
                emissive: [0.0; 3],
            }
        }
        PatternLayer::FibrousGrain {
            scale_x,
            scale_y,
            warp,
        } => {
            let sx = (*scale_x).round().clamp(1.0, 256.0) as u32;
            let sy = (*scale_y).round().clamp(1.0, 256.0) as u32;
            let w = fbm_p(u, v, 4, 4, seed ^ 0x2211, 2) - 0.5;
            let phase = v * sy as f32 * TAU + w * *warp * 6.0
                + (u * sx as f32 * TAU + w * *warp * 2.0).sin() * 0.35;
            let fibre = (phase.sin() * 0.5 + 0.5).powf(1.7);
            let fine = vnoise(u, v, sx.max(2) * 2, sy.max(2) * 4, seed ^ 0x99);
            let streak = vnoise(u, v, sx.max(1), (sy * 2).max(2), seed ^ 0x77);
            let h = (0.30 + 0.40 * fibre + 0.16 * fine + 0.12 * streak).clamp(0.0, 1.0);
            let tone = 0.72 + 0.32 * fibre + 0.12 * (fine - 0.5);
            let base = [
                0.58 * tone + 0.04 * (streak - 0.5),
                0.47 * tone + 0.03 * (streak - 0.5),
                0.34 * tone,
            ];
            Sample {
                albedo: base,
                height: h,
                rough: (0.66 + 0.20 * (1.0 - fibre) - 0.10 * fine).clamp(0.1, 1.0),
                metal: 0.0,
                ao: 0.82 + 0.18 * fibre,
                emissive: [0.0; 3],
            }
        }
        PatternLayer::AsphaltTarmac {
            aggregate_scale,
            crack_density,
            lane_stripe,
            wet_puddle_bias,
        } => {
            let agg_p = (*aggregate_scale).round().clamp(4.0, 256.0) as u32;
            let agg = fbm_p(u, v, agg_p, agg_p, seed ^ 0x1234, 2);
            let macro_n = fbm_p(u, v, 3, 3, seed ^ 0x4321, 3);
            let crack_n = fbm_p(u, v, 6, 6, seed ^ 0x9911, 2);
            let crack_ridge = (crack_n * 2.0 - 1.0).abs();
            let crack = (1.0 - sstep(0.0, (*crack_density).clamp(0.0, 0.3) * 0.35, crack_ridge))
                * sstep(0.3, 0.7, macro_n);
            let puddle_raw = fbm_p(u, v, 4, 4, seed ^ 0xbeef, 2);
            let puddle = sstep(0.55, 0.72, puddle_raw) * (*wet_puddle_bias).clamp(0.0, 1.0);
            let grain = 0.78 + 0.32 * agg + 0.12 * (macro_n - 0.5);
            let wet = 1.0 - 0.42 * puddle;
            let mut col = [
                0.135 * grain * wet,
                0.140 * grain * wet,
                0.150 * grain * wet * 1.05,
            ];
            let mut h = (0.42 + 0.22 * agg - puddle * 0.30 - crack * 0.25).clamp(0.0, 1.0);
            let mut rough = (0.90 - 0.58 * puddle - 0.10 * agg + 0.35 * crack).clamp(0.05, 1.0);
            let mut metal = 0.0f32;
            let mut emis = [0.0f32; 3];
            if let Some(st) = lane_stripe {
                let cycles = (1.0 / st.dash_len.max(0.02)).round().clamp(1.0, 64.0);
                let dv = (v * cycles).fract();
                let dash = sstep(0.50, 0.56, dv) * sstep(1.0, 0.94, dv);
                let band = 1.0 - sstep(st.width * 0.45, st.width * 0.55, (u - 0.5).abs());
                let worn = 0.72 + 0.28 * sstep(0.25, 0.65, agg);
                let m = (band * dash * worn).clamp(0.0, 1.0);
                if m > 0.001 {
                    col = mix3(col, st.color, m);
                    h = h.max(0.55 + 0.08 * m);
                    rough = rough * (1.0 - m) + 0.42 * m;
                    metal = 0.05 * m;
                }
                // Thin metal reflection inside the stripe edge.
                let _ = &mut emis;
            }
            Sample {
                albedo: col,
                height: h,
                rough,
                metal,
                ao: (1.0 - 0.35 * crack - 0.12 * (1.0 - agg)).clamp(0.0, 1.0),
                emissive: emis,
            }
        }
        PatternLayer::OrnateStoneRelief {
            arch_motifs,
            fluting,
            relief_depth,
        } => {
            let n = fbm_p(u, v, 6, 6, seed ^ 0x7a11, 3);
            let fine = vnoise(u, v, 48, 48, seed ^ 0xaa22);
            let motif_cols = (*arch_motifs).max(1);
            let motif_rows = (motif_cols / 2).max(1);
            let mut carve = 0.0f32;
            if motif_cols > 0 {
                let gx = u * motif_cols as f32;
                let gy = v * motif_rows as f32;
                let cx = gx.floor() as i32;
                let cy = gy.floor() as i32;
                let lx = (gx - cx as f32) * 2.0 - 1.0;
                let ly = gy - cy as f32;
                let wx = cx.rem_euclid(motif_cols as i32);
                let wy = cy.rem_euclid(motif_rows as i32);
                let id = hash_u32(wx, wy, seed ^ 0x5555);
                // Pointed lancet arch opening inside each panel.
                let ax = lx.abs();
                let spring = 0.58f32;
                let width_at = if ly < spring {
                    0.56
                } else {
                    let t = ((ly - spring) / (1.0 - spring)).clamp(0.0, 1.0);
                    0.56 * (1.0 - t).powf(1.35)
                };
                let inside = (ax < width_at) && ly > 0.10 && ly < 0.94;
                let rim = (ax - width_at).abs() < 0.065 && ly > 0.10 && ly < 0.94;
                let inner = inside && (ax < width_at - 0.10) && ly > 0.18;
                if inner {
                    carve += 0.42 * id.max(0.35);
                } else if rim {
                    carve += 0.78;
                } else if inside {
                    carve += 0.20;
                }
                // Small trefoil/cross boss inside the lancet.
                let boss = (ax * ax + (ly - 0.42).powi(2)).sqrt() < 0.12;
                if boss {
                    carve += 0.55;
                }
            }
            let flute_n = (*fluting).max(0);
            let flute = if flute_n > 0 {
                let s = (u * flute_n as f32 * TAU).sin() * 0.5 + 0.5;
                s * s
            } else {
                0.45
            };
            let rd = (*relief_depth).clamp(0.0, 1.0);
            let h = (0.34 + 0.16 * flute + (carve * 0.35 + 0.06 * n) * rd + 0.05 * (fine - 0.5))
                .clamp(0.0, 1.0);
            let tone = 0.72 + 0.20 * n + 0.10 * (carve * 0.5);
            let col = [
                0.60 * tone + 0.04 * (fine - 0.5),
                0.56 * tone + 0.03 * (fine - 0.5),
                0.49 * tone,
            ];
            Sample {
                albedo: col,
                height: h,
                rough: (0.74 + 0.16 * (1.0 - carve) + 0.08 * n).clamp(0.1, 1.0),
                metal: 0.0,
                ao: (0.70 + 0.30 * carve + 0.14 * flute).clamp(0.0, 1.0),
                emissive: [0.0; 3],
            }
        }
    };
    Sample {
        albedo: sample.albedo,
        height: sample.height,
        rough: sample.rough,
        metal: sample.metal,
        ao: sample.ao.clamp(0.0, 1.0),
        emissive: sample.emissive,
    }
}

fn wrap_idx(x: i32, y: i32, n: i32) -> usize {
    (y.rem_euclid(n) * n + x.rem_euclid(n)) as usize
}

/// Synthesize one tileable PBR material set from a data blueprint.
pub fn synthesize_material(bp: &MaterialBlueprint, size: usize) -> MaterialTextureSet {
    let n = size.clamp(8, 2048);
    let count = n * n;
    let mut albedo = vec![[0.0f32; 3]; count];
    let mut height = vec![0.0f32; count];
    let mut rough = vec![0.0f32; count];
    let mut metal = vec![0.0f32; count];
    let mut ao = vec![0.0f32; count];
    let mut emissive = vec![[0.0f32; 3]; count];
    let mut emissive_sum = [0.0f32; 3];
    let mut any_emissive = false;

    let inv = 1.0 / n as f32;
    let base = bp.base_color;
    for y in 0..n {
        let v = (y as f32 + 0.5) * inv;
        for x in 0..n {
            let u = (x as f32 + 0.5) * inv;
            let s = eval_pattern(&bp.pattern, u, v, bp.seed);
            let idx = y * n + x;
            albedo[idx] = [
                (s.albedo[0] * base[0]).clamp(0.0, 1.0),
                (s.albedo[1] * base[1]).clamp(0.0, 1.0),
                (s.albedo[2] * base[2]).clamp(0.0, 1.0),
            ];
            height[idx] = s.height.clamp(0.0, 1.0);
            rough[idx] = (bp.roughness * 0.55 + s.rough * 0.45).clamp(0.02, 1.0);
            metal[idx] = (bp.metallic * 0.55 + s.metal * 0.45).clamp(0.0, 1.0);
            ao[idx] = s.ao.clamp(0.0, 1.0);
            let strength = bp.emissive_strength.max(0.0);
            let e = [
                s.emissive[0] * strength,
                s.emissive[1] * strength,
                s.emissive[2] * strength,
            ];
            emissive[idx] = e;
            if strength > 0.0 && (s.emissive[0] > 1e-4 || s.emissive[1] > 1e-4 || s.emissive[2] > 1e-4) {
                any_emissive = true;
                emissive_sum[0] += s.emissive[0];
                emissive_sum[1] += s.emissive[1];
                emissive_sum[2] += s.emissive[2];
            }
        }
    }

    // Wear passes use the height field for convex edges and cavities.
    let ni = n as i32;
    for wear in &bp.wear {
        match wear {
            WearLayer::EdgeWear {
                strength,
                exposed_metallic,
            } => {
                let st = strength.clamp(0.0, 4.0);
                for y in 0..ni {
                    for x in 0..ni {
                        let i = wrap_idx(x, y, ni);
                        let h = height[i];
                        let avg = (height[wrap_idx(x - 1, y, ni)]
                            + height[wrap_idx(x + 1, y, ni)]
                            + height[wrap_idx(x, y - 1, ni)]
                            + height[wrap_idx(x, y + 1, ni)])
                            * 0.25;
                        let convex = ((h - avg) * 28.0 * st).clamp(0.0, 1.0);
                        if convex > 1e-4 {
                            albedo[i] = mix3(albedo[i], [0.62, 0.65, 0.70], convex * 0.45);
                            rough[i] = (rough[i] - convex * 0.22).max(0.04);
                            if *exposed_metallic {
                                metal[i] = metal[i].max(convex * 0.85);
                            }
                        }
                    }
                }
            }
            WearLayer::CavityGrime { strength, color } => {
                let st = strength.clamp(0.0, 2.0);
                for y in 0..ni {
                    for x in 0..ni {
                        let i = wrap_idx(x, y, ni);
                        let h = height[i];
                        let avg = (height[wrap_idx(x - 1, y, ni)]
                            + height[wrap_idx(x + 1, y, ni)]
                            + height[wrap_idx(x, y - 1, ni)]
                            + height[wrap_idx(x, y + 1, ni)])
                            * 0.25;
                        let cavity = ((avg - h) * 26.0 * st).clamp(0.0, 1.0);
                        if cavity > 1e-4 {
                            albedo[i] = mix3(albedo[i], *color, cavity * 0.75);
                            rough[i] = (rough[i] + cavity * 0.22).min(1.0);
                            metal[i] *= 1.0 - cavity * 0.7;
                            ao[i] = (ao[i] * (1.0 - 0.35 * cavity)).max(0.0);
                        }
                    }
                }
            }
            WearLayer::VerticalStreaks { density, color } => {
                let cols = ((*density).clamp(0.05, 1.0) * 28.0).round().max(1.0) as i32;
                let dens = density.clamp(0.0, 1.0);
                for y in 0..ni {
                    let v = (y as f32 + 0.5) * inv;
                    for x in 0..ni {
                        let u = (x as f32 + 0.5) * inv;
                        let ci = ((u * cols as f32).floor() as i32).rem_euclid(cols);
                        let hs = hash_u32(ci, 17, bp.seed ^ 0xd11f);
                        if hs < dens * 0.75 {
                            let local_u = u * cols as f32 - (u * cols as f32).floor();
                            let core = 1.0 - sstep(0.08, 0.42, (local_u - 0.5).abs());
                            let flow = 0.45 + 0.55 * (v * TAU * (1.0 + (hs * 2.0).floor()) + hs * 9.0).sin().powi(2);
                            let amount = (core * flow * (0.35 + 0.65 * dens)).clamp(0.0, 1.0);
                            let i = y as usize * n + x as usize;
                            albedo[i] = mix3(albedo[i], *color, amount * 0.55);
                            rough[i] = (rough[i] + amount * 0.08).min(1.0);
                        }
                    }
                }
            }
            WearLayer::MicroRoughness { amplitude } => {
                let amp = amplitude.clamp(0.0, 1.0);
                for y in 0..ni {
                    for x in 0..ni {
                        let i = y as usize * n + x as usize;
                        let noise = vnoise(
                            (x as f32 + 0.5) * inv,
                            (y as f32 + 0.5) * inv,
                            64,
                            64,
                            bp.seed ^ 0x3333,
                        );
                        rough[i] = (rough[i] + (noise - 0.5) * 2.0 * amp).clamp(0.02, 1.0);
                    }
                }
            }
        }
    }

    // Generate normals from the final height field (periodic Sobel, +Y up in image space).
    let mut normal_data = TextureData::new(n as u32, n as u32, TextureKind::Linear);
    let mut albedo_data = TextureData::new(n as u32, n as u32, TextureKind::Srgb);
    let mut orm_data = TextureData::new(n as u32, n as u32, TextureKind::Linear);
    let mut emissive_data = if any_emissive {
        Some(TextureData::new(n as u32, n as u32, TextureKind::Linear))
    } else {
        None
    };
    let byte = |x: f32| (x.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    let k = 1.6 * (n as f32 / 256.0) / 8.0;

    for y in 0..n {
        let yi = y as i32;
        for x in 0..n {
            let xi = x as i32;
            let h = |dx: i32, dy: i32| height[wrap_idx(xi + dx, yi + dy, ni)];
            let gx = (h(1, -1) + 2.0 * h(1, 0) + h(1, 1))
                - (h(-1, -1) + 2.0 * h(-1, 0) + h(-1, 1));
            let gy = (h(-1, 1) + 2.0 * h(0, 1) + h(1, 1))
                - (h(-1, -1) + 2.0 * h(0, -1) + h(1, -1));
            let nx = -gx * k;
            let ny = gy * k;
            let nz = 1.0;
            let inv_len = 1.0 / (nx * nx + ny * ny + nz * nz).sqrt();
            let i = y * n + x;
            let a = albedo[i];
            albedo_data.pixels[i * 4..i * 4 + 4].copy_from_slice(&[
                byte(a[0]),
                byte(a[1]),
                byte(a[2]),
                255,
            ]);
            normal_data.pixels[i * 4..i * 4 + 4].copy_from_slice(&[
                byte(nx * inv_len * 0.5 + 0.5),
                byte(ny * inv_len * 0.5 + 0.5),
                byte(nz * inv_len * 0.5 + 0.5),
                255,
            ]);
            orm_data.pixels[i * 4..i * 4 + 4].copy_from_slice(&[
                byte(ao[i]),
                byte(rough[i]),
                byte(metal[i]),
                byte(height[i]),
            ]);
            if let Some(em) = emissive_data.as_mut() {
                let e = emissive[i];
                em.pixels[i * 4..i * 4 + 4].copy_from_slice(&[
                    byte(e[0]),
                    byte(e[1]),
                    byte(e[2]),
                    255,
                ]);
            }
        }
    }

    let emissive_rgb = if any_emissive {
        let inv = 1.0 / (count as f32).max(1.0);
        [
            (emissive_sum[0] * inv).clamp(0.0, 1.0),
            (emissive_sum[1] * inv).clamp(0.0, 1.0),
            (emissive_sum[2] * inv).clamp(0.0, 1.0),
        ]
    } else {
        [0.0, 0.0, 0.0]
    };
    let emissive_intensity = if any_emissive {
        let lum = (emissive_rgb[0] + emissive_rgb[1] + emissive_rgb[2]) / 3.0;
        if lum > 1e-4 {
            bp.emissive_strength.max(0.0) / lum.max(0.25)
        } else {
            bp.emissive_strength
        }
    } else {
        0.0
    };

    MaterialTextureSet {
        albedo: albedo_data,
        normal: normal_data,
        orm: orm_data,
        emissive_rgb,
        emissive_mask: emissive_data,
        emissive_intensity,
    }
}
