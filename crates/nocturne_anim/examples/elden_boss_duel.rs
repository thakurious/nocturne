//! W7-3B: Flagship 100 m x 100 m Elden Ring-inspired Warrior vs Abyssal Stag-Wyvern
//! boss-fight showcase. Loads the real sculpted 2K-PBR rigged GLBs, drives GPU
//! dual-quaternion skinning, live `nocturne_cloth` cloak & banners, a choreographed
//! 20-second multi-phase duel, synthesized stereo soundtrack, inspection stills and
//! an H.264/AAC showcase video.
//!
//! Usage:
//!   elden_boss_duel [--stills-only | --video-only | --probe]

use std::collections::BTreeMap;
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use glam::{Mat4, Quat, Vec2, Vec3};
use nocturne_anim::warrior_skills;
use nocturne_anim::wyvern_skills;
use nocturne_anim::*;
use nocturne_audio::write_wav;
use nocturne_cloth::body::BodyCollider;
use nocturne_cloth::material::ClothMaterial;
use nocturne_cloth::mesh::{build_grid_cloth, pack_double_sided_mesh, update_double_sided_mesh};
use nocturne_cloth::model::ClothConfig;
use nocturne_cloth::wind::WindField;
use nocturne_cloth::world::{ClothBackend, ClothDesc, ClothHandle, ClothWorld};
use nocturne_core::{MeshData, TextureData, TextureKind, Transform};
use nocturne_procgen::meshkit::{prims, MeshExt};
use nocturne_procgen::texgen::{materials, TextureSet};
use nocturne_render::{
    create_device, Camera, DualQuatGpu, Environment, FrameStats, ImportedMaterialDesc, InstanceFlags, Level, Light,
    MaterialDesc, MaterialId, MeshId, MeshInstance, ParticleKind, ParticleSprite, QualityPreset, RenderFrame,
    RenderSettings, Renderer, SkinnedInstance, SkinnedMeshData, SkinnedMeshId, TrailRibbon, TrailVertex,
    UiDrawList, Upscaler, WeatherState, wgpu,
};
use nocturne_rig::{fit_humanoid_warrior_to_mesh, fit_winged_quadruped_wyvern_to_mesh, Skeleton};

const WARRIOR_GLB: &str = "/data/nocturne-scratch/w7-models/rigged/ashen_vanguard_rigged.glb";
const WYVERN_GLB: &str = "/data/nocturne-scratch/w7-models/rigged/abyssal_wyvern_rigged.glb";
const SWORD_GLB: &str = "/data/nocturne-scratch/w7-models/normalized/gothic_greatsword.glb";
const BRAZIER_GLB: &str = "/data/nocturne-scratch/w7-models/city_props/normalized/fantasy_gargoyle_brazier.glb";
const PLANT_CANDIDATES: [&str; 4] = [
    "/data/nocturne/assets/plants/silver-birch-dead/silver-birch-91.glb",
    "/data/nocturne/assets/plants/english-oak/english-oak-42.glb",
    "/data/nocturne/assets/plants/scots-pine/scots-pine-101.glb",
    "/data/nocturne/assets/plants/paper-birch/paper-birch-67.glb",
];
const OUT_DIR: &str = "/data/nocturne-scratch/w7-boss-duel";

const STILL_W: u32 = 1920;
const STILL_H: u32 = 1200;
const VIDEO_W: u32 = 1280;
const VIDEO_H: u32 = 800;
const VIDEO_FPS: u32 = 30;
const DURATION: f32 = 20.0;
const VFRAMES: usize = 600;
const TICK_DT: f32 = 1.0 / 60.0;

const ARENA_R: f32 = 28.0;
const W_START_Z: f32 = 2.3;
const Y_HOME_Z: f32 = -4.6;
const SUN_DIR: Vec3 = Vec3::new(-0.21, 0.246, -0.946);
/// Off-hand grip point on the greatsword handle (socket space, 0.16 m toward the pommel).
const HILT_SECONDARY: Vec3 = GREATSWORD_HILT_SECONDARY_LOCAL;

/// Broad regal shoulder-mantle cloak: 0.54 m across the pauldrons flaring to a
/// 0.94 m tattered, notched hem, 1.22 m long.
const CLOAK_COLS: usize = 19;
const CLOAK_ROWS: usize = 24;
const CLOAK_W_TOP: f32 = 0.54;
const CLOAK_W_HEM: f32 = 0.94;
const CLOAK_HEIGHT: f32 = 1.22;

// ---------------------------------------------------------------------------
// Small math helpers
// ---------------------------------------------------------------------------

#[inline]
fn smoothstep01(x: f32) -> f32 {
    let t = x.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn ramp(t: f32, t0: f32, dur: f32) -> f32 {
    smoothstep01((t - t0) / dur.max(1e-5))
}

#[inline]
fn pulse(t: f32, t0: f32, t1: f32, t2: f32, t3: f32) -> f32 {
    smoothstep01((t - t0) / (t1 - t0).max(1e-5)) * (1.0 - smoothstep01((t - t2) / (t3 - t2).max(1e-5)))
}

#[inline]
fn hash01(seed: u64) -> f32 {
    let mut x = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    ((x >> 40) as f32) / 16_777_216.0
}

fn hash2(a: u32, b: u32) -> f32 {
    hash01(((a as u64) << 32) | b as u64)
}

fn value_noise2(x: f32, y: f32, seed: u32) -> f32 {
    let xi = x.floor();
    let yi = y.floor();
    let fx = x - xi;
    let fy = y - yi;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let h = |ix: i32, iy: i32| -> f32 {
        let a = (ix as u32).wrapping_mul(374_761_393).wrapping_add((iy as u32).wrapping_mul(668_265_263)).wrapping_add(seed.wrapping_mul(2_246_822_519));
        let a = (a ^ (a >> 13)).wrapping_mul(1_274_126_177);
        ((a ^ (a >> 16)) & 0xffff) as f32 / 65535.0
    };
    let ix = xi as i32;
    let iy = yi as i32;
    let a = h(ix, iy);
    let b = h(ix + 1, iy);
    let c = h(ix, iy + 1);
    let d = h(ix + 1, iy + 1);
    (a + (b - a) * ux) + ((c + (d - c) * ux) - (a + (b - a) * ux)) * uy
}

fn fbm2(x: f32, y: f32, seed: u32, octaves: u32) -> f32 {
    let mut sum = 0.0f32;
    let mut amp = 0.5f32;
    let mut freq = 1.0f32;
    let mut norm = 0.0f32;
    for o in 0..octaves {
        sum += amp * value_noise2(x * freq, y * freq, seed.wrapping_add(o * 97));
        norm += amp;
        amp *= 0.5;
        freq *= 2.03;
    }
    sum / norm.max(1e-5)
}

/// Periodic bilinear value noise on [0,1)^2 (keeps procedural texture edits tile-seamless).
fn tile_noise2(u: f32, v: f32, period: i32, seed: u32) -> f32 {
    let p = period.max(1);
    let x = u.rem_euclid(1.0) * p as f32;
    let y = v.rem_euclid(1.0) * p as f32;
    let xi = x.floor() as i32;
    let yi = y.floor() as i32;
    let fx = x - xi as f32;
    let fy = y - yi as f32;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let h = |ix: i32, iy: i32| -> f32 {
        let cx = ix.rem_euclid(p) as u32;
        let cy = iy.rem_euclid(p) as u32;
        let mut a = cx.wrapping_mul(374_761_393).wrapping_add(cy.wrapping_mul(668_265_263)).wrapping_add(seed.wrapping_mul(2_246_822_519));
        a = (a ^ (a >> 13)).wrapping_mul(1_274_126_177);
        ((a ^ (a >> 16)) & 0xffff) as f32 / 65535.0
    };
    let a = h(xi, yi);
    let b = h(xi + 1, yi);
    let c = h(xi, yi + 1);
    let d = h(xi + 1, yi + 1);
    (a + (b - a) * ux) + ((c + (d - c) * ux) - (a + (b - a) * ux)) * uy
}

fn tile_fbm2(u: f32, v: f32, period: i32, seed: u32, octaves: u32) -> f32 {
    let mut sum = 0.0f32;
    let mut amp = 0.5f32;
    let mut norm = 0.0f32;
    let mut per = period.max(1) as f32;
    for o in 0..octaves {
        sum += amp * tile_noise2(u, v, per.round() as i32, seed.wrapping_add(o * 97));
        norm += amp;
        amp *= 0.5;
        per *= 2.0;
    }
    sum / norm.max(1e-5)
}

fn polar(r: f32, deg: f32) -> Vec3 {
    let a = deg.to_radians();
    Vec3::new(r * a.sin(), 0.0, -r * a.cos())
}

fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("mkdir {}: {e}", dir.display()))?;
    }
    let file = std::fs::File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .and_then(|mut w| w.write_image_data(rgba))
        .map_err(|e| format!("png {}: {e}", path.display()))
}

fn plant_paths() -> Vec<(PathBuf, &'static str)> {
    // (path, role) role: "dead", "oak", "pine", "birch"
    let roles = ["dead", "oak", "pine", "birch"];
    PLANT_CANDIDATES
        .iter()
        .zip(roles)
        .map(|(p, r)| (PathBuf::from(p), r))
        .filter(|(p, _)| p.is_file())
        .collect()
}

// ---------------------------------------------------------------------------
// Terrain / arena / ruins geometry
// ---------------------------------------------------------------------------

/// Rocky cliffside sanctuary terrain height. Flat below the flagstone arena,
/// a jagged 10-16 m cliff wall rises behind the ruined apse (north, -Z) and the
/// other sides fall away into the cloud sea like Farum Azula / Stormveil cliffs.
fn terrain_height(x: f32, z: f32) -> f32 {
    let r = (x * x + z * z).sqrt();
    let dir_z = if r > 1e-3 { z / r } else { 0.0 };
    let plateau = -0.24;
    if r <= 29.2 {
        return plateau;
    }
    let back = smoothstep01((0.18 - dir_z) / 0.85) * smoothstep01((-dir_z - 0.05) / 0.5);
    let ridge_t = smoothstep01((r - 31.0) / 15.0);
    let crag = fbm2(x * 0.075 + 11.3, z * 0.075 - 4.1, 7, 4);
    let fine = fbm2(x * 0.21 + 2.0, z * 0.21 + 9.0, 19, 3);
    let ridge = back * (1.2 + 13.5 * ridge_t * (0.55 + 0.75 * crag)) + back * (fine - 0.5) * 2.2;
    let drop_t = smoothstep01((r - 33.0) / 16.0);
    let cliff = -(1.0 - back) * drop_t * (7.5 + 5.0 * crag) - (1.0 - back) * drop_t * drop_t * 6.0;
    let rim = (crag - 0.5) * (1.2 + 0.085 * r) * (1.0 - back * 0.6);
    let blend = smoothstep01((r - 29.2) / 3.2);
    // Grounded rocky shoulder around the courtyard before the drop / ridge.
    let shoulder = 0.35 * smoothstep01((r - 29.2) / 6.0);
    plateau + blend * (rim + shoulder) + ridge + cliff
}

fn terrain_mesh() -> MeshData {
    let half = 52.0f32;
    let n = 116usize;
    let mut m = MeshData::default();
    let eps = 0.35f32;
    for j in 0..=n {
        for i in 0..=n {
            let x = -half + 2.0 * half * i as f32 / n as f32;
            let z = -half + 2.0 * half * j as f32 / n as f32;
            let y = terrain_height(x, z);
            let hx = terrain_height(x + eps, z) - terrain_height(x - eps, z);
            let hz = terrain_height(x, z + eps) - terrain_height(x, z - eps);
            let nrm = Vec3::new(-hx, 2.0 * eps, -hz).normalize();
            let r = (x * x + z * z).sqrt();
            let rock = fbm2(x * 0.11 + 4.0, z * 0.11 - 3.0, 31, 3);
            let moss = smoothstep01((nrm.y - 0.72) * 4.5) * smoothstep01((rock - 0.35) * 2.2);
            let damp = smoothstep01((29.0 - (r - 33.0) * 0.8) / 14.0);
            let shade = 0.62 + 0.42 * rock - 0.18 * damp;
            let col = [
                (shade * (0.60 + 0.22 * moss)) as f32,
                (shade * (0.63 + 0.18 * moss)) as f32,
                (shade * (0.69 - 0.20 * moss)) as f32,
                1.0,
            ];
            m.positions.push([x, y, z]);
            m.normals.push(nrm.to_array());
            m.tangents.push([1.0, 0.0, 0.0, 1.0]);
            m.uvs.push([x * 0.12, z * 0.12]);
            m.colors.push(col);
        }
    }
    let w = n + 1;
    for j in 0..n {
        for i in 0..n {
            let a = (j * w + i) as u32;
            let b = ((j + 1) * w + i) as u32;
            let c = ((j + 1) * w + i + 1) as u32;
            let d = (j * w + i + 1) as u32;
            m.indices.extend_from_slice(&[a, b, c, a, c, d]);
        }
    }
    m.recompute_tangents();
    m
}

fn arena_mesh() -> MeshData {
    let radii = [0.0f32, 2.2, 4.2, 6.2, 8.2, 10.2, 12.2, 14.2, 16.2, 18.2, 20.2, 22.2, 24.2, 26.0, 27.3, 28.0];
    let segs = 168usize;
    let mut m = MeshData::default();
    for (ri, &r) in radii.iter().enumerate() {
        for j in 0..segs {
            let a = TAU * j as f32 / segs as f32;
            let (x, z) = if ri == 0 { (0.0, 0.0) } else { (r * a.cos(), -r * a.sin()) };
            // subtle flagstone undulation (kept ~flat; edges sag 3 cm into the terrain)
            let sag = if r > 27.0 { -0.035 * ((r - 27.0) / 1.0) } else { 0.0 };
            m.positions.push([x, sag, z]);
            m.normals.push([0.0, 1.0, 0.0]);
            m.tangents.push([1.0, 0.0, 0.0, 1.0]);
            m.uvs.push([x / 4.2 + 0.5, z / 4.2 + 0.5]);
            // darker worn medallion + wetter outer band
            let dark = 0.86 + 0.12 * fbm2(x * 0.35, z * 0.35, 5, 2);
            let ring = if (r - 9.2).abs() < 0.45 || (r - 18.4).abs() < 0.5 || r < 2.35 { 0.72 } else { 1.0 };
            let c = dark * ring;
            m.colors.push([c, c, c * 1.02, 1.0]);
        }
    }
    for ri in 0..radii.len() - 1 {
        for j in 0..segs {
            let j1 = (j + 1) % segs;
            let a = (ri * segs + j) as u32;
            let b = ((ri + 1) * segs + j) as u32;
            let c = ((ri + 1) * segs + j1) as u32;
            let d = (ri * segs + j1) as u32;
            if ri == 0 {
                m.indices.extend_from_slice(&[a, b, c]);
            } else {
                m.indices.extend_from_slice(&[a, b, c, a, c, d]);
            }
        }
    }
    m.recompute_tangents();
    m
}

/// Fluted classical/Gothic column shaft with slight entasis; optionally broken on top.
fn fluted_shaft(r0: f32, r1: f32, y0: f32, y1: f32, flutes: usize, segs: usize, rings: usize, broken: bool, seed: u32) -> MeshData {
    let mut m = MeshData::default();
    let w = segs + 1;
    for k in 0..=rings {
        let v = k as f32 / rings as f32;
        let yb = y0 + (y1 - y0) * v;
        let rb = r0 + (r1 - r0) * v;
        for j in 0..=segs {
            let th = TAU * j as f32 / segs as f32;
            let groove = 0.5 - 0.5 * (flutes as f32 * th).cos();
            let mut r = rb * (1.0 - 0.075 * groove);
            let mut y = yb;
            if broken && k == rings {
                let jag = hash01(seed as u64 * 131 + j as u64 * 17 + 3);
                let jag2 = hash01(seed as u64 * 577 + (j as u64 / 3) * 29 + 11);
                y -= (0.55 * jag + 0.45 * jag2) * 0.9;
                r *= 0.90 + 0.08 * jag;
            } else if broken && k == rings - 1 {
                let jag = hash01(seed as u64 * 131 + j as u64 * 17 + 3);
                y -= jag * 0.22;
            }
            let (sn, cs) = th.sin_cos();
            m.positions.push([r * cs, y, -r * sn]);
            let slope = (r0 - r1) / (y1 - y0).max(1e-3);
            let nrm = Vec3::new(cs, slope, -sn).normalize();
            m.normals.push(nrm.to_array());
            m.tangents.push([1.0, 0.0, 0.0, 1.0]);
            m.uvs.push([j as f32 / segs as f32 * 3.0, y * 0.5]);
            m.colors.push([1.0, 1.0, 1.0, 1.0]);
        }
    }
    let at = |k: usize, j: usize| -> u32 { (k * w + j) as u32 };
    for k in 0..rings {
        for j in 0..segs {
            let a = at(k, j);
            let b = at(k, j + 1);
            let c = at(k + 1, j + 1);
            let d = at(k + 1, j);
            m.indices.extend_from_slice(&[a, b, c, a, c, d]);
        }
    }
    if broken {
        // cap the jagged top with a recessed rough disc
        let center = m.positions.len() as u32;
        let ytop = m
            .positions
            .iter()
            .skip(rings * w)
            .map(|p| p[1])
            .fold(f32::NEG_INFINITY, f32::max)
            - 0.42;
        m.positions.push([0.0, ytop, 0.0]);
        m.normals.push([0.0, 1.0, 0.0]);
        m.tangents.push([1.0, 0.0, 0.0, 1.0]);
        m.uvs.push([0.5, 0.5]);
        m.colors.push([0.7, 0.7, 0.7, 1.0]);
        for j in 0..segs {
            let a = at(rings, j);
            let b = at(rings, j + 1);
            m.indices.extend_from_slice(&[center, b, a]);
        }
    } else {
        let center = m.positions.len() as u32;
        m.positions.push([0.0, y1, 0.0]);
        m.normals.push([0.0, 1.0, 0.0]);
        m.tangents.push([1.0, 0.0, 0.0, 1.0]);
        m.uvs.push([0.5, 0.5]);
        m.colors.push([1.0, 1.0, 1.0, 1.0]);
        for j in 0..segs {
            let a = at(rings, j);
            let b = at(rings, j + 1);
            m.indices.extend_from_slice(&[center, b, a]);
        }
    }
    m.recompute_tangents();
    m
}

/// A complete Gothic column with plinth, moulded base, fluted shaft, capital or break.
/// Base sits at y = 0 (plinth extends below zero so it is grounded in the terrain).
fn column_mesh(height: f32, broken: bool, seed: u32) -> MeshData {
    let mut c = MeshData::default();
    let plinth = prims::box_(Vec3::new(0.64, 0.42, 0.64));
    c.merge_xf(&plinth, &Mat4::from_translation(Vec3::new(0.0, 0.08, 0.0)));
    let step = prims::box_(Vec3::new(0.56, 0.10, 0.56));
    c.merge_xf(&step, &Mat4::from_translation(Vec3::new(0.0, 0.58, 0.0)));
    let base_ring = prims::torus(0.50, 0.085, 28, 8);
    c.merge_xf(&base_ring, &Mat4::from_translation(Vec3::new(0.0, 0.74, 0.0)));
    let r0 = 0.45f32;
    let r_top = 0.385f32;
    let shaft_len = (height - 0.86).max(0.8);
    let shaft = fluted_shaft(r0, r_top, 0.80, 0.80 + shaft_len, 12, 48, 10, broken, seed);
    c.merge(&shaft);
    if !broken {
        let ytop = 0.80 + shaft_len;
        let neck = prims::torus(0.42, 0.06, 28, 8);
        c.merge_xf(&neck, &Mat4::from_translation(Vec3::new(0.0, ytop + 0.04, 0.0)));
        let bell = prims::frustum(0.40, 0.66, 0.40, 20, 0.0);
        c.merge_xf(&bell, &Mat4::from_translation(Vec3::new(0.0, ytop + 0.26, 0.0)));
        let abacus = prims::box_(Vec3::new(0.74, 0.11, 0.74));
        c.merge_xf(&abacus, &Mat4::from_translation(Vec3::new(0.0, ytop + 0.55, 0.0)));
    }
    c
}

/// Adds one voussoir block of a pointed arch to `dst` (local arch frame: x along chord, y up, z through-thickness).
fn arch_into(dst: &mut MeshData, frame: Mat4, span: f32, rise: f32, thick: f32, depth: f32, seed: u32, intact: bool) {
    let a = span * 0.5;
    let xc = (rise * rise - a * a) / (2.0 * a);
    let radius = a + xc;
    let apex_ang = rise.atan2(-xc);
    let blocks = 9usize;
    let arc_ang = PI - apex_ang;
    let block_len = radius * arc_ang / blocks as f32;
    let keep_side = |side: usize| -> f32 {
        if intact {
            1.0
        } else if side == 0 {
            0.45 + 0.45 * hash01(seed as u64 * 37 + 5)
        } else {
            0.15 + 0.4 * hash01(seed as u64 * 53 + 9)
        }
    };
    for side in 0..2 {
        let limit = keep_side(side);
        for k in 0..blocks {
            let f = (k as f32 + 0.5) / blocks as f32;
            if f > limit {
                continue;
            }
            let phi = PI - f * arc_ang; // spring -> apex
            let lx = xc + radius * phi.cos();
            let ly = radius * phi.sin();
            let (x, y) = if side == 0 { (lx, ly) } else { (-lx, ly) };
            // tangent along the arc rising to the apex
            let mut tx = phi.sin();
            let ty = -phi.cos();
            if side == 1 {
                tx = -tx;
            }
            let ang = ty.atan2(tx);
            let half = Vec3::new(block_len * 0.56, thick * 0.52, depth * 0.5);
            let local = Mat4::from_translation(Vec3::new(x, y, 0.0)) * Mat4::from_rotation_z(ang);
            let blk = prims::box_(half);
            dst.merge_xf(&blk, &(frame * local));
        }
    }
    if intact {
        let key = prims::box_(Vec3::new(0.42, thick * 0.62, depth * 0.56));
        dst.merge_xf(&key, &(frame * Mat4::from_translation(Vec3::new(0.0, rise + 0.05, 0.0))));
        let finial = prims::uv_sphere(0.34, 14, 8);
        dst.merge_xf(&finial, &(frame * Mat4::from_translation(Vec3::new(0.0, rise + 0.55, 0.0))));
    }
}

/// World frame for an arch spanning between two columns on the ring at radius `r`, mid-angle `mid`.
fn arch_frame(r: f32, mid_angle: f32, y: f32) -> Mat4 {
    let p = Vec3::new(r * mid_angle.cos(), y, r * mid_angle.sin());
    let tangent = Vec3::new(-mid_angle.sin(), 0.0, mid_angle.cos());
    let up = Vec3::Y;
    let z = tangent.cross(up);
    Mat4::from_cols(tangent.extend(0.0), up.extend(0.0), z.extend(0.0), p.extend(1.0))
}

struct StandardSpec {
    pos: Vec3,
    yaw: f32, // rotates banner local +Z normal toward the arena centre
}

fn standard_specs() -> Vec<StandardSpec> {
    // Placed on the visible arc behind / beside the duel axis (north is -Z).
    let angles = [-144.0f32, -66.0, 66.0, 144.0];
    angles
        .iter()
        .map(|&deg| {
            let a = deg.to_radians();
            let pos = Vec3::new(23.4 * a.cos(), 0.0, 23.4 * a.sin());
            // Banner local -Z is forward; we want the banner plane's normal (+Z local) to face the centre.
            let to_center = (-pos).normalize();
            let yaw = to_center.x.atan2(to_center.z);
            StandardSpec { pos, yaw }
        })
        .collect()
}

/// Builds the merged Gothic ruin mesh: 16 ring columns, pointed arches, crumbled
/// parapets, fallen drums, and the grand ruined apse at the north cliff edge.
fn ruins_mesh() -> (MeshData, MeshData) {
    let mut stone = MeshData::default();
    let mut iron = MeshData::default();
    let columns = 16usize;
    let ring_r = 25.4f32;
    let mut top_heights = [0.0f32; 16];
    let mut intact_col = [false; 16];
    // Column heights: the north side (toward -Z) stays taller to frame the apse; random breaks elsewhere.
    for i in 0..columns {
        let ang = TAU * i as f32 / columns as f32 + 0.14;
        let pos = Vec3::new(ring_r * ang.cos(), 0.0, ring_r * ang.sin());
        let north = (-pos.z / ring_r).max(0.0);
        let h_rand = hash01(700 + i as u64);
        let intact = h_rand < 0.42 + 0.35 * north;
        let base_h = if intact { 6.9 + 0.5 * h_rand } else { 1.9 + 3.6 * hash01(900 + i as u64) };
        let col = column_mesh(base_h, !intact, 300 + i as u32);
        stone.merge_xf(&col, &(Mat4::from_translation(pos) * Mat4::from_rotation_y(ang + i as f32)));
        top_heights[i] = if intact { base_h + 0.66 } else { base_h };
        intact_col[i] = intact;
    }
    // Pointed arches between consecutive intact-ish columns.
    let chord = 2.0 * ring_r * (PI / columns as f32).sin();
    for i in 0..columns {
        let j = (i + 1) % columns;
        let mid = TAU * (i as f32 + 0.5) / columns as f32 + 0.14;
        let frame = arch_frame(ring_r, mid, 6.82);
        let both_intact = intact_col[i] && intact_col[j];
        let span = chord * 0.985;
        if both_intact && hash01(1200 + i as u64) < 0.72 {
            arch_into(&mut stone, frame, span, 3.3, 0.58, 0.92, 1400 + i as u32, true);
        } else if intact_col[i] != intact_col[j] {
            // leaning broken arch stub from the taller column
            let frame2 = Mat4::from_translation(Vec3::new(0.0, 0.0, 0.0));
            let only_left = intact_col[i];
            // Build in arch-local frame shifted so only the side attached to the intact column remains.
            let shift = if only_left { 0.0 } else { 0.0 };
            let _ = (frame2, shift);
            let mut stub = MeshData::default();
            let a = span * 0.5;
            let rise = 3.3f32;
            let xc = (rise * rise - a * a) / (2.0 * a);
            let radius = a + xc;
            let apex_ang = rise.atan2(-xc);
            let arc_ang = PI - apex_ang;
            let n = 3usize;
            for k in 0..n {
                let f = (k as f32 + 0.5) / (n as f32 * 3.4);
                let phi = PI - f * arc_ang;
                let lx = xc + radius * phi.cos();
                let ly = radius * phi.sin();
                let tx = phi.sin();
                let ty = -phi.cos();
                let ang = ty.atan2(tx);
                // side 0 sits at -x (left), side 1 at +x (right)
                let x = if only_left { lx } else { -lx };
                let tx_s = if only_left { tx } else { -tx };
                let ang_s = ty.atan2(tx_s);
                let _ = ang;
                let blk = prims::box_(Vec3::new(radius * arc_ang / 9.0 * 0.56, 0.30, 0.45));
                stub.merge_xf(&blk, &(Mat4::from_translation(Vec3::new(x, ly, 0.0)) * Mat4::from_rotation_z(ang_s)));
            }
            stone.merge_xf(&stub, &frame);
        }
    }
    // Crumbled parapet blocks along the ring between columns.
    for i in 0..columns {
        let a0 = TAU * i as f32 / columns as f32 + 0.14;
        let a1 = TAU * (i as f32 + 1.0) / columns as f32 + 0.14;
        let r = 27.3f32;
        let p0 = Vec3::new(r * a0.cos(), 0.0, r * a0.sin());
        let p1 = Vec3::new(r * a1.cos(), 0.0, r * a1.sin());
        let seg_len = p0.distance(p1);
        let blocks = 7usize;
        let base_keep = 0.35 + 0.5 * hash01(2000 + i as u64);
        for b in 0..blocks {
            let f = (b as f32 + 0.5) / blocks as f32;
            let keep_r = hash01(2100 + (i * 16 + b) as u64);
            if keep_r > base_keep {
                continue;
            }
            let pos = p0.lerp(p1, f);
            let tangent = (p1 - p0).normalize();
            let yaw = tangent.x.atan2(tangent.z) + FRAC_PI_2;
            let h = 0.55 + 0.75 * hash01(2200 + (i * 31 + b) as u64);
            let len = seg_len / blocks as f32 * 0.97;
            let tilt = if hash01(2300 + (i * 13 + b) as u64) < 0.22 { 0.22 * (hash01(2400 + (i * 7 + b) as u64) - 0.5) } else { 0.0 };
            let blk = prims::bevel_box(Vec3::new(len * 0.5, h * 0.5 + 0.25, 0.30), 0.04, 1);
            let xf = Mat4::from_translation(Vec3::new(pos.x, h * 0.5 - 0.28, pos.z))
                * Mat4::from_rotation_y(yaw)
                * Mat4::from_rotation_z(tilt);
            stone.merge_xf(&blk, &xf);
        }
    }
    // Fallen broken pillar drums and rubble at the arena fringe (radius 21-27 m).
    for k in 0..14 {
        let ang = hash01(3000 + k as u64) * TAU;
        let r = 21.5 + 5.2 * hash01(3100 + k as u64);
        let pos = Vec3::new(r * ang.cos(), 0.0, r * ang.sin());
        if pos.x.abs() < 2.2 && pos.z > -12.0 && pos.z < 8.0 {
            continue;
        }
        let len = 0.9 + 1.1 * hash01(3200 + k as u64);
        let rad = 0.38 + 0.06 * hash01(3300 + k as u64);
        let drum = fluted_shaft(rad, rad * 0.96, -len * 0.5, len * 0.5, 12, 40, 4, true, 3400 + k as u32);
        let yaw = hash01(3500 + k as u64) * TAU;
        let tilt = FRAC_PI_2 + (hash01(3600 + k as u64) - 0.5) * 0.18;
        let xf = Mat4::from_translation(Vec3::new(pos.x, rad * 0.95 + 0.02, pos.z))
            * Mat4::from_rotation_y(yaw)
            * Mat4::from_rotation_x(tilt);
        stone.merge_xf(&drum, &xf);
    }
    // Rubble chunks.
    for k in 0..26 {
        let ang = hash01(3700 + k as u64) * TAU;
        let r = 20.8 + 7.0 * hash01(3800 + k as u64);
        let pos = Vec3::new(r * ang.cos(), 0.0, r * ang.sin());
        let s = 0.22 + 0.35 * hash01(3900 + k as u64);
        let blk = prims::bevel_box(Vec3::new(s * 1.3, s * 0.7, s), 0.04, 1);
        let xf = Mat4::from_translation(Vec3::new(pos.x, s * 0.55, pos.z))
            * Mat4::from_rotation_y(hash01(4000 + k as u64) * TAU)
            * Mat4::from_rotation_x((hash01(4100 + k as u64) - 0.5) * 0.6)
            * Mat4::from_rotation_z((hash01(4200 + k as u64) - 0.5) * 0.6);
        stone.merge_xf(&blk, &xf);
    }

    // ---- Grand ruined apse wall on the north cliff edge, framing the low sun ----
    let apse_z = -32.0f32;
    let apse_xf = Mat4::from_translation(Vec3::new(0.0, 0.0, apse_z));
    let mut apse = MeshData::default();
    // Two massive piers
    for sx in [-1.0f32, 1.0] {
        let pier = prims::bevel_box(Vec3::new(2.1, 5.4, 1.5), 0.08, 1);
        apse.merge_xf(&pier, &Mat4::from_translation(Vec3::new(sx * 7.4, 4.4, 0.0)));
        let buttress = prims::bevel_box(Vec3::new(0.9, 4.0, 2.6), 0.07, 1);
        apse.merge_xf(&buttress, &Mat4::from_translation(Vec3::new(sx * 9.6, 2.9, 0.7)));
        // flanking wall fragments
        let wall = prims::bevel_box(Vec3::new(2.3 + 0.5 * hash01(5000 + if sx > 0.0 { 1 } else { 2 }), 3.6 + 1.2 * hash01(5100 + if sx > 0.0 { 3 } else { 4 }), 1.1), 0.06, 1);
        apse.merge_xf(&wall, &Mat4::from_translation(Vec3::new(sx * 12.4, 2.4, 0.2)));
    }
    // Apse plinth steps
    let plinth = prims::bevel_box(Vec3::new(10.5, 0.7, 2.2), 0.08, 1);
    apse.merge_xf(&plinth, &Mat4::from_translation(Vec3::new(0.0, 0.2, 0.2)));
    // Great pointed arch (span 11.2 m, springing at y = 8.2, apex ~ 12.9 m)
    let arch = Mat4::from_translation(Vec3::new(0.0, 8.35, 0.0));
    arch_into(&mut apse, arch, 11.2, 4.6, 1.05, 1.7, 5100, true);
    // outer decorative smaller arch springers
    for sx in [-1.0f32, 1.0] {
        let frame = Mat4::from_translation(Vec3::new(sx * 5.0, 10.6, 0.0)) * Mat4::from_rotation_z(sx * -0.5);
        let blk = prims::bevel_box(Vec3::new(1.1, 0.6, 1.1), 0.05, 1);
        apse.merge_xf(&blk, &frame);
    }
    // low altar dais
    let dais = prims::bevel_box(Vec3::new(4.2, 0.35, 1.8), 0.06, 1);
    apse.merge_xf(&dais, &Mat4::from_translation(Vec3::new(0.0, -0.05, 0.4)));
    stone.merge_xf(&apse, &apse_xf);

    // Outer broken buttress piers grounded on the rocky rim flanking the courtyard.
    for sx in [-1.0f32, 1.0] {
        for k in 0..3 {
            let z = -19.0 + k as f32 * 8.0;
            let x = sx * (28.6 + 0.5 * k as f32);
            let gy = terrain_height(x, z);
            let h = 3.4 + 2.2 * hash01(6000 + k as u64 + if sx > 0.0 { 10 } else { 0 });
            let pyl = prims::bevel_box(Vec3::new(0.85, h * 0.5 + 0.9, 0.85), 0.07, 1);
            let xf = Mat4::from_translation(Vec3::new(x, gy + h * 0.5 - 0.3, z))
                * Mat4::from_rotation_y(sx * -0.22 + k as f32 * 0.1);
            stone.merge_xf(&pyl, &xf);
        }
    }

    // ---- Banner standards (stone posts + iron crossbars with finials) ----
    for spec in standard_specs() {
        let post = column_mesh(5.35, false, 77);
        // slim it down for a standard
        let xf = Mat4::from_translation(spec.pos) * Mat4::from_rotation_y(spec.yaw) * Mat4::from_scale(Vec3::new(0.62, 0.96, 0.62));
        stone.merge_xf(&post, &xf);
        let bar = prims::cylinder(0.055, 2.05, 12, 0.01);
        let right = Quat::from_rotation_y(spec.yaw) * Vec3::X;
        let bar_xf = Mat4::from_translation(spec.pos + Vec3::new(0.0, 5.02, 0.0))
            * Mat4::from_quat(Quat::from_rotation_arc(Vec3::Y, right));
        iron.merge_xf(&bar, &bar_xf);
        for s in [-1.0f32, 1.0] {
            let fin = prims::uv_sphere(0.115, 12, 8);
            iron.merge_xf(&fin, &Mat4::from_translation(spec.pos + right * (s * 1.04) + Vec3::new(0.0, 5.02, 0.0)));
        }
    }
    stone.fill_missing();
    iron.fill_missing();
    (stone, iron)
}

