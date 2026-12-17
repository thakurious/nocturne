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
fn ui_add(ui: &mut [f32; 3], ui_base: &mut [f32; 3], m: f32, c: [f32; 3]) {
    if m > 1e-4 {
        let k = m.min(1.0);
        for i in 0..3 {
            ui_base[i] = ui_base[i].max(c[i] * 0.42 * k);
            ui[i] = (ui[i] + c[i] * k).min(1.6);
        }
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
        } => {
            // Crisp high-res dark-charcoal display screen: thin metallic bezel, clean glowing neon
            // border tube, fine geometric UI (header bar, status pips, data rows with progress fills,
            // bar chart) and subtle horizontal scanlines. No chunky blocky glyphs.
            let primary = *primary_rgb;
            let secondary = *secondary_rgb;
            let border = u.min(1.0 - u).min(v.min(1.0 - v));
            let aa = 0.0045f32;
            // Anti-aliased rectangle mask.
            let rect = |x: f32, y: f32, x0: f32, x1: f32, y0: f32, y1: f32| -> f32 {
                sstep(x0, x0 + aa, x) * (1.0 - sstep(x1 - aa, x1, x)) * sstep(y0, y0 + aa, y) * (1.0 - sstep(y1 - aa, y1, y))
            };
            let bezel = 1.0 - sstep(0.024, 0.024 + aa, border);
            let tube = 1.0 - sstep(0.0052, 0.0052 + aa, (border - 0.038).abs());
            // Dark charcoal glass with a faint diagonal sheen and fine scanlines.
            let sheen = 0.82 + 0.34 * (1.0 - v) + 0.05 * (u * 3.0 + v * 1.7).sin();
            let scan = 0.87 + 0.13 * (v * TAU * 64.0).sin();
            let mut base = [0.014 * sheen, 0.018 * sheen, 0.027 * sheen];
            let mut glow = [0.0f32; 3];
            let mut h = 0.32f32;
            let mut rough = 0.20f32;
            let mut metal = 0.20f32;

            // Accumulate lit UI strokes as additive RGB.
            let mut ui = [0.0f32; 3];
            let mut ui_base = [0.0f32; 3];

            // --- Header bar ---
            let head = rect(u, v, 0.075, 0.335, 0.862, 0.884);
            ui_add(&mut ui, &mut ui_base, head, primary);
            let sub = rect(u, v, 0.075, 0.215, 0.838, 0.850);
            ui_add(&mut ui, &mut ui_base, sub * 0.62, secondary);
            // Status pips on the right of the header.
            for k in 0..5i32 {
                let cu = 0.755 + k as f32 * 0.034;
                let hp = hash_u32(k, 5, seed ^ 0x71c3);
                let on = if hp > 0.30 { 1.0 } else { 0.18 };
                let col = if hp > 0.62 { primary } else { secondary };
                let m = rect(u, v, cu - 0.0085, cu + 0.0085, 0.858, 0.884) * on;
                ui_add(&mut ui, &mut ui_base, m, col);
            }
            // Thin divider under the header.
            let div = rect(u, v, 0.075, 0.925, 0.8215, 0.8255);
            let div_c = mix3(primary, secondary, 0.35);
            ui_add(&mut ui, &mut ui_base, div * 0.45, div_c);

            // --- Left panel: horizontal data / code rows with sleek progress fills ---
            let n_rows = ((*glyphs + 3) / 2).clamp(3, 5) as i32;
            let top = 0.790f32;
            let pitch = 0.112f32;
            for r in 0..n_rows {
                let yc = top - r as f32 * pitch;
                let h1 = hash_u32(r, 11, seed ^ 0x1234);
                let h2 = hash_u32(r, 23, seed ^ 0x5678);
                let h3 = hash_u32(r, 37, seed ^ 0x9abc);
                // Dim track.
                let tr = rect(u, v, 0.075, 0.605, yc - 0.007, yc + 0.007);
                ui_add(&mut ui, &mut ui_base, tr * 0.20, [0.50, 0.58, 0.70]);
                // Filled progress segment.
                let fill_len = 0.115 + 0.415 * h1;
                let col = if h2 < 0.58 { primary } else { secondary };
                let seg = rect(u, v, 0.075, 0.075 + fill_len, yc - 0.018, yc + 0.018);
                ui_add(&mut ui, &mut ui_base, seg * (0.62 + 0.34 * h3), col);
                // Hot core line inside the filled segment.
                let core = rect(u, v, 0.075, 0.075 + fill_len, yc - 0.006, yc + 0.006);
                let hot = mix3(col, [1.0, 1.0, 1.0], 0.45);
                ui_add(&mut ui, &mut ui_base, core * 0.55, hot);
                // Bright end cap.
                let cap = rect(u, v, 0.071 + fill_len, 0.079 + fill_len, yc - 0.030, yc + 0.030);
                ui_add(&mut ui, &mut ui_base, cap * 0.9, hot);
                // Small square bullet at the row start.
                let bul = rect(u, v, 0.062, 0.070, yc - 0.010, yc + 0.010);
                ui_add(&mut ui, &mut ui_base, bul * 0.8, secondary);
            }
            // Ticker line along the bottom of the left panel.
            let tick_y = 0.150f32;
            let tr = rect(u, v, 0.075, 0.605, tick_y - 0.004, tick_y + 0.004);
            ui_add(&mut ui, &mut ui_base, tr * 0.22, [0.50, 0.58, 0.70]);
            for k in 0..4i32 {
                let hk = hash_u32(k, 61, seed ^ 0xbeef);
                let x0 = 0.085 + k as f32 * 0.128 + hk * 0.045;
                let x1 = x0 + 0.030 + 0.035 * hk;
                let col = if k % 2 == 0 { primary } else { secondary };
                let seg = rect(u, v, x0, x1, tick_y - 0.008, tick_y + 0.008);
                ui_add(&mut ui, &mut ui_base, seg * 0.72, col);
            }

            // --- Right panel: bar chart in a hairline box ---
            let bx0 = 0.640f32;
            let bx1 = 0.925f32;
            let by0 = 0.135f32;
            let by1 = 0.790f32;
            let frame_c = mix3(primary, secondary, 0.5);
            // Box outline (4 hairlines).
            let ol = rect(u, v, bx0, bx1, by1 - 0.004, by1) + rect(u, v, bx0, bx1, by0, by0 + 0.004)
                + rect(u, v, bx0, bx0 + 0.004, by0, by1) + rect(u, v, bx1 - 0.004, bx1, by0, by1);
            ui_add(&mut ui, &mut ui_base, ol * 0.42, frame_c);
            let nb = (*bars).clamp(3, 8) as i32;
            let span = bx1 - bx0 - 0.050;
            let colw = span / nb as f32;
            let base_y = by0 + 0.022;
            for b in 0..nb {
                let hb = hash_u32(b, 97, seed ^ 0x3141);
                let hb2 = hash_u32(b, 113, seed ^ 0x2718);
                // Slight stepped curve so the chart looks like a live signal.
                let hump = 0.22 * (((b as f32 / (nb - 1).max(1) as f32) * 2.6 + hb * 1.4 + seed as f32 * 0.01).sin() * 0.5 + 0.5);
                let bh = 0.075 + 0.42 * (0.62 * hb + hump).min(1.0);
                let cx = bx0 + 0.025 + (b as f32 + 0.5) * colw;
                let hw = colw * 0.26;
                let col = if hb2 < 0.55 { primary } else { secondary };
                let bar = rect(u, v, cx - hw, cx + hw, base_y, base_y + bh);
                ui_add(&mut ui, &mut ui_base, bar * (0.55 + 0.40 * hb2), col);
                // Bright top cap.
                let top_cap = rect(u, v, cx - hw, cx + hw, base_y + bh - 0.018, base_y + bh);
                ui_add(&mut ui, &mut ui_base, top_cap * 0.85, mix3(col, [1.0, 1.0, 1.0], 0.4));
                // Faint track behind each bar.
                let track = rect(u, v, cx - hw, cx + hw, base_y, by1 - 0.024);
                ui_add(&mut ui, &mut ui_base, track * 0.09, [0.50, 0.58, 0.70]);
            }

            // Compose the screen: scanlines modulate the glow, bezel/tube sit on top.
            let screen = sstep(0.049, 0.053, border);
            if bezel > 0.5 {
                if *frame_metal {
                    base = [0.085, 0.095, 0.115];
                    metal = 0.88;
                    rough = 0.30;
                    h = 0.86;
                } else {
                    base = [0.045, 0.050, 0.065];
                    metal = 0.45;
                    rough = 0.46;
                    h = 0.80;
                }
                glow = [0.0; 3];
            } else {
                let flick = 0.86 + 0.14 * (v * TAU * 3.0 + seed as f32 * 0.001).sin();
                let tube_v = tube * if border > 0.038 { 0.72 + 0.28 * flick } else { 0.92 };
                if screen > 0.002 {
                    // Faint emissive backlight wash + crisp UI strokes. The albedo carries the vivid
                    // neon strokes too (unlit signage and bloom read from the albedo texture).
                    let field = 0.040 + 0.030 * sheen;
                    let g = [
                        (ui[0] * 1.45 + primary[0] * field + secondary[0] * field * 0.35) * scan,
                        (ui[1] * 1.45 + primary[1] * field + secondary[1] * field * 0.35) * scan,
                        (ui[2] * 1.45 + primary[2] * field + secondary[2] * field * 0.35) * scan,
                    ];
                    base = [
                        (base[0] * screen + ui_base[0] * 0.42 + g[0] * 0.88).clamp(0.0, 1.0),
                        (base[1] * screen + ui_base[1] * 0.42 + g[1] * 0.88).clamp(0.0, 1.0),
                        (base[2] * screen + ui_base[2] * 0.42 + g[2] * 0.88).clamp(0.0, 1.0),
                    ];
                    glow = [
                        (g[0] * 1.10).clamp(0.0, 2.0),
                        (g[1] * 1.10).clamp(0.0, 2.0),
                        (g[2] * 1.10).clamp(0.0, 2.0),
                    ];
                    h = 0.32 + 0.08 * (1.0 - screen);
                }
                // Border tube: hot colored neon glass with a slightly whiter core line.
                let tube_g = tube_v * 1.35;
                let tc = [primary[0] * 0.95, primary[1] * 0.95, primary[2] * 0.95];
                base = mix3(base, tc, tube_v.min(1.0));
                let core = 1.0 - sstep(0.0012, 0.0034, (border - 0.038).abs());
                base = mix3(base, [1.0, 1.0, 1.0], core * 0.42);
                glow = [
                    glow[0] + primary[0] * tube_g,
                    glow[1] + primary[1] * tube_g,
                    glow[2] + primary[2] * tube_g,
                ];
                // Thin dark reveal line between bezel and tube.
                let reveal = 1.0 - sstep(0.005, 0.009, (border - 0.028).abs());
                base = mix3(base, [0.008, 0.010, 0.014], reveal * 0.8);
                glow = [glow[0] * (1.0 - reveal * 0.8), glow[1] * (1.0 - reveal * 0.8), glow[2] * (1.0 - reveal * 0.8)];
                h = h.max(0.42 * tube + 0.35 * screen);
                rough = rough * (1.0 - tube) + 0.10 * tube;
                metal *= 1.0 - 0.85 * tube;
            }
            let noise = (vnoise(u, v, 56, 56, seed ^ 0x11) - 0.5) * 0.022;
            Sample {
                albedo: [
                    (base[0] + noise).clamp(0.0, 1.0),
                    (base[1] + noise).clamp(0.0, 1.0),
                    (base[2] + noise).clamp(0.0, 1.0),
                ],
                height: h.clamp(0.0, 1.0),
                rough: rough.clamp(0.05, 1.0),
                metal: metal.clamp(0.0, 1.0),
                ao: (1.0 - 0.22 * bezel).clamp(0.0, 1.0),
                emissive: [
                    glow[0].clamp(0.0, 2.0),
                    glow[1].clamp(0.0, 2.0),
                    glow[2].clamp(0.0, 2.0),
                ],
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