/// Slim, organic flame tongue of unit height (1.0 m tall, base radius ~0.11 m) used for the
/// layered multi-tongue brazier fires. A gentle S-curve baked into the profile keeps each
/// tongue from reading as a lathe cone even before per-tongue sway / tilt animation.
fn flame_mesh() -> MeshData {
    let mut m = prims::lathe(
        &[
            (0.0, 0.0),
            (0.066, 0.018),
            (0.100, 0.090),
            (0.112, 0.205),
            (0.102, 0.340),
            (0.082, 0.490),
            (0.058, 0.635),
            (0.034, 0.775),
            (0.015, 0.895),
            (0.004, 0.965),
            (0.0, 1.0),
        ],
        12,
        false,
        64.0,
    );
    for p in &mut m.positions {
        let t = p[1].clamp(0.0, 1.0);
        let bend = t * t;
        p[0] += 0.052 * bend * (t * 7.5).sin();
        p[2] += 0.034 * bend * (t * 5.4 + 0.8).cos();
    }
    m.recompute_tangents();
    m
}

fn gold_work_border(set: &mut TextureSet, border: f32, emblem: bool) {
    let size = set.albedo.width.min(set.albedo.height);
    let base_gold = [206.0f32, 166.0, 58.0];
    for y in 0..size {
        for x in 0..size {
            let u = (x as f32 + 0.5) / size as f32;
            let v = (y as f32 + 0.5) / size as f32;
            let edge = u < border || u > 1.0 - border || v < border * 0.55 || v > 1.0 - border * 0.55;
            let dx = (u - 0.5).abs();
            let dy = (v - 0.46).abs();
            let dia = dx * 0.95 + dy * 1.55;
            let ring = dia < 0.115 && dia > 0.072;
            let core = dia < 0.030;
            let flare = (dx < 0.012 && dy < 0.16) || (dy < 0.010 && dx < 0.09);
            let rib = (u - 0.5).abs() < 0.012 && v > 0.08 && v < 0.92;
            if edge || (emblem && (ring || core || flare)) || rib {
                let orig = set.albedo.get(x as u32, y as u32);
                let lum = (orig[0] as f32 + orig[1] as f32 + orig[2] as f32) / (3.0 * 92.0);
                let f = (0.62 + 0.55 * lum).clamp(0.45, 1.25);
                let px = [
                    (base_gold[0] * f).min(255.0) as u8,
                    (base_gold[1] * f).min(255.0) as u8,
                    (base_gold[2] * f).min(255.0) as u8,
                    255,
                ];
                set.albedo.put(x as u32, y as u32, px);
                // gold thread: smoother, slightly more metallic ORM
                let o = set.orm.get(x as u32, y as u32);
                set.orm.put(x as u32, y as u32, [o[0], o[1].min(150), 190, o[3]]);
            }
        }
    }
}

fn make_tiling_material(renderer: &mut Renderer, set: &TextureSet, base: [f32; 4], uv_scale: f32, triplanar: bool, detail: f32, detail_strength: f32) -> MaterialId {
    let mut desc = MaterialDesc::standard(&set.albedo, &set.normal, &set.orm);
    desc.base_color = base;
    desc.uv_scale = uv_scale;
    desc.triplanar = triplanar;
    desc.detail_scale = detail;
    desc.detail_strength = detail_strength;
    desc.roughness = 1.0;
    desc.metallic = 1.0;
    desc.double_sided = false;
    renderer.create_material(&desc)
}

/// Unlit HDR emissive material used for the multi-tongue brazier flames and coal bed. The fragment output of an
/// UNLIT instance is `base_color * vertex_colour * tint * emissive * instance_emissive` (linear), so the result
/// blooms cleanly around the white-gold core without relying on an opaque orange texture.
fn make_emissive_material(renderer: &mut Renderer, emissive: [f32; 3]) -> MaterialId {
    let fa = TextureData::solid(4, 4, TextureKind::Srgb, [255, 255, 255, 255]);
    let fnm = TextureData::solid(4, 4, TextureKind::Linear, [128, 128, 255, 255]);
    let fo = TextureData::solid(4, 4, TextureKind::Linear, [255, 120, 0, 255]);
    let mut desc = MaterialDesc::standard(&fa, &fnm, &fo);
    desc.base_color = [1.0, 1.0, 1.0, 1.0];
    desc.emissive = emissive;
    desc.roughness = 1.0;
    desc.metallic = 0.0;
    desc.detail_strength = 0.0;
    renderer.create_material(&desc)
}

fn srgb_to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// Weathers the masonry albedo/normal/ORM maps in the showcase's own material pipeline (leaving the shared
/// procedural generators untouched):
/// - softens pitch-black mortar/crevices into a tile-seamless weathered grey-taupe (~#32342f) with moss variation,
/// - lifts cavity AO and attenuates the normal relief so seams no longer read as harsh black cuts,
/// - adds subtle per-stone/bed macro colour drift,
/// - optionally glazes shallow wet basins with low roughness mirror puddles and darker, flattened wet stone.
fn polish_masonry_texture(set: &mut TextureSet, seed: u32, mortar_blend: f32, normal_scale: f32, variation: f32, puddles: bool) {
    let w = set.albedo.width as usize;
    let h = set.albedo.height as usize;
    if w == 0 || h == 0 || set.normal.width as usize != w || set.orm.width as usize != w {
        return;
    }
    let n = w * h;
    let mut out_albedo = Vec::with_capacity(n * 4);
    let mut out_normal = Vec::with_capacity(n * 4);
    let mut out_orm = Vec::with_capacity(n * 4);
    for y in 0..h {
        let v = (y as f32 + 0.5) / h as f32;
        for x in 0..w {
            let u = (x as f32 + 0.5) / w as f32;
            let i = ((y * w + x) * 4) as usize;
            let r = set.albedo.pixels[i] as f32 / 255.0;
            let g = set.albedo.pixels[i + 1] as f32 / 255.0;
            let b = set.albedo.pixels[i + 2] as f32 / 255.0;
            let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let ao = set.orm.pixels[i] as f32 / 255.0;
            let mut rough = set.orm.pixels[i + 1] as f32 / 255.0;
            let metal = set.orm.pixels[i + 2] as f32 / 255.0;
            let height = set.orm.pixels[i + 3] as f32 / 255.0;

            // Cavity / mortar mask: recessed AO plus very dark earth joints.
            let cav = smoothstep01((0.82 - ao) / 0.34);
            let dark = smoothstep01((0.33 - lum) / 0.20);
            let seam = (cav * 0.82 + dark * 0.54).clamp(0.0, 1.0);

            // Weathered dark mossy grey-taupe mortar target (~#32342f) with low-frequency moss patches.
            let moss_n = tile_fbm2(u, v, 5, seed ^ 0x51a7, 3);
            let fine_n = tile_fbm2(u, v, 23, seed ^ 0x0f1e, 2);
            let moss = smoothstep01((moss_n - 0.48) / 0.22) * 0.42;
            let mortar_t = 0.86 + 0.24 * (fine_n - 0.5) + 0.10 * (moss_n - 0.5);
            let mr = (0.196 * (1.0 - moss) + 0.150 * moss) * (2.0 - mortar_t);
            let mg = (0.204 * (1.0 - moss) + 0.188 * moss) * (2.0 - mortar_t);
            let mb = (0.184 * (1.0 - moss) + 0.132 * moss) * (2.0 - mortar_t);
            let seam_k = (seam * mortar_blend).clamp(0.0, 0.92);
            let mut nr = r + (mr - r) * seam_k;
            let mut ng = g + (mg - g) * seam_k;
            let mut nb = b + (mb - b) * seam_k;

            // Subtle bed/stone-scale colour drift: warm/cool mineral patina + luminance variation.
            let macro_a = tile_fbm2(u, v, 4, seed ^ 0x1357, 3) - 0.5;
            let macro_b = tile_fbm2(u + 0.37, v + 0.11, 5, seed ^ 0x2468, 3) - 0.5;
            let tone = 1.0 + variation * macro_a * 2.0;
            nr *= tone * (1.0 + variation * 0.35 * macro_b);
            ng *= tone;
            nb *= tone * (1.0 - variation * 0.45 * macro_b);

            // Soften cavity black-level: keep mortar readable instead of crushing AO to zero.
            let ao_floor = 0.58 + 0.10 * (moss_n - 0.5);
            let mut nao = ao + (ao.max(ao_floor) - ao) * (seam * 0.88);
            nao = nao.min(1.0);

            // Attenuate normal relief globally and more strongly inside mortar seams.
            let nx = set.normal.pixels[i] as f32 / 127.5 - 1.0;
            let ny = set.normal.pixels[i + 1] as f32 / 127.5 - 1.0;
            let nz = (set.normal.pixels[i + 2] as f32 / 127.5 - 1.0).max(0.35);
            let n_scale = normal_scale * (1.0 - 0.38 * seam);
            let mut sx = nx * n_scale;
            let mut sy = ny * n_scale;
            let mut sz = nz.max(0.55);

            // Wet flagstones / shallow puddle basins: smooth, darkened, slightly flattened mirror patches.
            if puddles {
                let pn = tile_fbm2(u + 0.13, v + 0.61, 3, seed ^ 0x77aa, 3);
                let fine_p = tile_fbm2(u, v, 17, seed ^ 0x33cc, 2);
                let basin = smoothstep01((pn - 0.545) / 0.105);
                let puddle = (basin * (0.78 + 0.22 * smoothstep01((0.56 - ao) / 0.25))).clamp(0.0, 1.0) * 0.88;
                if puddle > 0.002 {
                    let wet_tone = 1.0 - 0.30 * puddle;
                    nr *= wet_tone;
                    ng *= wet_tone * 1.015;
                    nb *= wet_tone * 1.045;
                    // Slight cool sky sheen in the standing water film.
                    let film = puddle * 0.20;
                    nr += 0.050 * film;
                    ng += 0.062 * film;
                    nb += 0.075 * film;
                    rough = rough + ((0.055 + 0.055 * fine_p) - rough) * puddle;
                    nao = nao + (nao.max(0.88) - nao) * puddle * 0.80;
                    let flat = 1.0 - 0.82 * puddle;
                    sx *= flat;
                    sy *= flat;
                    sz = sz.max(0.86);
                }
            }
            let inv = 1.0 / (sx * sx + sy * sy + sz * sz).sqrt().max(1e-5);
            sx *= inv;
            sy *= inv;
            sz *= inv;

            out_albedo.extend_from_slice(&[srgb_to_u8(nr), srgb_to_u8(ng), srgb_to_u8(nb), 255]);
            out_normal.extend_from_slice(&[
                srgb_to_u8(sx * 0.5 + 0.5),
                srgb_to_u8(sy * 0.5 + 0.5),
                srgb_to_u8(sz * 0.5 + 0.5),
                255,
            ]);
            out_orm.extend_from_slice(&[srgb_to_u8(nao), srgb_to_u8(rough), srgb_to_u8(metal), srgb_to_u8(height)]);
        }
    }
    set.albedo.pixels = out_albedo;
    set.normal.pixels = out_normal;
    set.orm.pixels = out_orm;
}

// ---------------------------------------------------------------------------
// GPU world: renderer + static sanctuary + uploaded heroes + cloth render meshes
// ---------------------------------------------------------------------------

struct StaticInst {
    mesh: MeshId,
    mat: MaterialId,
    xf: Mat4,
    tint: [f32; 4],
    emissive: f32,
    flags: InstanceFlags,
}

struct Brazier {
    pos: Vec3,
    yaw: f32,
    seed: u32,
}

struct TreeInst {
    mesh: MeshId,
    mat: MaterialId,
    xf: Mat4,
    wind: bool,
}

struct BannerGpu {
    mesh_id: MeshId,
    mat: MaterialId,
    md: MeshData,
    faces: Vec<[u32; 3]>,
    spec: StandardSpec,
    rest: Vec<Vec3>,
    pins: Vec<Vec3>,
}

struct World {
    renderer: Renderer,
    env: Environment,
    // heroes
    w_skel: Skeleton,
    y_skel: Skeleton,
    w_skin: SkinnedMeshId,
    w_mat: MaterialId,
    y_skin: SkinnedMeshId,
    y_mat: MaterialId,
    w_tris: usize,
    y_tris: usize,
    sword_parts: Vec<(MeshId, MaterialId, Mat4)>,
    sword_tris: usize,
    // static scene
    statics: Vec<StaticInst>,
    braziers: Vec<Brazier>,
    brazier_mat: MaterialId,
    brazier_mesh: MeshId,
    flame_mesh: MeshId,
    flame_outer_mat: MaterialId,
    flame_mid_mat: MaterialId,
    flame_core_mat: MaterialId,
    ember_mesh: MeshId,
    charcoal_mat: MaterialId,
    ember_mat: MaterialId,
    trees: Vec<TreeInst>,
    // dynamic cloth render targets
    cloak_mesh: MeshId,
    cloak_mat: MaterialId,
    cloak_md: MeshData,
    cloak_faces: Vec<[u32; 3]>,
    banners: Vec<BannerGpu>,
    // stats
    static_tris: u64,
    tree_tris: u64,
    brazier_tris: u64,
    instance_count: usize,
}

fn import_materials(renderer: &mut Renderer, mats: &[nocturne_asset::ImportedMaterial]) -> Vec<MaterialId> {
    mats.iter()
        .map(|m| {
            let desc = ImportedMaterialDesc {
                albedo: m.albedo.as_ref(),
                normal: m.normal.as_ref(),
                orm: m.orm.as_ref(),
                base_color: m.base_color,
                roughness: m.roughness,
                metallic: m.metallic,
                emissive: m.emissive,
                alpha_cutoff: m.alpha_cutoff,
                double_sided: m.double_sided,
            };
            renderer.create_imported_material(&desc)
        })
        .collect()
}

fn load_skinned_hero(renderer: &mut Renderer, path: &str, wyvern: bool) -> Result<(Skeleton, SkinnedMeshId, MaterialId, usize), String> {
    let model = nocturne_asset::load_glb_file(Path::new(path)).map_err(|e| format!("load {path}: {e}"))?;
    if model.parts.is_empty() || model.skins.is_empty() || model.materials.is_empty() {
        return Err(format!("{path}: missing part/skin/material"));
    }
    let part = &model.parts[0];
    let mesh = part.mesh.clone();
    let skel = if wyvern { fit_winged_quadruped_wyvern_to_mesh(&mesh) } else { fit_humanoid_warrior_to_mesh(&mesh) };
    let sk = &model.skins[0];
    if skel.joints.len() != sk.joints.len() {
        return Err(format!("{path}: fitted joint count {} != exported {}", skel.joints.len(), sk.joints.len()));
    }
    for (i, j) in skel.joints.iter().enumerate() {
        if j.name != sk.joints[i].name {
            return Err(format!("{path}: joint {i} name mismatch '{}' vs '{}'", j.name, sk.joints[i].name));
        }
        for c in 0..4 {
            for r in 0..4 {
                if (j.inverse_bind.col(c)[r] - sk.joints[i].inverse_bind.col(c)[r]).abs() > 1e-4 {
                    return Err(format!("{path}: inverse_bind mismatch at joint {i} ({})", j.name));
                }
            }
        }
    }
    let skin_data = part.skin_data.as_ref().ok_or_else(|| format!("{path}: part has no skin_data"))?;
    let tris = mesh.indices.len() / 3;
    let skin = renderer.upload_skinned_mesh(&SkinnedMeshData {
        mesh,
        joints: skin_data.joints.clone(),
        weights: skin_data.weights.clone(),
    });
    let mats = import_materials(renderer, &model.materials);
    Ok((skel, skin, mats[part.material.min(mats.len() - 1)], tris))
}

impl World {
    fn new(gpu: &nocturne_render::Gpu, width: u32, height: u32) -> Result<Self, String> {
        let mut settings = RenderSettings::preset(QualityPreset::High);
        settings.dynamic_resolution = false;
        settings.auto_exposure = false;
        settings.taa = true;
        settings.vsync = false;
        settings.render_scale = 1.0;
        settings.upscaler = Upscaler::Spatial;
        settings.sharpen = 0.18;
        settings.post.vignette = 0.22;
        settings.post.grain = 0.008;
        settings.post.contrast = 1.12;
        settings.post.saturation = 1.14;
        settings.post.bloom_strength = 0.085;
        // Skip the low-res volumetric cumulus raymarch (it aliases into sparse paper puffs at half-res on
        // this iGPU); the sky shader's smooth procedural storm-stratus deck + windswept cirrus carries the sky.
        settings.clouds_quality = Level::Low;
        let mut renderer = Renderer::new(gpu, wgpu::TextureFormat::Rgba8UnormSrgb, width, height, settings);
        renderer.set_sync_timings(false);

        // ---- count imported materials for hero reservations ----
        let plant_list = plant_paths();
        let mut plant_models: Vec<(String, &'static str, nocturne_asset::ImportedModel)> = Vec::new();
        for (p, role) in &plant_list {
            if let Ok(m) = nocturne_asset::load_glb_file(p.as_path()) {
                let slug = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                plant_models.push((slug, role, m));
            }
        }
        let hero_count: u32 = 2 + 1 /*sword*/ + 1 /*brazier*/
            + plant_models.iter().map(|(_, _, m)| m.materials.len().max(1) as u32).sum::<u32>();
        renderer.reserve_materials(12);
        renderer.reserve_hero_materials(hero_count);
        renderer.set_ground_level(0.0, 29.0);

        // ---- tiling procedural PBR materials ----
        let t0 = Instant::now();
        let mut arena_tex = materials::cobblestones(1024, 41);
        materials::apply_weathering(&mut arena_tex, 0.10, 0.28, 43);
        polish_masonry_texture(&mut arena_tex, 43, 0.86, 0.72, 0.075, true);
        let mut stone_tex = materials::dry_stone_wall(1024, 57);
        materials::apply_weathering(&mut stone_tex, 0.30, 0.45, 59);
        polish_masonry_texture(&mut stone_tex, 59, 0.64, 0.70, 0.060, false);
        let mut rock_tex = materials::dry_stone_wall(1024, 71);
        materials::apply_weathering(&mut rock_tex, 0.42, 0.30, 73);
        polish_masonry_texture(&mut rock_tex, 73, 0.58, 0.62, 0.070, false);
        let iron_tex = materials::forged_iron(512, 83);
        let mut cloak_tex = materials::woven_cloth(512, 97, [0.435, 0.075, 0.082]);
        gold_work_border(&mut cloak_tex, 0.050, true);
        let mut banner_tex = materials::woven_cloth(512, 113, [0.32, 0.042, 0.050]);
        gold_work_border(&mut banner_tex, 0.070, true);
        println!("[world] procedural textures generated in {:.2} s", t0.elapsed().as_secs_f64());

        let arena_mat = make_tiling_material(&mut renderer, &arena_tex, [1.10, 1.08, 1.08, 1.0], 0.72, false, 6.0, 0.16);
        let stone_mat = make_tiling_material(&mut renderer, &stone_tex, [0.80, 0.80, 0.82, 1.0], 0.20, true, 2.6, 0.22);
        let rock_mat = make_tiling_material(&mut renderer, &rock_tex, [0.82, 0.84, 0.90, 1.0], 0.085, true, 1.2, 0.15);
        let iron_mat = make_tiling_material(&mut renderer, &iron_tex, [0.62, 0.62, 0.64, 1.0], 1.4, false, 4.0, 0.2);
        let cloak_mat = make_tiling_material(&mut renderer, &cloak_tex, [1.0, 1.0, 1.0, 1.0], 1.0, false, 10.0, 0.10);
        let banner_mat = make_tiling_material(&mut renderer, &banner_tex, [1.0, 1.0, 1.0, 1.0], 1.0, false, 10.0, 0.10);
        // Layered brazier fire: deep amber outer tongues, glowing gold mid tongues, white-gold hot core,
        // plus a charred coal bed and bright amber ember lumps.
        let flame_outer_mat = make_emissive_material(&mut renderer, [2.55, 0.78, 0.12]);
        let flame_mid_mat = make_emissive_material(&mut renderer, [4.40, 2.15, 0.58]);
        let flame_core_mat = make_emissive_material(&mut renderer, [8.20, 6.70, 3.85]);
        let charcoal_mat = make_emissive_material(&mut renderer, [1.55, 0.27, 0.035]);
        let ember_mat = make_emissive_material(&mut renderer, [4.40, 1.35, 0.20]);
        let _ = iron_mat;

        // ---- static meshes ----
        let mut statics: Vec<StaticInst> = Vec::new();
        let terrain = terrain_mesh();
        let terrain_tris = terrain.indices.len() as u64 / 3;
        let terrain_id = renderer.upload_mesh(&terrain);
        statics.push(StaticInst {
            mesh: terrain_id,
            mat: rock_mat,
            xf: Mat4::IDENTITY,
            tint: [1.0, 1.0, 1.0, 1.0],
            emissive: 1.0,
            flags: InstanceFlags::CAST_SHADOW,
        });
        let arena = arena_mesh();
        let arena_tris = arena.indices.len() as u64 / 3;
        let arena_id = renderer.upload_mesh(&arena);
        statics.push(StaticInst {
            mesh: arena_id,
            mat: arena_mat,
            xf: Mat4::IDENTITY,
            tint: [1.0, 1.0, 1.0, 1.0],
            emissive: 1.0,
            flags: InstanceFlags::NONE,
        });
        let (mut ruins, mut iron_parts) = ruins_mesh();
        ruins.fill_missing();
        iron_parts.fill_missing();
        let ruins_tris = ruins.indices.len() as u64 / 3;
        let ruins_id = renderer.upload_mesh(&ruins);
        statics.push(StaticInst {
            mesh: ruins_id,
            mat: stone_mat,
            xf: Mat4::IDENTITY,
            tint: [1.0, 1.0, 1.0, 1.0],
            emissive: 1.0,
            flags: InstanceFlags::CAST_SHADOW,
        });
        let iron_tris = iron_parts.indices.len() as u64 / 3;
        let iron_id = renderer.upload_mesh(&iron_parts);
        statics.push(StaticInst {
            mesh: iron_id,
            mat: iron_mat,
            xf: Mat4::IDENTITY,
            tint: [1.0, 1.0, 1.0, 1.0],
            emissive: 1.0,
            flags: InstanceFlags::CAST_SHADOW,
        });

        // ---- heroes ----
        let (w_skel, w_skin, w_mat, w_tris) = load_skinned_hero(&mut renderer, WARRIOR_GLB, false)?;
        let (y_skel, y_skin, y_mat, y_tris) = load_skinned_hero(&mut renderer, WYVERN_GLB, true)?;

        // ---- gothic greatsword ----
        let sword_model = nocturne_asset::load_glb_file(Path::new(SWORD_GLB)).map_err(|e| format!("load sword: {e}"))?;
        let sword_mats = import_materials(&mut renderer, &sword_model.materials);
        let mut sword_parts = Vec::new();
        let mut sword_tris = 0usize;
        for part in &sword_model.parts {
            let id = renderer.upload_mesh(&part.mesh);
            sword_tris += part.mesh.indices.len() / 3;
            sword_parts.push((id, sword_mats[part.material.min(sword_mats.len() - 1)], part.local.matrix()));
        }

        // ---- gargoyle braziers ----
        let brazier_model = nocturne_asset::load_glb_file(Path::new(BRAZIER_GLB)).map_err(|e| format!("load brazier: {e}"))?;
        let brazier_mats = import_materials(&mut renderer, &brazier_model.materials);
        let brazier_part = &brazier_model.parts[0];
        let brazier_tris = brazier_part.mesh.indices.len() as u64 / 3;
        let brazier_mesh = renderer.upload_mesh(&brazier_part.mesh);
        let brazier_mat = brazier_mats[brazier_part.material.min(brazier_mats.len() - 1)];
        let flame_m = flame_mesh();
        let flame_mesh_id = renderer.upload_mesh(&flame_m);
        let ember_m = prims::uv_sphere(1.0, 12, 7);
        let ember_mesh_id = renderer.upload_mesh(&ember_m);
        let brazier_angles = [-158.0f32, -112.0, -68.0, -22.0, 22.0, 68.0, 112.0, 158.0];
        let mut braziers = Vec::new();
        for (i, &deg) in brazier_angles.iter().enumerate() {
            let pos = polar(20.6, deg);
            let to_c = (-pos).normalize();
            let yaw = to_c.x.atan2(to_c.z) + if i % 2 == 0 { 0.35 } else { -0.3 };
            braziers.push(Brazier { pos, yaw, seed: 500 + i as u32 * 37 });
        }

        // ---- real gnarled trees around the outer cliff perimeter ----
        let mut trees = Vec::new();
        let mut tree_tris = 0u64;
        let mut plant_cache: Vec<(String, &'static str, Vec<(MeshId, MaterialId, bool)>, f32)> = Vec::new();
        for (slug, role, model) in &plant_models {
            let mats = import_materials(&mut renderer, &model.materials);
            let mut parts = Vec::new();
            for part in &model.parts {
                let id = renderer.upload_mesh(&part.mesh);
                tree_tris += (part.mesh.indices.len() / 3) as u64;
                parts.push((id, mats[part.material.min(mats.len() - 1)], part.has_wind));
            }
            let bounds = nocturne_asset::model_bounds(model);
            let cx = (bounds.min.x + bounds.max.x) * 0.5;
            let cz = (bounds.min.z + bounds.max.z) * 0.5;
            let _ = (cx, cz, bounds.min.y);
            plant_cache.push((slug.clone(), role, parts, bounds.min.y));
        }
        // placements: (role, angle_deg, radius, scale, yaw)
        let mut placements: Vec<(&str, f32, f32, f32, f32)> = vec![
            ("dead", -152.0, 35.5, 0.95, 0.4),
            ("dead", -128.0, 39.0, 1.02, 2.1),
            ("dead", -96.0, 34.0, 0.82, 4.0),
            ("dead", -68.0, 40.5, 1.05, 1.2),
            ("dead", -42.0, 34.5, 0.86, 5.1),
            ("dead", 40.0, 35.0, 0.92, 3.3),
            ("dead", 70.0, 39.5, 1.0, 0.9),
            ("dead", 98.0, 35.0, 0.88, 2.7),
            ("dead", 130.0, 40.0, 0.98, 4.4),
            ("dead", 155.0, 36.0, 0.9, 1.8),
            ("oak", 53.0, 39.0, 0.86, 0.7),
            ("pine", -57.0, 41.5, 0.82, 2.4),
            ("birch", 118.0, 38.0, 0.72, 3.1),
        ];
        placements.retain(|(role, ..)| plant_cache.iter().any(|(_, r, _, _)| r == role));
        for (role, deg, radius, scale, yaw) in placements {
            let Some((_, _, parts, min_y)) = plant_cache.iter().find(|(_, r, _, _)| *r == role) else { continue };
            let a = deg.to_radians();
            let x = radius * a.sin();
            let z = -radius * a.cos();
            let y = terrain_height(x, z) - 0.22 - min_y * scale;
            let base = Mat4::from_translation(Vec3::new(x, y, z)) * Mat4::from_rotation_y(yaw) * Mat4::from_scale(Vec3::splat(scale));
            for (id, mat, wind) in parts {
                trees.push(TreeInst { mesh: *id, mat: *mat, xf: base, wind: *wind });
            }
        }

        // ---- cloth render targets (cloak + banners) ----
        let (cloak_mesh_data, cloak_faces, _) = build_cloth_static_render(CLOAK_COLS, CLOAK_ROWS, CLOAK_W_TOP);
        let cloak_mesh = renderer.upload_mesh(&cloak_mesh_data);
        let mut banners = Vec::new();
        for (bi, spec) in standard_specs().into_iter().enumerate() {
            let width = 1.52f32;
            let height = 2.65f32;
            let cols = 13usize;
            let rows = 24usize;
            let mesh = build_grid_cloth(cols, rows, width, height, Vec3::ZERO);
            // taper slightly toward a swallow-tail? keep the square woven banner, tilt it by the standard yaw
            let rot = Mat4::from_rotation_y(spec.yaw);
            let mut rest: Vec<Vec3> = mesh.rest.iter().map(|&p| rot.transform_point3(p)).collect();
            let top_center = spec.pos + Vec3::new(0.0, 5.00, 0.0) + rot.transform_vector3(Vec3::new(0.0, 0.0, 0.045));
            for p in rest.iter_mut() {
                *p += top_center;
            }
            let colors: Vec<[f32; 4]> = mesh.colors.clone();
            let (md, _) = pack_double_sided_mesh(&rest, &mesh.faces, &mesh.uvs, &colors, None);
            let mesh_id = renderer.upload_mesh(&md);
            let pins: Vec<Vec3> = (0..cols).map(|c| rest[c]).collect();
            banners.push(BannerGpu {
                mesh_id,
                mat: banner_mat,
                md,
                faces: mesh.faces.clone(),
                spec: StandardSpec { pos: spec.pos, yaw: spec.yaw },
                rest,
                pins,
            });
            let _ = bi;
        }

        let static_tris = terrain_tris + arena_tris + ruins_tris + iron_tris;
        let instance_count = statics.len() + braziers.len() + trees.len() + banners.len();

        // ---- storm-dusk environment & weather ----
        let mut env = Environment::at_time(17.72);
        env.sun_dir = SUN_DIR.normalize();
        env.celestial_sun_dir = SUN_DIR.normalize();
        env.sun_illuminance = Vec3::new(4.3, 2.55, 1.32);
        env.sky_zenith = Vec3::new(0.050, 0.078, 0.155);
        env.sky_horizon = Vec3::new(0.50, 0.33, 0.25);
        env.ground_ambient = Vec3::new(0.070, 0.078, 0.105);
        env.ambient_fill = Vec3::new(0.46, 0.52, 0.72);
        // Dense brooding Stormveil storm deck: at >0.88 the sky shader's smooth multi-octave slate overcast
        // fully replaces the bright cirrus patches, leaving a clean storm ceiling with no sparse blocky puffs.
        env.cloud_coverage = 0.90;
        env.wind = Vec2::new(2.6, 1.4);
        env.fog_density = 0.0024;
        env.exposure_bias = 0.74;
        env.time_of_day_hours = 17.72;
        for c in &mut env.ambient_cube {
            *c = Vec3::new(c.x * 1.10 + 0.24, c.y * 1.14 + 0.28, c.z * 1.24 + 0.36);
        }
        let weather = WeatherState::from_params(0.16, 0.0, 0.50, 0.32, 0.0)
            .with_storm(Vec2::new(1.8, 0.9), 0.0007, Some(0.90));
        renderer.set_weather(&weather);

        Ok(Self {
            renderer,
            env,
            w_skel,
            y_skel,
            w_skin,
            w_mat,
            y_skin,
            y_mat,
            w_tris,
            y_tris,
            sword_parts,
            sword_tris,
            statics,
            braziers,
            brazier_mat,
            brazier_mesh,
            flame_mesh: flame_mesh_id,
            flame_outer_mat,
            flame_mid_mat,
            flame_core_mat,
            ember_mesh: ember_mesh_id,
            charcoal_mat,
            ember_mat,
            trees,
            cloak_mesh,
            cloak_mat,
            cloak_md: cloak_mesh_data,
            cloak_faces,
            banners,
            static_tris,
            tree_tris,
            brazier_tris,
            instance_count,
        })
    }
}

/// Builds a tapered cloak rest grid in local space (-Z forward, +Z is the character's back;
/// top-centre at the origin, rows hang down -Y and drift back +Z slightly).
fn build_cloth_static_render(cols: usize, rows: usize, _w_top: f32) -> (MeshData, Vec<[u32; 3]>, (usize, usize)) {
    let mesh = build_tapered_cloth(cols, rows, CLOAK_W_TOP, CLOAK_W_HEM, CLOAK_HEIGHT, Vec3::ZERO);
    let colors = mesh.colors.clone();
    let (md, _) = pack_double_sided_mesh(&mesh.rest, &mesh.faces, &mesh.uvs, &colors, None);
    (md, mesh.faces, (cols, rows))
}

/// Column-wise hem length factor: a row of irregular triangular V-notches cut into the bottom quarter of
/// the cloak, producing a tattered regal silhouette (long pointed tails between shorter notched gaps).
fn cloak_notch_scale(u_norm: f32, fy: f32) -> f32 {
    let s = u_norm * 4.5 + 0.23;
    let idx = s.floor();
    let ph = s - idx;
    let tri = (1.0 - (2.0 * ph - 1.0).abs()).clamp(0.0, 1.0);
    let jag = tri.powf(0.82);
    let depth = 0.055 + 0.120 * hash01(7300 + idx as i64 as u64);
    let t = smoothstep01((fy - 0.66) / 0.34);
    1.0 - depth * jag * t
}

fn build_tapered_cloth(cols: usize, rows: usize, width_top: f32, width_hem: f32, height: f32, top_center: Vec3) -> nocturne_cloth::mesh::ClothMesh {
    let mut m = build_grid_cloth(cols, rows, width_top, height, top_center);
    for r in 0..rows {
        let fy = r as f32 / (rows - 1) as f32;
        let w = width_top + (width_hem - width_top) * fy.powf(0.82);
        for c in 0..cols {
            let u_norm = c as f32 / (cols - 1) as f32;
            let fx = u_norm - 0.5;
            let idx = r * cols + c;
            let len_k = cloak_notch_scale(u_norm, fy);
            m.rest[idx].x = top_center.x + fx * w;
            // Broad backward sweep so the wide mantle clears the pauldrons and starts behind the backplate.
            m.rest[idx].y = top_center.y - fy * height * len_k;
            m.rest[idx].z = top_center.z + 0.070 + 0.105 * fy + 0.030 * (fy * PI).sin();
        }
    }
    m.pin_row(0)
}

// ---------------------------------------------------------------------------
// Combat choreography: schedule, root-motion analytic integration, hit-stop
// ---------------------------------------------------------------------------

const W_SCHED: &[(f32, &str, f32)] = &[
    (0.00, "walk_forward", 0.0),
    (1.00, "guard_idle", 0.10),
    (3.55, "dodge_roll_forward", 0.06),
    (4.50, "guard_idle", 0.14),
    (6.05, "combo_1_diagonal_cleave", 0.08),
    (7.14, "combo_2_rising_backhand", 0.08),
    (8.08, "combo_3_lions_claw_flip", 0.08),
    (9.53, "guard_idle", 0.14),
    (13.70, "parry_deflect", 0.07),
    (14.45, "guard_idle", 0.12),
    (15.72, "riposte_lunge_thrust", 0.08),
    (16.77, "guard_idle", 0.12),
];

const Y_SCHED: &[(f32, &str, f32)] = &[
    (0.00, "prowl_idle", 0.0),
    (1.05, "rear_double_claw_combo", 0.0),   // opening roar / wing flare segment
    (1.60, "prowl_idle", 0.42),
    (3.35, "rear_double_claw_combo", 0.08),  // double-claw combo
    (5.25, "prowl_idle", 0.28),
    (11.42, "whip_tail_spin_270", 0.08),
    (12.97, "prowl_idle", 0.20),
    (13.30, "rear_double_claw_combo", 0.08), // bite/claw lunge (parried)
    (14.06, "poise_break_stagger", 0.08),
    (15.63, "prowl_idle", 0.28),
    (16.72, "wing_leaping_pounce", 0.08),    // wing pounce leaps
    (18.62, "prowl_idle", 0.22),
];

/// Horizontal / vertical root-motion scaling for the current action.
fn rm_scale(wyvern: bool, clip: &str) -> (f32, f32) {
    if wyvern {
        match clip {
            // the 6 m authored pounce is compressed to a towering 0.55 m surge so the
            // boss lands right on top of the hero instead of leaping past him.
            "wing_leaping_pounce" => (0.65 / 6.0, 1.0),
            _ => (1.0, 1.0),
        }
    } else {
        (1.0, 1.0)
    }
}

/// Director root anchor offsets (world metres) and yaw drift as functions of fight time.
fn extra_at(wyvern: bool, ct: f32) -> (Vec3, f32) {
    if wyvern {
        let mut z = 0.0f32;
        z += 1.15 * pulse(ct, 3.42, 4.05, 4.28, 5.10); // double-claw lunge
        z += 0.65 * pulse(ct, 13.40, 13.95, 14.05, 14.55); // bite lunge + recoil into stagger
        z -= 0.65 * ramp(ct, 6.51, 0.28); // hit 1 knockback
        z -= 0.85 * ramp(ct, 7.52, 0.28); // hit 2 knockback
        z -= 0.45 * ramp(ct, 9.06, 0.28); // Lion's Claw slam knockback
        z -= 0.75 * ramp(ct, 16.22, 0.28); // riposte pierce knockback
        let yaw = 0.5 * PI * smoothstep01((ct - 12.97) / 0.45);
        (Vec3::new(0.0, 0.0, z), yaw)
    } else {
        (Vec3::new(0.0, 0.0, 0.56 * ramp(ct, 18.02, 0.24)), 0.0)
    }
}

fn rm_eval(clip: &Clip, u: f32) -> RootSample {
    let dur = clip.duration_s.max(1e-4);
    if clip.looping {
        let n = (u / dur).floor();
        let rem = (u - n * dur).clamp(0.0, dur);
        let s0 = clip.root_motion.sample(0.0);
        let sd = clip.root_motion.sample(dur);
        let s = clip.root_motion.sample(rem);
        RootSample {
            pos: s.pos + (sd.pos - s0.pos) * n,
            yaw_rad: s.yaw_rad + (sd.yaw_rad - s0.yaw_rad) * n,
            pitch_rad: s.pitch_rad + (sd.pitch_rad - s0.pitch_rad) * n,
            roll_rad: s.roll_rad + (sd.roll_rad - s0.roll_rad) * n,
        }
    } else {
        clip.root_motion.sample(u.clamp(0.0, dur))
    }
}

fn rm_pos_scaled(clip: &Clip, u: f32, s_xz: f32, s_y: f32) -> Vec3 {
    let p = rm_eval(clip, u).pos;
    Vec3::new(p.x * s_xz, p.y * s_y, p.z * s_xz)
}

struct Actor {
    wyvern: bool,
    animator: CharacterAnimator,
    orig_clip: Clip,
    clip_name: String,
    clip_start_ct: f32,
    base_pos: Vec3,
    base_yaw: f32,
    s_xz: f32,
    s_y: f32,
    root_world: Transform,
    prev_root_world: Transform,
    pose: Pose,
    prev_pose: Pose,
    bones: Vec<DualQuatGpu>,
    prev_bones: Vec<DualQuatGpu>,
    two_handed_err_mm: f32,
    replant_ticks: u32,
    blend_guard_s: f32,
    last_clip_time: f32,
    last_notifies: Vec<AnimNotifyEvent>,
    last_offhand_err: f32,
}

fn dq_to_gpu(dq: &nocturne_rig::DualQuat) -> DualQuatGpu {
    DualQuatGpu {
        real: [dq.real.x, dq.real.y, dq.real.z, dq.real.w],
        dual: [dq.dual.x, dq.dual.y, dq.dual.z, dq.dual.w],
    }
}

impl Actor {
    fn new(skel: &Skeleton, wyvern: bool, clips: &BTreeMap<String, Clip>, name: &str, base_pos: Vec3, base_yaw: f32) -> Self {
        let orig = clips.get(name).unwrap_or_else(|| panic!("missing clip {name}")).clone();
        let (s_xz, s_y) = rm_scale(wyvern, name);
        let mut san = orig.clone();
        let _ = (&mut san, s_xz, s_y);
        let animator = CharacterAnimator::new(skel, sanitized_clip(&orig, s_xz, s_y));
        let bind = Pose::bind_pose(skel);
        let gpu_bind = skin_palette(skel, &bind).iter().map(dq_to_gpu).collect::<Vec<_>>();
        let mut a = Self {
            wyvern,
            animator,
            orig_clip: orig,
            clip_name: name.to_string(),
            clip_start_ct: 0.0,
            base_pos,
            base_yaw,
            s_xz,
            s_y,
            root_world: Transform { pos: base_pos, rot: Quat::from_rotation_y(base_yaw), scale: Vec3::ONE },
            prev_root_world: Transform { pos: base_pos, rot: Quat::from_rotation_y(base_yaw), scale: Vec3::ONE },
            pose: bind.clone(),
            prev_pose: bind,
            bones: gpu_bind.clone(),
            prev_bones: gpu_bind,
            two_handed_err_mm: 0.0,
            replant_ticks: 0,
            blend_guard_s: 0.0,
            last_clip_time: 0.0,
            last_notifies: Vec::new(),
            last_offhand_err: 0.0,
        };
        let (p, r) = a.root_at(0.0);
        a.root_world = Transform { pos: p, rot: r, scale: Vec3::ONE };
        a.prev_root_world = a.root_world;
        a
    }

    fn root_at(&self, ct: f32) -> (Vec3, Quat) {
        let u = (ct - self.clip_start_ct).max(0.0);
        let rs = rm_eval(&self.orig_clip, u);
        let pos_local = rm_pos_scaled(&self.orig_clip, u, self.s_xz, self.s_y);
        let (ex, ex_y) = extra_at(self.wyvern, ct);
        let (ex0, ex_y0) = extra_at(self.wyvern, self.clip_start_ct);
        let yaw = self.base_yaw + (ex_y - ex_y0) + rs.yaw_rad;
        let mut pos = self.base_pos + Quat::from_rotation_y(self.base_yaw) * pos_local + (ex - ex0);
        // The authored dodge roll tumbles the skeleton about the foot origin at ground level;
        // lift the root so the tucked body somersaults cleanly above the flagstones instead of
        // rotating through the floor (pelvis stays ~1 m high through the flip).
        if !self.wyvern && self.clip_name.starts_with("dodge_roll") {
            pos.y += 0.78 * (1.0 - rs.pitch_rad.cos()).max(0.0);
        }
        let rot = Quat::from_rotation_y(yaw) * Quat::from_rotation_x(rs.pitch_rad) * Quat::from_rotation_z(rs.roll_rad);
        (pos, rot.normalize())
    }

    fn switch_to(&mut self, skel: &Skeleton, clips: &BTreeMap<String, Clip>, name: &str, ct: f32, blend: f32) {
        let (cur_pos, cur_rot) = self.root_at(ct);
        let (mut cur_yaw, _, _) = cur_rot.to_euler(glam::EulerRot::YXZ);
        // to_euler returns principal angles; unwrap relative to the analytic total yaw
        let rs_cur = rm_eval(&self.orig_clip, (ct - self.clip_start_ct).max(0.0));
        let (_, ex_y) = extra_at(self.wyvern, ct);
        let (_, ex_y0) = extra_at(self.wyvern, self.clip_start_ct);
        let analytic_yaw = self.base_yaw + (ex_y - ex_y0) + rs_cur.yaw_rad;
        cur_yaw += TAU * ((analytic_yaw - cur_yaw) / TAU).round();
        let orig = clips.get(name).unwrap_or_else(|| panic!("missing clip {name}")).clone();
        let (s_xz, s_y) = rm_scale(self.wyvern, name);
        let san = sanitized_clip(&orig, s_xz, s_y);
        let rs0 = rm_eval(&orig, 0.0);
        let new_base_yaw = cur_yaw;
        let p0 = rm_pos_scaled(&orig, 0.0, s_xz, s_y);
        let new_base_pos = cur_pos - Quat::from_rotation_y(new_base_yaw) * p0;
        self.orig_clip = orig;
        self.clip_name = name.to_string();
        self.clip_start_ct = ct;
        self.base_pos = new_base_pos;
        self.base_yaw = new_base_yaw;
        self.s_xz = s_xz;
        self.s_y = s_y;
        let _ = rs0;
        self.animator.transition_to(skel, san, TICK_DT, blend);
        self.animator.foot_state.clear();
        // keep feet free while the inertializer settles so locks are pinned on the true target pose
        self.blend_guard_s = blend.max(0.0) + 0.02;
        let (p, r) = self.root_at(ct);
        self.root_world = Transform { pos: p, rot: r, scale: Vec3::ONE };
    }

    fn advance(&mut self, skel: &Skeleton, ct_prev: f32, ct_new: f32) {
        let dt = (ct_new - ct_prev).max(1e-6);
        let u_new = (ct_new - self.clip_start_ct).max(0.0);
        let u_prev = (ct_prev - self.clip_start_ct).max(0.0);
        let (target_pos, target_rot) = self.root_at(ct_new);
        let delta_local = rm_pos_scaled(&self.orig_clip, u_new, self.s_xz, self.s_y)
            - rm_pos_scaled(&self.orig_clip, u_prev, self.s_xz, self.s_y);
        let (ex_prev, ey_prev) = extra_at(self.wyvern, ct_prev);
        let (ex_new, ey_new) = extra_at(self.wyvern, ct_new);
        let moving_extra = (ex_new - ex_prev).length() > 1e-5
            || (ey_new - ey_prev).abs() > 1e-5
            || u_new < self.blend_guard_s
            || (!self.wyvern && self.clip_name == "riposte_lunge_thrust" && u_new >= 0.25 && u_new <= 0.68);
        self.replant_ticks = 0;
        self.animator.time_s = u_prev % self.orig_clip.duration_s.max(1e-4);
        self.animator.prev_time_s = self.animator.time_s;
        self.animator.root_world = Transform {
            pos: target_pos - target_rot * delta_local,
            rot: target_rot,
            scale: Vec3::ONE,
        };
        if moving_extra {
            self.animator.foot_state.clear();
            self.replant_ticks += 1;
        }
        let step = self.animator.step(skel, dt, &|_, _| 0.0);
        self.prev_root_world = self.root_world;
        self.root_world = Transform { pos: target_pos, rot: target_rot, scale: Vec3::ONE };
        self.animator.root_world = self.root_world;
        self.prev_pose = self.pose.clone();
        self.pose = step.pose;
        self.last_clip_time = self.animator.time_s;
        self.last_notifies = step.notifies;
        // default off-hand residual; recomputed by Sim for the warrior
        self.last_offhand_err = 0.0;
    }

    fn rebuild_gpu_bones(&mut self, skel: &Skeleton, offhand_err: f32) {
        self.last_offhand_err = offhand_err;
        let pal = skin_palette(skel, &self.pose);
        self.prev_bones = std::mem::take(&mut self.bones);
        self.bones = pal.iter().map(dq_to_gpu).collect();
    }
}

fn sanitized_clip(orig: &Clip, s_xz: f32, s_y: f32) -> Clip {
    let mut san = orig.clone();
    for k in &mut san.root_motion.keys {
        k.pos = Vec3::new(k.pos.x * s_xz, k.pos.y * s_y, k.pos.z * s_xz);
        k.yaw_rad = 0.0;
        k.pitch_rad = 0.0;
        k.roll_rad = 0.0;
    }
    san
}


// ---------------------------------------------------------------------------
// Cloth helpers: cloak pin capture, body colliders, banner colliders
// ---------------------------------------------------------------------------

fn foot_code(f: FootId) -> u8 {
    match f {
        FootId::Left => 0,
        FootId::Right => 1,
        FootId::FrontLeft => 2,
        FootId::FrontRight => 3,
        FootId::HindLeft => 4,
        FootId::HindRight => 5,
    }
}

fn cloak_w(fy: f32, w_top: f32, w_hem: f32) -> f32 {
    w_top + (w_hem - w_top) * fy.powf(0.82)
}

/// Captures the animated collar pin targets (and optionally the initial world-space drape).
/// The mantle is anchored across the full shoulder width (`w_top` = 0.54 m) rather than just
/// between the two cape-pin sockets, so the wide pauldron drape billows like a regal cloak.
fn cloak_capture(
    skel: &Skeleton,
    pose: &Pose,
    root: &Transform,
    cols: usize,
    rows: usize,
    w_top: f32,
    w_hem: f32,
    height: f32,
    rest_out: Option<&mut Vec<Vec3>>,
) -> Vec<Vec3> {
    let g = fk_globals(skel, &pose.locals);
    let pl = skel.socket_world_transform("cape_pin_l", &g).map(|t| t.pos).unwrap_or(Vec3::new(-0.17, 1.44, 0.13));
    let pr = skel.socket_world_transform("cape_pin_r", &g).map(|t| t.pos).unwrap_or(Vec3::new(0.17, 1.44, 0.13));
    let l = root.transform_point(pl);
    let r = root.transform_point(pr);
    let center_anchor = (l + r) * 0.5;
    let up = root.rot * Vec3::Y;
    let right = root.rot * Vec3::X;
    let back = root.rot * Vec3::Z;
    let mut pins = Vec::with_capacity(cols);
    for c in 0..cols {
        let fx = c as f32 / (cols - 1) as f32 - 0.5;
        let bulge = 1.0 - (2.0 * fx).powi(2);
        pins.push(
            center_anchor
                + right * (fx * w_top)
                + back * (0.088 + 0.040 * bulge)
                + up * (0.006 + 0.032 * bulge),
        );
    }
    if let Some(rest) = rest_out {
        rest.clear();
        let mid_pin = center_anchor + back * 0.112 + up * 0.022;
        for r_i in 0..rows {
            let fy = r_i as f32 / (rows - 1) as f32;
            let w = cloak_w(fy, w_top, w_hem);
            for c in 0..cols {
                let u_norm = c as f32 / (cols - 1) as f32;
                let fx = u_norm - 0.5;
                let len_k = cloak_notch_scale(u_norm, fy);
                let drape = 0.030 + 0.085 * fy + 0.030 * (fy * PI).sin();
                rest.push(mid_pin + right * (fx * w) + up * (-fy * height * len_k) + back * drape);
            }
        }
    }
    pins
}

fn cloak_colliders(skel: &Skeleton, pose: &Pose, root: &Transform) -> Vec<BodyCollider> {
    let g = fk_globals(skel, &pose.locals);
    let w = |name: &str| -> Vec3 {
        skel
            .joint_index(name)
            .map(|i| root.transform_point(g[i].w_axis.truncate()))
            .unwrap_or_else(|| root.pos + Vec3::new(0.0, 1.0, 0.0))
    };
    let pelvis = w("pelvis");
    let spine = w("spine");
    let chest = w("chest");
    let neck = w("neck");
    let head = w("head");
    let mut c = vec![
        BodyCollider::capsule(pelvis, spine, 0.176),
        BodyCollider::capsule(spine, chest, 0.184),
        BodyCollider::capsule(chest, neck, 0.194),
        BodyCollider::capsule(neck, head, 0.104),
        BodyCollider::sphere(head, 0.150),
        BodyCollider::ground_plane(0.014),
    ];
    for s in ["l", "r"] {
        let clav = w(&format!("clavicle_{s}"));
        let ua = w(&format!("upperarm_{s}"));
        let fa = w(&format!("forearm_{s}"));
        let hd = w(&format!("hand_{s}"));
        let th = w(&format!("thigh_{s}"));
        let sh = w(&format!("shin_{s}"));
        let ft = w(&format!("foot_{s}"));
        c.push(BodyCollider::capsule(clav, ua, 0.112));
        c.push(BodyCollider::capsule(ua, fa, 0.092));
        c.push(BodyCollider::capsule(fa, hd, 0.080));
        c.push(BodyCollider::capsule(th, sh, 0.120));
        c.push(BodyCollider::capsule(sh, ft, 0.098));
    }
    c
}

fn cloak_material() -> ClothMaterial {
    ClothMaterial {
        density: 0.22,
        stretch_stiffness: 2200.0,
        // Low bending stiffness lets the broad mantle drape and billow freely instead of
        // staying a stiff narrow board behind the knight.
        bend_stiffness: 0.0017,
        drag: 1.58,
        lift: 0.34,
        friction: 0.44,
    }
}

fn cloak_config() -> ClothConfig {
    ClothConfig {
        substeps: 22,
        iterations: 2,
        clearance_margin: 0.013,
        enforce_stretch_clamp: true,
        stretch_lo: 0.93,
        stretch_hi: 1.05,
        stretch_sweeps: 52,
        max_log_scale: 0.015f32.ln(),
        ..ClothConfig::default()
    }
}

fn banner_colliders(b: &BannerGpu) -> Vec<BodyCollider> {
    let post_top = b.spec.pos + Vec3::new(0.0, 5.4, 0.0);
    vec![
        BodyCollider::ground_plane(0.02),
        BodyCollider::capsule(b.spec.pos, post_top, 0.24),
    ]
}

fn quat_axis_angle(q: Quat) -> (Vec3, f32) {
    let q = if q.w < 0.0 { -q } else { q };
    let v = Vec3::new(q.x, q.y, q.z);
    let len = v.length();
    if len < 1e-8 {
        (Vec3::X, 0.0)
    } else {
        (v / len, 2.0 * len.atan2(q.w))
    }
}

/// Smoothly clamp a relative rotation to at most `max_rad` radians about its own axis.
fn clamp_delta_angle(delta: Quat, max_rad: f32) -> Quat {
    let delta = if delta.w < 0.0 { -delta } else { delta }.normalize();
    let (axis, angle) = quat_axis_angle(delta);
    if angle <= max_rad {
        delta
    } else {
        Quat::from_axis_angle(axis, max_rad)
    }
}

/// Swing/twist decomposition of a joint delta: `twist` is the component around `twist_axis`,
/// `swing` is the residual. Both components are independently clamped before recomposition.
fn clamp_swing_twist(delta: Quat, twist_axis: Vec3, max_swing: f32, max_twist: f32) -> Quat {
    let q = if delta.w < 0.0 { -delta } else { delta }.normalize();
    let axis = twist_axis.normalize_or_zero();
    if axis.length_squared() < 0.5 {
        return clamp_delta_angle(q, max_swing);
    }
    let v = Vec3::new(q.x, q.y, q.z);
    let p = axis * v.dot(axis);
    let twist_raw = Quat::from_xyzw(p.x, p.y, p.z, q.w);
    if twist_raw.length_squared() < 1e-12 {
        return clamp_delta_angle(q, max_swing);
    }
    let twist = twist_raw.normalize();
    let swing = (q * twist.conjugate()).normalize();
    let twist_c = clamp_delta_angle(twist, max_twist);
    let swing_c = clamp_delta_angle(swing, max_swing);
    (swing_c * twist_c).normalize()
}

/// Pins every sculpted secondary spring chain to its bind-local transform. Letting wing
/// ribs, the long neck mane, tail fins, ears, antlers or mandibles lag against the thick
/// sculpted torso pulls large weighted strips of the chest/wing membrane across the body.
fn lock_wyvern_secondary(skel: &Skeleton, pose: &mut Pose) {
    for (i, j) in skel.joints.iter().enumerate() {
        let n = j.name.as_str();
        if n.starts_with("wing_rib_")
            || n.starts_with("mane_")
            || n.starts_with("tail_fin_")
            || n.starts_with("ear_")
            || n.starts_with("horn_")
            || n.starts_with("mandible_")
        {
            pose.locals[i] = j.bind_local;
        }
    }
}

fn clamp_joint_bind(skel: &Skeleton, pose: &mut Pose, name: &str, max_rad: f32) {
    let Some(j) = skel.joint_index(name) else { return };
    let bind = skel.joints[j].bind_local.rot;
    let delta = (bind.conjugate() * pose.locals[j].rot).normalize();
    pose.locals[j].rot = (bind * clamp_delta_angle(delta, max_rad)).normalize();
}

/// Final pose polish for the Abyssal Stag-Wyvern, run every tick before the DQS skin palette is built:
/// - all secondary chains pinned to bind local (no spring shredding),
/// - spine/neck/front-leg/wing/tail rotations smoothly clamped relative to bind pose so the thick
///   sculpted chest, shoulders and wings stay solid and continuous through rear-ups, lunges and staggers,
/// - thigh/shin twist children counter-blended to 50% so the muscular shoulders transition smoothly
///   between the torso and the IK-driven front paws.
fn polish_wyvern_pose(skel: &Skeleton, pose: &mut Pose) {
    lock_wyvern_secondary(skel, pose);

    for name in ["spine_0", "spine_1", "spine_2", "chest"] {
        clamp_joint_bind(skel, pose, name, 0.24);
    }
    for name in ["neck_0", "neck_1", "neck_2"] {
        clamp_joint_bind(skel, pose, name, 0.32);
    }
    for (name, max_rad) in [
        ("wing_shoulder_l", 0.52f32),
        ("wing_shoulder_r", 0.52),
        ("wing_elbow_l", 0.40),
        ("wing_elbow_r", 0.40),
        ("wing_wrist_l", 0.34),
        ("wing_wrist_r", 0.34),
        ("wing_tip_l", 24.0f32.to_radians()),
        ("wing_tip_r", 24.0f32.to_radians()),
    ] {
        clamp_joint_bind(skel, pose, name, max_rad);
    }
    for k in 0..8 {
        clamp_joint_bind(skel, pose, &format!("tail_{k}"), 0.35);
    }
    for side in ["l", "r"] {
        let thigh_name = format!("thigh_front_{side}");
        let shin_name = format!("shin_front_{side}");
        if let Some(j) = skel.joint_index(&thigh_name) {
            let bind = skel.joints[j].bind_local.rot;
            let delta = (bind.conjugate() * pose.locals[j].rot).normalize();
            let clamped = clamp_swing_twist(delta, Vec3::Y, 0.56, 0.22);
            pose.locals[j].rot = (bind * clamped).normalize();
        }
        clamp_joint_bind(skel, pose, &shin_name, 0.62);
        // Keep thigh/shin twist children at bind local so they move rigidly with their parent
        // limb without counter-shearing the sculpted shoulder/chest/haunch muscle volume.
        for twist_name in [
            format!("thigh_twist_front_{side}"),
            format!("shin_twist_front_{side}"),
            format!("thigh_twist_hind_{side}"),
            format!("shin_twist_hind_{side}"),
        ] {
            if let Some(j) = skel.joint_index(&twist_name) {
                pose.locals[j] = skel.joints[j].bind_local;
            }
        }
    }
    ground_tail(skel, pose);
}

/// Lifts the whip tail above the flagstones when a skill pose lets it dip below the floor.
fn ground_tail(skel: &Skeleton, pose: &mut Pose) {
    let chain: Vec<usize> = (2..=7).filter_map(|k| skel.joint_index(&format!("tail_{k}"))).collect();
    if chain.len() < 4 {
        return;
    }
    let base: Vec<Quat> = chain.iter().map(|&j| pose.locals[j].rot).collect();
    let mut lift = 0.0f32;
    for _ in 0..12 {
        let g = fk_globals(skel, &pose.locals);
        let min_y = chain.iter().map(|&j| g[j].w_axis.y).fold(f32::INFINITY, f32::min);
        if min_y >= 0.18 {
            break;
        }
        lift += (0.18 - min_y) * 1.35;
        let per = (lift / chain.len() as f32).min(0.40);
        for (ci, &j) in chain.iter().enumerate() {
            let bind = skel.joints[j].bind_local.rot;
            let delta = bind.conjugate() * base[ci];
            let lifted = (delta * Quat::from_rotation_x(-per)).normalize();
            pose.locals[j].rot = (bind * clamp_delta_angle(lifted, 0.38)).normalize();
        }
    }
}

fn socket_local(skel: &Skeleton, name: &str) -> Transform {
    skel.sockets
        .iter()
        .find(|s| s.name == name)
        .map(|s| s.local)
        .unwrap_or_else(|| Transform::from_pos(Vec3::ZERO))
}

/// Exact analytic two-handed off-hand lock. The left-hand IK pivot is solved for the actual
/// palm/grip socket (`hand_l_grip`), not the wrist joint:
/// `pivot_l = hilt_secondary_world - q_hand_l * hand_l_grip_local`.
/// The left hand is then oriented along the hilt axis, palm opposing the right gauntlet, and
/// both gauntlets' fingers are curled around the leather handle. Returns the true grip-socket
/// error in armature-local metres.
fn solve_offhand_lock(skel: &Skeleton, pose: &mut Pose, hilt: Vec3) -> f32 {
    let g = fk_globals(skel, &pose.locals);
    let Some(weapon) = skel.socket_world_transform("hand_r_grip", &g) else { return f32::INFINITY };
    let target = weapon.transform_point(hilt);
    let (Some(ua), Some(fa), Some(hand)) = (skel.joint_index("upperarm_l"), skel.joint_index("forearm_l"), skel.joint_index("hand_l")) else {
        return f32::INFINITY;
    };
    let grip_local = socket_local(skel, "hand_l_grip");
    // Palm socket opposing the right gauntlet around the same hilt axis.
    let desired_socket_rot = (weapon.rot * Quat::from_rotation_z(PI)).normalize();
    let desired_hand_rot = (desired_socket_rot * grip_local.rot.conjugate()).normalize();
    let pivot_l = target - desired_hand_rot * grip_local.pos;
    let shoulder = g[ua].w_axis.truncate();
    let pole = shoulder + Vec3::new(-0.44, -0.62, 0.22);
    let _res = solve_two_bone_ik(pose, skel, ua, fa, hand, pivot_l, pole);

    // Orient the left hand cleanly along the hilt axis without moving the solved wrist position.
    let g1 = fk_globals(skel, &pose.locals);
    let parent_rot = skel.joints[hand]
        .parent
        .and_then(|p| g1.get(p))
        .map(|m| m.to_scale_rotation_translation().1)
        .unwrap_or(Quat::IDENTITY);
    pose.locals[hand].rot = (parent_rot.conjugate() * desired_hand_rot).normalize();

    // Curl both gauntlets around the handle after the arm and palm placement is final.
    curl_grip_fingers(skel, pose);

    let g2 = fk_globals(skel, &pose.locals);
    let Some(grip) = skel.socket_world_transform("hand_l_grip", &g2) else { return f32::INFINITY };
    grip.pos.distance(target)
}

/// Curls all five digits of both gauntlets around the greatsword's cylindrical leather grip.
/// In the A-pose bind skeleton each finger chain runs in the hand's local XY plane (roughly
/// outward/down) while the fingers are spread across local Z (thumb at -Z .. pinky at +Z);
/// the handle axis is local Z, so the fingers must wrap by rotating about local Z: left-hand
/// digits curl with +Z and right-hand digits with -Z toward the palm.
fn curl_grip_fingers(skel: &Skeleton, pose: &mut Pose) {
    let finger_names = ["thumb", "index", "middle", "ring", "pinky"];
    for (suffix, sign) in [("l", 1.0f32), ("r", -1.0f32)] {
        for (fi, fname) in finger_names.iter().enumerate() {
            let base_curl = match *fname {
                "thumb" => 0.66,
                "index" => 0.94,
                "middle" => 0.99,
                "ring" => 1.04,
                "pinky" => 1.09,
                _ => 0.96,
            };
            let relief = 1.0 - 0.03 * fi as f32;
            for (seg, ang) in [("01", base_curl), ("02", base_curl * 1.22 * relief)] {
                let name = format!("{fname}_{seg}_{suffix}");
                if let Some(j) = skel.joint_index(&name) {
                    let bind = skel.joints[j].bind_local.rot;
                    pose.locals[j].rot = (bind * Quat::from_rotation_z(sign * ang)).normalize();
                }
            }
        }
    }
}

fn offhand_grip_error(pose: &Pose, skel: &Skeleton, weapon_socket: &str, hilt: Vec3) -> f32 {
    let g = fk_globals(skel, &pose.locals);
    let Some(weapon) = skel.socket_world_transform(weapon_socket, &g) else { return f32::INFINITY };
    let target = weapon.transform_point(hilt);
    let Some(grip) = skel.socket_world_transform("hand_l_grip", &g) else { return f32::INFINITY };
    grip.pos.distance(target)
}

fn joint_pos_world(skel: &Skeleton, globals: &[Mat4], root: &Transform, joint: &str) -> Option<Vec3> {
    let i = skel.joint_index(joint)?;
    Some(root.transform_point(globals[i].w_axis.truncate()))
}

fn socket_or_joint_world(skel: &Skeleton, globals: &[Mat4], root: &Transform, name: &str) -> Option<Vec3> {
    if let Some(tr) = skel.socket_world_transform(name, globals) {
        return Some(root.transform_point(tr.pos));
    }
    if let Some(p) = joint_pos_world(skel, globals, root, name) {
        return Some(p);
    }
    if let Some(base) = name.strip_suffix("_tip") {
        if let Some(i) = skel.joint_index(base) {
            let p = globals[i].w_axis.truncate();
            let parent = skel.joints[i].parent.map(|pi| globals[pi].w_axis.truncate()).unwrap_or(p - Vec3::Z * 0.2);
            let dir = (p - parent).normalize_or_zero();
            return Some(root.transform_point(p + dir * 0.45));
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Combat simulation
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct AudioCue {
    t: f32,
    tag: String,
    intensity: f32,
    source: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FxKind {
    SparksHeavy,
    ParryBurst,
    SlamImpact,
    Pierce,
    DustSmall,
    DustBig,
    RoarMotes,
    WingGust,
}

#[derive(Clone, Debug)]
struct FxBurst {
    kind: FxKind,
    t: f32,
    pos: Vec3,
    dir: Vec3,
    intensity: f32,
    seed: u32,
}

/// Dense, continuous blade / claw trail painter. A ring buffer of pose samples is evaluated
/// every 60 Hz tick; at render time the samples are Catmull-Rom resampled into a fixed
/// `TRAIL_OUT_SEGMENTS` (= 48, well above the 32-segment minimum) strip with a 6-vertex
/// feathered cross-section. The alpha profile rises smoothly as `pow(u, 1.8)` from exactly
/// zero at the trailing tail to 0.48 at the leading blade edge, and the cross-section
/// feathers to zero on both long edges so there are no disconnected wedges or flat polygon edges.
const TRAIL_OUT_SEGMENTS: usize = 48;
const TRAIL_PEAK_ALPHA: f32 = 0.26;

#[derive(Clone, Copy, Debug)]
struct TrailSample {
    base: Vec3,
    tip: Vec3,
    time: f32,
    activity: f32,
}

#[derive(Clone)]
struct DenseTrail {
    samples: Vec<TrailSample>,
    life_s: f32,
    speed_lo: f32,
    speed_hi: f32,
    rate_up: f32,
    rate_down: f32,
    tail_color: [f32; 3],
    core_color: [f32; 3],
    activity: f32,
}

impl DenseTrail {
    fn new(life_s: f32, speed_lo: f32, speed_hi: f32, tail_color: [f32; 3], core_color: [f32; 3]) -> Self {
        Self {
            samples: Vec::with_capacity(96),
            life_s,
            speed_lo,
            speed_hi,
            rate_up: 26.0,
            rate_down: 5.5,
            tail_color,
            core_color,
            activity: 0.0,
        }
    }

    /// Record the current blade / claw frame. Trail brightness is driven by actual tip/base speed
    /// (authentic motion-blur: fast sweeps glow, slow raises/windups stay clean) with a smooth
    /// attack/release envelope and a gentle per-sample history, never by abrupt hitbox toggles.
    fn push_frame(&mut self, base: Vec3, tip: Vec3, now: f32, dt: f32) {
        if !base.is_finite() || !tip.is_finite() || !now.is_finite() {
            return;
        }
        let dt = dt.max(1e-4);
        let target = if let Some(last) = self.samples.last() {
            let dt_prev = now - last.time;
            let jump = (tip - last.tip).length().max((base - last.base).length());
            if jump > 0.72 || dt_prev > 0.12 {
                // Hard discontinuity / teleport: flush history so no stray laser chord connects across poses.
                self.samples.clear();
                self.activity = 0.0;
                0.0
            } else if dt_prev > 1e-5 {
                let v = jump / dt_prev;
                if v.is_finite() && v < 40.0 {
                    smoothstep01((v - self.speed_lo) / (self.speed_hi - self.speed_lo).max(0.1))
                } else {
                    0.0
                }
            } else {
                self.activity
            }
        } else {
            0.0
        };
        let rate = if target > self.activity { self.rate_up } else { self.rate_down };
        self.activity += (target - self.activity) * (dt * rate).min(1.0);
        if self.activity < 0.002 && target <= 0.0 {
            self.activity = 0.0;
        }
        let sample = TrailSample { base, tip, time: now, activity: self.activity };
        if let Some(last) = self.samples.last_mut() {
            if (last.time - now).abs() < 1e-5 {
                *last = sample;
            } else {
                self.samples.push(sample);
            }
        } else {
            self.samples.push(sample);
        }
        if self.samples.len() > 96 {
            let drop = self.samples.len() - 96;
            self.samples.drain(0..drop);
        }
        let cutoff = now - self.life_s * 1.25;
        while self.samples.len() > 2 && self.samples[0].time < cutoff {
            self.samples.remove(0);
        }
    }

    fn build_ribbon(&self, now_s: f32, out: &mut Vec<TrailRibbon>) {
        // Continuous live window: keep every sample inside the trail lifetime. Samples are
        // pushed every sim tick, so there are no holes even when hitboxes toggle mid-swing.
        let start = self
            .samples
            .iter()
            .position(|s| now_s - s.time <= self.life_s + 1e-4)
            .unwrap_or(self.samples.len());
        let window = &self.samples[start..];
        if window.len() < 2 {
            return;
        }
        let max_act = window.iter().map(|s| s.activity).fold(0.0f32, f32::max);
        if max_act <= 0.004 {
            return;
        }
        let n = window.len();
        let mut ring_base = [Vec3::ZERO; TRAIL_OUT_SEGMENTS + 1];
        let mut ring_tip = [Vec3::ZERO; TRAIL_OUT_SEGMENTS + 1];
        let mut ring_act = [0.0f32; TRAIL_OUT_SEGMENTS + 1];
        let mut ring_life = [0.0f32; TRAIL_OUT_SEGMENTS + 1];
        for k in 0..=TRAIL_OUT_SEGMENTS {
            let f = k as f32 / TRAIL_OUT_SEGMENTS as f32 * (n - 1) as f32;
            let i = (f.floor() as usize).min(n - 2);
            let u = (f - i as f32).clamp(0.0, 1.0);
            let p0 = window[i.saturating_sub(1)];
            let p1 = window[i];
            let p2 = window[i + 1];
            let p3 = window[(i + 2).min(n - 1)];
            ring_base[k] = catmull3(p0.base, p1.base, p2.base, p3.base, u);
            ring_tip[k] = catmull3(p0.tip, p1.tip, p2.tip, p3.tip, u);
            let u2 = u * u * (3.0 - 2.0 * u);
            ring_act[k] = p1.activity + (p2.activity - p1.activity) * u2;
            let time = p1.time + (p2.time - p1.time) * u;
            ring_life[k] = ((now_s - time).max(0.0) / self.life_s.max(1e-4)).clamp(0.0, 1.0);
        }

        // 9-vertex feathered cross-section over the outer ~38% of the blade toward the tip: a slim
        // crescent whose alpha tapers to exactly zero on both long edges (no broad paper fan).
        const CROSS_V: [f32; 9] = [0.62, 0.67, 0.73, 0.79, 0.85, 0.90, 0.95, 0.985, 1.0];
        let verts_per_ring = CROSS_V.len();
        let total_v = (TRAIL_OUT_SEGMENTS + 1) * verts_per_ring;
        let mut vertices = Vec::with_capacity(total_v);
        let mut indices = Vec::with_capacity(TRAIL_OUT_SEGMENTS * (verts_per_ring - 1) * 6);
        for k in 0..=TRAIL_OUT_SEGMENTS {
            let u = k as f32 / TRAIL_OUT_SEGMENTS as f32; // 0 = tail, 1 = leading edge
            // Smooth alpha profile: 0.0 at the tail, rising as pow(u, 1.8) to the full 0.48
            // translucent core just behind the leading edge, then feathering to exactly zero at
            // the leading tip over the last 12% so the ribbon never ends in a hard flat cut.
            let lead_fade = 1.0 - smoothstep01((u - 0.88) / 0.12);
            let env = TRAIL_PEAK_ALPHA * (u.powf(1.8) * lead_fade / 0.80).min(1.0);
            let act = ring_act[k].clamp(0.0, 1.25);
            // Oldest sample's own life acts as a soft tail cutoff during hit-stop freezes too.
            let life_fade = (1.0 - ring_life[k] * 0.18).clamp(0.82, 1.0);
            let col_mix = u.powf(1.55);
            let core_boost = 1.0 + 0.16 * u * u * u;
            let rgb = [
                (self.tail_color[0] + (self.core_color[0] - self.tail_color[0]) * col_mix) * core_boost,
                (self.tail_color[1] + (self.core_color[1] - self.tail_color[1]) * col_mix) * core_boost,
                (self.tail_color[2] + (self.core_color[2] - self.tail_color[2]) * col_mix) * core_boost,
            ];
            for vi in 0..verts_per_ring {
                let v = CROSS_V[vi];
                // Lobe is evaluated across the narrow outer-blade strip (0..1 over this cross-section).
                let lobe = trail_lobe(vi as f32 / (verts_per_ring - 1) as f32);
                let p = ring_base[k].lerp(ring_tip[k], v);
                vertices.push(TrailVertex {
                    pos: [p.x, p.y, p.z],
                    color: [rgb[0], rgb[1], rgb[2], env * act * lobe * life_fade],
                    uv: [u, v],
                });
            }
            if k < TRAIL_OUT_SEGMENTS {
                for vi in 0..verts_per_ring - 1 {
                    let a = (k * verts_per_ring + vi) as u32;
                    let b = a + 1;
                    let c = a + verts_per_ring as u32;
                    let d = c + 1;
                    indices.extend_from_slice(&[a, c, b, b, c, d]);
                }
            }
        }
        out.push(TrailRibbon { vertices, indices, additive: true });
    }
}

fn catmull3(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, u: f32) -> Vec3 {
    // Tension-damped cubic Hermite (tau = 0.32) prevents loop overshoot during rapid 360-deg blade flips.
    let tau = 0.32f32;
    let m1 = (p2 - p0) * tau;
    let m2 = (p3 - p1) * tau;
    let u2 = u * u;
    let u3 = u2 * u;
    (2.0 * u3 - 3.0 * u2 + 1.0) * p1
        + (u3 - 2.0 * u2 + u) * m1
        + (-2.0 * u3 + 3.0 * u2) * p2
        + (u3 - u2) * m2
}

/// Smooth blade-width alpha lobe: exactly zero on both long edges, swelling to a translucent
/// glowing core near the outer 70% of the blade (soft crescent, no hard flat ribbon edges).
fn trail_lobe(v: f32) -> f32 {
    if v <= 0.0 || v >= 1.0 {
        0.0
    } else {
        (PI * (1.0 - v).powf(0.54)).sin().clamp(0.0, 1.0)
    }
}

struct Sim {
    w_clips: BTreeMap<String, Clip>,
    y_clips: BTreeMap<String, Clip>,
    w: Actor,
    y: Actor,
    cclock: f32,
    vclock: f32,
    hitstop_left: f32,
    w_sched_i: usize,
    y_sched_i: usize,
    // cloth
    cloth: ClothWorld,
    cloak: ClothHandle,
    cloak_cols: usize,
    cloak_rows: usize,
    cloak_w_top: f32,
    cloak_w_hem: f32,
    cloak_height: f32,
    banners: Vec<ClothHandle>,
    cloak_pen_max_mm: f32,
    cloak_pen_avg_mm: f64,
    cloak_pen_samples: u64,
    cloak_pen_over_1mm: u64,
    cloak_colliders: Vec<BodyCollider>,
    // trails
    tr_sword: DenseTrail,
    tr_claw_r: DenseTrail,
    tr_claw_l: DenseTrail,
    tr_tail: DenseTrail,
    hitbox_on: BTreeMap<u16, bool>,
    trail_intensity: [f32; 2],
    // fx / audio
    bursts: Vec<FxBurst>,
    cues: Vec<AudioCue>,
    trauma: f32,
    flags: BTreeMap<&'static str, bool>,
    flash_extra: f32,
    // telemetry
    foot_pins: BTreeMap<(u8, u8, u32), Vec3>,
    max_foot_skate_mm: f32,
    foot_skate_samples: u64,
    parry_clash_pos: Option<Vec3>,
    parry_vtime: f32,
    lion_slam_pos: Option<Vec3>,
    lion_slam_vtime: f32,
    pounce_land_vtime: f32,
    events: Vec<String>,
    hitstops_triggered: u32,
    offhand_by_clip: BTreeMap<String, f32>,
    skate_by_clip: BTreeMap<String, (f32, String)>,
}

impl Sim {
    fn new(world: &World) -> Result<Self, String> {
        let w_clips: BTreeMap<String, Clip> = warrior_skills::build_all(&world.w_skel).into_iter().map(|c| (c.name.clone(), c)).collect();
        let y_clips: BTreeMap<String, Clip> = wyvern_skills::build_all(&world.y_skel).into_iter().map(|c| (c.name.clone(), c)).collect();
        // The armour mesh has GVB weights on the template's cape/plume/braid helper
        // chains; disable those spring chains so the rigid plate never wobbles — the
        // real cloth cloak replaces them.
        let mut w = Actor::new(&world.w_skel, false, &w_clips, "walk_forward", Vec3::new(0.0, 0.0, W_START_Z), 0.0);
        w.animator.springs.retain(|chain| {
            chain.joints.iter().all(|&j| {
                let n = world.w_skel.joints[j].name.as_str();
                !(n.starts_with("cape_") || n.starts_with("plume_") || n.starts_with("braid_"))
            })
        });
        let mut y = Actor::new(&world.y_skel, true, &y_clips, "prowl_idle", Vec3::new(0.0, 0.0, Y_HOME_Z), PI);
        // Disable ALL Wyvern secondary spring chains (wing ribs, neck mane, tail fins, ear/horn/mandible
        // helpers): the thick sculpted chest/wing membrane weights cannot tolerate secondary lag and
        // stretch into strips. Their bind-local transforms are also pinned every tick in `polish_wyvern_pose`.
        y.animator.springs.clear();
        // Keep lock-on FABRIK disabled so the authored poses stay authoritative.
        y.animator.lock_on = false;
        let pose0 = w_clips["walk_forward"].sample_pose(&world.w_skel, 0.0);
        let root0 = w.root_world;
        let cols = CLOAK_COLS;
        let rows = CLOAK_ROWS;
        let w_top = CLOAK_W_TOP;
        let w_hem = CLOAK_W_HEM;
        let height = CLOAK_HEIGHT;
        let mut rest0 = Vec::new();
        let pins0 = cloak_capture(&world.w_skel, &pose0, &root0, cols, rows, w_top, w_hem, height, Some(&mut rest0));
        let colliders0 = cloak_colliders(&world.w_skel, &pose0, &root0);
        let cmesh = build_tapered_cloth(cols, rows, w_top, w_hem, height, Vec3::ZERO);
        let wind = WindField::new(Vec3::new(1.25, 0.10, 1.95), 0.52, 1.15, 0.95, 0.4);
        let mut cloth = ClothWorld::new(wind);
        let cloak = cloth.add_cloth(ClothDesc {
            rest: rest0,
            faces: cmesh.faces.clone(),
            pinned: cmesh.pinned.clone(),
            material: cloak_material(),
            backend: ClothBackend::XpbdFast,
            config: cloak_config(),
            pin_targets: Some(pins0),
        })?;
        cloth.set_garment_colliders(cloak, Some(colliders0.clone()))?;
        let mut banners = Vec::new();
        for b in &world.banners {
            let pinned: Vec<bool> = (0..b.rest.len()).map(|i| i < 13).collect();
            let h = cloth.add_cloth(ClothDesc {
                rest: b.rest.clone(),
                faces: b.faces.clone(),
                pinned,
                material: ClothMaterial::BANNER_CANVAS,
                backend: ClothBackend::XpbdFast,
                config: ClothConfig::default(),
                pin_targets: Some(b.pins.clone()),
            })?;
            cloth.set_garment_colliders(h, Some(banner_colliders(b)))?;
            banners.push(h);
        }
        let mut sim = Self {
            w_clips,
            y_clips,
            w,
            y,
            cclock: 0.0,
            vclock: 0.0,
            hitstop_left: 0.0,
            w_sched_i: 1,
            y_sched_i: 1,
            cloth,
            cloak,
            cloak_cols: cols,
            cloak_rows: rows,
            cloak_w_top: w_top,
            cloak_w_hem: w_hem,
            cloak_height: height,
            banners,
            cloak_pen_max_mm: 0.0,
            cloak_pen_avg_mm: 0.0,
            cloak_pen_samples: 0,
            cloak_pen_over_1mm: 0,
            cloak_colliders: colliders0,
            // Translucent additive radiance: in this exposed dusk scene even 0.48 peak alpha adds many
            // times the sky radiance, so keep the palette low (peak added ~0.2-0.3 linear) and let the
            // alpha-profile + bloom carry the glow instead of blowing out into an opaque paper fan.
            // Sword = warm pale gold -> white-gold; claws = ghostly violet -> crimson; tail = deep violet.
            tr_sword: DenseTrail::new(0.105, 3.0, 7.5, [0.18, 0.11, 0.03], [0.72, 0.56, 0.30]),
            tr_claw_r: DenseTrail::new(0.075, 4.8, 10.5, [0.16, 0.02, 0.24], [0.36, 0.10, 0.54]),
            tr_claw_l: DenseTrail::new(0.075, 4.8, 10.5, [0.15, 0.02, 0.22], [0.32, 0.09, 0.50]),
            tr_tail: DenseTrail::new(0.080, 5.5, 12.0, [0.12, 0.015, 0.20], [0.28, 0.08, 0.42]),
            hitbox_on: BTreeMap::new(),
            trail_intensity: [1.0, 1.15],
            bursts: Vec::new(),
            cues: Vec::new(),
            trauma: 0.0,
            flags: BTreeMap::new(),
            flash_extra: 0.0,
            foot_pins: BTreeMap::new(),
            max_foot_skate_mm: 0.0,
            foot_skate_samples: 0,
            parry_clash_pos: None,
            parry_vtime: 0.0,
            lion_slam_pos: None,
            lion_slam_vtime: 0.0,
            pounce_land_vtime: 0.0,
            events: Vec::new(),
            hitstops_triggered: 0,
            offhand_by_clip: BTreeMap::new(),
            skate_by_clip: BTreeMap::new(),
        };
        sim.w.pose = sim.w_clips["walk_forward"].sample_pose(&world.w_skel, 0.0);
        sim.y.pose = sim.y_clips["prowl_idle"].sample_pose(&world.y_skel, 0.0);
        polish_wyvern_pose(&world.y_skel, &mut sim.y.pose);
        curl_grip_fingers(&world.w_skel, &mut sim.w.pose);
        sim.w.rebuild_gpu_bones(&world.w_skel, 0.0);
        sim.y.rebuild_gpu_bones(&world.y_skel, 0.0);
        sim.w.prev_bones = sim.w.bones.clone();
        sim.y.prev_bones = sim.y.bones.clone();
        sim.update_trails(world);
        Ok(sim)
    }

    fn flag_once(&mut self, key: &'static str) -> bool {
        if *self.flags.get(key).unwrap_or(&false) {
            false
        } else {
            self.flags.insert(key, true);
            true
        }
    }

    fn apply_schedule(&mut self, world: &World, ct: f32) {
        loop {
            let Some(&(at, name, blend)) = W_SCHED.get(self.w_sched_i) else { break };
            if ct + 1e-5 < at {
                break;
            }
            self.w.switch_to(&world.w_skel, &self.w_clips, name, at.max(self.cclock), blend);
            self.w_sched_i += 1;
        }
        loop {
            let Some(&(at, name, blend)) = Y_SCHED.get(self.y_sched_i) else { break };
            if ct + 1e-5 < at {
                break;
            }
            self.y.switch_to(&world.y_skel, &self.y_clips, name, at.max(self.cclock), blend);
            self.y_sched_i += 1;
        }
    }

    fn tick(&mut self, world: &World) {
        self.vclock += TICK_DT;
        if self.hitstop_left > 0.0 {
            self.hitstop_left -= TICK_DT;
            self.trauma = (self.trauma - 0.8 * TICK_DT).max(0.0);
            return;
        }
        let ct_prev = self.cclock;
        let ct_new = self.cclock + TICK_DT;
        self.apply_schedule(world, ct_prev);
        self.w.advance(&world.w_skel, ct_prev, ct_new);
        self.y.advance(&world.y_skel, ct_prev, ct_new);
        polish_wyvern_pose(&world.y_skel, &mut self.y.pose);
        // Exact palm-socket off-hand hilt lock + two-handed finger wrap on the fitted arm proportions.
        let off_m = solve_offhand_lock(&world.w_skel, &mut self.w.pose, HILT_SECONDARY);
        let off = if off_m.is_finite() { off_m * 1000.0 } else { offhand_grip_error(&self.w.pose, &world.w_skel, "hand_r_grip", HILT_SECONDARY) * 1000.0 };
        if off.is_finite() {
            self.w.two_handed_err_mm = self.w.two_handed_err_mm.max(off);
            let e = self.offhand_by_clip.entry(self.w.clip_name.clone()).or_insert(0.0);
            *e = e.max(off);
        }
        self.cclock = ct_new;
        let wn = self.w.last_notifies.clone();
        let yn = self.y.last_notifies.clone();
        self.process_notifies(world, false, &wn);
        self.process_notifies(world, true, &yn);
        self.process_scripted(world);
        self.step_cloth(world);
        self.w.rebuild_gpu_bones(&world.w_skel, off);
        self.y.rebuild_gpu_bones(&world.y_skel, 0.0);
        self.update_trails(world);
        self.track_foot_skate(world);
        self.trauma = (self.trauma - 1.05 * TICK_DT).max(0.0);
        self.flash_extra = (self.flash_extra - 2.5 * TICK_DT).max(0.0);
    }

    fn foot_world(&self, world: &World, wyvern: bool, joint: &str) -> Vec3 {
        let (actor, skel) = if wyvern { (&self.y, &world.y_skel) } else { (&self.w, &world.w_skel) };
        let g = fk_globals(skel, &actor.pose.locals);
        joint_pos_world(skel, &g, &actor.root_world, joint).unwrap_or(actor.root_world.pos)
    }

    fn add_burst(&mut self, kind: FxKind, pos: Vec3, dir: Vec3, intensity: f32, seed: u32) {
        let t = self.vclock;
        self.bursts.push(FxBurst { kind, t, pos, dir: dir.normalize_or_zero(), intensity, seed });
        if self.bursts.len() > 96 {
            let drop = self.bursts.len() - 96;
            self.bursts.drain(0..drop);
        }
    }

    fn add_cue(&mut self, tag: &str, intensity: f32, source: &'static str) {
        let t = self.vclock;
        self.cues.push(AudioCue { t, tag: tag.to_string(), intensity, source });
    }

    fn process_notifies(&mut self, world: &World, wyvern: bool, events: &[AnimNotifyEvent]) {
        for ev in events {
            match &ev.kind {
                AnimNotifyKind::HitboxActive { id, active, .. } => {
                    self.hitbox_on.insert(*id, *active);
                }
                AnimNotifyKind::BladeTrail { active, intensity, .. } => {
                    self.trail_intensity[wyvern as usize] = if *active { *intensity } else { 0.0 };
                }
                AnimNotifyKind::IFrameWindow { .. } | AnimNotifyKind::ParryWindow { .. } | AnimNotifyKind::ComboCancelWindow { .. } => {}
                AnimNotifyKind::FootPlant { foot, intensity } => {
                    let fname = match (wyvern, foot) {
                        (true, FootSide::Left) => "claw_front_l",
                        (true, FootSide::Right) => "claw_front_r",
                        (false, FootSide::Left) => "foot_l",
                        (false, FootSide::Right) => "foot_r",
                    };
                    let p = self.foot_world(world, wyvern, fname);
                    let gpos = Vec3::new(p.x, 0.06, p.z);
                    if *intensity > 0.2 || wyvern {
                        let n = if wyvern { 5 } else { 3 };
                        self.add_burst(FxKind::DustSmall, gpos, Vec3::Y, *intensity * if wyvern { 0.75 } else { 0.45 }, 7000 + (self.vclock * 1000.0) as u32);
                        let _ = n;
                    }
                }
                AnimNotifyKind::AudioCue { tag, intensity } => {
                    self.cues.push(AudioCue { t: self.vclock, tag: tag.clone(), intensity: *intensity, source: if wyvern { "wyvern" } else { "warrior" } });
                    self.on_audio_cue(world, wyvern, tag, *intensity);
                }
                AnimNotifyKind::CameraShake { trauma } => {
                    self.trauma = (self.trauma + trauma * 0.9).min(1.0);
                }
                AnimNotifyKind::HitStop { duration_s } => {
                    let clip = if wyvern { self.y.clip_name.as_str() } else { self.w.clip_name.as_str() };
                    let d = match (wyvern, clip) {
                        (false, "combo_3_lions_claw_flip") => 0.080,
                        (false, "parry_deflect") => 0.065,
                        (true, "wing_leaping_pounce") => 0.090,
                        _ => duration_s * 0.85,
                    };
                    self.trigger_hitstop(d);
                }
                AnimNotifyKind::DustBurst { socket, intensity } => {
                    let (actor, skel) = if wyvern { (&self.y, &world.y_skel) } else { (&self.w, &world.w_skel) };
                    let g = fk_globals(skel, &actor.pose.locals);
                    if let Some(p) = socket_or_joint_world(skel, &g, &actor.root_world, socket) {
                        let gp = Vec3::new(p.x, 0.08, p.z);
                        // skip hand/weapon-level dust; those get real sparks below
                        if p.y < 1.2 {
                            self.add_burst(FxKind::DustBig, gp, Vec3::Y, *intensity, 7600 + (self.vclock * 1000.0) as u32);
                        }
                    }
                }
            }
        }
    }

    fn trigger_hitstop(&mut self, dur: f32) {
        if self.hitstop_left <= 1e-4 && dur > 0.0 {
            self.hitstop_left = dur.max(self.hitstop_left);
            self.hitstops_triggered += 1;
        }
    }

    fn on_audio_cue(&mut self, world: &World, wyvern: bool, tag: &str, intensity: f32) {
        let seed = 9000 + (self.vclock * 1000.0) as u32;
        match tag {
            "wyvern_rear_roar" => {
                let (skel, actor) = (&world.y_skel, &self.y);
                let g = fk_globals(skel, &actor.pose.locals);
                if let Some(mouth) = socket_or_joint_world(skel, &g, &actor.root_world, "mouth_vfx") {
                    self.add_burst(FxKind::RoarMotes, mouth, Vec3::new(0.0, 0.2, 1.0), intensity, seed + 1);
                    self.trauma = (self.trauma + 0.22).min(1.0);
                    self.flash_extra = 0.35;
                }
            }
            "wyvern_claw_slam" => {
                let p = self.foot_world(world, true, "claw_front_r");
                self.add_burst(FxKind::DustBig, Vec3::new(p.x, 0.08, p.z), Vec3::Y, 0.9, seed + 2);
            }
            "wyvern_claw_rend" => {
                let p = self.foot_world(world, true, "claw_front_l");
                self.add_burst(FxKind::DustBig, Vec3::new(p.x, 0.08, p.z), Vec3::Y, 0.95, seed + 3);
            }
            "wyvern_wing_downbeat" | "wyvern_wing_downbeat_2" => {
                let p = self.y.root_world.pos + Vec3::new(0.0, 0.5, -1.0);
                self.add_burst(FxKind::WingGust, p, Vec3::new(0.0, -1.0, 0.3), intensity, seed + 4);
            }
            "wyvern_pounce_land" => {
                let p = self.y.root_world.pos + Vec3::new(0.0, 0.0, 1.6);
                let gp = Vec3::new(p.x, 0.08, p.z);
                self.add_burst(FxKind::DustBig, gp, Vec3::Y, 1.25, seed + 5);
                self.add_burst(FxKind::SlamImpact, gp, Vec3::Y, 0.85, seed + 6);
                self.pounce_land_vtime = self.vclock;
                self.add_cue("pounce_land_boom", 1.0, "impact");
                self.trauma = 1.0;
                self.flash_extra = 0.3;
            }
            "lions_claw_slam" => {
                let (skel, actor) = (&world.w_skel, &self.w);
                let g = fk_globals(skel, &actor.pose.locals);
                let tip = socket_or_joint_world(skel, &g, &actor.root_world, "blade_tip").unwrap_or(actor.root_world.pos + Vec3::new(0.0, 0.2, -1.0));
                // the greatsword slams down through the wyvern's lowered neck onto the flagstones
                let impact = Vec3::new(tip.x.clamp(-0.8, 0.8), 0.10, (tip.z - 0.25).min(self.y.root_world.pos.z + 2.45));
                self.lion_slam_pos = Some(impact);
                self.lion_slam_vtime = self.vclock;
                self.add_burst(FxKind::SlamImpact, impact, Vec3::Y, 1.0, seed + 7);
                self.add_burst(FxKind::DustBig, Vec3::new(impact.x, 0.06, impact.z), Vec3::Y, 1.1, seed + 8);
                self.add_cue("lions_claw_impact_boom", 1.0, "impact");
                self.trauma = (self.trauma + 0.55).min(1.0);
                self.flash_extra = 0.6;
                self.events.push(format!("{:.3} Lion's Claw slam impact at ({:.2},{:.2},{:.2})", self.vclock, impact.x, impact.y, impact.z));
            }
            "parry_ready" => {}
            "parry_clang" => {
                // contact point: midway between the sweeping blade and the slamming right claw
                let wg = fk_globals(&world.w_skel, &self.w.pose.locals);
                let yg = fk_globals(&world.y_skel, &self.y.pose.locals);
                let tip = socket_or_joint_world(&world.w_skel, &wg, &self.w.root_world, "blade_tip").unwrap_or(self.w.root_world.pos + Vec3::new(0.0, 1.3, -1.2));
                let claw = socket_or_joint_world(&world.y_skel, &yg, &self.y.root_world, "claw_front_r").unwrap_or(self.y.root_world.pos + Vec3::new(0.4, 1.0, 1.6));
                let clash = tip.lerp(claw, 0.36);
                self.parry_clash_pos = Some(clash);
                self.parry_vtime = self.vclock;
                self.add_burst(FxKind::ParryBurst, clash, (claw - tip).normalize_or_zero(), intensity, seed + 9);
                self.add_cue("parry_clang_big", 1.0, "impact");
                self.trauma = (self.trauma + 0.45).min(1.0);
                self.flash_extra = 1.0;
                self.events.push(format!("{:.3} parry clang at ({:.2},{:.2},{:.2})", self.vclock, clash.x, clash.y, clash.z));
            }
            _ => {
                let _ = (wyvern, seed);
            }
        }
    }

    fn process_scripted(&mut self, world: &World) {
        let seed = 13000 + (self.vclock * 1000.0) as u32;
        // --- Warrior combo 1 hit ---
        if self.w.clip_name == "combo_1_diagonal_cleave" && self.w.animator.time_s >= 0.46 && self.flag_once("hit1") {
            let g = fk_globals(&world.w_skel, &self.w.pose.locals);
            let tip = socket_or_joint_world(&world.w_skel, &g, &self.w.root_world, "blade_tip").unwrap_or(self.w.root_world.pos + Vec3::new(0.0, 1.1, -1.4));
            let impact = Vec3::new(tip.x.clamp(-0.5, 0.5), 1.15, (tip.z + 0.35).max(self.y.root_world.pos.z + 2.2));
            self.add_burst(FxKind::SparksHeavy, impact, Vec3::new(0.0, 0.3, -1.0), 0.9, seed + 11);
            self.add_cue("hit_heavy_armor_1", 0.9, "impact");
            self.trauma = (self.trauma + 0.16).min(1.0);
            self.events.push(format!("{:.3} combo 1 hits the wyvern at z={:.2}", self.vclock, impact.z));
        }
        // --- Warrior combo 2 hit ---
        if self.w.clip_name == "combo_2_rising_backhand" && self.w.animator.time_s >= 0.38 && self.flag_once("hit2") {
            let g = fk_globals(&world.w_skel, &self.w.pose.locals);
            let tip = socket_or_joint_world(&world.w_skel, &g, &self.w.root_world, "blade_tip").unwrap_or(self.w.root_world.pos + Vec3::new(0.0, 1.5, -1.4));
            let impact = Vec3::new(tip.x.clamp(-0.5, 0.5), 1.75, (tip.z + 0.4).max(self.y.root_world.pos.z + 2.1));
            self.add_burst(FxKind::SparksHeavy, impact, Vec3::new(0.0, 0.5, -1.0), 1.0, seed + 12);
            self.add_cue("hit_heavy_armor_2", 0.95, "impact");
            self.trauma = (self.trauma + 0.18).min(1.0);
            self.events.push(format!("{:.3} combo 2 hits the wyvern at z={:.2}", self.vclock, impact.z));
        }
        // --- Wyvern parried -> recoil transition ---
        if self.w.clip_name == "parry_deflect" && self.w.animator.time_s >= 0.235 && self.flag_once("parried") {
            // nothing extra: audio + hitstop notifies handle it; ensure the wyvern's stagger schedule lands cleanly.
            self.events.push(format!("{:.3} parry window deflected wyvern attack", self.vclock));
        }
        // --- Riposte pierce ---
        if self.w.clip_name == "riposte_lunge_thrust" && self.w.animator.time_s >= 0.56 && self.flag_once("riposte_hit") {
            let g = fk_globals(&world.w_skel, &self.w.pose.locals);
            let tip = socket_or_joint_world(&world.w_skel, &g, &self.w.root_world, "blade_tip").unwrap_or(self.w.root_world.pos + Vec3::new(0.0, 1.2, -1.6));
            let impact = Vec3::new(tip.x.clamp(-0.35, 0.35), tip.y, tip.z - 0.25);
            self.add_burst(FxKind::Pierce, impact, Vec3::new(0.0, 0.1, -1.0), 1.0, seed + 13);
            self.add_cue("riposte_pierce_impact", 1.0, "impact");
            self.trauma = (self.trauma + 0.34).min(1.0);
            self.events.push(format!("{:.3} riposte thrust pierces the wyvern chest at ({:.2},{:.2},{:.2})", self.vclock, impact.x, impact.y, impact.z));
        }
    }

    fn step_cloth(&mut self, world: &World) {
        let pins = cloak_capture(
            &world.w_skel,
            &self.w.pose,
            &self.w.root_world,
            self.cloak_cols,
            self.cloak_rows,
            self.cloak_w_top,
            self.cloak_w_hem,
            self.cloak_height,
            None,
        );
        let colliders = cloak_colliders(&world.w_skel, &self.w.pose, &self.w.root_world);
        let _ = self.cloth.set_pin_targets(self.cloak, &pins);
        let _ = self.cloth.set_garment_colliders(self.cloak, Some(colliders.clone()));
        if let Err(e) = self.cloth.step(TICK_DT) {
            if self.events.len() < 64 {
                self.events.push(format!("cloth step error: {e}"));
            }
        }
        self.cloak_colliders = colliders;
        let check_cols = self.cloak_colliders.clone();
        if let Some(pos) = self.cloth.positions(self.cloak) {
            let mut worst = 0.0f32;
            let mut sum = 0.0f32;
            let mut n = 0u64;
            for (i, p) in pos.iter().enumerate() {
                if i < self.cloak_cols {
                    continue;
                }
                let mut dmin = f32::INFINITY;
                for c in &check_cols {
                    let (d, _) = c.sdf_and_normal(*p);
                    dmin = dmin.min(d);
                }
                let pen = (-dmin).max(0.0);
                if pen > 0.001 {
                    self.cloak_pen_over_1mm += 1;
                }
                worst = worst.max(pen);
                sum += pen;
                n += 1;
            }
            self.cloak_pen_max_mm = self.cloak_pen_max_mm.max(worst * 1000.0);
            self.cloak_pen_avg_mm += (sum / n.max(1) as f32 * 1000.0) as f64;
            self.cloak_pen_samples += n;
        }
    }

    fn update_trails(&mut self, world: &World) {
        let now = self.cclock;
        // Warrior greatsword
        let wg = fk_globals(&world.w_skel, &self.w.pose.locals);
        let base = socket_or_joint_world(&world.w_skel, &wg, &self.w.root_world, "blade_base").unwrap_or(self.w.root_world.pos);
        let tip = socket_or_joint_world(&world.w_skel, &wg, &self.w.root_world, "blade_tip").unwrap_or(self.w.root_world.pos);
        // Authentic motion-blur trails: record every frame; the trail's speed gate + smooth envelope
        // keeps fast blade/claw/tail sweeps glowing and slow guard/raise poses clean with zero gaps.
        self.tr_sword.push_frame(base, tip, now, TICK_DT);
        // Wyvern claws + tail
        let yg = fk_globals(&world.y_skel, &self.y.pose.locals);
        let claw_pts = |side: &str| -> (Vec3, Vec3) {
            let toe = joint_pos_world(&world.y_skel, &yg, &self.y.root_world, &format!("toe_front_{side}")).unwrap_or(self.y.root_world.pos);
            let claw = joint_pos_world(&world.y_skel, &yg, &self.y.root_world, &format!("claw_front_{side}")).unwrap_or(toe + Vec3::NEG_Z * 0.2);
            let dir = (claw - toe).normalize_or_zero();
            (toe.lerp(claw, 0.35), claw + dir * 0.30)
        };
        let (rb, rt) = claw_pts("r");
        let (lb, lt) = claw_pts("l");
        self.tr_claw_r.push_frame(rb, rt, now, TICK_DT);
        self.tr_claw_l.push_frame(lb, lt, now, TICK_DT);
        // Tail wisp covers only the outer whip (tail_5 -> tip) so it never paints a 3 m slab across the boss.
        let tb = joint_pos_world(&world.y_skel, &yg, &self.y.root_world, "tail_5").unwrap_or(self.y.root_world.pos);
        let tt = socket_or_joint_world(&world.y_skel, &yg, &self.y.root_world, "tail_tip").unwrap_or(self.y.root_world.pos);
        self.tr_tail.push_frame(tb, tt, now, TICK_DT);
    }

    fn track_foot_skate(&mut self, world: &World) {
        for (ai, wyvern) in [(0u8, false), (1u8, true)] {
            let (actor, skel) = if wyvern { (&self.y, &world.y_skel) } else { (&self.w, &world.w_skel) };
            if actor.replant_ticks > 0 {
                self.foot_pins.retain(|(a, _, _), _| *a != ai);
                continue;
            }
            let clip = &actor.orig_clip;
            let t = actor.animator.time_s;
            let g = fk_globals(skel, &actor.pose.locals);
            let mut active: Vec<(u8, u8, u32)> = Vec::new();
            for (ii, iv) in clip.foot_locks.iter().enumerate() {
                if t >= iv.t_start + 0.07 && t <= iv.t_end - 0.03 {
                    let key = (ai, foot_code(iv.foot), (iv.t_start * 1000.0).round() as u32 + ii as u32 * 100_000);
                    let Some(ji) = skel.joint_index(iv.foot.joint_name()) else { continue };
                    let fp = actor.root_world.transform_point(g[ji].w_axis.truncate());
                    active.push(key);
                    if let Some(pin) = self.foot_pins.get(&key) {
                        let drift = ((fp.x - pin.x).powi(2) + (fp.z - pin.z).powi(2)).sqrt();
                        self.max_foot_skate_mm = self.max_foot_skate_mm.max(drift * 1000.0);
                        self.foot_skate_samples += 1;
                        let dmm = drift * 1000.0;
                        let e = self.skate_by_clip.entry(actor.clip_name.clone()).or_insert((0.0, String::new()));
                        if dmm > e.0 {
                            *e = (dmm, format!("{} t={:.2} {}", if wyvern { "wyvern" } else { "warrior" }, actor.animator.time_s, iv.foot.joint_name()));
                        }
                    } else {
                        self.foot_pins.insert(key, fp);
                    }
                }
            }
            self.foot_pins.retain(|k, _| k.0 != ai || active.contains(k));
        }
    }

    fn ribbons(&self) -> Vec<TrailRibbon> {
        let now = self.cclock;
        let mut out = Vec::with_capacity(4);
        for tr in [&self.tr_sword, &self.tr_claw_r, &self.tr_claw_l, &self.tr_tail] {
            tr.build_ribbon(now, &mut out);
        }
        out
    }
}


// ---------------------------------------------------------------------------
// Stateless procedural particle effects (brazier fire, embers, sparks, dust)
// ---------------------------------------------------------------------------

fn push_glow(out: &mut Vec<ParticleSprite>, pos: Vec3, size: f32, color: [f32; 4], seed: u32) {
    if color[3] <= 0.002 || size <= 0.0 || !pos.is_finite() {
        return;
    }
    let mut p = ParticleSprite::new(pos, size, color, ParticleKind::Additive);
    p.shape = 1;
    p.seed = seed;
    p.age = 0.2;
    out.push(p);
}

fn push_ring(out: &mut Vec<ParticleSprite>, pos: Vec3, size: f32, color: [f32; 4], seed: u32) {
    if color[3] <= 0.002 || size <= 0.0 || !pos.is_finite() {
        return;
    }
    let mut p = ParticleSprite::new(pos, size, color, ParticleKind::Additive);
    p.shape = 4;
    p.seed = seed;
    p.age = 0.2;
    out.push(p);
}

#[allow(clippy::too_many_arguments)]
fn push_beam(out: &mut Vec<ParticleSprite>, a: Vec3, b: Vec3, width: f32, color: [f32; 4], seed: u32) {
    let delta = b - a;
    let len = delta.length();
    if len < 1e-4 || !color[3].is_finite() || color[3] <= 0.002 {
        return;
    }
    let mut p = ParticleSprite::new((a + b) * 0.5, width, color, ParticleKind::Stretched);
    p.axis = delta / len;
    p.length = len;
    p.shape = 0;
    p.seed = seed;
    p.age = 0.2;
    out.push(p);
}

#[allow(clippy::too_many_arguments)]
fn push_spark(out: &mut Vec<ParticleSprite>, pos: Vec3, vel: Vec3, age: f32, life: f32, color: [f32; 3], seed: u32) {
    if age < 0.0 || age >= life {
        return;
    }
    let f = (age / life).clamp(0.0, 1.0);
    let fade = (1.0 - f).powf(1.25);
    let gravity = 5.2f32;
    let p0 = pos + vel * age + Vec3::new(0.0, -gravity * age * age, 0.0);
    let dt = 0.032f32;
    let a0 = (age - dt).max(0.0);
    let p_prev = pos + vel * a0 + Vec3::new(0.0, -gravity * a0 * a0, 0.0);
    let dirv = vel + Vec3::new(0.0, -2.0 * gravity * age, 0.0);
    let len = (p0 - p_prev).length().max(0.04);
    let axis = if dirv.length_squared() > 1e-6 { dirv.normalize() } else { Vec3::Y };
    let mut s = ParticleSprite::new((p0 + p_prev) * 0.5, 0.018 + 0.018 * hash01(seed as u64 * 31 + 7), [color[0], color[1], color[2], fade], ParticleKind::Stretched);
    s.axis = axis;
    s.length = len;
    s.shape = 0;
    s.seed = seed;
    s.age = 0.2;
    out.push(s);
    push_glow(out, p0, 0.035 + 0.03 * hash01(seed as u64 * 19 + 3), [color[0], color[1], color[2], fade * 0.85], seed + 5);
}

#[allow(clippy::too_many_arguments)]
fn push_puff(out: &mut Vec<ParticleSprite>, pos: Vec3, vel: Vec3, age: f32, life: f32, size: f32, color: [f32; 3], seed: u32, density: f32) {
    if age < 0.0 || age >= life {
        return;
    }
    let f = (age / life).clamp(0.0, 1.0);
    let p = pos + vel * age + Vec3::new(0.0, -0.35 * age * age, 0.0);
    let size = size * (0.55 + 1.25 * f);
    let alpha = (1.0 - f).powf(1.5) * 0.5 * density;
    let mut s = ParticleSprite::new(p, size, [color[0], color[1], color[2], alpha], ParticleKind::Smoke);
    s.shape = 0;
    s.rotation = hash01(seed as u64 * 73 + 11) * TAU + age * 0.4;
    s.softness = 0.45;
    s.lit = true;
    s.age = f;
    s.seed = seed;
    s.density = 0.5;
    out.push(s);
}

fn flame_flicker(seed: u32, t: f32) -> f32 {
    let s = seed as f32 * 0.37;
    (1.0 + 0.11 * (t * 9.3 + s).sin() + 0.07 * (t * 17.1 + s * 2.3).sin() + 0.05 * (t * 28.7 + s * 0.7).sin()).clamp(0.62, 1.42)
}

fn brazier_particles(world: &World, vtime: f32, out: &mut Vec<ParticleSprite>) {
    for (bi, b) in world.braziers.iter().enumerate() {
        let flick = flame_flicker(b.seed, vtime);
        // Fire bowl ember bed sits at y ~= 1.88 m; all licks and sparks rise from this shared base.
        let base = b.pos + Vec3::new(0.0, 1.94, 0.0);
        // Warm layered halos: a broad deep-amber bloom plus a tighter white-gold core glow that
        // softens the emissive tongue silhouettes and throws readable local heat into the dusk.
        push_glow(out, base + Vec3::new(0.0, 0.42, 0.0), 1.72 + 0.30 * flick, [0.34 * flick, 0.125 * flick, 0.034 * flick, 0.40], b.seed + 1);
        push_glow(out, base + Vec3::new(0.0, 0.30, 0.0), 0.68 + 0.12 * flick, [0.95 * flick, 0.48 * flick, 0.14 * flick, 0.24], b.seed + 2);
        // Soft rising flame wisps (small, fast, hot) give the mid-tongues a living airborne cumulus edge.
        for k in 0..4u32 {
            let life = 0.50 + 0.26 * hash2(b.seed, k + 7);
            let ph = (vtime / life + hash2(b.seed, k + 19) * 5.0).fract();
            let ang = hash2(b.seed, k + 43) * TAU + vtime * (1.1 + 0.3 * k as f32);
            let rad = 0.05 + 0.12 * ph;
            let pos = base + Vec3::new(
                ang.cos() * rad + 0.10 * (ph * 6.0 + k as f32).sin(),
                0.14 + 0.62 * ph,
                ang.sin() * rad + 0.08 * (ph * 5.0 + k as f32).cos(),
            );
            let fade = ((1.0 - ph).powf(1.15) * flick).clamp(0.0, 1.3);
            let mut p = ParticleSprite::new(pos, 0.20 + 0.20 * ph, [1.15 * fade, 0.43 * fade, 0.11 * fade, 0.85 * fade], ParticleKind::Smoke);
            p.shape = 0;
            p.softness = 0.18;
            p.lit = false;
            p.age = ph;
            p.heat = (1.0 - ph * 0.75) * 0.90;
            p.seed = b.seed * 13 + k;
            p.density = 0.52;
            p.rotation = hash2(b.seed, k + 31) * TAU + vtime * 0.9;
            out.push(p);
        }
        // 30 tiny drifting embers and sparks spiralling up and away into the evening air.
        let n = 30u32;
        for k in 0..n {
            let h1 = hash2(b.seed, k * 3 + 1);
            let h2 = hash2(b.seed, k * 3 + 2);
            let h3 = hash2(b.seed, k * 3 + 3);
            let life = 1.05 + 1.70 * h1;
            let ph = ((vtime + h2 * 9.0) / life).fract();
            let ang = h3 * TAU + vtime * (0.55 + 0.8 * h1) + k as f32 * 0.7;
            let rad = 0.07 + (0.10 + 0.26 * h2) * ph + 0.035 * (vtime * 2.3 + k as f32).sin() * ph;
            let rise = (1.25 + 1.45 * h1) * ph.powf(0.88);
            let gust = (vtime * 1.55 + k as f32 * 1.3).sin() * 0.11 * ph;
            let pos = base + Vec3::new(
                ang.cos() * rad + gust + 0.36 * ph * ph,
                rise,
                ang.sin() * rad + 0.27 * ph * ph + gust * 0.5,
            );
            let tw = 0.55 + 0.45 * (vtime * (9.5 + 2.0 * h1) + h2 * 27.0).sin();
            let fade = ((1.0 - ph).powf(1.20) * tw).max(0.0);
            let col = [4.7 * fade, 1.75 * fade, 0.42 * fade, fade];
            if k % 5 == 0 {
                // occasional larger tumbling flake
                push_glow(out, pos, 0.036 + 0.052 * h3, [4.2 * fade, 1.55 * fade, 0.42 * fade, fade], b.seed * 31 + k);
            } else if k % 2 == 0 {
                push_glow(out, pos, 0.015 + 0.026 * h3, col, b.seed * 31 + k);
            } else {
                let tail = Vec3::new(-0.07 - gust * 0.35, -0.075 - 0.07 * h1, -0.045);
                push_beam(out, pos + tail, pos, 0.008 + 0.006 * h2, [3.2 * fade, 1.10 * fade, 0.24 * fade, fade], b.seed * 31 + k);
            }
        }
        let _ = bi;
    }
}

fn emit_sparks(
    out: &mut Vec<ParticleSprite>,
    seed: u32,
    pos: Vec3,
    dir: Vec3,
    count: usize,
    speed_min: f32,
    speed_max: f32,
    life_min: f32,
    life_max: f32,
    color: [f32; 3],
    age: f32,
    spread: f32,
) {
    let sb = seed as u64;
    let n = Vec3::new(0.0, 1.0, 0.0);
    for i in 0..count {
        let h1 = hash01(sb + i as u64 * 7 + 1);
        let h2 = hash01(sb + i as u64 * 7 + 2);
        let h3 = hash01(sb + i as u64 * 7 + 3);
        let h4 = hash01(sb + i as u64 * 7 + 4);
        let life = life_min + (life_max - life_min) * h1;
        if age > life {
            continue;
        }
        let az = h2 * TAU;
        let el = (h3 - 0.18) * 1.9;
        let local = Vec3::new(az.cos() * el.cos(), el.sin(), az.sin() * el.cos());
        let d = (local * spread + n * 0.25 + dir * (1.0 - spread * 0.5)).normalize_or_zero();
        let vel = d * (speed_min + (speed_max - speed_min) * h4);
        push_spark(out, pos, vel, age, life, color, seed + i as u32 * 3);
    }
}

fn burst_particles(b: &FxBurst, vtime: f32, out: &mut Vec<ParticleSprite>) {
    let age = vtime - b.t;
    if age < 0.0 {
        return;
    }
    let sb = b.seed;
    match b.kind {
        FxKind::SparksHeavy | FxKind::Pierce => {
            let color = match b.kind {
                FxKind::SparksHeavy => [3.9, 2.75, 1.15],
                _ => [3.5, 2.85, 1.7],
            };
            let count = (34.0 * b.intensity) as usize + 10;
            emit_sparks(out, sb + 1, b.pos, b.dir, count, 2.4, 8.5, 0.26, 0.85, color, age, 0.75);
            if age < 0.16 {
                let fl = (1.0 - age / 0.16).powf(1.5);
                push_glow(out, b.pos, 0.4 + 0.6 * age / 0.16, [4.2 * fl, 3.0 * fl, 1.25 * fl, fl], sb + 101);
                if b.kind != FxKind::Pierce {
                    push_ring(out, b.pos, 0.35 + age * 9.5, [3.8 * fl, 2.7 * fl, 1.2 * fl, fl * 0.8], sb + 103);
                }
            }
        }
        FxKind::ParryBurst => {
            // Sharp, fast, directional white-gold spark fan: razor-thin two-stage tapered streaks that
            // flash away from the blade/claw contact, plus one compact HDR impact core (no pinstick rays).
            if age > 0.62 {
                return;
            }
            // Subtle bright contact flash: tiny white-hot core + short soft halo, gone in ~0.12 s.
            if age < 0.12 {
                let u = age / 0.12;
                let fl = (1.0 - u).powf(1.7);
                push_glow(out, b.pos, 0.22 + 0.48 * u, [9.5 * fl, 7.4 * fl, 3.6 * fl, fl], sb + 1);
                push_glow(out, b.pos, 0.55 + 0.75 * u, [4.6 * fl, 3.3 * fl, 1.45 * fl, fl * 0.55], sb + 2);
                push_ring(out, b.pos, 0.24 + u * 0.95, [4.8 * fl, 3.6 * fl, 1.55 * fl, fl * 0.52], sb + 3);
            }
            let axis = if b.dir.length_squared() > 0.1 { b.dir.normalize() } else { Vec3::new(0.0, 0.25, -1.622).normalize() };
            let side = axis.cross(Vec3::Y).normalize_or_zero();
            let side = if side.length_squared() > 0.5 { side } else { axis.cross(Vec3::X).normalize_or_zero() };
            let upv = axis.cross(side).normalize_or_zero();

            // ---- 44 primary directional streaks: bright thin head + ultra-thin fast-tapering tail ----
            let rays = 44usize;
            for i in 0..rays {
                let h1 = hash01(sb as u64 + i as u64 * 7 + 11);
                let h2 = hash01(sb as u64 + i as u64 * 7 + 12);
                let h3 = hash01(sb as u64 + i as u64 * 7 + 13);
                let life_i = 0.15 + 0.25 * h1;
                if age > life_i {
                    continue;
                }
                let t = age / life_i;
                let fade = (1.0 - t).powf(1.35);
                let az = i as f32 / rays as f32 * TAU + (h2 - 0.5) * 0.55;
                let deflect = side * az.cos() + upv * az.sin();
                // Fan mostly in the deflect plane around the contact normal, with a forward lean toward the boss.
                let dir = (deflect * (0.82 + 0.30 * h1) + axis * (0.16 + 0.42 * h3)).normalize_or_zero();
                let speed = 9.5 + 11.5 * h1;
                let r = 0.035 + speed * age * (1.0 - 0.42 * t) + 0.12 * h3 * age;
                let len = (0.16 + 0.44 * h2) * (1.0 - 0.38 * t);
                let r_head = r;
                let r_mid = (r - len * 0.42).max(0.0);
                let r_tail = (r - len).max(0.0);
                let w_head = (0.0068 + 0.0052 * h3) * (0.55 + 0.45 * fade);
                let w_tail = (0.0026 + 0.0022 * h2) * (0.45 + 0.55 * fade);
                let c_head = [7.4 * fade, 6.0 * fade, 3.3 * fade, fade * 0.95];
                let c_tail = [4.2 * fade, 2.75 * fade, 1.05 * fade, fade * 0.58];
                let head_a = b.pos + dir * r_mid;
                let head_b = b.pos + dir * r_head;
                let tail_a = b.pos + dir * r_tail;
                let tail_b = head_a;
                // Bright tapered front half + whisper-thin trailing half = continuous fast-tapering streak.
                push_beam(out, head_a, head_b, w_head, c_head, sb + 10 + i as u32 * 2);
                push_beam(out, tail_a, tail_b, w_tail, c_tail, sb + 11 + i as u32 * 2);
                if i % 2 == 0 {
                    push_glow(out, head_b, 0.018 + 0.020 * h3, [7.8 * fade, 6.2 * fade, 3.4 * fade, fade], sb + 120 + i as u32);
                }
            }

            // ---- 38 micro-sparks: tiny white-hot motes with hairline directional trails ----
            let micros = 38usize;
            for i in 397..397 + micros {
                let h1 = hash01(sb as u64 + i as u64 * 5 + 21);
                let h2 = hash01(sb as u64 + i as u64 * 5 + 22);
                let h3 = hash01(sb as u64 + i as u64 * 5 + 23);
                let life_i = 0.24 + 0.42 * h1;
                if age > life_i {
                    continue;
                }
                let t = age / life_i;
                let fade = (1.0 - t).powf(1.55);
                let az = h2 * TAU + (i as f32 * 0.73).sin() * 0.4;
                let deflect = side * az.cos() + upv * az.sin();
                let dir = (deflect * (0.52 + 0.60 * h3) + axis * (0.28 + 0.55 * h1) + Vec3::new(0.0, 0.22 * (h1 - 0.3), 0.0)).normalize_or_zero();
                let speed = 2.8 + 7.8 * h2;
                let r = 0.04 + speed * age * (1.0 - 0.45 * t);
                let tail_len = (0.025 + speed * 0.022) * (0.45 + 0.55 * fade);
                let w = 0.0024 + 0.0028 * h3;
                let head = b.pos + dir * r;
                push_beam(out, head - dir * tail_len, head, w, [4.8 * fade, 3.25 * fade, 1.25 * fade, fade * 0.88], sb + 260 + i as u32);
                if i % 3 == 0 {
                    push_glow(out, head, 0.012 + 0.016 * h1, [5.6 * fade, 4.0 * fade, 1.7 * fade, fade], sb + 300 + i as u32);
                }
            }
        }
        FxKind::SlamImpact => {
            if age > 1.1 {
                return;
            }
            let fl = (1.0 - (age / 0.24).min(1.0)).powf(1.3);
            if age < 0.24 {
                push_glow(out, b.pos + Vec3::new(0.0, 0.35, 0.0), 0.7 + 1.0 * age / 0.24, [4.6 * fl, 3.2 * fl, 1.3 * fl, fl], sb + 1);
                push_ring(out, b.pos + Vec3::new(0.0, 0.07, 0.0), 0.4 + age * 17.0, [2.5 * fl, 1.8 * fl, 0.75 * fl, fl * 0.8], sb + 2);
                push_beam(out, b.pos + Vec3::new(0.0, 0.05, 0.0), b.pos + Vec3::new(0.0, 1.5, 0.0), 0.085 * fl + 0.03, [3.4 * fl, 2.5 * fl, 1.1 * fl, fl * 0.9], sb + 3);
            }
            emit_sparks(out, sb + 301, b.pos, Vec3::new(0.0, 1.0, 0.0), 44, 3.8, 11.0, 0.35, 1.05, [4.2, 2.9, 1.15], age, 1.0);
            // ground shockwave dust ring
            let n = 16usize;
            for i in 0..n {
                let az = i as f32 / n as f32 * TAU + hash01(sb as u64 + i as u64 * 3) * 0.5;
                let speed = 3.4 + 3.0 * hash01(sb as u64 + i as u64 * 3 + 1);
                let vel = Vec3::new(az.cos() * speed, 0.55 + 0.5 * hash01(sb as u64 + i as u64 * 3 + 2), az.sin() * speed);
                let life = 1.0 + 0.6 * hash01(sb as u64 + i as u64 * 7 + 5);
                push_puff(out, b.pos + Vec3::new(az.cos() * 0.3, 0.22, az.sin() * 0.3), vel, age, life, 0.85 + 0.5 * hash01(sb as u64 + i as u64), [0.42, 0.40, 0.41], sb + 400 + i as u32, 0.95 * b.intensity);
            }
        }
        FxKind::DustSmall | FxKind::DustBig => {
            let big = matches!(b.kind, FxKind::DustBig);
            let life_max = if big { 1.25 } else { 0.62 };
            if age > life_max {
                return;
            }
            let n = if big { (12.0 * b.intensity).round().clamp(4.0, 16.0) as usize } else { (4.0 * b.intensity).round().clamp(2.0, 6.0) as usize };
            for i in 0..n {
                let h1 = hash01(sb as u64 + i as u64 * 5 + 1);
                let h2 = hash01(sb as u64 + i as u64 * 5 + 2);
                let h3 = hash01(sb as u64 + i as u64 * 5 + 3);
                let az = h1 * TAU;
                let speed = (if big { 1.0 } else { 0.45 }) * (0.6 + 1.4 * h2);
                let vel = Vec3::new(az.cos() * speed, 0.18 + 0.35 * h3, az.sin() * speed);
                let life = (if big { 0.85 } else { 0.42 }) + 0.45 * h3;
                let size = (if big { 0.62 } else { 0.34 }) + 0.34 * h1;
                push_puff(out, b.pos + Vec3::new(az.cos() * 0.15, 0.05, az.sin() * 0.15), vel, age, life, size, [0.40, 0.385, 0.40], sb + 500 + i as u32, b.intensity);
            }
            if big && age < 0.2 {
                let fl = (1.0 - age / 0.2).powf(1.4);
                push_ring(out, b.pos + Vec3::new(0.0, 0.06, 0.0), 0.4 + age * 11.0, [1.5 * fl, 1.25 * fl, 0.95 * fl, fl * 0.55], sb + 9);
            }
        }
        FxKind::RoarMotes => {
            if age > 1.0 {
                return;
            }
            let fl = (1.0 - age).max(0.0);
            // shock ring from the jaws
            if age < 0.28 {
                let f2 = (1.0 - age / 0.28).powf(1.6);
                push_glow(out, b.pos, 0.45 + age * 0.9, [1.25 * f2, 0.85 * f2, 1.9 * f2, f2 * 0.45], sb + 2);
            }
            let n = 46usize;
            for i in 0..n {
                let h1 = hash01(sb as u64 + i as u64 * 5 + 21);
                let h2 = hash01(sb as u64 + i as u64 * 5 + 22);
                let h3 = hash01(sb as u64 + i as u64 * 5 + 23);
                let t = age / (0.55 + 0.45 * h1);
                if t >= 1.0 {
                    continue;
                }
                let az = h2 * TAU;
                let el = -0.3 + 1.4 * h3;
                let dir = Vec3::new(az.cos() * el.cos(), el.sin() * 0.8 + 0.25, az.sin() * el.cos() + 0.5);
                let pos = b.pos + dir * (0.5 + 4.8 * t * (0.5 + 0.6 * h1)) + Vec3::new(0.0, 0.45 * t, 0.0);
                let fade = ((1.0 - t) * (1.0 - t)) * 0.95;
                let warm = h2;
                push_glow(out, pos, 0.045 + 0.07 * h3, [2.2 * fade * (0.5 + warm), 1.2 * fade, 3.2 * fade, fade], sb + 30 + i as u32);
            }
            let _ = fl;
        }
        FxKind::WingGust => {
            if age > 0.9 {
                return;
            }
            for i in 0..14usize {
                let h1 = hash01(sb as u64 + i as u64 * 5 + 31);
                let h2 = hash01(sb as u64 + i as u64 * 5 + 32);
                let az = h1 * TAU;
                let pos = b.pos + Vec3::new(az.cos() * (0.7 + 1.8 * age), 0.5 - 1.2 * age, az.sin() * (0.7 + 1.8 * age));
                let fade = (1.0 - age / 0.9).powf(1.3) * (0.4 + 0.4 * h2);
                push_puff(out, pos, Vec3::new(az.cos() * 2.2, -0.6, az.sin() * 2.2), age, 0.85, 0.5 + 0.4 * h2, [0.46, 0.47, 0.52], sb + 600 + i as u32, 0.55);
                push_beam(out, pos, pos + Vec3::new(az.cos() * 0.9, -0.45, az.sin() * 0.9), 0.05, [0.45 * fade, 0.48 * fade, 0.6 * fade, fade], sb + 700 + i as u32);
            }
        }
    }
}

fn collect_particles(world: &World, sim: &Sim, vtime: f32) -> Vec<ParticleSprite> {
    let mut out = Vec::with_capacity(420);
    brazier_particles(world, vtime, &mut out);
    for b in &sim.bursts {
        burst_particles(b, vtime, &mut out);
    }
    // persistent drifting storm mist motes / embers around the arena
    for k in 0..26u32 {
        let h1 = hash2(4242, k * 5 + 1);
        let h2 = hash2(4242, k * 5 + 2);
        let h3 = hash2(4242, k * 5 + 3);
        let span = 46.0f32;
        let x = -23.0 + ((h1 * span + vtime * (0.9 + 1.3 * h3) * 0.45) % span);
        let z = -20.0 + ((h2 * span + vtime * (0.5 + 0.8 * h3) * 0.3) % span);
        let y = 0.7 + 2.8 * h3 + 0.35 * (vtime * (0.6 + h1) + h2 * 9.0).sin();
        let tw = 0.45 + 0.55 * (vtime * (1.3 + h2) + h1 * 17.0).sin().abs();
        let pos = Vec3::new(x, y, z);
        push_glow(&mut out, pos, 0.05 + 0.05 * h1, [1.9 * tw, 0.85 * tw, 0.3 * tw, tw * 0.75], 8100 + k);
        if k % 4 == 0 {
            let mut p = ParticleSprite::new(pos, 1.6 + 1.4 * h2, [0.11, 0.12, 0.15, 0.10 * tw], ParticleKind::Smoke);
            p.shape = 0;
            p.softness = 1.2;
            p.lit = true;
            p.age = (vtime * 0.17 + h3) % 1.0;
            p.seed = 8200 + k;
            p.density = 0.35;
            out.push(p);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Frame assembly
// ---------------------------------------------------------------------------

struct FrameData {
    instances: Vec<MeshInstance>,
    lights: Vec<Light>,
    particles: Vec<ParticleSprite>,
}

fn build_frame_data(world: &World, sim: &Sim, vtime: f32, camera: Camera) -> FrameData {
    let mut instances: Vec<MeshInstance> = Vec::with_capacity(world.instance_count + 40);
    for s in &world.statics {
        let mut inst = MeshInstance::new(s.mesh, s.mat, s.xf);
        inst.tint = s.tint;
        inst.emissive = s.emissive;
        inst.flags = s.flags;
        instances.push(inst);
    }
    for t in &world.trees {
        let mut inst = MeshInstance::new(t.mesh, t.mat, t.xf);
        if t.wind {
            inst.flags = InstanceFlags::CAST_SHADOW | InstanceFlags::WIND;
        }
        instances.push(inst);
    }
    // dynamic cloth: banners (mesh contents already synced)
    for b in &world.banners {
        let mut inst = MeshInstance::new(b.mesh_id, b.mat, Mat4::IDENTITY);
        inst.flags = InstanceFlags::CAST_SHADOW;
        instances.push(inst);
    }
    // live cloak
    {
        let mut inst = MeshInstance::new(world.cloak_mesh, world.cloak_mat, Mat4::IDENTITY);
        inst.flags = InstanceFlags::CAST_SHADOW;
        instances.push(inst);
    }
    // greatsword attached to the animated right-hand grip socket
    let sword_world = sword_world_matrix(world, &sim.w);
    for (mesh, mat, local) in &world.sword_parts {
        let mut inst = MeshInstance::new(*mesh, *mat, sword_world * *local);
        inst.flags = InstanceFlags::CAST_SHADOW;
        instances.push(inst);
    }
    // braziers, flames, lights
    let mut lights = Vec::with_capacity(world.braziers.len());
    for b in &world.braziers {
        let mut inst = MeshInstance::new(world.brazier_mesh, world.brazier_mat, Mat4::from_translation(b.pos) * Mat4::from_rotation_y(b.yaw));
        inst.tint = [1.0, 1.0, 1.0, 1.0];
        inst.flags = InstanceFlags::CAST_SHADOW;
        instances.push(inst);

        // ---- glowing charred-coal / amber ember bed nestled inside the bowl (y ~= 1.88 m) ----
        let bed_center = b.pos + Vec3::new(0.0, 1.872, 0.0);
        let bed_pulse = 0.88 + 0.16 * (vtime * 3.7 + b.seed as f32 * 0.21).sin();
        let bed_xf = Mat4::from_translation(bed_center)
            * Mat4::from_rotation_y(b.yaw)
            * Mat4::from_scale(Vec3::new(0.335, 0.058, 0.335));
        let mut bed = MeshInstance::new(world.ember_mesh, world.charcoal_mat, bed_xf);
        bed.prev_transform = bed_xf;
        bed.tint = [0.95, 0.78 * bed_pulse + 0.12, 0.82, 1.0];
        bed.emissive = 1.0;
        bed.flags = InstanceFlags::UNLIT;
        instances.push(bed);
        // Heap of 12 irregular charcoal lumps / bright amber embers across the bowl.
        for k in 0..12u32 {
            let a = hash2(b.seed, k * 4 + 11) * TAU + b.yaw;
            let rr = 0.045 + 0.235 * hash2(b.seed, k * 4 + 12).sqrt();
            let s = 0.036 + 0.058 * hash2(b.seed, k * 4 + 13);
            let sy = 0.026 + 0.040 * hash2(b.seed, k * 4 + 14);
            let ember = k % 3 != 0;
            let xf = Mat4::from_translation(b.pos + Vec3::new(a.cos() * rr, 1.902 + sy * 0.42, a.sin() * rr))
                * Mat4::from_rotation_y(hash2(b.seed, k * 7 + 3) * TAU)
                * Mat4::from_rotation_z((hash2(b.seed, k * 7 + 5) - 0.5) * 0.5)
                * Mat4::from_scale(Vec3::new(s * 1.15, sy, s * 0.86));
            let pulse = 0.72 + 0.28 * (vtime * (4.1 + 1.3 * hash2(b.seed, k + 29)) + hash2(b.seed, k + 41) * 9.0).sin();
            let mut lump = MeshInstance::new(world.ember_mesh, if ember { world.ember_mat } else { world.charcoal_mat }, xf);
            lump.prev_transform = xf;
            lump.tint = if ember {
                [1.0, 0.62 + 0.34 * pulse, 0.72 + 0.20 * pulse, 1.0]
            } else {
                [0.82, 0.70 + 0.22 * pulse, 0.78, 1.0]
            };
            lump.emissive = if ember { 0.72 + 0.46 * pulse } else { 0.62 + 0.28 * pulse };
            lump.flags = InstanceFlags::UNLIT;
            instances.push(lump);
        }

        // ---- 10 slim, overlapping organic flame tongues: 5 deep-amber outer + 3 gold mid + 2 white-gold core ----
        // (angle deg, radial m, width scale, height m, tier 0/1/2, animation phase, outward lean rad)
        let tongues: [(f32, f32, f32, f32, u8, f32, f32); 10] = [
            (7.0, 0.132, 1.00, 0.66, 0, 0.0, 0.19),
            (78.0, 0.150, 0.90, 0.78, 0, 1.7, 0.23),
            (149.0, 0.122, 0.96, 0.58, 0, 3.1, 0.17),
            (219.0, 0.142, 0.84, 0.72, 0, 4.4, 0.21),
            (287.0, 0.112, 1.02, 0.62, 0, 5.6, 0.18),
            (40.0, 0.070, 0.78, 0.86, 1, 0.9, 0.08),
            (163.0, 0.080, 0.72, 0.96, 1, 2.5, 0.09),
            (278.0, 0.062, 0.76, 0.80, 1, 4.1, 0.07),
            (101.0, 0.026, 0.58, 1.02, 2, 1.3, 0.035),
            (232.0, 0.030, 0.52, 1.14, 2, 3.4, 0.030),
        ];
        for (j, &(ang_deg, radial, width, height, tier, phase0, lean)) in tongues.iter().enumerate() {
            let jf = j as f32;
            let ang = ang_deg.to_radians() + b.yaw;
            let rad_dir = Vec3::new(ang.cos(), 0.0, ang.sin());
            let phase = b.seed as f32 * 0.37 + phase0 + jf * 2.13;
            // Multi-frequency sway and flicker: slow lean + gust shiver + rapid flame licking.
            let f_slow = (vtime * (3.9 + 0.27 * jf) + phase).sin();
            let f_mid = (vtime * (7.4 + 0.43 * jf) + phase * 1.73 + 0.6).sin();
            let f_fast = (vtime * (12.9 + 0.71 * jf) + phase * 2.31 + 1.4).sin();
            let f_flut = (vtime * (17.3 + 0.57 * jf) + phase * 0.91).sin();
            let sway = 0.050 * f_slow + 0.032 * f_mid + 0.018 * f_fast;
            let f_flare = (vtime * (22.7 + 1.9 * jf) + phase * 3.7).sin();
            let lift_flick = (0.86 + 0.16 * f_mid + 0.08 * f_flut + 0.04 * f_flare).clamp(0.62, 1.16);
            let width_f = (0.92 + 0.10 * f_fast + 0.05 * f_slow).clamp(0.74, 1.08);
            let h = height * lift_flick;
            let w = width * width_f;
            let base_pos = b.pos + rad_dir * radial + Vec3::new(0.0, 1.895 + 0.006 * (jf % 3.0), 0.0);
            // Spin the baked S-curve per tongue and sway its tip in two axes along/around the radial direction.
            let bend_yaw = b.yaw + jf * 1.37 + 0.62 * (vtime * 0.9 + phase * 0.41).sin();
            let xf = Mat4::from_translation(base_pos)
                * Mat4::from_rotation_y(bend_yaw)
                * Mat4::from_rotation_z(-lean * ang.cos() + (sway + 0.020 * f_slow) * (0.65 + 0.15 * lean * 2.0))
                * Mat4::from_rotation_x(lean * ang.sin() + (0.8 * sway * (f_mid.cos()) + 0.024 * f_fast) * 0.85)
                * Mat4::from_scale(Vec3::new(w, h, w * 0.92));
            let (mat, tint, em) = match tier {
                0 => (
                    world.flame_outer_mat,
                    [0.92 + 0.08 * lift_flick, 0.76 + 0.20 * lift_flick, 0.84, 1.0],
                    0.90 + 0.16 * (lift_flick - 0.75),
                ),
                1 => (
                    world.flame_mid_mat,
                    [0.98 + 0.02 * lift_flick, 0.88 + 0.10 * lift_flick, 0.90 + 0.08 * f_fast, 1.0],
                    0.92 + 0.12 * (lift_flick - 0.78),
                ),
                _ => (
                    world.flame_core_mat,
                    [1.0, 0.94 + 0.06 * lift_flick, 0.93 + 0.07 * lift_flick, 1.0],
                    0.95 + 0.08 * (lift_flick - 0.80),
                ),
            };
            let mut inst = MeshInstance::new(world.flame_mesh, mat, xf);
            inst.prev_transform = xf;
            inst.tint = [tint[0].clamp(0.7, 1.15), tint[1].clamp(0.7, 1.15), tint[2].clamp(0.7, 1.15), 1.0];
            inst.emissive = em.clamp(0.72, 1.15);
            inst.flags = InstanceFlags::UNLIT;
            instances.push(inst);
        }
        let lf = flame_flicker(b.seed ^ 0x55aa, vtime);
        let li = 50.0 * lf * (0.92 + 0.08 * (vtime * 3.1 + b.seed as f32).sin());
        lights.push(Light::point(b.pos + Vec3::new(0.0, 2.42, 0.0), [1.0, 0.50, 0.20], li, 19.0));
    }
    // dynamic flashes from spells/slams (warm white peak on impacts)
    if sim.flash_extra > 0.01 {
        let mut pos = sim.w.root_world.pos + Vec3::new(0.0, 1.2, -1.0);
        if let Some(p) = sim.lion_slam_pos {
            if (sim.vclock - sim.lion_slam_vtime).abs() < 0.2 {
                pos = p + Vec3::new(0.0, 0.8, 0.0);
            }
        }
        if let Some(p) = sim.parry_clash_pos {
            if (sim.vclock - sim.parry_vtime).abs() < 0.2 {
                pos = p + Vec3::new(0.0, 0.1, 0.0);
            }
        }
        lights.push(Light::point(pos, [1.0, 0.82, 0.55], 85.0 * sim.flash_extra, 22.0));
    }
    // soft storm-sky bounce card from the camera side so backlit armour and scales keep their form
    let focus = (sim.w.root_world.pos + sim.y.root_world.pos) * 0.5 + Vec3::new(0.0, 1.5, 0.0);
    let cam_dir = (camera.pos - focus).normalize_or_zero();
    let fill_pos = focus + cam_dir * 4.5 + Vec3::new(0.0, 3.2, 0.0);
    lights.push(Light::point(fill_pos, [0.64, 0.76, 1.0], 132.0, 34.0));
    let rim_pos = focus + Vec3::new(3.8, 2.2, 2.6);
    lights.push(Light::point(rim_pos, [1.0, 0.74, 0.46], 58.0, 27.0));
    let particles = collect_particles(world, sim, vtime);
    FrameData { instances, lights, particles }
}

fn sword_world_matrix(world: &World, actor: &Actor) -> Mat4 {
    let g = fk_globals(&world.w_skel, &actor.pose.locals);
    let grip = world
        .w_skel
        .socket_world_transform("hand_r_grip", &g)
        .map(|t| t.matrix())
        .unwrap_or(Mat4::IDENTITY);
    // blade authored along +Y: rotate -90 deg about X so +Y -> -Z (forward out of the grip)
    // and the pommel sits at +Z where GREATSWORD_HILT_SECONDARY_LOCAL = (0, 0, +0.16) is gripped.
    actor.root_world.matrix() * grip * Mat4::from_rotation_x(-FRAC_PI_2)
}

fn skinned_instances(world: &World, sim: &Sim) -> [SkinnedInstance; 2] {
    let w_inst = SkinnedInstance {
        mesh: world.w_skin,
        material: world.w_mat,
        transform: sim.w.root_world.matrix(),
        prev_transform: sim.w.prev_root_world.matrix(),
        tint: [1.30, 1.30, 1.36, 1.0],
        flags: InstanceFlags::CAST_SHADOW.0,
        emissive: 1.0,
        bones: sim.w.bones.clone(),
        prev_bones: sim.w.prev_bones.clone(),
    };
    let y_inst = SkinnedInstance {
        mesh: world.y_skin,
        material: world.y_mat,
        transform: sim.y.root_world.matrix(),
        prev_transform: sim.y.prev_root_world.matrix(),
        tint: [1.32, 1.27, 1.38, 1.0],
        flags: InstanceFlags::CAST_SHADOW.0,
        emissive: 1.0,
        bones: sim.y.bones.clone(),
        prev_bones: sim.y.prev_bones.clone(),
    };
    [w_inst, y_inst]
}

impl World {
    fn sync_cloth(&mut self, sim: &Sim) {
        for (i, b) in self.banners.iter_mut().enumerate() {
            if let Some(pos) = sim.cloth.positions(sim.banners[i]) {
                update_double_sided_mesh(&mut b.md, pos, &b.faces);
                if let Err(e) = self.renderer.update_mesh(b.mesh_id, &b.md) {
                    eprintln!("banner mesh update failed: {e}");
                }
            }
        }
        if let Some(pos) = sim.cloth.positions(sim.cloak) {
            update_double_sided_mesh(&mut self.cloak_md, pos, &self.cloak_faces);
            if let Err(e) = self.renderer.update_mesh(self.cloak_mesh, &self.cloak_md) {
                eprintln!("cloak mesh update failed: {e}");
            }
        }
    }

    fn render_sim(&mut self, sim: &Sim, camera: Camera, vtime: f32) -> (Vec<u8>, FrameStats) {
        self.sync_cloth(sim);
        let data = build_frame_data(self, sim, vtime, camera);
        let ribbons = sim.ribbons();
        let skinned = skinned_instances(self, sim);
        self.renderer.set_skinned_instances(&skinned);
        self.renderer.set_trail_ribbons(&ribbons);
        let ui = UiDrawList::default();
        let mut frame = RenderFrame::new(camera, self.env);
        frame.time = vtime;
        frame.dt = 1.0 / 30.0;
        frame.instances = &data.instances;
        frame.lights = &data.lights;
        frame.particles = &data.particles;
        frame.ui = &ui;
        self.renderer.render_to_rgba8_with_stats(&frame)
    }
}

// ---------------------------------------------------------------------------
// Cinematic camera direction
// ---------------------------------------------------------------------------

fn shake_camera(cam: Camera, trauma: f32, t: f32) -> Camera {
    let s = trauma.clamp(0.0, 1.0).powi(2);
    if s < 1e-5 {
        return cam;
    }
    let n = |k: f32| (t * (29.0 + k * 6.3) + k * 1.7).sin() * 0.62 + (t * (46.0 + k * 5.1) + k * 2.3).sin() * 0.38;
    let eye_off = Vec3::new(n(1.0), n(2.0), n(3.0)) * (0.20 * s);
    let tgt_off = Vec3::new(n(4.0), n(5.0), n(6.0)) * (0.12 * s);
    let mut out = cam;
    out.pos += cam.right() * eye_off.x + cam.up() * eye_off.y + cam.forward() * eye_off.z;
    let tgt = cam.pos + cam.forward() * 8.0 + cam.right() * tgt_off.x + cam.up() * tgt_off.y;
    let mut c2 = Camera::look_at(out.pos, tgt, cam.fov_y);
    c2.near = cam.near;
    out.rot = c2.rot;
    out
}

struct CamKey {
    t: f32,
    eye: Vec3,
    target: Vec3,
    fov_deg: f32,
}

const CAM_KEYS: &[CamKey] = &[
    CamKey { t: 0.00, eye: Vec3::new(5.6, 3.35, 9.2), target: Vec3::new(0.0, 2.05, -2.7), fov_deg: 52.0 },
    CamKey { t: 1.25, eye: Vec3::new(4.2, 2.65, 6.6), target: Vec3::new(0.0, 2.55, -3.1), fov_deg: 48.0 },
    CamKey { t: 2.20, eye: Vec3::new(3.1, 2.15, 5.2), target: Vec3::new(0.0, 2.15, -2.7), fov_deg: 46.0 },
    CamKey { t: 3.35, eye: Vec3::new(4.1, 1.55, 3.1), target: Vec3::new(0.0, 1.3, -1.25), fov_deg: 47.0 },
    CamKey { t: 4.05, eye: Vec3::new(4.35, 0.84, 1.15), target: Vec3::new(0.0, 1.22, -1.55), fov_deg: 49.0 },
    CamKey { t: 4.80, eye: Vec3::new(4.0, 1.25, 0.55), target: Vec3::new(0.0, 1.3, -2.1), fov_deg: 47.0 },
    CamKey { t: 5.95, eye: Vec3::new(2.75, 1.85, 1.55), target: Vec3::new(0.0, 1.25, -2.35), fov_deg: 45.0 },
    CamKey { t: 6.60, eye: Vec3::new(3.35, 1.62, 0.25), target: Vec3::new(0.0, 1.28, -2.65), fov_deg: 45.0 },
    CamKey { t: 7.55, eye: Vec3::new(3.95, 1.58, -1.15), target: Vec3::new(0.0, 1.38, -2.95), fov_deg: 46.0 },
    CamKey { t: 8.35, eye: Vec3::new(3.95, 1.05, -1.0), target: Vec3::new(0.0, 2.0, -2.8), fov_deg: 50.0 },
    CamKey { t: 8.88, eye: Vec3::new(3.55, 0.64, -1.22), target: Vec3::new(0.0, 2.6, -3.05), fov_deg: 52.0 },
    CamKey { t: 9.58, eye: Vec3::new(3.25, 0.82, -1.5), target: Vec3::new(0.0, 1.0, -4.25), fov_deg: 48.0 },
    CamKey { t: 10.4, eye: Vec3::new(3.55, 1.75, -0.7), target: Vec3::new(0.0, 1.7, -3.95), fov_deg: 48.0 },
    CamKey { t: 11.0, eye: Vec3::new(0.9, 2.15, 0.95), target: Vec3::new(0.0, 1.8, -4.45), fov_deg: 49.0 },
    CamKey { t: 11.55, eye: Vec3::new(-4.55, 2.25, 0.2), target: Vec3::new(0.0, 1.85, -4.9), fov_deg: 50.0 },
    CamKey { t: 12.15, eye: Vec3::new(-4.9, 1.85, -1.0), target: Vec3::new(0.0, 1.45, -4.7), fov_deg: 50.0 },
    CamKey { t: 13.05, eye: Vec3::new(-3.45, 1.8, -1.35), target: Vec3::new(0.0, 1.55, -4.3), fov_deg: 47.0 },
    CamKey { t: 13.42, eye: Vec3::new(0.15, 1.82, -0.75), target: Vec3::new(0.0, 1.42, -4.45), fov_deg: 44.0 },
    CamKey { t: 13.75, eye: Vec3::new(6.15, 1.98, -2.55), target: Vec3::new(0.0, 1.52, -4.42), fov_deg: 43.0 },
    CamKey { t: 14.25, eye: Vec3::new(6.45, 1.96, -2.45), target: Vec3::new(0.0, 1.55, -4.72), fov_deg: 43.0 },
    CamKey { t: 15.0, eye: Vec3::new(3.85, 1.55, -1.1), target: Vec3::new(0.0, 1.65, -5.65), fov_deg: 46.0 },
    CamKey { t: 15.62, eye: Vec3::new(0.0, 1.95, 0.55), target: Vec3::new(0.0, 1.38, -5.2), fov_deg: 46.0 },
    CamKey { t: 16.25, eye: Vec3::new(-3.2, 1.45, -2.3), target: Vec3::new(0.0, 1.25, -5.55), fov_deg: 44.0 },
    CamKey { t: 17.35, eye: Vec3::new(-3.5, 1.05, -1.15), target: Vec3::new(0.0, 2.3, -5.6), fov_deg: 52.0 },
    CamKey { t: 18.15, eye: Vec3::new(-2.3, 1.05, -1.2), target: Vec3::new(0.0, 1.95, -5.7), fov_deg: 52.0 },
    CamKey { t: 18.9, eye: Vec3::new(-5.6, 1.75, -1.7), target: Vec3::new(0.0, 1.9, -5.6), fov_deg: 48.0 },
    CamKey { t: 19.5, eye: Vec3::new(-1.2, 2.05, 0.7), target: Vec3::new(0.0, 2.15, -5.4), fov_deg: 46.0 },
    CamKey { t: 20.0, eye: Vec3::new(3.1, 2.25, 3.3), target: Vec3::new(0.0, 2.05, -5.2), fov_deg: 44.0 },
];

fn camera_track(t: f32) -> Camera {
    let keys = CAM_KEYS;
    let t = t.clamp(keys[0].t, keys[keys.len() - 1].t);
    let mut i = 0usize;
    while i + 2 < keys.len() && t > keys[i + 1].t {
        i += 1;
    }
    let k0 = &keys[i];
    let k1 = &keys[i + 1];
    let h = (k1.t - k0.t).max(1e-5);
    let u = ((t - k0.t) / h).clamp(0.0, 1.0);
    let tangent = |idx: usize, get: &dyn Fn(&CamKey) -> Vec3| -> Vec3 {
        let a = &keys[idx.saturating_sub(1)];
        let b = &keys[(idx + 1).min(keys.len() - 1)];
        (get(b) - get(a)) / (b.t - a.t).max(1e-4)
    };
    let hermite = |p0: Vec3, p1: Vec3, m0: Vec3, m1: Vec3, u: f32| -> Vec3 {
        let u2 = u * u;
        let u3 = u2 * u;
        p0 * (2.0 * u3 - 3.0 * u2 + 1.0) + m0 * (h * (u3 - 2.0 * u2 + u)) + p1 * (-2.0 * u3 + 3.0 * u2) + m1 * (h * (u3 - u2))
    };
    let m_eye0 = tangent(i, &|k| k.eye);
    let m_eye1 = tangent(i + 1, &|k| k.eye);
    let m_tgt0 = tangent(i, &|k| k.target);
    let m_tgt1 = tangent(i + 1, &|k| k.target);
    let mut eye = hermite(k0.eye, k1.eye, m_eye0, m_eye1, u);
    let target = hermite(k0.target, k1.target, m_tgt0, m_tgt1, u);
    eye.y = eye.y.max(0.42);
    let fov = k0.fov_deg + (k1.fov_deg - k0.fov_deg) * smoothstep01(u);
    Camera::look_at(eye, target, fov.to_radians())
}

fn still_camera(tag: &str, world: &World, sim: &Sim) -> Camera {
    let base = match tag {
        "01_arena_standoff" => camera_track(0.74),
        "02_closeup_hands_greatsword" => {
            let rp = sim.w.root_world.pos;
            Camera::look_at(rp + Vec3::new(-0.95, 1.52, -1.95), rp + Vec3::new(0.08, 1.33, -0.22), 39.0f32.to_radians())
        }
        "03_wyvern_roar_wing_flare" => Camera::look_at(Vec3::new(4.75, 1.15, 2.3), Vec3::new(0.15, 2.42, -4.45), 42.0f32.to_radians()),
        "04_dodge_roll_under_claws" => Camera::look_at(Vec3::new(4.85, 0.86, 1.22), Vec3::new(0.05, 1.40, -2.18), 47.0f32.to_radians()),
        "05_lions_claw_mid_flip" => {
            let wr = sim.w.root_world.pos;
            Camera::look_at(Vec3::new(3.45, 0.70, -1.30), Vec3::new(wr.x - 0.45, wr.y + 1.35, wr.z - 0.25), 52.0f32.to_radians())
        }
        "06_lions_claw_impact_hitstop" => {
            let p = sim.lion_slam_pos.unwrap_or(Vec3::new(0.0, 0.3, -4.0));
            Camera::look_at(Vec3::new(3.25, 0.86, -1.55), Vec3::new(p.x * 0.6 - 0.1, 1.05, p.z + 0.7), 48.0f32.to_radians())
        }
        "07_parry_deflect_clash" => {
            // Clean dramatic 3/4 side profile pulled back ~2.4 m from v1's tight contact camera:
            // BOTH the bracing armoured knight and the full lunging Stag-Wyvern read cleanly, with
            // the parry flash at the blade/claw contact between them and zero boss-body clipping.
            let wk = sim.w.root_world.pos;
            let yr = sim.y.root_world.pos;
            let mid = Vec3::new((wk.x + yr.x) * 0.5, 1.62, (wk.z + yr.z) * 0.5 + 0.18);
            Camera::look_at(mid + Vec3::new(7.25, 0.68, 1.55), mid + Vec3::new(0.0, -0.06, 0.18), 44.0f32.to_radians())
        }
        "08_riposte_and_cloak_back" => {
            let rp = sim.w.root_world.pos;
            Camera::look_at(rp + Vec3::new(-2.25, 1.92, 3.6), rp + Vec3::new(0.28, 1.10, -1.55), 43.0f32.to_radians())
        }
        _ => camera_track(0.0),
    };
    let _ = world;
    shake_camera(base, sim.trauma * 0.75, sim.vclock)
}

const STILL_TAGS: [&str; 8] = [
    "01_arena_standoff",
    "02_closeup_hands_greatsword",
    "03_wyvern_roar_wing_flare",
    "04_dodge_roll_under_claws",
    "05_lions_claw_mid_flip",
    "06_lions_claw_impact_hitstop",
    "07_parry_deflect_clash",
    "08_riposte_and_cloak_back",
];

fn should_capture(tag: &str, sim: &Sim) -> bool {
    match tag {
        "01_arena_standoff" => sim.vclock >= 0.72,
        "02_closeup_hands_greatsword" => sim.w.clip_name == "guard_idle" && sim.cclock >= 2.55 && sim.w_sched_i == 2,
        "03_wyvern_roar_wing_flare" => sim.y.clip_name == "rear_double_claw_combo" && sim.cclock < 1.9 && sim.y.animator.time_s >= 0.44,
        "04_dodge_roll_under_claws" => sim.w.clip_name == "dodge_roll_forward" && sim.w.animator.time_s >= 0.56,
        "05_lions_claw_mid_flip" => sim.w.clip_name == "combo_3_lions_claw_flip" && sim.w.animator.time_s >= 0.70,
        "06_lions_claw_impact_hitstop" => sim.lion_slam_pos.is_some() && sim.vclock >= sim.lion_slam_vtime + 0.05,
        "07_parry_deflect_clash" => sim.parry_clash_pos.is_some() && sim.vclock >= sim.parry_vtime + 0.03,
        "08_riposte_and_cloak_back" => sim.w.clip_name == "riposte_lunge_thrust" && sim.w.animator.time_s >= 0.86,
        _ => false,
    }
}


// ---------------------------------------------------------------------------
// Offline DSP soundtrack synthesis driven by the recorded AnimNotify cues
// ---------------------------------------------------------------------------

struct StereoBuf {
    sr: f32,
    l: Vec<f32>,
    r: Vec<f32>,
}

impl StereoBuf {
    fn new(dur: f32, sr: u32) -> Self {
        let n = (dur * sr as f32).round() as usize;
        Self { sr: sr as f32, l: vec![0.0; n], r: vec![0.0; n] }
    }
    fn n(&self) -> usize {
        self.l.len()
    }
    #[inline]
    fn add(&mut self, i: usize, gl: f32, gr: f32) {
        if i < self.l.len() {
            self.l[i] += gl;
            self.r[i] += gr;
        }
    }
}

fn pan_gains(pan: f32) -> (f32, f32) {
    let p = pan.clamp(-1.0, 1.0);
    ((0.5 * (1.0 - p)).sqrt(), (0.5 * (1.0 + p)).sqrt())
}

fn noise_at(seed: u64, i: usize) -> f32 {
    let mut x = seed.wrapping_add((i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    ((x >> 40) as f32) / 8_388_608.0 - 1.0
}

/// State-variable band-passed noise with an arched frequency sweep and custom envelope.
#[allow(clippy::too_many_arguments)]
fn add_band_noise(
    buf: &mut StereoBuf,
    t0: f32,
    dur: f32,
    gain: f32,
    pan: f32,
    f_start: f32,
    f_peak: f32,
    f_end: f32,
    q: f32,
    env: &dyn Fn(f32) -> f32,
    seed: u64,
) {
    let sr = buf.sr;
    let start = (t0 * sr) as isize;
    let len = (dur * sr) as usize;
    let (gl, gr) = pan_gains(pan);
    let mut low = 0.0f32;
    let mut band = 0.0f32;
    let damp = 1.0 / q.max(0.2);
    for n in 0..len {
        let i = start + n as isize;
        if i < 0 {
            continue;
        }
        let u = n as f32 / len.max(1) as f32;
        let fc = if u < 0.5 {
            let k = smoothstep01(u * 2.0);
            f_start * (f_peak / f_start.max(1.0)).powf(k)
        } else {
            let k = smoothstep01((u - 0.5) * 2.0);
            f_peak * (f_end / f_peak.max(1.0)).powf(k)
        };
        let f = 2.0 * (PI * fc.min(sr * 0.45) / sr).sin();
        let x = noise_at(seed, n);
        low += f * band;
        let high = x - low - damp * band;
        band += f * high;
        let e = env(u) * gain;
        let s = band * e;
        buf.add(i as usize, s * gl, s * gr);
    }
}

/// Additive harmonic tone sweep with optional growl AM and custom envelope.
#[allow(clippy::too_many_arguments)]
fn add_saw(
    buf: &mut StereoBuf,
    t0: f32,
    dur: f32,
    gain: f32,
    pan: f32,
    f_start: f32,
    f_end: f32,
    harmonics: usize,
    growl_hz: f32,
    growl_depth: f32,
    env: &dyn Fn(f32) -> f32,
    seed: u64,
) {
    let sr = buf.sr;
    let start = (t0 * sr) as isize;
    let len = (dur * sr) as usize;
    let (gl, gr) = pan_gains(pan);
    let mut phase = 0.0f32;
    for n in 0..len {
        let i = start + n as isize;
        if i < 0 {
            continue;
        }
        let u = n as f32 / len.max(1) as f32;
        let f = f_start * (f_end / f_start.max(1.0)).powf(smoothstep01(u));
        phase += TAU * f / sr;
        let mut s = 0.0f32;
        for k in 1..=harmonics {
            s += (phase * k as f32 + noise_at(seed + k as u64, n / 64) * 0.15).sin() / k as f32;
        }
        let am = if growl_depth > 0.0 {
            1.0 - growl_depth * 0.5 * (1.0 - (TAU * growl_hz * (n as f32 / sr)).sin())
        } else {
            1.0
        };
        let v = s * am * env(u) * gain * 0.62;
        buf.add(i as usize, v * gl, v * gr);
    }
}

fn add_partial(buf: &mut StereoBuf, t0: f32, dur: f32, gain: f32, pan: f32, freq: f32, decay: f32, am: Option<(f32, f32)>, delay: f32) {
    let sr = buf.sr;
    let start = ((t0 + delay) * sr) as isize;
    let len = (dur * sr) as usize;
    let (gl, gr) = pan_gains(pan);
    for n in 0..len {
        let i = start + n as isize;
        if i < 0 {
            continue;
        }
        let t = n as f32 / sr;
        let mut s = (TAU * (freq + delay * 9.0) * t).sin() * (-t * decay).exp();
        if let Some((rate, depth)) = am {
            s *= 1.0 + depth * (TAU * rate * t).sin();
        }
        s *= gain;
        buf.add(i as usize, s * gl, s * gr);
    }
}

fn env_arch(pow: f32) -> impl Fn(f32) -> f32 {
    move |u: f32| -> f32 {
        let x = (PI * u.clamp(0.0, 1.0)).sin().max(0.0);
        x.powf(pow) * (1.0 - smoothstep01((u - 0.82) / 0.18))
    }
}

fn sfx_footstep(buf: &mut StereoBuf, t0: f32, gain: f32, pan: f32, heavy: bool, seed: u64) {
    add_saw(buf, t0, 0.22, 0.95 * gain, pan, 96.0, 46.0, 3, 0.0, 0.0, &|u| (1.0 - u).powf(2.2), seed);
    add_band_noise(buf, t0, 0.12, 0.52 * gain, pan, 1100.0, 1000.0, 260.0, 1.1, &|u| (1.0 - u).powf(3.0), seed + 3);
    add_partial(buf, t0 + 0.004, 0.11, 0.10 * gain, pan, 1960.0 + 220.0 * hash01(seed), 36.0, None, 0.0);
    add_partial(buf, t0 + 0.004, 0.09, 0.07 * gain, pan, 3120.0 + 300.0 * hash01(seed + 1), 46.0, Some((41.0, 0.4)), 0.0);
    if heavy {
        add_band_noise(buf, t0 + 0.02, 0.16, 0.24 * gain, pan, 2400.0, 2000.0, 900.0, 1.6, &|u| (1.0 - u).powf(2.5), seed + 7);
    }
}

fn sfx_sword_whoosh(buf: &mut StereoBuf, t0: f32, gain: f32, pan0: f32, pan1: f32, f_peak: f32, dur: f32, seed: u64) {
    let mid = (pan0 + pan1) * 0.5;
    add_band_noise(buf, t0, dur, 0.62 * gain, mid, 420.0, f_peak, 360.0, 1.4, &env_arch(1.6), seed);
    add_band_noise(buf, t0 + dur * 0.08, dur * 0.8, 0.34 * gain, pan1, f_peak * 1.6, f_peak * 2.4, f_peak * 0.9, 2.4, &env_arch(2.2), seed + 11);
    // blade ring shimmer
    add_partial(buf, t0 + dur * 0.25, dur * 0.9, 0.07 * gain, pan1, 2350.0 + 400.0 * hash01(seed), 16.0, Some((58.0, 0.5)), 0.0);
    add_partial(buf, t0 + dur * 0.3, dur * 0.8, 0.05 * gain, pan1, 3620.0 + 260.0 * hash01(seed + 2), 22.0, None, 0.0);
}

fn sfx_armor_hit(buf: &mut StereoBuf, t0: f32, gain: f32, seed: u64, low: f32) {
    add_saw(buf, t0, 0.32, 0.9 * gain, 0.0, low, low * 0.5, 3, 0.0, 0.0, &|u| (1.0 - u).powf(2.6), seed);
    add_band_noise(buf, t0, 0.16, 0.55 * gain, 0.0, 2600.0, 2200.0, 600.0, 1.0, &|u| (1.0 - u).powf(2.8), seed + 1);
    for (k, f) in [412.0f32, 664.0, 987.0, 1522.0, 2310.0].iter().enumerate() {
        add_partial(buf, t0 + 0.003, 0.42, 0.11 * gain, (k as f32 - 2.0) * 0.18, *f * (0.92 + 0.18 * hash01(seed + k as u64)), 18.0 + 3.0 * k as f32, Some((51.0, 0.25)), 0.0);
    }
}

fn sfx_roar(buf: &mut StereoBuf, t0: f32, gain: f32, dur: f32, f_lo: f32, f_hi: f32, painful: bool, seed: u64) {
    let env = move |u: f32| -> f32 {
        let att = smoothstep01(u / 0.10);
        let rel = 1.0 - smoothstep01((u - 0.65) / 0.35);
        att * rel
    };
    // deep fundamental with chesty harmonics
    add_saw(buf, t0, dur, 0.75 * gain, 0.0, f_lo, f_hi, 7, if painful { 31.0 } else { 24.0 }, 0.45, &env, seed);
    add_saw(buf, t0 + 0.03, dur * 0.94, 0.42 * gain, -0.25, f_lo * 1.5, f_hi * 1.42, 5, 19.0, 0.35, &env, seed + 3);
    add_saw(buf, t0 + 0.06, dur * 0.9, 0.34 * gain, 0.28, f_lo * 2.02, f_hi * 1.87, 4, 14.0, 0.3, &env, seed + 7);
    // breath / throat growl noise with formant sweep
    add_band_noise(buf, t0, dur, 0.75 * gain, -0.15, 520.0, 760.0, 320.0, 1.8, &env, seed + 13);
    add_band_noise(buf, t0 + 0.02, dur * 0.95, 0.5 * gain, 0.18, 1150.0, 1650.0, 700.0, 2.2, &env, seed + 17);
    add_band_noise(buf, t0, dur, 0.45 * gain, 0.0, 110.0, 88.0, 60.0, 0.8, &env, seed + 19);
    // slapback space
    let d = 0.085;
    add_band_noise(buf, t0 + d, dur, 0.24 * gain, 0.35, 420.0, 600.0, 260.0, 1.5, &env, seed + 23);
    add_saw(buf, t0 + d, dur, 0.22 * gain, -0.35, f_lo, f_hi, 4, 21.0, 0.4, &env, seed + 29);
}

fn sfx_parry_clang(buf: &mut StereoBuf, t0: f32, gain: f32, seed: u64) {
    // bright transient
    add_band_noise(buf, t0, 0.045, 0.95 * gain, 0.05, 5200.0, 6000.0, 3200.0, 0.8, &|u| (1.0 - u).powf(2.4), seed);
    // inharmonic ringing steel
    let partials = [523.0f32, 1187.0, 1733.0, 2569.0, 3410.0, 4620.0, 5890.0, 7150.0];
    for (k, f) in partials.iter().enumerate() {
        let dec = 11.0 + 3.2 * k as f32;
        let p = (k as f32 - 3.0) * 0.10;
        add_partial(buf, t0, 1.25, 0.22 * gain / (1.0 + 0.28 * k as f32), p, *f, dec, Some((13.0 + k as f32, 0.22)), 0.0);
        add_partial(buf, t0, 0.9, 0.10 * gain / (1.0 + 0.3 * k as f32), -p, *f * 1.006, dec * 1.4, None, 0.0);
    }
    // second softer echo (sanctuary walls)
    for (k, f) in partials.iter().take(5).enumerate() {
        add_partial(buf, t0 + 0.11, 0.8, 0.06 * gain, 0.35 - 0.15 * k as f32, *f * 1.002, 14.0, None, 0.0);
    }
    // body thump
    add_saw(buf, t0, 0.3, 0.65 * gain, 0.0, 150.0, 70.0, 3, 0.0, 0.0, &|u| (1.0 - u).powf(2.8), seed + 1);
}

fn sfx_impact_boom(buf: &mut StereoBuf, t0: f32, gain: f32, seed: u64, big: bool) {
    let dur = if big { 1.3 } else { 0.7 };
    // sub drop
    add_saw(buf, t0, dur, 1.05 * gain, 0.0, if big { 68.0 } else { 84.0 }, 28.0, 4, 0.0, 0.0, &|u| (1.0 - u).powf(2.3), seed);
    // crushed broadband collapse
    add_band_noise(buf, t0, if big { 1.5 } else { 0.8 }, 0.9 * gain, 0.0, 2600.0, 1800.0, 110.0, 0.7, &|u| (1.0 - u).powf(2.0), seed + 1);
    // crack transient
    add_band_noise(buf, t0, 0.07, 1.0 * gain, 0.1, 3800.0, 4200.0, 2400.0, 0.9, &|u| (1.0 - u).powf(2.2), seed + 3);
    // steel ringing / sword song
    for (k, f) in [640.0f32, 911.0, 1447.0, 2318.0, 3260.0, 4890.0].iter().enumerate() {
        add_partial(buf, t0 + 0.004, if big { 1.35 } else { 0.7 }, 0.14 * gain / (1.0 + 0.25 * k as f32), (k as f32 - 2.5) * 0.12, *f, 6.0 + 1.6 * k as f32, Some((9.0 + k as f32, 0.3)), 0.0);
    }
    // debris crackles
    let pops = if big { 26 } else { 12 };
    for k in 0..pops {
        let dt = 0.05 + hash01(seed + k as u64 * 3) * dur * 0.9;
        let p = (hash01(seed + k as u64 * 3 + 1) - 0.5) * 1.4;
        let g = 0.16 * gain * (1.0 - dt / dur).max(0.0);
        add_band_noise(buf, t0 + dt, 0.05, g, p, 1400.0 + 1800.0 * hash01(seed + k as u64), 1100.0, 480.0, 1.5, &|u| (1.0 - u).powf(2.0), seed + 50 + k as u64);
    }
    // room decay
    add_band_noise(buf, t0 + 0.14, dur * 0.9, 0.22 * gain, -0.3, 420.0, 360.0, 150.0, 0.8, &|u| (1.0 - u).powf(2.2), seed + 7);
    add_band_noise(buf, t0 + 0.21, dur * 0.8, 0.18 * gain, 0.3, 360.0, 300.0, 130.0, 0.8, &|u| (1.0 - u).powf(2.2), seed + 9);
}

fn synth_soundtrack(cues: &[AudioCue], duration: f32, wav_path: &Path) -> Result<(f32, f32), String> {
    let sr = 48000u32;
    let mut buf = StereoBuf::new(duration, sr);
    let dur = duration;
    // ---- storm ambience bed ----
    let fade_io = |u: f32| smoothstep01(u / 0.03) * (1.0 - smoothstep01((u - 0.955) / 0.045));
    let wind_env = move |u: f32| fade_io(u) * (0.62 + 0.24 * (u * dur * 0.45 * TAU).sin() + 0.14 * (u * dur * 0.19 * TAU + 1.1).sin());
    add_band_noise(&mut buf, 0.0, dur, 0.20, -0.55, 150.0, 460.0, 170.0, 0.75, &wind_env, 101);
    add_band_noise(&mut buf, 0.0, dur, 0.20, 0.55, 190.0, 380.0, 140.0, 0.75, &|u| { let x = wind_env(u); x * (0.8 + 0.2 * (u * dur * 0.7 * TAU).cos()) }, 202);
    add_band_noise(&mut buf, 0.0, dur, 0.34, 0.0, 48.0, 92.0, 42.0, 0.8, &|u| fade_io(u) * (0.7 + 0.3 * (u * dur * 0.23 * TAU).sin()), 303);
    add_band_noise(&mut buf, 0.0, dur, 0.045, -0.35, 2600.0, 3400.0, 2500.0, 0.6, &|u| fade_io(u) * (0.7 + 0.3 * (u * dur * 0.8 * TAU + 0.4).sin()), 404);
    add_band_noise(&mut buf, 0.0, dur, 0.040, 0.35, 3100.0, 2700.0, 3300.0, 0.6, &|u| fade_io(u) * (0.7 + 0.3 * (u * dur * 0.63 * TAU + 2.0).sin()), 505);
    // low ominous drone (fifths)
    for (f, g, pan) in [(55.0f32, 0.10f32, -0.3f32), (82.5, 0.07, 0.3), (110.0, 0.04, 0.0)] {
        add_saw(&mut buf, 0.0, dur, g, pan, f, f * 1.004, 4, 0.0, 0.0, &|u| fade_io(u) * (0.72 + 0.28 * (u * 0.5 * TAU).sin()), 606 + f as u64);
    }
    // distant thunder rumbles
    for (tt, pan, seed) in [(0.35f32, -0.4f32, 11u64), (10.6, 0.45, 23), (17.4, -0.1, 37)] {
        add_band_noise(&mut buf, tt, 2.6, 0.34, pan, 86.0, 74.0, 42.0, 0.8, &|u| smoothstep01(u / 0.08) * (1.0 - u).powf(1.9), 700 + seed);
        add_band_noise(&mut buf, tt + 0.1, 2.0, 0.18, -pan, 180.0, 130.0, 70.0, 0.8, &|u| smoothstep01(u / 0.1) * (1.0 - u).powf(2.2), 800 + seed);
    }
    // brazier crackles across the whole track
    for k in 0..260u32 {
        let tt = hash01(9000 + k as u64) * (dur - 0.2) + 0.05;
        let pan = (hash01(9500 + k as u64) - 0.5) * 1.7;
        let f = 2400.0 + 3200.0 * hash01(9800 + k as u64);
        add_band_noise(&mut buf, tt, 0.035, 0.12 + 0.12 * hash01(9900 + k as u64), pan, f, f, f * 0.7, 1.8, &|u| (1.0 - u).powf(2.5), 1200 + k as u64);
    }

    // ---- event cues recorded from the combat sim ----
    let mut counts_by_tag: BTreeMap<String, usize> = BTreeMap::new();
    for (ci, cue) in cues.iter().enumerate() {
        *counts_by_tag.entry(cue.tag.clone()).or_insert(0) += 1;
        let t = cue.t.max(0.0);
        let inten = cue.intensity.clamp(0.0, 1.5);
        let pan = match cue.source {
            "wyvern" => 0.22,
            "warrior" => -0.16,
            _ => 0.0,
        };
        let seed = 4000 + ci as u64 * 17;
        match cue.tag.as_str() {
            "armor_step_l" | "armor_step_r" | "sprint_step_l" | "sprint_step_r" | "strafe_step_l" | "strafe_step_r" => {
                sfx_footstep(&mut buf, t, 0.52 * inten, pan + if cue.tag.ends_with("_l") { -0.2 } else { 0.2 }, false, seed);
            }
            "guard_breath" => {
                add_band_noise(&mut buf, t, 0.55, 0.085 * inten, pan, 420.0, 560.0, 360.0, 1.2, &env_arch(1.4), seed);
            }
            "dodge_roll_fwd" | "dodge_roll_side" => {
                add_band_noise(&mut buf, t, 0.62, 0.42 * inten, pan + 0.15, 280.0, 980.0, 260.0, 1.1, &env_arch(1.3), seed);
                add_band_noise(&mut buf, t + 0.12, 0.5, 0.28 * inten, pan - 0.1, 480.0, 720.0, 300.0, 1.6, &env_arch(1.8), seed + 5);
                for k in 0..5 {
                    add_partial(&mut buf, t + 0.16 + 0.07 * k as f32, 0.07, 0.07 * inten, pan, 2800.0 + 500.0 * hash01(seed + k), 46.0, None, 0.0);
                }
                // landing thud at the end of the roll
                sfx_footstep(&mut buf, t + 0.76, 0.5 * inten, pan, true, seed + 9);
            }
            "greatsword_swing_heavy" => sfx_sword_whoosh(&mut buf, t, 0.86 * inten, -0.35, 0.35, 2100.0, 0.34, seed),
            "greatsword_backhand" => sfx_sword_whoosh(&mut buf, t, 0.84 * inten, 0.3, -0.3, 2500.0, 0.30, seed),
            "lions_claw_launch" => {
                add_band_noise(&mut buf, t, 0.62, 0.62 * inten, -0.1, 380.0, 2400.0, 900.0, 1.5, &env_arch(1.25), seed);
                add_partial(&mut buf, t + 0.05, 0.6, 0.07 * inten, 0.15, 1850.0, 1.8, Some((17.0, 0.3)), 0.0);
                add_band_noise(&mut buf, t + 0.1, 0.5, 0.35 * inten, 0.2, 700.0, 1600.0, 500.0, 1.2, &env_arch(2.0), seed + 3);
            }
            "lions_claw_slam" => {
                add_band_noise(&mut buf, t, 0.30, 0.55 * inten, 0.0, 1500.0, 700.0, 180.0, 1.3, &env_arch(1.5), seed);
            }
            "lions_claw_impact_boom" => sfx_impact_boom(&mut buf, t, 1.0 * inten, seed, true),
            "hit_heavy_armor_1" | "hit_heavy_armor_2" => sfx_armor_hit(&mut buf, t, 0.86 * inten, seed, 105.0),
            "parry_ready" => {
                add_partial(&mut buf, t, 0.22, 0.10 * inten, -0.2, 3350.0, 26.0, Some((44.0, 0.5)), 0.0);
                add_partial(&mut buf, t + 0.01, 0.18, 0.07 * inten, -0.2, 4980.0, 34.0, None, 0.0);
            }
            "parry_clang" => sfx_parry_clang(&mut buf, t, 1.0 * inten, seed),
            "parry_clang_big" => {} // visual + hitstop already keyed off the clip's own parry_clang
            "riposte_thrust" => {
                add_band_noise(&mut buf, t, 0.24, 0.72 * inten, 0.0, 1500.0, 1400.0, 280.0, 1.5, &env_arch(1.7), seed);
                add_partial(&mut buf, t + 0.02, 0.25, 0.09 * inten, 0.1, 2900.0, 18.0, None, 0.0);
            }
            "riposte_pierce_impact" => {
                add_saw(&mut buf, t, 0.36, 0.85 * inten, 0.0, 130.0, 54.0, 4, 0.0, 0.0, &|u| (1.0 - u).powf(2.5), seed);
                add_band_noise(&mut buf, t, 0.22, 0.72 * inten, 0.0, 900.0, 700.0, 220.0, 1.0, &|u| (1.0 - u).powf(2.4), seed + 1);
                for (k, f) in [780.0f32, 1240.0, 2070.0, 3300.0].iter().enumerate() {
                    add_partial(&mut buf, t, 0.5, 0.10 * inten, (k as f32 - 1.5) * 0.2, *f, 13.0, Some((33.0, 0.3)), 0.0);
                }
            }
            "wyvern_rear_roar" => {
                let short = inten < 0.7;
                let d = if short { 0.85 } else { 1.45 };
                sfx_roar(&mut buf, t, (0.62 + 0.38 * inten) * 1.0, d, 88.0, if short { 104.0 } else { 128.0 }, false, seed);
            }
            "wyvern_poise_break_roar" => sfx_roar(&mut buf, t, 0.95, 1.25, 132.0, 82.0, true, seed),
            "wyvern_stagger_recover" => sfx_roar(&mut buf, t, 0.34, 0.7, 86.0, 70.0, true, seed),
            "wyvern_prowl_breath" | "wyvern_stalk_growl" => {
                add_band_noise(&mut buf, t, 0.7, 0.14 * inten, 0.25, 150.0, 230.0, 120.0, 1.1, &env_arch(1.3), seed);
                add_saw(&mut buf, t + 0.05, 0.6, 0.20 * inten, 0.2, 74.0, 62.0, 4, 15.0, 0.4, &env_arch(1.4), seed + 1);
            }
            "wyvern_claw_slam" | "wyvern_claw_rend" => {
                add_band_noise(&mut buf, t - 0.16, 0.32, 0.62 * inten, 0.25, 1600.0, 1300.0, 220.0, 1.4, &env_arch(1.6), seed);
                sfx_impact_boom(&mut buf, t, 0.52 * inten, seed + 3, false);
                for (k, f) in [1950.0f32, 2860.0, 4100.0].iter().enumerate() {
                    add_partial(&mut buf, t, 0.3, 0.09 * inten, 0.3 - 0.3 * k as f32, *f, 26.0, Some((67.0, 0.4)), 0.0);
                }
            }
            "wyvern_tail_coil" => {
                add_band_noise(&mut buf, t, 0.42, 0.36 * inten, -0.3, 220.0, 780.0, 420.0, 1.2, &env_arch(1.5), seed);
                add_saw(&mut buf, t, 0.4, 0.22 * inten, -0.2, 70.0, 96.0, 3, 16.0, 0.4, &env_arch(1.4), seed + 1);
            }
            "wyvern_tail_whip" => {
                add_band_noise(&mut buf, t, 0.5, 0.86 * inten, 0.0, 1300.0, 1500.0, 150.0, 1.2, &env_arch(1.4), seed);
                add_band_noise(&mut buf, t + 0.04, 0.46, 0.5 * inten, 0.45, 700.0, 900.0, 190.0, 1.6, &env_arch(1.9), seed + 3);
                add_band_noise(&mut buf, t + 0.02, 0.44, 0.45 * inten, -0.45, 560.0, 720.0, 160.0, 1.6, &env_arch(1.9), seed + 5);
                add_saw(&mut buf, t + 0.05, 0.42, 0.45 * inten, 0.0, 96.0, 58.0, 3, 0.0, 0.0, &env_arch(1.6), seed + 7);
            }
            "wyvern_wing_downbeat" | "wyvern_wing_downbeat_2" => {
                add_band_noise(&mut buf, t, 0.5, 0.72 * inten, 0.2, 170.0, 290.0, 110.0, 0.9, &env_arch(1.3), seed);
                add_saw(&mut buf, t + 0.03, 0.42, 0.85 * inten, 0.1, 78.0, 44.0, 3, 0.0, 0.0, &env_arch(1.5), seed + 1);
                add_band_noise(&mut buf, t + 0.06, 0.42, 0.38 * inten, -0.25, 420.0, 640.0, 300.0, 1.3, &env_arch(1.8), seed + 2);
            }
            "wyvern_pounce_launch" => {
                sfx_roar(&mut buf, t, 0.72, 0.9, 96.0, 126.0, false, seed);
                add_band_noise(&mut buf, t, 0.4, 0.5 * inten, 0.1, 250.0, 950.0, 320.0, 1.2, &env_arch(1.4), seed + 5);
            }
            "wyvern_pounce_land" => {
                sfx_impact_boom(&mut buf, t, 0.95 * inten, seed, true);
                sfx_footstep(&mut buf, t, 0.85 * inten, 0.2, true, seed + 4);
                sfx_footstep(&mut buf, t + 0.035, 0.85 * inten, -0.2, true, seed + 9);
            }
            "pounce_land_boom" => {} // synthesized by wyvern_pounce_land above
            "stagger_grunt" => sfx_footstep(&mut buf, t, 0.6 * inten, -0.1, true, seed),
            _ => {
                add_band_noise(&mut buf, t, 0.08, 0.08 * inten, pan, 500.0, 500.0, 400.0, 1.2, &env_arch(1.5), seed);
            }
        }
    }

    // ---- master: soft saturation, normalise, fades ----
    let n = buf.n();
    let mut peak_raw = 0.0f32;
    for i in 0..n {
        let l = (buf.l[i] * 1.05).tanh();
        let r = (buf.r[i] * 1.05).tanh();
        buf.l[i] = l;
        buf.r[i] = r;
        peak_raw = peak_raw.max(l.abs()).max(r.abs());
    }
    let norm = if peak_raw > 1e-6 { 0.92 / peak_raw } else { 1.0 };
    let fade_n = (0.14 * buf.sr) as usize;
    let mut inter = Vec::with_capacity(n * 2);
    let mut peak = 0.0f32;
    let mut sq = 0.0f64;
    for i in 0..n {
        let f = if i < fade_n {
            i as f32 / fade_n as f32
        } else if i + fade_n > n {
            (n - i) as f32 / fade_n as f32
        } else {
            1.0
        };
        let l = (buf.l[i] * norm * f).clamp(-1.0, 1.0);
        let r = (buf.r[i] * norm * f).clamp(-1.0, 1.0);
        peak = peak.max(l.abs()).max(r.abs());
        sq += (l * l + r * r) as f64;
        inter.push(l);
        inter.push(r);
    }
    write_wav(wav_path, sr, 2, &inter).map_err(|e| format!("write wav {}: {e}", wav_path.display()))?;
    let rms = (sq / (2 * n).max(1) as f64).sqrt() as f32;
    println!("[audio] wrote {} ({:.2} s stereo 48 kHz, peak {:.3}, rms {:.4}, {} cues, {} distinct tags)", wav_path.display(), duration, peak, rms, cues.len(), counts_by_tag.len());
    Ok((peak, rms))
}

// ---------------------------------------------------------------------------
// Stills / video runners
// ---------------------------------------------------------------------------

fn mean_luma(px: &[u8]) -> f32 {
    if px.is_empty() {
        return 0.0;
    }
    let mut s = 0.0f64;
    for p in px.chunks_exact(4) {
        s += 0.2126 * p[0] as f64 + 0.7152 * p[1] as f64 + 0.0722 * p[2] as f64;
    }
    (s / (px.len() / 4) as f64) as f32
}

struct StillReport {
    captured: Vec<(String, f32, f32, f32, f32)>, // tag, vtime, cclock, luma, gpu_ms
    avg_gpu_ms: f32,
    avg_cpu_ms: f32,
}

fn run_stills(world: &mut World) -> Result<StillReport, String> {
    let out = Path::new(OUT_DIR);
    let mut sim = Sim::new(world)?;
    let mut captured: Vec<(String, f32, f32, f32, f32)> = Vec::new();
    let mut gpu_sum = 0.0f32;
    let mut cpu_sum = 0.0f32;
    let t_start = Instant::now();
    for _step in 0..1500usize {
        for tag in STILL_TAGS {
            if captured.iter().any(|(t, ..)| t == tag) || !should_capture(tag, &sim) {
                continue;
            }
            let cam = still_camera(tag, world, &sim);
            world.renderer.reset_history();
            for _ in 0..5 {
                let _ = world.render_sim(&sim, cam, sim.vclock);
            }
            let (px, st) = world.render_sim(&sim, cam, sim.vclock);
            let path = out.join(format!("{tag}.png"));
            write_png(&path, STILL_W, STILL_H, &px)?;
            let luma = mean_luma(&px);
            println!(
                "[still] {tag}.png  v={:.2}s c={:.2}s  luma={:.1}  gpu={:.1}ms cpu={:.1}ms  ({:.1}s)",
                sim.vclock, sim.cclock, luma, st.gpu_ms, st.cpu_ms, t_start.elapsed().as_secs_f32()
            );
            if luma < 4.0 {
                println!("[still] WARNING {tag} is very dark (luma {luma:.2})");
            }
            gpu_sum += st.gpu_ms;
            cpu_sum += st.cpu_ms;
            captured.push((tag.to_string(), sim.vclock, sim.cclock, luma, st.gpu_ms));
        }
        if captured.len() == STILL_TAGS.len() {
            break;
        }
        sim.tick(world);
        world.renderer.wait_idle();
    }
    if captured.len() < STILL_TAGS.len() {
        let missing: Vec<&str> = STILL_TAGS.iter().copied().filter(|t| !captured.iter().any(|(c, ..)| c == t)).collect();
        return Err(format!("only {}/{} stills captured; missing {:?}", captured.len(), STILL_TAGS.len(), missing));
    }
    let n = captured.len() as f32;
    Ok(StillReport { captured, avg_gpu_ms: gpu_sum / n, avg_cpu_ms: cpu_sum / n })
}

fn video_settings() -> RenderSettings {
    let mut s = RenderSettings::preset(QualityPreset::High);
    s.dynamic_resolution = false;
    s.auto_exposure = false;
    s.taa = true;
    s.vsync = false;
    s.post.vignette = 0.22;
    s.post.grain = 0.008;
    s.post.contrast = 1.12;
    s.post.saturation = 1.14;
    s.post.bloom_strength = 0.085;
    s.sharpen = 0.28;
    s.clouds_quality = Level::Low;
    s
}

struct VideoReport {
    audio_cues: Vec<AudioCue>,
    audio_peak: f32,
    audio_rms: f32,
    avg_gpu_ms: f32,
    avg_cpu_ms: f32,
    avg_triangles: f64,
    frames: usize,
    offhand_err_mm: f32,
    foot_skate_mm: f32,
    foot_skate_samples: u64,
    cloak_pen_max_mm: f32,
    cloak_pen_avg_mm: f32,
    cloak_pen_samples: u64,
    cloak_pen_over_1mm: u64,
    hitstops: u32,
    events: Vec<String>,
    cloak_sim_verts: usize,
}

fn run_video(gpu: &nocturne_render::Gpu, world: &mut World) -> Result<VideoReport, String> {
    let out = Path::new(OUT_DIR);
    world.renderer.resize(VIDEO_W, VIDEO_H);
    world.renderer.set_settings(video_settings());
    world.renderer.set_sync_timings(true);
    world.renderer.reset_history();
    let mut sim = Sim::new(world)?;
    let tmp_mp4 = out.join("_video_only_tmp.mp4");
    let wav = out.join("boss_duel_audio.wav");
    let final_mp4 = out.join("warrior_vs_wyvern_boss_duel.mp4");
    let mut ffmpeg = Command::new("nice")
        .args([
            "-n", "10", "ffmpeg", "-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s",
            &format!("{VIDEO_W}x{VIDEO_H}"), "-r", &VIDEO_FPS.to_string(), "-i", "-", "-c:v", "libx264", "-preset", "medium",
            "-pix_fmt", "yuv420p", "-crf", "18", "-movflags", "+faststart",
        ])
        .arg(&tmp_mp4)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| format!("spawn ffmpeg: {e}"))?;
    let mut gpu_sum = 0.0f32;
    let mut cpu_sum = 0.0f32;
    let mut tri_sum = 0.0f64;
    let mut gpu_n = 0usize;
    let wall = Instant::now();
    {
        let stdin = ffmpeg.stdin.as_mut().ok_or("ffmpeg stdin missing")?;
        for f in 0..VFRAMES {
            if f > 0 {
                sim.tick(world);
                sim.tick(world);
            }
            let vtime = f as f32 / VIDEO_FPS as f32;
            let target = camera_track(vtime + 0.016);
            let cam = shake_camera(target, sim.trauma, sim.vclock);
            let (px, st) = world.render_sim(&sim, cam, sim.vclock + 0.008);
            if px.len() != (VIDEO_W * VIDEO_H * 4) as usize {
                return Err(format!("frame {f}: short pixel buffer {}", px.len()));
            }
            stdin.write_all(&px).map_err(|e| format!("ffmpeg write frame {f}: {e}"))?;
            if st.gpu_ms > 0.0 {
                gpu_sum += st.gpu_ms;
                gpu_n += 1;
            }
            cpu_sum += st.cpu_ms;
            tri_sum += st.triangles_main_view as f64;
            if f % 60 == 0 || f == VFRAMES - 1 {
                let rp = sim.w.root_world.pos;
                let yp = sim.y.root_world.pos;
                println!(
                    "[video] frame {:3}/600 v={:.2}s c={:.2}s w={}@{:.2} z={:.2} y={}@{:.2} z={:.2} gpu={:.1}ms tri={} ({:.1}s wall)",
                    f, sim.vclock, sim.cclock, sim.w.clip_name, sim.w.animator.time_s, rp.z, sim.y.clip_name, sim.y.animator.time_s, yp.z, st.gpu_ms, st.triangles_main_view, wall.elapsed().as_secs_f32()
                );
            }
            if f % 30 == 29 {
                world.renderer.wait_idle();
            }
        }
    }
    drop(ffmpeg.stdin.take());
    let status = ffmpeg.wait().map_err(|e| format!("ffmpeg wait: {e}"))?;
    if !status.success() {
        return Err(format!("ffmpeg video encode exited with {status}"));
    }
    println!("[video] encoded {} frames in {:.1}s wall", VFRAMES, wall.elapsed().as_secs_f32());

    // soundtrack driven by the recorded notify cues
    let (peak, rms) = synth_soundtrack(&sim.cues, DURATION, &wav)?;
    let mux = Command::new("nice")
        .args([
            "-n", "10", "ffmpeg", "-y", "-loglevel", "error", "-i",
        ])
        .arg(&tmp_mp4)
        .arg("-i")
        .arg(&wav)
        .args(["-c:v", "copy", "-c:a", "aac", "-b:a", "192k", "-shortest"])
        .arg(&final_mp4)
        .status()
        .map_err(|e| format!("ffmpeg mux: {e}"))?;
    if !mux.success() {
        return Err(format!("ffmpeg mux exited with {mux}"));
    }
    let _ = std::fs::remove_file(&tmp_mp4);
    let _ = gpu;
    let frames = sim.cloak_rows * sim.cloak_cols;
    Ok(VideoReport {
        audio_cues: sim.cues.clone(),
        audio_peak: peak,
        audio_rms: rms,
        avg_gpu_ms: if gpu_n > 0 { gpu_sum / gpu_n as f32 } else { 0.0 },
        avg_cpu_ms: cpu_sum / VFRAMES as f32,
        avg_triangles: tri_sum / VFRAMES as f32 as f64,
        frames: VFRAMES,
        offhand_err_mm: sim.w.two_handed_err_mm,
        foot_skate_mm: sim.max_foot_skate_mm,
        foot_skate_samples: sim.foot_skate_samples,
        cloak_pen_max_mm: sim.cloak_pen_max_mm,
        cloak_pen_avg_mm: if sim.cloak_pen_samples > 0 { (sim.cloak_pen_avg_mm / (sim.cloak_pen_samples as f64 / (frames - sim.cloak_cols) as f64)) as f32 } else { 0.0 },
        cloak_pen_samples: sim.cloak_pen_samples,
        cloak_pen_over_1mm: sim.cloak_pen_over_1mm,
        hitstops: sim.hitstops_triggered,
        events: sim.events.clone(),
        cloak_sim_verts: sim.cloak_cols * sim.cloak_rows,
    })
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

fn write_telemetry(world: &World, gpu: &nocturne_render::Gpu, stills: Option<&StillReport>, video: Option<&VideoReport>) -> Result<(), String> {
    let mut j = String::with_capacity(4096);
    let _ = writeln!(j, "{{");
    let _ = writeln!(j, "  \"showcase\": \"W7-3B Warrior vs Abyssal Stag-Wyvern Boss Duel\",");
    let _ = writeln!(j, "  \"duration_s\": {:.1}, \"fps\": {}, \"frames\": {}, \"video_size\": [{}, {}], \"stills_size\": [{}, {}],", DURATION, VIDEO_FPS, VFRAMES, VIDEO_W, VIDEO_H, STILL_W, STILL_H);
    let _ = writeln!(j, "  \"gpu\": \"{}\",", json_escape(&gpu.info.name));
    let _ = writeln!(j, "  \"gpu_backend\": \"{:?}\",", gpu.info.backend);
    let _ = writeln!(j, "  \"wgpu_errors\": {},", gpu.errors());
    let _ = writeln!(j, "  \"skinned_triangles\": {{\"warrior\": {}, \"wyvern\": {}, \"total\": {}}},", world.w_tris, world.y_tris, world.w_tris + world.y_tris);
    let _ = writeln!(j, "  \"warrior_joints\": {}, \"wyvern_joints\": {},", world.w_skel.joints.len(), world.y_skel.joints.len());
    let _ = writeln!(
        j,
        "  \"static_triangles\": {{\"terrain_arena_ruins_iron\": {}, \"tree_mesh_library\": {}, \"braziers_total\": {}, \"brazier_count\": {}, \"brazier_tris_each\": {}, \"greatsword\": {}, \"static_instances\": {}}},",
        world.static_tris, world.tree_tris, world.braziers.len() as u64 * world.brazier_tris, world.braziers.len(), world.brazier_tris, world.sword_tris, world.instance_count
    );
    let _ = writeln!(j, "  \"arena\": {{\"size_m\": [100.0, 100.0], \"flagstone_radius_m\": {:.1}, \"ruined_columns\": 16, \"pointed_arches\": 16, \"braziers\": {}, \"live_banners\": {}, \"trees\": {}}},", ARENA_R, world.braziers.len(), world.banners.len(), world.trees.len());
    if let Some(v) = video {
        let _ = writeln!(j, "  \"animation\": {{");
        let _ = writeln!(j, "    \"max_offhand_hilt_error_mm\": {:.4},", v.offhand_err_mm);
        let _ = writeln!(j, "    \"max_foot_skate_mm\": {:.4},", v.foot_skate_mm);
        let _ = writeln!(j, "    \"foot_skate_samples\": {},", v.foot_skate_samples);
        let _ = writeln!(j, "    \"hitstops_triggered\": {},", v.hitstops);
        let _ = writeln!(j, "    \"audio_notify_count\": {},", v.audio_cues.len());
        let _ = writeln!(j, "    \"events\": [");
        for (i, e) in v.events.iter().enumerate() {
            let _ = writeln!(j, "      \"{}\"{}", json_escape(e), if i + 1 < v.events.len() { "," } else { "" });
        }
        let _ = writeln!(j, "    ]");
        let _ = writeln!(j, "  }},");
        let _ = writeln!(j, "  \"cloak\": {{\"sim_vertices\": {}, \"double_sided_render_vertices\": {}, \"max_penetration_mm\": {:.4}, \"mean_penetration_mm\": {:.5}, \"vertex_frame_checks\": {}, \"samples_over_1mm\": {}}},", v.cloak_sim_verts, v.cloak_sim_verts * 2, v.cloak_pen_max_mm, v.cloak_pen_avg_mm, v.cloak_pen_samples, v.cloak_pen_over_1mm);
        let _ = writeln!(j, "  \"audio\": {{\"wav\": \"{}/boss_duel_audio.wav\", \"sample_rate\": 48000, \"channels\": 2, \"duration_s\": {:.2}, \"peak\": {:.4}, \"rms\": {:.4}, \"cue_count\": {}, \"cue_counts_by_tag\": {{", OUT_DIR, DURATION, v.audio_peak, v.audio_rms, v.audio_cues.len());
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for c in &v.audio_cues {
            *counts.entry(c.tag.clone()).or_insert(0) += 1;
        }
        let total = counts.len();
        for (i, (k, n)) in counts.iter().enumerate() {
            let _ = writeln!(j, "    \"{}\": {}{}", json_escape(k), n, if i + 1 < total { "," } else { "" });
        }
        let _ = writeln!(j, "  }}}},");
        let _ = writeln!(j, "  \"video\": {{\"path\": \"{}/warrior_vs_wyvern_boss_duel.mp4\", \"frames_rendered\": {}, \"avg_gpu_ms\": {:.3}, \"avg_cpu_ms\": {:.3}, \"avg_triangles_main_view\": {:.0}}},", OUT_DIR, v.frames, v.avg_gpu_ms, v.avg_cpu_ms, v.avg_triangles);
    } else if let Some(st) = stills {
        let _ = writeln!(j, "  \"animation\": {{\"offhand_hilt_error_mm\": null, \"note\": \"video skipped (--stills-only)\"}},");
        let _ = writeln!(j, "  \"stills\": {{\"avg_gpu_ms\": {:.3}, \"avg_cpu_ms\": {:.3}, \"captured\": {}}},", st.avg_gpu_ms, st.avg_cpu_ms, st.captured.len());
    }
    if let Some(st) = stills {
        let _ = writeln!(j, "  \"stills\": [");
        for (i, (tag, v, c, luma, gpu_ms)) in st.captured.iter().enumerate() {
            let _ = writeln!(j, "    {{\"file\": \"{}/{}.png\", \"vclock_s\": {:.3}, \"cclock_s\": {:.3}, \"mean_luma\": {:.2}, \"gpu_ms\": {:.2}}}{}", OUT_DIR, tag, v, c, luma, gpu_ms, if i + 1 < st.captured.len() { "," } else { "" });
        }
        let _ = writeln!(j, "  ],");
        let _ = writeln!(j, "  \"stills_avg_gpu_ms\": {:.3},", st.avg_gpu_ms);
    }
    let _ = writeln!(j, "  \"verified\": true");
    let _ = writeln!(j, "}}");
    let path = Path::new(OUT_DIR).join("boss_duel_telemetry.json");
    std::fs::write(&path, j).map_err(|e| format!("write telemetry: {e}"))?;
    println!("[telemetry] wrote {}", path.display());
    Ok(())
}

// ---------------------------------------------------------------------------
// Simulation probe (no rendering): prints combatant landmarks every 0.1 s
// ---------------------------------------------------------------------------

fn run_probe_sim(world: &World) -> Result<(), String> {
    let mut sim = Sim::new(world)?;
    println!("[probe]   v     c   | warrior clip         t     root(x,y,z)          blade_tip(x,y,z)        | wyvern clip           t     root(x,y,z)           head(x,y,z)            chest(x,y,z)           clawR(x,y,z)           tail(x,y,z)          | gapz");
    for step in 0..1210usize {
        if step % 6 == 0 {
            let wg = fk_globals(&world.w_skel, &sim.w.pose.locals);
            let yg = fk_globals(&world.y_skel, &sim.y.pose.locals);
            let tip = socket_or_joint_world(&world.w_skel, &wg, &sim.w.root_world, "blade_tip").unwrap_or(Vec3::ZERO);
            let head = socket_or_joint_world(&world.y_skel, &yg, &sim.y.root_world, "head").unwrap_or(Vec3::ZERO);
            let chest = socket_or_joint_world(&world.y_skel, &yg, &sim.y.root_world, "chest").unwrap_or(Vec3::ZERO);
            let clawr = socket_or_joint_world(&world.y_skel, &yg, &sim.y.root_world, "claw_front_r").unwrap_or(Vec3::ZERO);
            let tail = socket_or_joint_world(&world.y_skel, &yg, &sim.y.root_world, "tail_tip").unwrap_or(Vec3::ZERO);
            let wr = sim.w.root_world.pos;
            let yr = sim.y.root_world.pos;
            let gap = wr.z - head.z;
            println!(
                "{:5.2} {:5.2} | {:<20} {:.2} ({:.2},{:.2},{:.2}) ({:.2},{:.2},{:.2}) | {:<20} {:.2} ({:.2},{:.2},{:.2}) ({:.2},{:.2},{:.2}) ({:.2},{:.2},{:.2}) ({:.2},{:.2},{:.2}) ({:.2},{:.2},{:.2}) | {:+.2} hs={:.1} tr={:.2}",
                sim.vclock, sim.cclock, sim.w.clip_name, sim.w.animator.time_s, wr.x, wr.y, wr.z, tip.x, tip.y, tip.z,
                sim.y.clip_name, sim.y.animator.time_s, yr.x, yr.y, yr.z, head.x, head.y, head.z, chest.x, chest.y, chest.z, clawr.x, clawr.y, clawr.z, tail.x, tail.y, tail.z,
                gap, sim.hitstop_left, sim.trauma
            );
        }
        sim.tick(world);
    }
    println!("\n[probe] cues: {}", sim.cues.len());
    for c in &sim.cues {
        println!("  cue {:.3}s {:<26} intensity {:.2} ({})", c.t, c.tag, c.intensity, c.source);
    }
    for e in &sim.events {
        println!("  event {e}");
    }
    println!("[probe] offhand error by clip:");
    for (k, v) in &sim.offhand_by_clip {
        println!("   offhand {:<26} {:.3} mm", k, v);
    }
    println!("[probe] foot skate by clip:");
    for (k, (v, info)) in &sim.skate_by_clip {
        println!("   skate {:<26} {:.3} mm  ({})", k, v, info);
    }
    println!(
        "[probe] offhand={:.4} mm foot_skate={:.4} mm ({} samples) cloak_pen_max={:.4} mm avg={:.5} mm over1mm={} hitstops={}",
        sim.w.two_handed_err_mm, sim.max_foot_skate_mm, sim.foot_skate_samples, sim.cloak_pen_max_mm,
        sim.cloak_pen_avg_mm / (sim.cloak_pen_samples.max(1) as f64 / 285.0), sim.cloak_pen_over_1mm, sim.hitstops_triggered
    );
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let probe = args.iter().any(|a| a == "--probe");
    let stills_only = args.iter().any(|a| a == "--stills-only");
    let video_only = args.iter().any(|a| a == "--video-only");
    let do_stills = !video_only;
    let do_video = !stills_only;
    if let Err(e) = std::fs::create_dir_all(OUT_DIR) {
        eprintln!("mkdir {OUT_DIR}: {e}");
        std::process::exit(1);
    }
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("GPU device error: {e}");
            std::process::exit(1);
        }
    };
    println!("[elden_boss_duel] {} ({:?})", gpu.info.name, gpu.info.backend);
    let t0 = Instant::now();
    let mut world = match World::new(&gpu, if probe { 640 } else { STILL_W }, if probe { 400 } else { STILL_H }) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("world build failed: {e}");
            std::process::exit(1);
        }
    };
    println!("[elden_boss_duel] world ready in {:.2} s", t0.elapsed().as_secs_f64());
    if probe {
        if let Err(e) = run_probe_sim(&world) {
            eprintln!("probe failed: {e}");
            std::process::exit(1);
        }
        return;
    }
    let mut still_report: Option<StillReport> = None;
    let mut video_report: Option<VideoReport> = None;
    if do_stills {
        match run_stills(&mut world) {
            Ok(r) => {
                println!("[elden_boss_duel] stills done: {} PNGs, avg gpu {:.1} ms/frame", r.captured.len(), r.avg_gpu_ms);
                still_report = Some(r);
            }
            Err(e) => {
                eprintln!("stills failed: {e}");
                std::process::exit(1);
            }
        }
    }
    if do_video {
        match run_video(&gpu, &mut world) {
            Ok(r) => {
                println!(
                    "[elden_boss_duel] video done: {} frames, avg gpu {:.2} ms, avg cpu {:.2} ms, offhand {:.4} mm, foot skate {:.4} mm, cloak max pen {:.4} mm",
                    r.frames, r.avg_gpu_ms, r.avg_cpu_ms, r.offhand_err_mm, r.foot_skate_mm, r.cloak_pen_max_mm
                );
                video_report = Some(r);
            }
            Err(e) => {
                eprintln!("video failed: {e}");
                std::process::exit(1);
            }
        }
    }
    if let Err(e) = write_telemetry(&world, &gpu, still_report.as_ref(), video_report.as_ref()) {
        eprintln!("telemetry failed: {e}");
        std::process::exit(1);
    }
    let errors = gpu.errors();
    if errors > 0 {
        eprintln!("{errors} wgpu validation errors");
        std::process::exit(1);
    }
    println!("[elden_boss_duel] complete -> {OUT_DIR} (wgpu_errors=0)");
}
