//! W8-4C: Athletic Fluid Dragon Motion, Matte Organic Skin, Zero Head-Shake & Autonomous Combat AI.
//!
//! Drives BOTH heroes directly from their imported glTF animation clips (`ashen_vanguard_mocap.glb`
//! with 17 real CC0 human mocap clips and `abyssal_wyvern_mocap.glb` with 8 athletic dragon clips)
//! through live autonomous reactive state machines (WyvernBrain + WarriorBrain) instead of any
//! hardcoded timeline, with matte organic PBR skin remap and continuous look-at/tail/wing inertia,
//! using exact `ImportedSkin` inverse-bind matrices, smooth quintic `Inertializer` transitions,
//! incremental pelvis root-motion extraction, live ground-contact verification, dynamic `nocturne_cloth`
//! cloak & banners, GPU `GrassField` sanctuary tufts, weathered dark-basalt flagstones & ruins,
//! 16 real `.glb` trees, 8 sculpted gargoyle braziers, stereo DSP combat audio, 8 high-res stills,
//! and a 20.0-second 1280x800@30fps H.264/AAC showcase video.
//!
//! Usage:
//!   elden_boss_duel [--stills-only | --video-only | --probe]

use std::collections::BTreeMap;
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Instant;

use glam::{Mat4, Quat, Vec2, Vec3};
use nocturne_anim::{fk_globals, skin_palette, Inertializer, Pose};
use nocturne_asset::{
    ImportedAnimChannel, ImportedChannelTarget, ImportedClip, ImportedInterpolation, ImportedMaterial,
    ImportedModel, ImportedSkin,
};
use nocturne_audio::write_wav;
use nocturne_cloth::body::BodyCollider;
use nocturne_cloth::material::ClothMaterial;
use nocturne_cloth::mesh::{build_grid_cloth, pack_double_sided_mesh, update_double_sided_mesh, ClothMesh};
use nocturne_cloth::model::ClothConfig;
use nocturne_cloth::wind::WindField;
use nocturne_cloth::world::{ClothBackend, ClothDesc, ClothHandle, ClothWorld};
use nocturne_core::{MeshData, TextureData, TextureKind, Transform};
use nocturne_procgen::meshkit::{prims, MeshExt};
use nocturne_procgen::texgen::{materials, TextureSet};
use nocturne_render::{
    create_device, Camera, DualQuatGpu, Environment, FrameStats, GrassField, GrassPatchData,
    ImportedMaterialDesc, InstanceFlags, Level, Light, MaterialDesc, MaterialId, MeshId, MeshInstance,
    ParticleKind, ParticleSprite, QualityPreset, RenderFrame, RenderSettings, Renderer,
    SkinnedInstance, SkinnedMeshData, SkinnedMeshId, TrailRibbon, TrailVertex, UiDrawList, Upscaler,
    WeatherState, wgpu,
};
use nocturne_rig::{JointDesc, JointRole, Skeleton, SocketDesc};

const WARRIOR_GLB: &str = "/data/nocturne-scratch/w7-models/rigged/ashen_vanguard_mocap.glb";
const WYVERN_GLB: &str = "/data/nocturne-scratch/w7-models/rigged/abyssal_wyvern_mocap.glb";
const SWORD_GLB: &str = "/data/nocturne-scratch/w7-models/normalized/gothic_greatsword.glb";
const BRAZIER_GLB: &str = "/data/nocturne-scratch/w7-models/city_props/normalized/fantasy_gargoyle_brazier.glb";
const PLANT_CANDIDATES: [(&str, &str); 4] = [
    ("/data/nocturne/assets/plants/english-oak/english-oak-42.glb", "oak"),
    ("/data/nocturne/assets/plants/european-beech/european-beech-53.glb", "beech"),
    ("/data/nocturne/assets/plants/blue-spruce/blue-spruce-107.glb", "spruce"),
    ("/data/nocturne/assets/plants/silver-birch-dead/silver-birch-91.glb", "dead"),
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
const SUN_DIR: Vec3 = Vec3::new(-0.22, 0.235, -0.946);

/// Broad regal shoulder-mantle cloak: 0.50 m across the pauldrons flaring to a
/// 0.88 m tattered, notched hem, 1.18 m long.
const CLOAK_COLS: usize = 19;
const CLOAK_ROWS: usize = 24;
const CLOAK_W_TOP: f32 = 0.50;
const CLOAK_W_HEM: f32 = 0.88;
const CLOAK_HEIGHT: f32 = 1.18;

/// Calibrated greatsword attachment in `hand_r` local joint space:
/// Curled right-hand gauntlet fingers wrap centered around `(-0.008, -0.058, -0.010)` with
/// thumb along `-Z` and palm facing `-X`. Rotating the `+Y` blade by `Rx(-pi/2) * Ry(+pi/2)`
/// aligns the blade along `-Z` (out the thumb) and the crossguard / cutting edge with the swing arc.
const SWORD_LOCAL_OFFSET: Vec3 = Vec3::new(-0.008, -0.058, -0.010);
const SWORD_BLADE_BASE_Y: f32 = 0.24;
const SWORD_BLADE_TIP_Y: f32 = 1.38;

fn sword_local_mat() -> Mat4 {
    let rot = Quat::from_rotation_x(-FRAC_PI_2) * Quat::from_rotation_y(FRAC_PI_2);
    Mat4::from_translation(SWORD_LOCAL_OFFSET) * Mat4::from_quat(rot)
}

// ---------------------------------------------------------------------------
// Small math & noise helpers
// ---------------------------------------------------------------------------

#[inline]
fn smoothstep01(x: f32) -> f32 {
    let t = x.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn hash01(seed: u64) -> f32 {
    let mut x = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    ((x >> 40) as f32) / 16_777_216.0
}

#[inline]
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
        let a = (ix as u32)
            .wrapping_mul(374_761_393)
            .wrapping_add((iy as u32).wrapping_mul(668_265_263))
            .wrapping_add(seed.wrapping_mul(2_246_822_519));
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
        let mut a = cx
            .wrapping_mul(374_761_393)
            .wrapping_add(cy.wrapping_mul(668_265_263))
            .wrapping_add(seed.wrapping_mul(2_246_822_519));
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

fn wrap_pi(mut a: f32) -> f32 {
    while a > PI {
        a -= TAU;
    }
    while a <= -PI {
        a += TAU;
    }
    a
}

fn smooth_turn_yaw(current: f32, target: f32, max_rate: f32, dt: f32) -> f32 {
    let diff = wrap_pi(target - current);
    let step = (diff * (dt * 7.5).min(1.0)).clamp(-max_rate * dt, max_rate * dt);
    wrap_pi(current + step)
}

/// Facing yaw so local `-Z` points along horizontal vector `dir` (x, z).
fn yaw_from_forward_neg_z(dir: Vec3) -> f32 {
    (-dir.x).atan2(-dir.z)
}

fn polar(r: f32, deg: f32) -> Vec3 {
    let a = deg.to_radians();
    Vec3::new(r * a.sin(), 0.0, -r * a.cos())
}

fn srgb_to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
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
    PLANT_CANDIDATES
        .iter()
        .map(|(p, r)| (PathBuf::from(p), *r))
        .filter(|(p, _)| p.is_file())
        .collect()
}

// ---------------------------------------------------------------------------
// Realistic Dark-Fantasy Procedural PBR Textures (Basalt Flagstones, Limestone, Cliff)
// ---------------------------------------------------------------------------

fn build_normals_from_height(height: &[f32], size: usize, strength: f32) -> TextureData {
    let mut pixels = Vec::with_capacity(size * size * 4);
    for y in 0..size {
        let ym = (y + size - 1) % size;
        let yp = (y + 1) % size;
        for x in 0..size {
            let xm = (x + size - 1) % size;
            let xp = (x + 1) % size;
            let hl = height[y * size + xm];
            let hr = height[y * size + xp];
            let hd = height[ym * size + x];
            let hu = height[yp * size + x];
            let dx = (hr - hl) * strength;
            let dy = (hu - hd) * strength;
            let n = Vec3::new(-dx, -dy, 1.0).normalize();
            pixels.extend_from_slice(&[
                srgb_to_u8(n.x * 0.5 + 0.5),
                srgb_to_u8(n.y * 0.5 + 0.5),
                srgb_to_u8(n.z * 0.5 + 0.5),
                255,
            ]);
        }
    }
    TextureData {
        width: size as u32,
        height: size as u32,
        kind: TextureKind::Linear,
        pixels,
    }
}

/// Tile-seamless weathered dark basalt/granite sanctuary flagstones with subtle mossy joints
/// (ZERO harsh jet-black Voronoi lines!) and broad damp rainwater puddles reflecting the dusk sky.
fn build_basalt_flagstone_texture(size: usize, seed: u32) -> TextureSet {
    let n = size * size;
    let mut albedo = Vec::with_capacity(n * 4);
    let mut orm = Vec::with_capacity(n * 4);
    let mut height = vec![0.5f32; n];

    let rows = 6i32;
    let cols = 4i32;
    for y in 0..size {
        let v = (y as f32 + 0.5) / size as f32;
        for x in 0..size {
            let u = (x as f32 + 0.5) / size as f32;

            // Gentle periodic domain warp so slab edges feel centuries-worn, never stamped bricks.
            let wu = (tile_fbm2(u, v, 6, seed ^ 0x1111, 3) - 0.5) * 0.024;
            let wv = (tile_fbm2(u + 0.31, v + 0.17, 6, seed ^ 0x2222, 3) - 0.5) * 0.022;
            let uu = (u + wu).rem_euclid(1.0);
            let vv = (v + wv).rem_euclid(1.0);

            let rf = vv * rows as f32;
            let row = rf.floor() as i32;
            let r_local = rf - row as f32;

            // Irregular cathedral flagstone course widths & stagger.
            let row_u = row.rem_euclid(rows) as u32;
            let stagger = hash2(seed, row_u.wrapping_mul(31) + 7) * 0.72 + (row & 1) as f32 * 0.43;
            let row_cols = if row_u % 3 == 0 { cols - 1 } else { cols };
            let cf = (uu + stagger).rem_euclid(1.0) * row_cols as f32;
            let col = cf.floor() as i32;
            let c_local = cf - col as f32;

            let cell_id = (row_u << 8) | (col.rem_euclid(row_cols) as u32);
            let stone_tone = hash2(seed ^ 0x3333, cell_id);
            let stone_warm = hash2(seed ^ 0x4444, cell_id);

            let dy_edge = r_local.min(1.0 - r_local) / rows as f32;
            let dx_edge = c_local.min(1.0 - c_local) / row_cols as f32;
            let edge_d = dy_edge.min(dx_edge);

            // Subtle hairline weathered joint (no thick dark brick outlines!).
            let joint = 1.0 - smoothstep01((edge_d - 0.0014) / 0.0048);
            let bevel = smoothstep01((edge_d - 0.0018) / 0.0095);

            let macro_n = tile_fbm2(u, v, 4, seed ^ 0x5555, 3);
            let mid_n = tile_fbm2(u, v, 14, seed ^ 0x6666, 3);
            let fine_n = tile_fbm2(u, v, 44, seed ^ 0x7777, 2);
            let moss_patch = smoothstep01((tile_fbm2(u + 0.2, v + 0.5, 5, seed ^ 0x8888, 3) - 0.46) / 0.24);

            // Weathered dark basalt/granite cathedral flagstones with rich mineral variation.
            let base_l = 0.225 + 0.085 * stone_tone + 0.068 * (macro_n - 0.5) + 0.048 * (mid_n - 0.5) + 0.025 * (fine_n - 0.5);
            let mut r = base_l * (0.97 + 0.07 * stone_warm);
            let mut g = base_l * (0.99 + 0.02 * stone_warm);
            let mut b = base_l * (1.05 - 0.06 * stone_warm);

            // Subtle weathered mossy-slate joint fill (natural, never black cartoon lines).
            let moss_k = (joint * (0.35 + 0.65 * moss_patch) + moss_patch * (1.0 - bevel) * 0.24).clamp(0.0, 0.80);
            let joint_r = 0.175 * (1.0 - moss_k) + 0.145 * moss_k;
            let joint_g = 0.180 * (1.0 - moss_k) + 0.188 * moss_k;
            let joint_b = 0.172 * (1.0 - moss_k) + 0.125 * moss_k;
            r = r + (joint_r - r) * (joint * 0.62);
            g = g + (joint_g - g) * (joint * 0.62);
            b = b + (joint_b - b) * (joint * 0.62);
            let fringe_moss = (1.0 - bevel) * moss_patch * 0.24;
            r = r * (1.0 - fringe_moss) + 0.14 * fringe_moss;
            g = g * (1.0 - fringe_moss) + 0.18 * fringe_moss;
            b = b * (1.0 - fringe_moss) + 0.12 * fringe_moss;

            // Flatter worn slabs with subtle surface grain & soft crevices (no pillowy brick look!).
            let mut h = 0.58 + 0.14 * bevel + 0.06 * (stone_tone - 0.5) + 0.08 * (mid_n - 0.5) + 0.04 * (fine_n - 0.5) - 0.12 * joint;
            let mut ao = (0.72 + 0.26 * bevel - 0.06 * joint + 0.06 * (mid_n - 0.5)).clamp(0.64, 1.0);
            let mut rough = (0.62 + 0.20 * (1.0 - stone_tone) + 0.15 * (fine_n - 0.5) + 0.12 * joint).clamp(0.36, 0.90);

            // Broad damp rainwater puddle basins catching dusk sky & brazier fire reflections.
            let pn = tile_fbm2(u + 0.13, v + 0.61, 3, seed ^ 0x9999, 3);
            let puddle_basin = smoothstep01((pn - 0.48) / 0.13);
            let puddle = (puddle_basin * (0.84 + 0.16 * joint)).clamp(0.0, 0.94);
            if puddle > 0.01 {
                let wet_dark = 1.0 - 0.30 * puddle;
                r *= wet_dark;
                g *= wet_dark * 1.015;
                b *= wet_dark * 1.045;
                rough = rough + ((0.055 + 0.05 * fine_n) - rough) * puddle;
                ao = ao + (0.94 - ao) * puddle * 0.65;
                h = h + (0.62 - h) * puddle * 0.88;
            }

            height[y * size + x] = h.clamp(0.0, 1.0);
            albedo.extend_from_slice(&[srgb_to_u8(r), srgb_to_u8(g), srgb_to_u8(b), 255]);
            orm.extend_from_slice(&[srgb_to_u8(ao), srgb_to_u8(rough), 0, srgb_to_u8(h)]);
        }
    }

    let normal = build_normals_from_height(&height, size, 1.45);
    TextureSet {
        albedo: TextureData { width: size as u32, height: size as u32, kind: TextureKind::Srgb, pixels: albedo },
        normal,
        orm: TextureData { width: size as u32, height: size as u32, kind: TextureKind::Linear, pixels: orm },
    }
}

/// Weathered Gothic limestone/slate masonry for ruined arches, columns, and apse
/// (soft natural ashlar blocks with rain stains & moss — ZERO harsh Lego brick outlines!).
fn build_gothic_limestone_texture(size: usize, seed: u32) -> TextureSet {
    let n = size * size;
    let mut albedo = Vec::with_capacity(n * 4);
    let mut orm = Vec::with_capacity(n * 4);
    let mut height = vec![0.5f32; n];

    let rows = 10i32;
    let cols = 4i32;
    for y in 0..size {
        let v = (y as f32 + 0.5) / size as f32;
        for x in 0..size {
            let u = (x as f32 + 0.5) / size as f32;
            let wu = (tile_fbm2(u, v, 8, seed ^ 0x1010, 2) - 0.5) * 0.010;
            let wv = (tile_fbm2(u + 0.4, v + 0.2, 8, seed ^ 0x2020, 2) - 0.5) * 0.009;
            let uu = (u + wu).rem_euclid(1.0);
            let vv = (v + wv).rem_euclid(1.0);

            let rf = vv * rows as f32;
            let row = rf.floor() as i32;
            let r_local = rf - row as f32;
            let stagger = (row & 1) as f32 * 0.5 + hash2(seed, row.rem_euclid(rows) as u32 * 19) * 0.25;
            let cf = (uu + stagger).rem_euclid(1.0) * cols as f32;
            let col = cf.floor() as i32;
            let c_local = cf - col as f32;

            let cell_id = ((row.rem_euclid(rows) as u32) << 8) | (col.rem_euclid(cols) as u32);
            let tone = hash2(seed ^ 0x3030, cell_id);
            let dy_edge = r_local.min(1.0 - r_local) / rows as f32;
            let dx_edge = c_local.min(1.0 - c_local) / cols as f32;
            let edge_d = dy_edge.min(dx_edge);
            let mortar = 1.0 - smoothstep01((edge_d - 0.0018) / 0.0055);
            let bevel = smoothstep01((edge_d - 0.002) / 0.012);

            let macro_n = tile_fbm2(u, v, 4, seed ^ 0x4040, 3);
            let mid_n = tile_fbm2(u, v, 16, seed ^ 0x5050, 3);
            let streak = tile_fbm2(u * 2.0, v * 0.5, 8, seed ^ 0x6060, 2);
            let moss = smoothstep01((tile_fbm2(u, v, 6, seed ^ 0x7070, 3) - 0.52) / 0.22);

            let base = 0.34 + 0.08 * tone + 0.06 * (macro_n - 0.5) + 0.04 * (mid_n - 0.5) - 0.05 * streak;
            let mut r = base * 0.99;
            let mut g = base * 1.00;
            let mut b = base * 1.03;

            // Soft pale-taupe lime mortar (blends harmoniously instead of drawing black lines).
            let mr = 0.245;
            let mg = 0.252;
            let mb = 0.244;
            r = r + (mr - r) * (mortar * 0.65);
            g = g + (mg - g) * (mortar * 0.65);
            b = b + (mb - b) * (mortar * 0.65);

            let moss_k = moss * (0.16 + 0.34 * mortar);
            r = r * (1.0 - moss_k) + 0.18 * moss_k;
            g = g * (1.0 - moss_k) + 0.23 * moss_k;
            b = b * (1.0 - moss_k) + 0.16 * moss_k;

            let h = (0.55 + 0.24 * bevel + 0.08 * (mid_n - 0.5) + 0.05 * (tone - 0.5) - 0.16 * mortar).clamp(0.0, 1.0);
            let ao = (0.68 + 0.28 * bevel - 0.08 * mortar).clamp(0.60, 1.0);
            let rough = (0.76 + 0.14 * (mid_n - 0.5) + 0.08 * mortar).clamp(0.55, 0.96);

            height[y * size + x] = h;
            albedo.extend_from_slice(&[srgb_to_u8(r), srgb_to_u8(g), srgb_to_u8(b), 255]);
            orm.extend_from_slice(&[srgb_to_u8(ao), srgb_to_u8(rough), 0, srgb_to_u8(h)]);
        }
    }
    let normal = build_normals_from_height(&height, size, 1.9);
    TextureSet {
        albedo: TextureData { width: size as u32, height: size as u32, kind: TextureKind::Srgb, pixels: albedo },
        normal,
        orm: TextureData { width: size as u32, height: size as u32, kind: TextureKind::Linear, pixels: orm },
    }
}

/// Natural stratified coastal basalt cliff rock with damp moss shelves (no masonry grid!).
fn build_cliff_basalt_texture(size: usize, seed: u32) -> TextureSet {
    let n = size * size;
    let mut albedo = Vec::with_capacity(n * 4);
    let mut orm = Vec::with_capacity(n * 4);
    let mut height = vec![0.5f32; n];
    for y in 0..size {
        let v = (y as f32 + 0.5) / size as f32;
        for x in 0..size {
            let u = (x as f32 + 0.5) / size as f32;
            let warp = (tile_fbm2(u, v, 4, seed ^ 0x1234, 3) - 0.5) * 0.14;
            let strata = tile_fbm2(u, (v + warp).rem_euclid(1.0), 8, seed ^ 0x2345, 4);
            let crag = tile_fbm2(u, v, 16, seed ^ 0x3456, 3);
            let fine = tile_fbm2(u, v, 48, seed ^ 0x4567, 2);
            let moss = smoothstep01((tile_fbm2(u + 0.3, v + 0.1, 6, seed ^ 0x5678, 3) - 0.48) / 0.22);

            let base = 0.21 + 0.14 * strata + 0.08 * (crag - 0.5) + 0.04 * (fine - 0.5);
            let mut r = base * 0.94;
            let mut g = base * 0.98;
            let mut b = base * 1.08;
            let mk = moss * 0.35;
            r = r * (1.0 - mk) + 0.16 * mk;
            g = g * (1.0 - mk) + 0.22 * mk;
            b = b * (1.0 - mk) + 0.14 * mk;

            let h = (0.35 + 0.45 * strata + 0.15 * crag + 0.05 * fine).clamp(0.0, 1.0);
            let ao = (0.58 + 0.38 * strata).clamp(0.52, 1.0);
            let rough = (0.78 + 0.16 * (crag - 0.5) - 0.10 * moss).clamp(0.52, 0.96);

            height[y * size + x] = h;
            albedo.extend_from_slice(&[srgb_to_u8(r), srgb_to_u8(g), srgb_to_u8(b), 255]);
            orm.extend_from_slice(&[srgb_to_u8(ao), srgb_to_u8(rough), 0, srgb_to_u8(h)]);
        }
    }
    let normal = build_normals_from_height(&height, size, 2.8);
    TextureSet {
        albedo: TextureData { width: size as u32, height: size as u32, kind: TextureKind::Srgb, pixels: albedo },
        normal,
        orm: TextureData { width: size as u32, height: size as u32, kind: TextureKind::Linear, pixels: orm },
    }
}

// ---------------------------------------------------------------------------
// Terrain / arena / ruins geometry + GPU GrassField
// ---------------------------------------------------------------------------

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
    let shoulder = 0.35 * smoothstep01((r - 29.2) / 6.0);
    plateau + blend * (rim + shoulder) + ridge + cliff
}

fn terrain_mesh() -> MeshData {
    let half = 54.0f32;
    let n = 120usize;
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
            let shade = 0.66 + 0.38 * rock - 0.14 * damp;
            let col = [
                shade * (0.64 + 0.18 * moss),
                shade * (0.68 + 0.22 * moss),
                shade * (0.72 - 0.18 * moss),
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
            let sag = if r > 27.0 { -0.045 * ((r - 27.0) / 1.0) } else { 0.0 };
            m.positions.push([x, sag, z]);
            m.normals.push([0.0, 1.0, 0.0]);
            m.tangents.push([1.0, 0.0, 0.0, 1.0]);
            m.uvs.push([x / 4.8 + 0.5, z / 4.8 + 0.5]);
            let dark = 0.88 + 0.12 * fbm2(x * 0.25, z * 0.25, 5, 3);
            let ring = if (r - 9.2).abs() < 0.42 || (r - 18.4).abs() < 0.48 || r < 2.25 { 0.80 } else { 1.0 };
            let moss_rim = smoothstep01((r - 21.0) / 7.0) * fbm2(x * 0.22 + 3.0, z * 0.22 - 1.5, 13, 2) * 0.14;
            let c = dark * ring;
            m.colors.push([c * (1.0 - moss_rim), c * (1.0 + 0.06 * moss_rim), c * (1.02 - moss_rim), 1.0]);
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

/// Builds a live GPU `GrassField` sprouting organically around cracked outer flagstones (`r = 21..28 m`)
/// and lushly across the sanctuary ruins and cliff shoulders (`r = 28..45 m`).
fn build_sanctuary_grass(braziers: &[Brazier]) -> GrassField {
    let map_size = 256u32;
    let span_m = 104.0f32;
    let origin_xz = [-52.0f32, -52.0f32];
    let mut patch = GrassPatchData::new(map_size, origin_xz, span_m);
    let eps = 0.45f32;
    for iz in 0..map_size {
        let z = origin_xz[1] + (iz as f32 + 0.5) / map_size as f32 * span_m;
        for ix in 0..map_size {
            let x = origin_xz[0] + (ix as f32 + 0.5) / map_size as f32 * span_m;
            let r = (x * x + z * z).sqrt();
            let idx = (iz * map_size + ix) as usize;
            let gy = if r <= 27.6 {
                0.0
            } else if r < 29.6 {
                let t = smoothstep01((r - 27.6) / 2.0);
                let sag = -0.04 * (1.0 - t);
                sag * (1.0 - t) + terrain_height(x, z) * t
            } else {
                terrain_height(x, z)
            };
            let hx = terrain_height(x + eps, z) - terrain_height(x - eps, z);
            let hz = terrain_height(x, z + eps) - terrain_height(x, z - eps);
            let slope = (hx * hx + hz * hz).sqrt() / (2.0 * eps);

            let clump = fbm2(x * 0.24 + 5.1, z * 0.24 - 3.7, 91, 3);
            let fine = fbm2(x * 0.65 - 2.3, z * 0.65 + 4.4, 107, 2);

            let mut density = if r < 20.5 || r > 46.5 {
                0.0
            } else if r < 28.0 {
                // Organic mossy tufts sprouting through broken outer flagstones (r = 21..28 m).
                let ring_t = smoothstep01((r - 20.5) / 4.2);
                let tuft = smoothstep01((clump - 0.44) / 0.22);
                ring_t * tuft * (0.45 + 0.45 * fine)
            } else {
                // Wild dark-fantasy highland grass around the sanctuary perimeter (r = 28..45 m).
                let outer_fade = 1.0 - smoothstep01((r - 41.5) / 5.0);
                let flat_ok = 1.0 - smoothstep01((slope - 0.52) / 0.35);
                outer_fade * flat_ok * (0.48 + 0.48 * clump)
            };

            // Keep immediate brazier plinths clear of blades.
            for b in braziers {
                let d = ((x - b.pos.x).powi(2) + (z - b.pos.z).powi(2)).sqrt();
                if d < 1.35 {
                    density *= smoothstep01((d - 0.75) / 0.60);
                }
            }

            let blade_h = if r < 28.0 {
                0.20 + 0.22 * fine
            } else {
                0.34 + 0.36 * (0.55 * clump + 0.45 * fine)
            };
            let blade_w = if r < 28.0 { 0.032 } else { 0.044 };

            patch.height_density[idx] = [gy, density.clamp(0.0, 0.96), blade_h, blade_w];
            if density > 0.01 {
                let dry = smoothstep01((fine - 0.36) / 0.42);
                // Moody dark-fantasy Stormveil highland olive/sedge -> warm muted autumn-gold tips (linear unorm8).
                let br = (16.0 + 10.0 * dry) as u8;
                let bg = (24.0 + 10.0 * (1.0 - dry * 0.4)) as u8;
                let bb = (13.0 + 5.0 * (1.0 - dry)) as u8;
                let wb = (180.0 + 48.0 * clump) as u8;
                let tr = (44.0 + 26.0 * dry) as u8;
                let tg = (50.0 + 18.0 * (1.0 - dry * 0.25)) as u8;
                let tb = (24.0 + 12.0 * (1.0 - dry * 0.5)) as u8;
                patch.color_wind[idx] = [br, bg, bb, wb];
                patch.tip_color[idx] = [tr, tg, tb, 255];
            }
        }
    }
    patch.revision = 1;
    GrassField {
        radius_m: 48.0,
        grid_n: 196,
        center_xz: [0.0, 0.0],
        patch: Some(Arc::new(patch)),
    }
}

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
            let ao_y = 0.74 + 0.26 * smoothstep01(v / 0.35);
            m.colors.push([ao_y, ao_y, ao_y * 1.02, 1.0]);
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
    let center = m.positions.len() as u32;
    let ytop = if broken {
        m.positions.iter().skip(rings * w).map(|p| p[1]).fold(f32::NEG_INFINITY, f32::max) - 0.42
    } else {
        y1
    };
    m.positions.push([0.0, ytop, 0.0]);
    m.normals.push([0.0, 1.0, 0.0]);
    m.tangents.push([1.0, 0.0, 0.0, 1.0]);
    m.uvs.push([0.5, 0.5]);
    m.colors.push(if broken { [0.72, 0.72, 0.72, 1.0] } else { [1.0, 1.0, 1.0, 1.0] });
    for j in 0..segs {
        let a = at(rings, j);
        let b = at(rings, j + 1);
        m.indices.extend_from_slice(&[center, b, a]);
    }
    m.recompute_tangents();
    m
}

fn column_mesh(height: f32, broken: bool, seed: u32) -> MeshData {
    let mut c = MeshData::default();
    let plinth = prims::bevel_box(Vec3::new(0.64, 0.42, 0.64), 0.045, 1);
    c.merge_xf(&plinth, &Mat4::from_translation(Vec3::new(0.0, 0.08, 0.0)));
    let step = prims::bevel_box(Vec3::new(0.56, 0.10, 0.56), 0.025, 1);
    c.merge_xf(&step, &Mat4::from_translation(Vec3::new(0.0, 0.58, 0.0)));
    let base_ring = prims::torus(0.50, 0.085, 28, 8);
    c.merge_xf(&base_ring, &Mat4::from_translation(Vec3::new(0.0, 0.74, 0.0)));
    let shaft_len = (height - 0.86).max(0.8);
    let shaft = fluted_shaft(0.45, 0.385, 0.80, 0.80 + shaft_len, 12, 48, 10, broken, seed);
    c.merge(&shaft);
    if !broken {
        let ytop = 0.80 + shaft_len;
        let neck = prims::torus(0.42, 0.06, 28, 8);
        c.merge_xf(&neck, &Mat4::from_translation(Vec3::new(0.0, ytop + 0.04, 0.0)));
        let bell = prims::frustum(0.40, 0.66, 0.40, 20, 0.0);
        c.merge_xf(&bell, &Mat4::from_translation(Vec3::new(0.0, ytop + 0.26, 0.0)));
        let abacus = prims::bevel_box(Vec3::new(0.74, 0.11, 0.74), 0.03, 1);
        c.merge_xf(&abacus, &Mat4::from_translation(Vec3::new(0.0, ytop + 0.55, 0.0)));
    }
    c
}

fn arch_into(dst: &mut MeshData, frame: Mat4, span: f32, rise: f32, thick: f32, depth: f32, seed: u32, intact: bool) {
    let a = span * 0.5;
    let xc = (rise * rise - a * a) / (2.0 * a);
    let radius = a + xc;
    let apex_ang = rise.atan2(-xc);
    let blocks = 11usize;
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
            let phi = PI - f * arc_ang;
            let lx = xc + radius * phi.cos();
            let ly = radius * phi.sin();
            let (x, y) = if side == 0 { (lx, ly) } else { (-lx, ly) };
            let mut tx = phi.sin();
            let ty = -phi.cos();
            if side == 1 {
                tx = -tx;
            }
            let ang = ty.atan2(tx);
            let half = Vec3::new(block_len * 0.58, thick * 0.52, depth * 0.5);
            let local = Mat4::from_translation(Vec3::new(x, y, 0.0)) * Mat4::from_rotation_z(ang);
            let blk = prims::bevel_box(half, 0.04, 1);
            dst.merge_xf(&blk, &(frame * local));
        }
    }
    if intact {
        let key = prims::bevel_box(Vec3::new(0.42, thick * 0.64, depth * 0.56), 0.045, 1);
        dst.merge_xf(&key, &(frame * Mat4::from_translation(Vec3::new(0.0, rise + 0.05, 0.0))));
        let finial = prims::frustum(0.32, 0.08, 0.68, 12, 0.0);
        dst.merge_xf(&finial, &(frame * Mat4::from_translation(Vec3::new(0.0, rise + 0.62, 0.0))));
    }
}

fn arch_frame(r: f32, mid_angle: f32, y: f32) -> Mat4 {
    let p = Vec3::new(r * mid_angle.cos(), y, r * mid_angle.sin());
    let tangent = Vec3::new(-mid_angle.sin(), 0.0, mid_angle.cos());
    let up = Vec3::Y;
    let z = tangent.cross(up);
    Mat4::from_cols(tangent.extend(0.0), up.extend(0.0), z.extend(0.0), p.extend(1.0))
}

struct StandardSpec {
    pos: Vec3,
    yaw: f32,
}

fn standard_specs() -> Vec<StandardSpec> {
    let angles = [-144.0f32, -66.0, 66.0, 144.0];
    angles
        .iter()
        .map(|&deg| {
            let a = deg.to_radians();
            let pos = Vec3::new(23.4 * a.cos(), 0.0, 23.4 * a.sin());
            let to_center = (-pos).normalize();
            let yaw = to_center.x.atan2(to_center.z);
            StandardSpec { pos, yaw }
        })
        .collect()
}

fn ruins_mesh() -> (MeshData, MeshData) {
    let mut stone = MeshData::default();
    let mut iron = MeshData::default();
    let columns = 16usize;
    let ring_r = 25.4f32;
    let mut intact_col = [false; 16];
    for i in 0..columns {
        let ang = TAU * i as f32 / columns as f32 + 0.14;
        let pos = Vec3::new(ring_r * ang.cos(), 0.0, ring_r * ang.sin());
        let north = (-pos.z / ring_r).max(0.0);
        let h_rand = hash01(700 + i as u64);
        let intact = h_rand < 0.42 + 0.35 * north;
        let base_h = if intact { 6.9 + 0.5 * h_rand } else { 1.9 + 3.6 * hash01(900 + i as u64) };
        let col = column_mesh(base_h, !intact, 300 + i as u32);
        stone.merge_xf(&col, &(Mat4::from_translation(pos) * Mat4::from_rotation_y(ang + i as f32)));
        intact_col[i] = intact;
    }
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
            let only_left = intact_col[i];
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
                let x = if only_left { lx } else { -lx };
                let tx_s = if only_left { tx } else { -tx };
                let ang_s = ty.atan2(tx_s);
                let blk = prims::bevel_box(Vec3::new(radius * arc_ang / 9.0 * 0.56, 0.30, 0.45), 0.035, 1);
                stub.merge_xf(&blk, &(Mat4::from_translation(Vec3::new(x, ly, 0.0)) * Mat4::from_rotation_z(ang_s)));
            }
            stone.merge_xf(&stub, &frame);
        }
    }
    // Crumbled weathered parapet segments around the outer courtyard edge.
    for i in 0..columns {
        let a0 = TAU * i as f32 / columns as f32 + 0.14;
        let a1 = TAU * (i as f32 + 1.0) / columns as f32 + 0.14;
        let r = 27.3f32;
        let p0 = Vec3::new(r * a0.cos(), 0.0, r * a0.sin());
        let p1 = Vec3::new(r * a1.cos(), 0.0, r * a1.sin());
        let seg_len = p0.distance(p1);
        let blocks = 7usize;
        let base_keep = 0.35 + 0.45 * hash01(2000 + i as u64);
        for b in 0..blocks {
            let f = (b as f32 + 0.5) / blocks as f32;
            if hash01(2100 + (i * 16 + b) as u64) > base_keep {
                continue;
            }
            let pos = p0.lerp(p1, f);
            let tangent = (p1 - p0).normalize();
            let yaw = tangent.x.atan2(tangent.z) + FRAC_PI_2;
            let h = 0.48 + 0.68 * hash01(2200 + (i * 31 + b) as u64);
            let len = seg_len / blocks as f32 * 0.96;
            let tilt = if hash01(2300 + (i * 13 + b) as u64) < 0.24 {
                0.20 * (hash01(2400 + (i * 7 + b) as u64) - 0.5)
            } else {
                0.0
            };
            let blk = prims::bevel_box(Vec3::new(len * 0.5, h * 0.5 + 0.25, 0.32), 0.055, 1);
            let xf = Mat4::from_translation(Vec3::new(pos.x, h * 0.5 - 0.28, pos.z))
                * Mat4::from_rotation_y(yaw)
                * Mat4::from_rotation_z(tilt);
            stone.merge_xf(&blk, &xf);
        }
    }
    // Fallen fluted column drums & rubble along the outer sanctuary edge.
    for k in 0..14 {
        let ang = hash01(3000 + k as u64) * TAU;
        let r = 22.0 + 4.8 * hash01(3100 + k as u64);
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
    for k in 0..24 {
        let ang = hash01(3700 + k as u64) * TAU;
        let r = 21.2 + 6.5 * hash01(3800 + k as u64);
        let pos = Vec3::new(r * ang.cos(), 0.0, r * ang.sin());
        let s = 0.22 + 0.32 * hash01(3900 + k as u64);
        let blk = prims::bevel_box(Vec3::new(s * 1.3, s * 0.68, s), 0.055, 1);
        let xf = Mat4::from_translation(Vec3::new(pos.x, s * 0.52, pos.z))
            * Mat4::from_rotation_y(hash01(4000 + k as u64) * TAU)
            * Mat4::from_rotation_x((hash01(4100 + k as u64) - 0.5) * 0.55)
            * Mat4::from_rotation_z((hash01(4200 + k as u64) - 0.5) * 0.55);
        stone.merge_xf(&blk, &xf);
    }

    // Grand ruined Gothic apse wall on the north cliff edge framing the dusk horizon.
    let apse_z = -32.0f32;
    let apse_xf = Mat4::from_translation(Vec3::new(0.0, 0.0, apse_z));
    let mut apse = MeshData::default();
    for sx in [-1.0f32, 1.0] {
        // Tapered cathedral pier with recessed pilaster shafts instead of flat Lego blocks.
        let pier = prims::bevel_box(Vec3::new(1.85, 5.4, 1.45), 0.12, 1);
        apse.merge_xf(&pier, &Mat4::from_translation(Vec3::new(sx * 7.4, 4.4, 0.0)));
        let cap = prims::bevel_box(Vec3::new(2.15, 0.28, 1.72), 0.06, 1);
        apse.merge_xf(&cap, &Mat4::from_translation(Vec3::new(sx * 7.4, 8.2, 0.0)));
        let pilaster = fluted_shaft(0.55, 0.48, 0.4, 8.2, 10, 28, 6, false, 5200);
        apse.merge_xf(&pilaster, &Mat4::from_translation(Vec3::new(sx * 5.75, 0.0, 0.85)));
        let buttress = prims::bevel_box(Vec3::new(0.85, 3.8, 2.5), 0.10, 1);
        apse.merge_xf(&buttress, &Mat4::from_translation(Vec3::new(sx * 9.5, 2.7, 0.7)));
        let wall = prims::bevel_box(
            Vec3::new(
                2.3 + 0.5 * hash01(5000 + if sx > 0.0 { 1 } else { 2 }),
                3.5 + 1.1 * hash01(5100 + if sx > 0.0 { 3 } else { 4 }),
                1.05,
            ),
            0.10,
            1,
        );
        apse.merge_xf(&wall, &Mat4::from_translation(Vec3::new(sx * 12.4, 2.3, 0.2)));
    }
    let plinth = prims::bevel_box(Vec3::new(10.5, 0.7, 2.2), 0.10, 1);
    apse.merge_xf(&plinth, &Mat4::from_translation(Vec3::new(0.0, 0.2, 0.2)));
    let arch = Mat4::from_translation(Vec3::new(0.0, 8.35, 0.0));
    arch_into(&mut apse, arch, 11.2, 4.6, 1.05, 1.65, 5100, true);
    let dais = prims::bevel_box(Vec3::new(4.2, 0.35, 1.8), 0.08, 1);
    apse.merge_xf(&dais, &Mat4::from_translation(Vec3::new(0.0, -0.05, 0.4)));
    stone.merge_xf(&apse, &apse_xf);

    // Banner standards (stone columns + forged iron crossbars).
    for spec in standard_specs() {
        let post = column_mesh(5.35, false, 77);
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
                let orig = set.albedo.get(x, y);
                let lum = (orig[0] as f32 + orig[1] as f32 + orig[2] as f32) / (3.0 * 92.0);
                let f = (0.62 + 0.55 * lum).clamp(0.45, 1.25);
                let px = [
                    (base_gold[0] * f).min(255.0) as u8,
                    (base_gold[1] * f).min(255.0) as u8,
                    (base_gold[2] * f).min(255.0) as u8,
                    255,
                ];
                set.albedo.put(x, y, px);
                let o = set.orm.get(x, y);
                set.orm.put(x, y, [o[0], o[1].min(150), 190, o[3]]);
            }
        }
    }
}

fn make_tiling_material(
    renderer: &mut Renderer,
    set: &TextureSet,
    base: [f32; 4],
    uv_scale: f32,
    triplanar: bool,
    detail: f32,
    detail_strength: f32,
) -> MaterialId {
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

// ---------------------------------------------------------------------------
// Exact glTF Skin & Mocap Clip Sampler (ZERO stiff procedural clips!)
// ---------------------------------------------------------------------------

fn skeleton_from_imported_skin(sk: &ImportedSkin) -> Result<Skeleton, String> {
    let joints: Vec<JointDesc> = sk
        .joints
        .iter()
        .map(|j| JointDesc {
            name: j.name.clone(),
            parent: j.parent,
            role: JointRole::Custom(0),
            bind_local: j.bind_local,
            inverse_bind: j.inverse_bind,
            limit: None,
            bone_length: 0.1,
        })
        .collect();
    let sockets: Vec<SocketDesc> = sk
        .sockets
        .iter()
        .map(|s| SocketDesc {
            name: s.name.clone(),
            parent_joint: s.joint_index,
            local: s.local,
        })
        .collect();
    let mut skel = Skeleton::new(joints, sockets)?;
    // Preserve exact exported inverse_bind matrices from the GLB verbatim.
    for (dst, src) in skel.joints.iter_mut().zip(sk.joints.iter()) {
        dst.inverse_bind = src.inverse_bind;
    }
    Ok(skel)
}

#[derive(Clone)]
struct Vec3Channel {
    times: Vec<f32>,
    values: Vec<Vec3>,
    interp: ImportedInterpolation,
}

#[derive(Clone)]
struct QuatChannel {
    times: Vec<f32>,
    values: Vec<Quat>,
    interp: ImportedInterpolation,
}

impl Vec3Channel {
    fn sample(&self, t: f32) -> Vec3 {
        let n = self.times.len();
        if n == 0 {
            return Vec3::ZERO;
        }
        if n == 1 || t <= self.times[0] {
            return match self.interp {
                ImportedInterpolation::CubicSpline => self.values.get(1).copied().unwrap_or(self.values[0]),
                _ => self.values[0],
            };
        }
        if t >= self.times[n - 1] {
            return match self.interp {
                ImportedInterpolation::CubicSpline => self.values.get((n - 1) * 3 + 1).copied().unwrap_or(Vec3::ZERO),
                _ => self.values[n - 1],
            };
        }
        let idx = self.times.partition_point(|&kt| kt <= t).saturating_sub(1).min(n - 2);
        let t0 = self.times[idx];
        let t1 = self.times[idx + 1];
        let dt = (t1 - t0).max(1e-6);
        let u = ((t - t0) / dt).clamp(0.0, 1.0);
        match self.interp {
            ImportedInterpolation::Step => self.values[idx],
            ImportedInterpolation::Linear => self.values[idx].lerp(self.values[idx + 1], u),
            ImportedInterpolation::CubicSpline => {
                let v0 = self.values[idx * 3 + 1];
                let out0 = self.values[idx * 3 + 2] * dt;
                let in1 = self.values[(idx + 1) * 3] * dt;
                let v1 = self.values[(idx + 1) * 3 + 1];
                let u2 = u * u;
                let u3 = u2 * u;
                (2.0 * u3 - 3.0 * u2 + 1.0) * v0
                    + (u3 - 2.0 * u2 + u) * out0
                    + (-2.0 * u3 + 3.0 * u2) * v1
                    + (u3 - u2) * in1
            }
        }
    }
}

impl QuatChannel {
    fn sample(&self, t: f32) -> Quat {
        let n = self.times.len();
        if n == 0 {
            return Quat::IDENTITY;
        }
        if n == 1 || t <= self.times[0] {
            return match self.interp {
                ImportedInterpolation::CubicSpline => self.values.get(1).copied().unwrap_or(self.values[0]).normalize(),
                _ => self.values[0].normalize(),
            };
        }
        if t >= self.times[n - 1] {
            return match self.interp {
                ImportedInterpolation::CubicSpline => {
                    self.values.get((n - 1) * 3 + 1).copied().unwrap_or(Quat::IDENTITY).normalize()
                }
                _ => self.values[n - 1].normalize(),
            };
        }
        let idx = self.times.partition_point(|&kt| kt <= t).saturating_sub(1).min(n - 2);
        let t0 = self.times[idx];
        let t1 = self.times[idx + 1];
        let dt = (t1 - t0).max(1e-6);
        let u = ((t - t0) / dt).clamp(0.0, 1.0);
        match self.interp {
            ImportedInterpolation::Step => self.values[idx].normalize(),
            ImportedInterpolation::Linear => {
                let q0 = self.values[idx].normalize();
                let mut q1 = self.values[idx + 1].normalize();
                if q0.dot(q1) < 0.0 {
                    q1 = -q1;
                }
                q0.slerp(q1, u).normalize()
            }
            ImportedInterpolation::CubicSpline => {
                let v0 = self.values[idx * 3 + 1];
                let out0 = self.values[idx * 3 + 2] * dt;
                let in1 = self.values[(idx + 1) * 3] * dt;
                let v1 = self.values[(idx + 1) * 3 + 1];
                let u2 = u * u;
                let u3 = u2 * u;
                let h00 = 2.0 * u3 - 3.0 * u2 + 1.0;
                let h10 = u3 - 2.0 * u2 + u;
                let h01 = -2.0 * u3 + 3.0 * u2;
                let h11 = u3 - u2;
                Quat::from_xyzw(
                    h00 * v0.x + h10 * out0.x + h01 * v1.x + h11 * in1.x,
                    h00 * v0.y + h10 * out0.y + h01 * v1.y + h11 * in1.y,
                    h00 * v0.z + h10 * out0.z + h01 * v1.z + h11 * in1.z,
                    h00 * v0.w + h10 * out0.w + h01 * v1.w + h11 * in1.w,
                )
                .normalize()
            }
        }
    }
}

#[derive(Clone)]
struct MocapClip {
    duration_s: f32,
    trans: Vec<Option<Vec3Channel>>,
    rot: Vec<Option<QuatChannel>>,
    scale: Vec<Option<Vec3Channel>>,
}

impl MocapClip {
    fn from_imported(clip: &ImportedClip, num_joints: usize) -> Self {
        let mut trans = vec![None; num_joints];
        let mut rot = vec![None; num_joints];
        let mut scale = vec![None; num_joints];
        for ImportedAnimChannel { joint_index, times, interpolation, target } in &clip.channels {
            let ji = *joint_index;
            if ji >= num_joints || times.is_empty() {
                continue;
            }
            match target {
                ImportedChannelTarget::Translation(vs) => {
                    trans[ji] = Some(Vec3Channel {
                        times: times.clone(),
                        values: vs.iter().map(|v| Vec3::from_array(*v)).collect(),
                        interp: *interpolation,
                    });
                }
                ImportedChannelTarget::Rotation(qs) => {
                    rot[ji] = Some(QuatChannel {
                        times: times.clone(),
                        values: qs.iter().map(|q| Quat::from_xyzw(q[0], q[1], q[2], q[3])).collect(),
                        interp: *interpolation,
                    });
                }
                ImportedChannelTarget::Scale(vs) => {
                    scale[ji] = Some(Vec3Channel {
                        times: times.clone(),
                        values: vs.iter().map(|v| Vec3::from_array(*v)).collect(),
                        interp: *interpolation,
                    });
                }
            }
        }
        Self {
            duration_s: clip.duration_s.max(1e-4),
            trans,
            rot,
            scale,
        }
    }

    fn eval_time(&self, time_s: f32, looping: bool) -> f32 {
        if looping {
            time_s.rem_euclid(self.duration_s)
        } else {
            time_s.clamp(0.0, self.duration_s)
        }
    }

    fn sample_pelvis_raw(&self, skel: &Skeleton, time_s: f32, looping: bool) -> Vec3 {
        let t = self.eval_time(time_s, looping);
        self.trans[0]
            .as_ref()
            .map(|c| c.sample(t))
            .unwrap_or(skel.joints[0].bind_local.pos)
    }

    /// Samples the clip at `time_s` into a `Pose`. Pelvis `(x, z)` is centered to its bind `(x, z)`
    /// while pelvis `y` is preserved intact so crouches, rolls, and parabolic pounces keep authentic height.
    fn sample_pose(&self, skel: &Skeleton, time_s: f32, looping: bool) -> (Pose, Vec3) {
        let t = self.eval_time(time_s, looping);
        let mut pose = Pose::bind_pose(skel);
        for i in 0..skel.joints.len() {
            if let Some(ch) = &self.trans[i] {
                pose.locals[i].pos = ch.sample(t);
            }
            if let Some(ch) = &self.rot[i] {
                pose.locals[i].rot = ch.sample(t);
            }
            if let Some(ch) = &self.scale[i] {
                pose.locals[i].scale = ch.sample(t);
            }
        }
        let pelvis_raw = pose.locals[0].pos;
        let bind_p0 = skel.joints[0].bind_local.pos;
        pose.locals[0].pos.x = bind_p0.x;
        pose.locals[0].pos.z = bind_p0.z;
        (pose, pelvis_raw)
    }
}

fn dq_to_gpu(dq: &nocturne_rig::DualQuat) -> DualQuatGpu {
    DualQuatGpu {
        real: [dq.real.x, dq.real.y, dq.real.z, dq.real.w],
        dual: [dq.dual.x, dq.dual.y, dq.dual.z, dq.dual.w],
    }
}

/// Curls the Warrior's right gauntlet fingers cleanly around the greatsword leather grip.
fn curl_right_grip_fingers(skel: &Skeleton, pose: &mut Pose) {
    let fingers = [
        ("thumb", 0.58f32),
        ("index", 0.96),
        ("middle", 1.02),
        ("ring", 1.06),
        ("pinky", 1.10),
    ];
    for (fi, (fname, base_curl)) in fingers.iter().enumerate() {
        let relief = 1.0 - 0.025 * fi as f32;
        for (seg, ang) in [("01", *base_curl), ("02", *base_curl * 1.18 * relief)] {
            let name = format!("{fname}_{seg}_r");
            if let Some(j) = skel.joint_index(&name) {
                let bind = skel.joints[j].bind_local.rot;
                pose.locals[j].rot = (bind * Quat::from_rotation_z(-ang)).normalize();
            }
        }
    }
}

/// Measures ground clearance and returns `(min_contact_y_before, lift_needed)` WITHOUT mutating the pose.
/// The actor applies `lift_needed` through a critically smooth spring so paws/feet are never yanked
/// rigidly upward. For the Wyvern only grounded hind stance paws + tail tip + pelvis clearance are
/// inspected (forepaws are authored floor-safe by Blender and may reach/lift high in claw strikes).
fn enforce_ground_contact(skel: &Skeleton, pose: &Pose, wyvern: bool, rolling: bool) -> (f32, f32) {
    let g = fk_globals(skel, &pose.locals);
    let mut min_y = f32::INFINITY;
    let mut lift_pelvis = 0.0f32;
    let mut lift = 0.0f32;
    if wyvern {
        for nm in ["claw_hind_l", "claw_hind_r", "toe_hind_l", "toe_hind_r", "tail_7"] {
            if let Some(ji) = skel.joint_index(nm) {
                min_y = min_y.min(g[ji].w_axis.y);
            }
        }
        if min_y < 0.056 {
            lift = (0.056 - min_y).clamp(0.0, 0.085);
        }
        if let Some(ji) = skel.joint_index("pelvis") {
            let py = g[ji].w_axis.y;
            if py < 0.50 {
                lift_pelvis = (0.50 - py).clamp(0.0, 0.08);
            }
        }
        lift = lift.max(lift_pelvis);
    } else {
        for nm in ["foot_l", "foot_r", "toe_l", "toe_r"] {
            if let Some(ji) = skel.joint_index(nm) {
                min_y = min_y.min(g[ji].w_axis.y);
            }
        }
        if min_y < 0.029 {
            lift = lift.max((0.029 - min_y).min(0.28));
        }
        if rolling {
            // Armored torso centerline needs >= 0.21 m clearance so backplate & cloak never dip through the flagstones.
            let mut body_min = f32::INFINITY;
            for nm in ["pelvis", "spine", "chest", "neck", "head"] {
                if let Some(ji) = skel.joint_index(nm) {
                    body_min = body_min.min(g[ji].w_axis.y);
                }
            }
            if body_min < 0.215 {
                lift = lift.max((0.215 - body_min).min(0.26));
            }
        }
    }
    (min_y, lift)
}

// ---------------------------------------------------------------------------
// GPU World: Renderer + Static Sanctuary + Real Mocap Heroes + Grass + Cloth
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
    grass: GrassField,
    // heroes + imported mocap clips
    w_skel: Skeleton,
    y_skel: Skeleton,
    w_clips: BTreeMap<String, MocapClip>,
    y_clips: BTreeMap<String, MocapClip>,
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
    tree_count: usize,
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

fn import_materials(renderer: &mut Renderer, mats: &[ImportedMaterial]) -> Vec<MaterialId> {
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
                clearcoat: 0.0,
                clearcoat_roughness: 0.08,
            };
            renderer.create_imported_material(&desc)
        })
        .collect()
}

/// W8-4C: Remaps the Abyssal Wyvern's glossy uniform PVC material into matte-leathery organic skin.
///
/// - Metallic (ORM B) -> 0.0 everywhere (kills the plastic/PVC specular sheen).
/// - Roughness (ORM G) -> rich matte dragon hide driven by local albedo luminance & high-pass contrast:
///   recessed dark scale grooves ~0.88..0.94 ultra-matte, raised ridge/horn/claw keratin ~0.62..0.74 satin,
///   thin brownish wing membranes ~0.80..0.90 velvety matte.
/// - Brownish wing membrane albedo texels are warmed subtly toward burnt-sienna / dark amber leather so
///   the membranes read as organic skin catching dusk light instead of glossy black vinyl.
/// Returns `(mean_roughness, min_roughness, max_roughness, membrane_fraction, warmed_pixels)`.
fn refine_wyvern_organic_pbr(model: &mut ImportedModel) -> (f32, f32, f32, f32, u64) {
    let mut sum_rough = 0.0f64;
    let mut min_rough = 1.0f32;
    let mut max_rough = 0.0f32;
    let mut total_px = 0u64;
    let mut membrane_px = 0u64;
    let mut warmed_px = 0u64;

    for m in model.materials.iter_mut() {
        // Organic dragon hide is never metallic, regardless of texture/factor input.
        m.metallic = 0.0;
        m.roughness = m.roughness.clamp(0.78, 0.90);

        let albedo_info = m.albedo.as_ref().map(|a| (a.width, a.height, a.pixels.clone()));
        let Some((aw, ah, albedo)) = albedo_info else { continue };

        // Build luminance map + integral image for O(1) local mean (high-pass contrast).
        let aw = aw as usize;
        let ah = ah as usize;
        if aw == 0 || ah == 0 || albedo.len() < aw * ah * 4 {
            continue;
        }
        let mut lum = vec![0.0f32; aw * ah];
        for i in 0..aw * ah {
            let r = albedo[i * 4] as f32 / 255.0;
            let g = albedo[i * 4 + 1] as f32 / 255.0;
            let b = albedo[i * 4 + 2] as f32 / 255.0;
            lum[i] = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        }
        let iw = aw + 1;
        let mut integral = vec![0.0f64; iw * (ah + 1)];
        for y in 0..ah {
            let mut row = 0.0f64;
            for x in 0..aw {
                row += lum[y * aw + x] as f64;
                integral[(y + 1) * iw + (x + 1)] = integral[y * iw + (x + 1)] + row;
            }
        }
        let box_mean = |x: usize, y: usize, rad: usize| -> f32 {
            let x0 = x.saturating_sub(rad);
            let y0 = y.saturating_sub(rad);
            let x1 = (x + rad + 1).min(aw);
            let y1 = (y + rad + 1).min(ah);
            let a = integral[y1 * iw + x1] - integral[y0 * iw + x1] - integral[y1 * iw + x0] + integral[y0 * iw + x0];
            let n = ((x1 - x0) * (y1 - y0)).max(1) as f64;
            (a / n) as f32
        };

        let blend = |a: f32, b: f32, t: f32| a + (b - a) * t.clamp(0.0, 1.0);
        let sstep = |e0: f32, e1: f32, x: f32| { let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0); t * t * (3.0 - 2.0 * t) };

        // Ensure an ORM texture exists, matching albedo dimensions.
        if m.orm.is_none() {
            m.orm = Some(TextureData::solid(aw as u32, ah as u32, TextureKind::Linear, [220, 220, 0, 128]));
        }
        let orm = m.orm.as_mut().unwrap();
        if orm.pixels.len() < aw * ah * 4 || orm.width as usize != aw || orm.height as usize != ah {
            let old_w = orm.width.max(1) as usize;
            let old_h = orm.height.max(1) as usize;
            let old = orm.pixels.clone();
            let mut resized = vec![0u8; aw * ah * 4];
            for y in 0..ah {
                let sy = y * old_h / ah;
                for x in 0..aw {
                    let sx = x * old_w / aw;
                    let si = (sy * old_w + sx) * 4;
                    let di = (y * aw + x) * 4;
                    if si + 3 < old.len() {
                        resized[di..di + 4].copy_from_slice(&old[si..si + 4]);
                    } else {
                        resized[di..di + 4].copy_from_slice(&[220, 220, 0, 128]);
                    }
                }
            }
            orm.width = aw as u32;
            orm.height = ah as u32;
            orm.pixels = resized;
        }

        // Pass 1: remap organic PBR + warm thin brownish wing membrane albedo.
        for y in 0..ah {
            for x in 0..aw {
                let i = y * aw + x;
                let px = i * 4;
                let r = albedo[px] as f32 / 255.0;
                let g = albedo[px + 1] as f32 / 255.0;
                let b = albedo[px + 2] as f32 / 255.0;
                let l = lum[i];
                let local = box_mean(x, y, 24);
                let contrast = l - local; // > 0 raised ridges/keratin, < 0 recessed scale grooves

                // Warm brownish thin membrane regions (burnt-sienna leathery undertone).
                let warm_hue = sstep(1.08, 1.26, r / b.max(0.04)) * sstep(1.02, 1.10, g / b.max(0.04));
                let mid_lum = sstep(0.10, 0.20, l) * (1.0 - sstep(0.48, 0.66, l));
                let mem_w = (warm_hue * mid_lum).clamp(0.0, 1.0);

                // Recessed dark scales ultra-matte; raised keratin ridges/horns/claws satin.
                let dark_recess = (1.0 - sstep(0.12, 0.34, l)) * (1.0 - sstep(-0.005, 0.05, contrast));
                let raised_keratin = sstep(0.045, 0.22, contrast) * sstep(0.30, 0.48, l);
                let horn_bright = sstep(0.50, 0.68, l);

                let hide = 0.795 + 0.085 * dark_recess - 0.055 * sstep(0.0, 0.15, contrast);
                let keratin = 0.62 + 0.12 * (1.0 - sstep(0.55, 0.85, l));
                let membrane = 0.865 - 0.055 * sstep(-0.03, 0.06, contrast);
                let mut rough = blend(hide, keratin, (raised_keratin * 0.75 + horn_bright * 0.85).clamp(0.0, 1.0));
                rough = blend(rough, membrane, mem_w * 0.80);
                rough = rough.clamp(0.62, 0.94);

                // Metallic = 0 everywhere; keep AO (R) and height (A) untouched.
                orm.pixels[px + 1] = (rough * 255.0 + 0.5) as u8;
                orm.pixels[px + 2] = 0;
                if orm.pixels[px] == 0 {
                    orm.pixels[px] = 220;
                }

                if mem_w > 0.35 {
                    membrane_px += 1;
                    // Subtle burnt-sienna / dark amber-leather warmth in the albedo texture itself.
                    let w = mem_w * 0.55;
                    if let Some(alb) = m.albedo.as_mut() {
                        let rr = alb.pixels[px] as f32 / 255.0;
                        let gg = alb.pixels[px + 1] as f32 / 255.0;
                        let bb = alb.pixels[px + 2] as f32 / 255.0;
                        let nr = (rr + 0.095 * w).clamp(0.0, 1.0);
                        let ng = (gg + 0.032 * w).clamp(0.0, 1.0);
                        let nb = (bb * (1.0 - 0.16 * w) + 0.012 * w).clamp(0.0, 1.0);
                        if nr > rr + 0.004 || nb < bb - 0.004 {
                            warmed_px += 1;
                        }
                        alb.pixels[px] = (nr * 255.0 + 0.5) as u8;
                        alb.pixels[px + 1] = (ng * 255.0 + 0.5) as u8;
                        alb.pixels[px + 2] = (nb * 255.0 + 0.5) as u8;
                    }
                }
                sum_rough += rough as f64;
                min_rough = min_rough.min(rough);
                max_rough = max_rough.max(rough);
                total_px += 1;
            }
        }
    }

    let mean_rough = if total_px > 0 { (sum_rough / total_px as f64) as f32 } else { 0.85 };
    let mem_frac = if total_px > 0 { membrane_px as f32 / total_px as f32 } else { 0.0 };
    (mean_rough, min_rough, max_rough, mem_frac, warmed_px)
}

fn load_mocap_hero(
    renderer: &mut Renderer,
    path: &str,
    organic_wyvern: bool,
) -> Result<(Skeleton, BTreeMap<String, MocapClip>, SkinnedMeshId, MaterialId, usize), String> {
    let mut model = nocturne_asset::load_glb_file(Path::new(path)).map_err(|e| format!("load {path}: {e}"))?;
    if organic_wyvern {
        let (mean_r, min_r, max_r, mem_frac, warmed) = refine_wyvern_organic_pbr(&mut model);
        println!(
            "[pbr] wyvern organic refine: metallic=0.0 (all texels), roughness mean={mean_r:.3} range={min_r:.3}..{max_r:.3}, membrane_frac={mem_frac:.3}, warmed_albedo_px={warmed}"
        );
        if !(mean_r >= 0.74 && mean_r <= 0.93 && max_r <= 0.95 && min_r >= 0.60) {
            return Err(format!("wyvern PBR roughness out of organic hide bounds: mean={mean_r:.3} range={min_r:.3}..{max_r:.3}"));
        }
        for mat in &model.materials {
            if let Some(orm) = &mat.orm {
                let max_metal = orm.pixels.chunks_exact(4).map(|p| p[2]).max().unwrap_or(0);
                if max_metal != 0 {
                    return Err(format!("wyvern ORM metallic channel not fully zeroed (max={max_metal})"));
                }
            }
        }
    }
    if model.parts.is_empty() || model.skins.is_empty() || model.materials.is_empty() {
        return Err(format!("{path}: missing part/skin/material"));
    }
    let sk = &model.skins[0];
    let skel = skeleton_from_imported_skin(sk)?;
    let num_joints = skel.joints.len();
    let mut clips = BTreeMap::new();
    for c in &model.clips {
        clips.insert(c.name.clone(), MocapClip::from_imported(c, num_joints));
    }
    let part = &model.parts[0];
    let skin_data = part.skin_data.as_ref().ok_or_else(|| format!("{path}: part has no skin_data"))?;
    let tris = part.mesh.indices.len() / 3;
    let skin = renderer.upload_skinned_mesh(&SkinnedMeshData {
        mesh: part.mesh.clone(),
        joints: skin_data.joints.clone(),
        weights: skin_data.weights.clone(),
    });
    let mats = import_materials(renderer, &model.materials);
    let mat = mats[part.material.min(mats.len() - 1)];
    println!(
        "[asset] loaded {path}: {tris} tris, {} joints, {} sockets, {} clips",
        skel.joints.len(),
        skel.sockets.len(),
        clips.len()
    );
    Ok((skel, clips, skin, mat, tris))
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
        settings.sharpen = 0.20;
        settings.post.vignette = 0.22;
        settings.post.grain = 0.008;
        settings.post.contrast = 1.10;
        settings.post.saturation = 1.12;
        settings.post.bloom_strength = 0.085;
        settings.clouds_quality = Level::Low;
        let mut renderer = Renderer::new(gpu, wgpu::TextureFormat::Rgba8UnormSrgb, width, height, settings);
        renderer.set_sync_timings(false);

        let plant_list = plant_paths();
        let mut plant_models: Vec<(String, &'static str, ImportedModel)> = Vec::new();
        for (p, role) in &plant_list {
            if let Ok(m) = nocturne_asset::load_glb_file(p.as_path()) {
                let slug = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                plant_models.push((slug, role, m));
            }
        }
        let hero_count: u32 = 4 + plant_models.iter().map(|(_, _, m)| m.materials.len().max(1) as u32).sum::<u32>();
        renderer.reserve_materials(12);
        renderer.reserve_hero_materials(hero_count);
        renderer.set_ground_level(0.0, 29.0);

        // ---- Bespoke realistic dark-fantasy PBR textures (NO harsh Voronoi/Lego lines!) ----
        let t0 = Instant::now();
        let arena_tex = build_basalt_flagstone_texture(1024, 41);
        let stone_tex = build_gothic_limestone_texture(1024, 57);
        let rock_tex = build_cliff_basalt_texture(1024, 71);
        let iron_tex = materials::forged_iron(512, 83);
        let mut cloak_tex = materials::woven_cloth(512, 97, [0.44, 0.072, 0.080]);
        gold_work_border(&mut cloak_tex, 0.050, true);
        let mut banner_tex = materials::woven_cloth(512, 113, [0.32, 0.042, 0.050]);
        gold_work_border(&mut banner_tex, 0.070, true);
        println!("[world] dark-fantasy PBR textures built in {:.2} s", t0.elapsed().as_secs_f64());

        let arena_mat = make_tiling_material(&mut renderer, &arena_tex, [1.08, 1.08, 1.10, 1.0], 0.46, false, 5.0, 0.14);
        let stone_mat = make_tiling_material(&mut renderer, &stone_tex, [0.84, 0.85, 0.88, 1.0], 0.22, true, 2.4, 0.18);
        let rock_mat = make_tiling_material(&mut renderer, &rock_tex, [0.86, 0.88, 0.94, 1.0], 0.095, true, 1.4, 0.16);
        let iron_mat = make_tiling_material(&mut renderer, &iron_tex, [0.60, 0.60, 0.62, 1.0], 1.4, false, 4.0, 0.18);
        let cloak_mat = make_tiling_material(&mut renderer, &cloak_tex, [1.0, 1.0, 1.0, 1.0], 1.0, false, 10.0, 0.10);
        let banner_mat = make_tiling_material(&mut renderer, &banner_tex, [1.0, 1.0, 1.0, 1.0], 1.0, false, 10.0, 0.10);
        let flame_outer_mat = make_emissive_material(&mut renderer, [2.55, 0.78, 0.12]);
        let flame_mid_mat = make_emissive_material(&mut renderer, [4.40, 2.15, 0.58]);
        let flame_core_mat = make_emissive_material(&mut renderer, [8.20, 6.70, 3.85]);
        let charcoal_mat = make_emissive_material(&mut renderer, [1.55, 0.27, 0.035]);
        let ember_mat = make_emissive_material(&mut renderer, [4.40, 1.35, 0.20]);

        // ---- Static sanctuary meshes ----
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

        // ---- Real mocap heroes ----
        let (w_skel, w_clips, w_skin, w_mat, w_tris) = load_mocap_hero(&mut renderer, WARRIOR_GLB, false)?;
        let (y_skel, y_clips, y_skin, y_mat, y_tris) = load_mocap_hero(&mut renderer, WYVERN_GLB, true)?;

        // ---- Gothic greatsword ----
        let sword_model = nocturne_asset::load_glb_file(Path::new(SWORD_GLB)).map_err(|e| format!("load sword: {e}"))?;
        let sword_mats = import_materials(&mut renderer, &sword_model.materials);
        let mut sword_parts = Vec::new();
        let mut sword_tris = 0usize;
        for part in &sword_model.parts {
            let id = renderer.upload_mesh(&part.mesh);
            sword_tris += part.mesh.indices.len() / 3;
            sword_parts.push((id, sword_mats[part.material.min(sword_mats.len() - 1)], part.local.matrix()));
        }

        // ---- 8 sculpted gargoyle braziers ----
        let brazier_model = nocturne_asset::load_glb_file(Path::new(BRAZIER_GLB)).map_err(|e| format!("load brazier: {e}"))?;
        let brazier_mats = import_materials(&mut renderer, &brazier_model.materials);
        let brazier_part = &brazier_model.parts[0];
        let brazier_tris = brazier_part.mesh.indices.len() as u64 / 3;
        let brazier_mesh = renderer.upload_mesh(&brazier_part.mesh);
        let brazier_mat = brazier_mats[brazier_part.material.min(brazier_mats.len() - 1)];
        let flame_mesh_id = renderer.upload_mesh(&flame_mesh());
        let ember_mesh_id = renderer.upload_mesh(&prims::uv_sphere(1.0, 12, 7));
        let brazier_angles = [-158.0f32, -112.0, -68.0, -22.0, 22.0, 68.0, 112.0, 158.0];
        let mut braziers = Vec::new();
        for (i, &deg) in brazier_angles.iter().enumerate() {
            let pos = polar(20.6, deg);
            let to_c = (-pos).normalize();
            let yaw = to_c.x.atan2(to_c.z) + if i % 2 == 0 { 0.35 } else { -0.3 };
            braziers.push(Brazier { pos, yaw, seed: 500 + i as u32 * 37 });
        }

        // ---- Live GPU GrassField around cracked outer flagstones & sanctuary ruins ----
        let grass = build_sanctuary_grass(&braziers);

        // ---- 16 real `.glb` trees around the outer sanctuary cliff rim ----
        let mut trees = Vec::new();
        let mut tree_tris = 0u64;
        let mut plant_cache: Vec<(&'static str, Vec<(MeshId, MaterialId, bool)>, f32)> = Vec::new();
        for (_, role, model) in &plant_models {
            let mats = import_materials(&mut renderer, &model.materials);
            let mut parts = Vec::new();
            for part in &model.parts {
                let id = renderer.upload_mesh(&part.mesh);
                tree_tris += (part.mesh.indices.len() / 3) as u64;
                parts.push((id, mats[part.material.min(mats.len() - 1)], part.has_wind));
            }
            let bounds = nocturne_asset::model_bounds(model);
            plant_cache.push((role, parts, bounds.min.y));
        }
        let mut placements: Vec<(&str, f32, f32, f32, f32)> = vec![
            ("oak", -148.0, 35.0, 0.85, 0.4),
            ("beech", -125.0, 38.5, 0.88, 2.1),
            ("spruce", -102.0, 34.5, 0.82, 4.0),
            ("dead", -80.0, 36.5, 0.98, 1.2),
            ("oak", -58.0, 39.5, 0.84, 5.1),
            ("spruce", -38.0, 36.0, 0.80, 0.8),
            ("beech", -18.0, 41.5, 0.86, 2.5),
            ("spruce", 18.0, 42.0, 0.84, 1.6),
            ("oak", 39.0, 35.5, 0.88, 3.3),
            ("dead", 58.0, 38.0, 0.96, 0.9),
            ("beech", 78.0, 35.0, 0.84, 2.7),
            ("spruce", 100.0, 39.0, 0.86, 4.4),
            ("oak", 122.0, 36.0, 0.85, 1.8),
            ("beech", 142.0, 38.5, 0.82, 0.7),
            ("dead", 162.0, 35.5, 0.92, 2.4),
            ("spruce", -166.0, 36.5, 0.80, 3.1),
        ];
        placements.retain(|(role, ..)| plant_cache.iter().any(|(r, _, _)| r == role));
        let tree_count = placements.len();
        for (role, deg, radius, scale, yaw) in placements {
            let Some((_, parts, min_y)) = plant_cache.iter().find(|(r, _, _)| *r == role) else { continue };
            let a = deg.to_radians();
            let x = radius * a.sin();
            let z = -radius * a.cos();
            let y = terrain_height(x, z) - 0.25 - min_y * scale;
            let base = Mat4::from_translation(Vec3::new(x, y, z))
                * Mat4::from_rotation_y(yaw)
                * Mat4::from_scale(Vec3::splat(scale));
            for (id, mat, wind) in parts {
                trees.push(TreeInst { mesh: *id, mat: *mat, xf: base, wind: *wind });
            }
        }

        // ---- Cloth render targets (cloak + 4 banners) ----
        let (cloak_mesh_data, cloak_faces) = build_cloth_static_render(CLOAK_COLS, CLOAK_ROWS);
        let cloak_mesh = renderer.upload_mesh(&cloak_mesh_data);
        let mut banners = Vec::new();
        for spec in standard_specs() {
            let width = 1.52f32;
            let height = 2.65f32;
            let cols = 13usize;
            let rows = 24usize;
            let mesh = build_grid_cloth(cols, rows, width, height, Vec3::ZERO);
            let rot = Mat4::from_rotation_y(spec.yaw);
            let mut rest: Vec<Vec3> = mesh.rest.iter().map(|&p| rot.transform_point3(p)).collect();
            let top_center = spec.pos + Vec3::new(0.0, 5.00, 0.0) + rot.transform_vector3(Vec3::new(0.0, 0.0, 0.045));
            for p in rest.iter_mut() {
                *p += top_center;
            }
            let (md, _) = pack_double_sided_mesh(&rest, &mesh.faces, &mesh.uvs, &mesh.colors, None);
            let mesh_id = renderer.upload_mesh(&md);
            let pins: Vec<Vec3> = (0..cols).map(|c| rest[c]).collect();
            banners.push(BannerGpu {
                mesh_id,
                mat: banner_mat,
                md,
                faces: mesh.faces.clone(),
                spec,
                rest,
                pins,
            });
        }

        let static_tris = terrain_tris + arena_tris + ruins_tris + iron_tris;
        let instance_count = statics.len() + braziers.len() + trees.len() + banners.len();

        // ---- Moody golden-dusk storm atmosphere & haze shrouding outer cliffs ----
        let mut env = Environment::at_time(17.74);
        env.sun_dir = SUN_DIR.normalize();
        env.celestial_sun_dir = SUN_DIR.normalize();
        env.sun_illuminance = Vec3::new(4.45, 2.60, 1.34);
        env.sky_zenith = Vec3::new(0.048, 0.074, 0.148);
        env.sky_horizon = Vec3::new(0.52, 0.34, 0.24);
        env.ground_ambient = Vec3::new(0.072, 0.080, 0.106);
        env.ambient_fill = Vec3::new(0.45, 0.51, 0.70);
        env.cloud_coverage = 0.90;
        env.wind = Vec2::new(1.5, 0.7);
        env.fog_density = 0.0042;
        env.exposure_bias = 0.74;
        env.time_of_day_hours = 17.74;
        for c in &mut env.ambient_cube {
            *c = Vec3::new(c.x * 1.10 + 0.23, c.y * 1.14 + 0.27, c.z * 1.24 + 0.35);
        }
        let weather = WeatherState::from_params(0.16, 0.0, 0.50, 0.32, 0.0)
            .with_storm(Vec2::new(1.4, 0.6), 0.0012, Some(0.90));
        renderer.set_weather(&weather);

        Ok(Self {
            renderer,
            env,
            grass,
            w_skel,
            y_skel,
            w_clips,
            y_clips,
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
            tree_count,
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

// ---------------------------------------------------------------------------
// Cloth: Natural gravity-draped knight mantle + live armor colliders
// ---------------------------------------------------------------------------

fn cloak_notch_scale(u_norm: f32, fy: f32) -> f32 {
    let s = u_norm * 4.5 + 0.23;
    let idx = s.floor();
    let ph = s - idx;
    let tri = (1.0 - (2.0 * ph - 1.0).abs()).clamp(0.0, 1.0);
    let jag = tri.powf(0.82);
    let depth = 0.055 + 0.115 * hash01(7300 + idx as i64 as u64);
    let t = smoothstep01((fy - 0.66) / 0.34);
    1.0 - depth * jag * t
}

fn cloak_w(fy: f32, w_top: f32, w_hem: f32) -> f32 {
    w_top + (w_hem - w_top) * fy.powf(0.82)
}

fn build_tapered_cloth(cols: usize, rows: usize, width_top: f32, width_hem: f32, height: f32, top_center: Vec3) -> ClothMesh {
    let mut m = build_grid_cloth(cols, rows, width_top, height, top_center);
    for r in 0..rows {
        let fy = r as f32 / (rows - 1) as f32;
        let w = cloak_w(fy, width_top, width_hem);
        for c in 0..cols {
            let u_norm = c as f32 / (cols - 1) as f32;
            let fx = u_norm - 0.5;
            let idx = r * cols + c;
            let len_k = cloak_notch_scale(u_norm, fy);
            m.rest[idx].x = top_center.x + fx * w;
            m.rest[idx].y = top_center.y - fy * height * len_k;
            // Gentle natural downward drape just behind the backplate (never an ironing-board shelf!).
            m.rest[idx].z = top_center.z + 0.065 + 0.055 * fy;
        }
    }
    m.pin_row(0)
}

fn build_cloth_static_render(cols: usize, rows: usize) -> (MeshData, Vec<[u32; 3]>) {
    let mesh = build_tapered_cloth(cols, rows, CLOAK_W_TOP, CLOAK_W_HEM, CLOAK_HEIGHT, Vec3::ZERO);
    let (md, _) = pack_double_sided_mesh(&mesh.rest, &mesh.faces, &mesh.uvs, &mesh.colors, None);
    (md, mesh.faces)
}

/// Captures the animated collar pin targets from the Warrior's live `chest` bone and
/// `cape_pin_l`/`cape_pin_r` sockets so the mantle rides his pauldrons authentically through
/// charges, cleaves, and tucked shoulder-rolls.
#[allow(clippy::too_many_arguments)]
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
    let chest_rot = skel
        .joint_index("chest")
        .map(|ci| (root.rot * g[ci].to_scale_rotation_translation().1).normalize())
        .unwrap_or(root.rot);
    let right = (r - l).normalize_or_zero();
    let right = if right.length_squared() > 0.5 { right } else { root.rot * Vec3::X };
    // Gravity-stabilized collar frame so the mantle stays draped behind the pauldrons
    // instead of flipping over the helmet during somersault rolls or forward lunges.
    let raw_back = chest_rot * Vec3::Z;
    let root_back = root.rot * Vec3::Z;
    let horiz_back = Vec3::new(raw_back.x, 0.0, raw_back.z).normalize_or_zero();
    let back = if horiz_back.length_squared() > 0.25 && horiz_back.dot(root_back) > 0.0 {
        (horiz_back * 0.65 + root_back * 0.35).normalize()
    } else {
        root_back
    };
    let up = (back.cross(right)).normalize_or_zero();
    let up = if up.y >= 0.0 && up.length_squared() > 0.5 { up } else { Vec3::Y };
    let mut pins = Vec::with_capacity(cols);
    for c in 0..cols {
        let fx = c as f32 / (cols - 1) as f32 - 0.5;
        let bulge = 1.0 - (2.0 * fx).powi(2);
        pins.push(
            center_anchor
                + right * (fx * w_top)
                + back * (0.098 + 0.044 * bulge)
                + up * (0.010 + 0.026 * bulge),
        );
    }
    if let Some(rest) = rest_out {
        rest.clear();
        let mid_pin = center_anchor + back * 0.088 + up * 0.015;
        for r_i in 0..rows {
            let fy = r_i as f32 / (rows - 1) as f32;
            let w = cloak_w(fy, w_top, w_hem);
            for c in 0..cols {
                let u_norm = c as f32 / (cols - 1) as f32;
                let fx = u_norm - 0.5;
                let len_k = cloak_notch_scale(u_norm, fy);
                // Hang naturally straight down under gravity with tiny backplate clearance.
                let drape = 0.020 + 0.045 * fy;
                rest.push(mid_pin + right * (fx * w) + Vec3::Y * (-fy * height * len_k) + back * drape);
            }
        }
    }
    pins
}

fn cloak_colliders(skel: &Skeleton, pose: &Pose, root: &Transform, rolling: bool) -> Vec<BodyCollider> {
    let g = fk_globals(skel, &pose.locals);
    let w = |name: &str| -> Vec3 {
        skel.joint_index(name)
            .map(|i| root.transform_point(g[i].w_axis.truncate()))
            .unwrap_or_else(|| root.pos + Vec3::new(0.0, 1.0, 0.0))
    };
    let pelvis = w("pelvis");
    let spine = w("spine");
    let chest = w("chest");
    let neck = w("neck");
    let head = w("head");
    let fwd = root.rot * Vec3::NEG_Z;
    let mut c = vec![
        BodyCollider::capsule(pelvis, spine, 0.172),
        BodyCollider::capsule(spine, chest, 0.180),
        BodyCollider::capsule(chest, neck, 0.188),
        BodyCollider::capsule(neck, head, 0.102),
        BodyCollider::sphere(head, 0.146),
        BodyCollider::ground_plane(0.016),
    ];
    // Non-overlapping frontal chest guide (22 cm ahead of backplate -> zero pinch!) keeps the
    // flowing mantle cleanly behind the pauldrons during rapid lunges and spin recoveries.
    if !rolling {
        c.push(BodyCollider::capsule(pelvis + fwd * 0.28, neck + fwd * 0.28, 0.18));
    }
    for s in ["l", "r"] {
        let clav = w(&format!("clavicle_{s}"));
        let ua = w(&format!("upperarm_{s}"));
        let fa = w(&format!("forearm_{s}"));
        let hd = w(&format!("hand_{s}"));
        let th = w(&format!("thigh_{s}"));
        let sh = w(&format!("shin_{s}"));
        let ft = w(&format!("foot_{s}"));
        c.push(BodyCollider::capsule(clav, ua, 0.108));
        c.push(BodyCollider::capsule(ua, fa, 0.088));
        c.push(BodyCollider::capsule(fa, hd, 0.076));
        c.push(BodyCollider::capsule(th, sh, 0.116));
        c.push(BodyCollider::capsule(sh, ft, 0.094));
    }
    c
}

/// Heavy regal wool-velvet mantle: authentic mass (`0.48 kg/m^2`), crisp natural crease-recovery
/// bending (`0.0085`), and modest aerodynamic drag (`0.58`) so gravity drapes it full-length down
/// the knight's back (unfolding smoothly after rolls) and it billows dynamically ONLY from real
/// sprints, rolls, and lunging sword slashes.
fn cloak_material() -> ClothMaterial {
    ClothMaterial {
        density: 0.48,
        stretch_stiffness: 2400.0,
        bend_stiffness: 0.0085,
        drag: 0.58,
        lift: 0.15,
        friction: 0.42,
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

// ---------------------------------------------------------------------------
// Mocap Actor & 20.0-Second Dynamic Boss Duel Choreography
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// W8-4C Autonomous Reactive Boss Duel AI (hardcoded schedules DELETED)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct ActionCmd {
    clip: &'static str,
    looping: bool,
    speed: f32,
    blend_s: f32,
    rm_scale: f32,
    fwd_speed: f32,
    yaw_offset: f32,
}

impl ActionCmd {
    fn loop_clip(clip: &'static str, fwd_speed: f32, yaw_offset: f32, blend_s: f32) -> Self {
        Self { clip, looping: true, speed: 1.0, blend_s, rm_scale: 0.0, fwd_speed, yaw_offset }
    }
    fn once(clip: &'static str, rm_scale: f32, blend_s: f32) -> Self {
        Self { clip, looping: false, speed: 1.0, blend_s, rm_scale, fwd_speed: 0.0, yaw_offset: 0.0 }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum YAct {
    ProwlIdle,
    Stalk,
    Roar,
    Claw,
    Bite,
    Backstep,
    Pounce,
    Stagger,
}

impl YAct {
    fn looping(self) -> bool {
        matches!(self, YAct::ProwlIdle | YAct::Stalk)
    }
    fn is_attack(self) -> bool {
        matches!(self, YAct::Claw | YAct::Bite | YAct::Pounce)
    }
    fn label(self) -> &'static str {
        match self {
            YAct::ProwlIdle => "prowl breather",
            YAct::Stalk => "stalking prowl",
            YAct::Roar => "Roar_WingFlare",
            YAct::Claw => "DoubleClaw_Swipe",
            YAct::Bite => "Bite_Lunge",
            YAct::Backstep => "Backstep_WingDash",
            YAct::Pounce => "WingPounce_Leap",
            YAct::Stagger => "Stagger_Recoil",
        }
    }
}

struct WyvernBrain {
    action: YAct,
    action_seq: u32,
    ev: [bool; 10],
    opening_done: bool,
    poise: f32,
    attack_cd: f32,
    backstep_cd: f32,
    roar_cd: f32,
    circle_dir: f32,
    circle_t: f32,
    breather_t: f32,
    next_bite: bool,
    n_roar: u32,
    n_claw: u32,
    n_bite: u32,
    n_backstep: u32,
    n_pounce: u32,
    n_stagger: u32,
}

impl WyvernBrain {
    fn new() -> Self {
        Self {
            action: YAct::Stalk,
            action_seq: 0,
            ev: [false; 10],
            opening_done: false,
            poise: 100.0,
            attack_cd: 0.0,
            backstep_cd: 0.0,
            roar_cd: 0.0,
            circle_dir: 1.0,
            circle_t: 0.0,
            breather_t: 0.0,
            next_bite: false,
            n_roar: 0,
            n_claw: 0,
            n_bite: 0,
            n_backstep: 0,
            n_pounce: 0,
            n_stagger: 0,
        }
    }
}

struct WarriorBrain {
    ev: [bool; 10],
    circle_dir: f32,
    evade_cd: f32,
    parry_cd: f32,
    attack_cd: f32,
    defended_seq: u32,
    parry_seq: Option<u32>,
    parry_impact_t: f32,
    swing_connect: bool,
    min_swing_dist: f32,
    roar_guard_t: f32,
    n_rolls: u32,
    n_parries: u32,
    n_attacks: u32,
    n_hits: u32,
    n_misses: u32,
}

impl WarriorBrain {
    fn new() -> Self {
        Self {
            ev: [false; 10],
            circle_dir: 1.0,
            evade_cd: 0.0,
            parry_cd: 0.0,
            attack_cd: 0.0,
            defended_seq: 0,
            parry_seq: None,
            parry_impact_t: 0.0,
            swing_connect: false,
            min_swing_dist: f32::INFINITY,
            roar_guard_t: 0.0,
            n_rolls: 0,
            n_parries: 0,
            n_attacks: 0,
            n_hits: 0,
            n_misses: 0,
        }
    }
}

struct MocapActor {
    wyvern: bool,
    clip_name: String,
    clip_time_s: f32,
    clip_dur_s: f32,
    looping: bool,
    speed: f32,
    rm_scale: f32,
    fwd_speed: f32,
    yaw_offset: f32,
    inertializer: Inertializer,
    root_world: Transform,
    prev_root_world: Transform,
    yaw: f32,
    last_pelvis_raw: Vec3,
    last_t: f32,
    pose: Pose,
    render_pose: Pose,
    prev_pose: Pose,
    bones: Vec<DualQuatGpu>,
    prev_bones: Vec<DualQuatGpu>,
    min_foot_y_before_fix: f32,
    max_ground_lift_mm: f32,
    ground_lift: f32,
    clips_played: Vec<String>,
}

impl MocapActor {
    fn new(skel: &Skeleton, clips: &BTreeMap<String, MocapClip>, wyvern: bool, first: ActionCmd, pos: Vec3, yaw: f32) -> Result<Self, String> {
        let clip = clips.get(first.clip).ok_or_else(|| format!("missing clip {}", first.clip))?;
        let (mut pose, pelvis0) = clip.sample_pose(skel, 0.0, first.looping);
        let rolling = !wyvern && first.clip.starts_with("Roll");
        if !wyvern {
            curl_right_grip_fingers(skel, &mut pose);
        }
        let (min_y, lift) = enforce_ground_contact(skel, &pose, wyvern, rolling);
        pose.locals[0].pos.y += lift;
        let root_world = Transform { pos, rot: Quat::from_rotation_y(yaw), scale: Vec3::ONE };
        let bones: Vec<DualQuatGpu> = skin_palette(skel, &pose).iter().map(dq_to_gpu).collect();
        Ok(Self {
            wyvern,
            clip_name: first.clip.to_string(),
            clip_time_s: 0.0,
            clip_dur_s: clip.duration_s,
            looping: first.looping,
            speed: first.speed,
            rm_scale: first.rm_scale,
            fwd_speed: first.fwd_speed,
            yaw_offset: first.yaw_offset,
            inertializer: Inertializer::new(skel),
            root_world,
            prev_root_world: root_world,
            yaw,
            last_pelvis_raw: pelvis0,
            last_t: 0.0,
            pose: pose.clone(),
            render_pose: pose.clone(),
            prev_pose: pose,
            bones: bones.clone(),
            prev_bones: bones,
            min_foot_y_before_fix: min_y,
            max_ground_lift_mm: lift * 1000.0,
            ground_lift: lift,
            clips_played: vec![first.clip.to_string()],
        })
    }

    fn switch_to(&mut self, skel: &Skeleton, clips: &BTreeMap<String, MocapClip>, entry: ActionCmd) -> Result<(), String> {
        let clip = clips.get(entry.clip).ok_or_else(|| format!("missing clip {}", entry.clip))?;
        let (mut incoming, pelvis0) = clip.sample_pose(skel, 0.0, entry.looping);
        if !self.wyvern {
            curl_right_grip_fingers(skel, &mut incoming);
        }
        let rolling = !self.wyvern && entry.clip.starts_with("Roll");
        let _ = enforce_ground_contact(skel, &incoming, self.wyvern, rolling);
        // Inertializer expects w0 = relative velocity (outgoing - incoming); build a
        // velocity-compensated previous-previous pose so the quintic blend is C2 smooth
        // with zero one-frame zigzag at the clip seam.
        let (mut incoming_next, _) = clip.sample_pose(skel, TICK_DT * entry.speed.max(0.05), entry.looping);
        if !self.wyvern {
            curl_right_grip_fingers(skel, &mut incoming_next);
        }
        let mut pp_fake = self.prev_pose.clone();
        for i in 0..pp_fake.locals.len().min(incoming.locals.len()) {
            let q1q0 = (incoming_next.locals[i].rot * incoming.locals[i].rot.conjugate()).normalize();
            pp_fake.locals[i].rot = (q1q0 * self.prev_pose.locals[i].rot).normalize();
            if i == 0 {
                pp_fake.locals[i].pos = self.prev_pose.locals[i].pos + (incoming_next.locals[i].pos - incoming.locals[i].pos);
            }
        }
        self.inertializer.trigger_transition(&self.pose, &pp_fake, &incoming, TICK_DT, entry.blend_s);
        self.clip_name = entry.clip.to_string();
        self.clip_time_s = 0.0;
        self.clip_dur_s = clip.duration_s;
        self.looping = entry.looping;
        self.speed = entry.speed;
        self.rm_scale = entry.rm_scale;
        self.fwd_speed = entry.fwd_speed;
        self.yaw_offset = entry.yaw_offset;
        self.last_pelvis_raw = pelvis0;
        self.last_t = 0.0;
        if !self.clips_played.iter().any(|c| c == entry.clip) {
            self.clips_played.push(entry.clip.to_string());
        }
        Ok(())
    }

    fn step(&mut self, skel: &Skeleton, clips: &BTreeMap<String, MocapClip>, dt: f32, target_pos: Vec3) {
        let Some(clip) = clips.get(&self.clip_name) else { return };
        self.clip_dur_s = clip.duration_s;
        // Sample at the current clip time BEFORE advancing: on the tick right after a
        // clip switch this matches the inertializer's frame-0 reference exactly, giving
        // C1-continuous velocity handoff with zero one-frame blend zigzag.
        let cur_t = self.clip_time_s;
        let next_t = cur_t + dt * self.speed;
        self.clip_time_s = if self.looping {
            next_t.rem_euclid(clip.duration_s)
        } else {
            next_t.min(clip.duration_s)
        };

        let to_target = Vec3::new(target_pos.x - self.root_world.pos.x, 0.0, target_pos.z - self.root_world.pos.z);
        let dist_to_target = to_target.length();
        let base_target_yaw = if dist_to_target > 1e-3 {
            yaw_from_forward_neg_z(to_target)
        } else {
            self.yaw
        };
        let desired_yaw = wrap_pi(base_target_yaw + self.yaw_offset);
        let yaw_rate = if self.wyvern {
            match self.clip_name.as_str() {
                "Wyvern_DoubleClaw_Swipe" => if self.clip_time_s > 0.24 && self.clip_time_s < 1.55 { 0.9 } else { 2.8 },
                "Wyvern_Bite_Lunge" => if self.clip_time_s > 0.30 && self.clip_time_s < 1.10 { 1.2 } else { 2.8 },
                "Wyvern_WingPounce_Leap" => if self.clip_time_s > 0.42 && self.clip_time_s < 1.68 { 0.55 } else { 2.2 },
                "Wyvern_Backstep_WingDash" => 2.4,
                "Wyvern_Stagger_Recoil" => 2.0,
                _ => 2.8,
            }
        } else if self.clip_name.starts_with("Roll") {
            1.35
        } else if self.clip_name == "Sword_Attack_RM" {
            if self.clip_time_s < 0.52 { 5.2 } else { 1.2 }
        } else {
            6.5
        };
        self.yaw = smooth_turn_yaw(self.yaw, desired_yaw, yaw_rate, dt);

        let (mut sampled, pelvis_raw) = clip.sample_pose(skel, cur_t, self.looping);

        let delta_pelvis = if self.looping && cur_t + clip.duration_s * 0.5 < self.last_t {
            let p_end = clip.sample_pelvis_raw(skel, clip.duration_s, false);
            let p_start = clip.sample_pelvis_raw(skel, 0.0, false);
            (p_end - self.last_pelvis_raw) + (pelvis_raw - p_start)
        } else {
            pelvis_raw - self.last_pelvis_raw
        };
        self.last_pelvis_raw = pelvis_raw;
        self.last_t = cur_t;

        let approach_scale = if self.yaw_offset.abs() < 0.25 && self.fwd_speed > 0.0 {
            smoothstep01((dist_to_target - 2.85) / 1.25)
        } else {
            1.0
        };
        let local_move = Vec3::new(delta_pelvis.x * self.rm_scale, 0.0, delta_pelvis.z * self.rm_scale)
            + Vec3::new(0.0, 0.0, -self.fwd_speed * approach_scale * dt);
        let rot = Quat::from_rotation_y(self.yaw);
        let mut new_pos = self.root_world.pos + rot * local_move;
        new_pos.y = 0.0;
        let horiz = Vec2::new(new_pos.x, new_pos.z);
        if horiz.length() > ARENA_R - 4.5 {
            let clamped = horiz.normalize() * (ARENA_R - 4.5);
            new_pos.x = clamped.x;
            new_pos.z = clamped.y;
        }

        self.inertializer.apply(&mut sampled, dt);
        if !self.wyvern {
            curl_right_grip_fingers(skel, &mut sampled);
        }
        let rolling = !self.wyvern && self.clip_name.starts_with("Roll");
        let (min_y, lift_target) = enforce_ground_contact(skel, &sampled, self.wyvern, rolling);
        self.min_foot_y_before_fix = self.min_foot_y_before_fix.min(min_y);
        self.max_ground_lift_mm = self.max_ground_lift_mm.max(lift_target * 1000.0);
        if self.wyvern {
            // Smooth springy clearance: never a rigid instantaneous upward yank during claw attacks.
            let lift_rate = if lift_target > self.ground_lift { 12.0 } else { 6.5 };
            self.ground_lift += (lift_target - self.ground_lift) * (1.0 - (-dt * lift_rate).exp());
        } else {
            self.ground_lift = lift_target;
        }
        if self.ground_lift > 1e-4 {
            sampled.locals[0].pos.y += self.ground_lift;
        }

        self.prev_root_world = self.root_world;
        self.root_world = Transform { pos: new_pos, rot, scale: Vec3::ONE };
        self.prev_pose = std::mem::replace(&mut self.pose, sampled);
    }

    fn rebuild_gpu_bones(&mut self, skel: &Skeleton) {
        let pose_ref = if self.wyvern { &self.render_pose } else { &self.pose };
        let pal = skin_palette(skel, pose_ref);
        self.prev_bones = std::mem::take(&mut self.bones);
        self.bones = pal.iter().map(dq_to_gpu).collect();
    }
}

fn joint_pos_world(skel: &Skeleton, globals: &[Mat4], root: &Transform, joint: &str) -> Option<Vec3> {
    let i = skel.joint_index(joint)?;
    Some(root.transform_point(globals[i].w_axis.truncate()))
}

fn socket_or_joint_world(skel: &Skeleton, globals: &[Mat4], root: &Transform, name: &str) -> Option<Vec3> {
    if let Some(tr) = skel.socket_world_transform(name, globals) {
        return Some(root.transform_point(tr.pos));
    }
    joint_pos_world(skel, globals, root, name)
}

fn sword_world_matrix(world: &World, actor: &MocapActor) -> Mat4 {
    let g = fk_globals(&world.w_skel, &actor.pose.locals);
    let hand = world
        .w_skel
        .joint_index("hand_r")
        .map(|i| g[i])
        .unwrap_or(Mat4::IDENTITY);
    actor.root_world.matrix() * hand * sword_local_mat()
}

fn sword_blade_endpoints(world: &World, actor: &MocapActor) -> (Vec3, Vec3) {
    let m = sword_world_matrix(world, actor);
    (
        m.transform_point3(Vec3::new(0.0, SWORD_BLADE_BASE_Y, 0.0)),
        m.transform_point3(Vec3::new(0.0, SWORD_BLADE_TIP_Y, 0.0)),
    )
}

// ---------------------------------------------------------------------------
// Dense Catmull-Rom Feathered Weapon & Claw Trails
// ---------------------------------------------------------------------------

const TRAIL_OUT_SEGMENTS: usize = 48;
const TRAIL_PEAK_ALPHA: f32 = 0.28;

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

    fn push_frame(&mut self, base: Vec3, tip: Vec3, now: f32, dt: f32, boost: f32) {
        if !base.is_finite() || !tip.is_finite() || !now.is_finite() {
            return;
        }
        let dt = dt.max(1e-4);
        let target = if let Some(last) = self.samples.last() {
            let dt_prev = now - last.time;
            let jump = (tip - last.tip).length().max((base - last.base).length());
            if jump > 0.85 || dt_prev > 0.14 {
                self.samples.clear();
                self.activity = 0.0;
                0.0
            } else if dt_prev > 1e-5 {
                let v = jump / dt_prev;
                if v.is_finite() && v < 45.0 {
                    smoothstep01((v - self.speed_lo) / (self.speed_hi - self.speed_lo).max(0.1)) * boost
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
        if max_act <= 0.005 {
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
        const CROSS_V: [f32; 9] = [0.60, 0.66, 0.72, 0.78, 0.84, 0.90, 0.95, 0.985, 1.0];
        let verts_per_ring = CROSS_V.len();
        let mut vertices = Vec::with_capacity((TRAIL_OUT_SEGMENTS + 1) * verts_per_ring);
        let mut indices = Vec::with_capacity(TRAIL_OUT_SEGMENTS * (verts_per_ring - 1) * 6);
        for k in 0..=TRAIL_OUT_SEGMENTS {
            let u = k as f32 / TRAIL_OUT_SEGMENTS as f32;
            let lead_fade = 1.0 - smoothstep01((u - 0.88) / 0.12);
            let env = TRAIL_PEAK_ALPHA * (u.powf(1.8) * lead_fade / 0.80).min(1.0);
            let act = ring_act[k].clamp(0.0, 1.25);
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

fn trail_lobe(v: f32) -> f32 {
    if v <= 0.0 || v >= 1.0 {
        0.0
    } else {
        (PI * (1.0 - v).powf(0.54)).sin().clamp(0.0, 1.0)
    }
}

// ---------------------------------------------------------------------------
// Combat Simulation (Choreography, Collision Separation, Cloth, FX, Audio Cues)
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

struct FluidBoneState {
    prev_q: Option<Quat>,
    prev_delta: Vec3,
    max_delta: Vec3,
}

impl Default for FluidBoneState {
    fn default() -> Self {
        Self { prev_q: None, prev_delta: Vec3::ZERO, max_delta: Vec3::ZERO }
    }
}

/// Continuous live fluidity post-pass for the Wyvern:
/// - Critically-damped live Neck/Head Look-At (neck_0..2 + head share ~30% tracking toward Warrior chest,
///   max 1.6 rad/s, smooth fade-out during Roar/Stagger, ZERO jitter).
/// - Smooth tail & wing-tip dynamic inertia reacting to live root yaw velocity & vertical acceleration.
struct WyvernFluidity {
    look_yaw: f32,
    look_pitch: f32,
    look_vel_yaw: f32,
    look_vel_pitch: f32,
    look_fade: f32,
    prev_yaw: f32,
    yaw_vel_s: f32,
    prev_pelvis_y: f32,
    initialized_y: bool,
    vel_y: f32,
    acc_y_s: f32,
    tail_yaw: f32,
    tail_yaw_v: f32,
    tail_pitch: f32,
    tail_pitch_v: f32,
    wing_up: f32,
    wing_up_v: f32,
    head_idx: [Option<usize>; 4],
    tail_idx: Vec<usize>,
    wing_tip_idx: [Option<usize>; 2],
    wing_claw_idx: [Option<usize>; 2],
    head_state: [FluidBoneState; 4],
    head_max_step_deg: f32,
    head_osc_reversals: u32,
    pelvis_world_y: f32,
}

fn crit_spring(x: &mut f32, v: &mut f32, target: f32, omega: f32, max_v: f32, dt: f32) {
    let acc = omega * omega * (target - *x) - 2.0 * omega * (*v);
    *v += acc * dt;
    *v = (*v).clamp(-max_v, max_v);
    *x += *v * dt;
}

impl WyvernFluidity {
    fn new(skel: &Skeleton, yaw: f32) -> Self {
        let head_idx = [
            skel.joint_index("neck_0"),
            skel.joint_index("neck_1"),
            skel.joint_index("neck_2"),
            skel.joint_index("head"),
        ];
        let mut tail_idx = Vec::with_capacity(8);
        for i in 0..8 {
            if let Some(ji) = skel.joint_index(&format!("tail_{i}")) {
                tail_idx.push(ji);
            }
        }
        Self {
            look_yaw: 0.0,
            look_pitch: 0.0,
            look_vel_yaw: 0.0,
            look_vel_pitch: 0.0,
            look_fade: 1.0,
            prev_yaw: yaw,
            yaw_vel_s: 0.0,
            prev_pelvis_y: 0.0,
            initialized_y: false,
            vel_y: 0.0,
            acc_y_s: 0.0,
            tail_yaw: 0.0,
            tail_yaw_v: 0.0,
            tail_pitch: 0.0,
            tail_pitch_v: 0.0,
            wing_up: 0.0,
            wing_up_v: 0.0,
            head_idx,
            tail_idx,
            wing_tip_idx: [skel.joint_index("wing_tip_l"), skel.joint_index("wing_tip_r")],
            wing_claw_idx: [skel.joint_index("wing_claw_l"), skel.joint_index("wing_claw_r")],
            head_state: [FluidBoneState::default(), FluidBoneState::default(), FluidBoneState::default(), FluidBoneState::default()],
            head_max_step_deg: 0.0,
            head_osc_reversals: 0,
            pelvis_world_y: 0.0,
        }
    }

    fn step(&mut self, world: &World, sim_y: &mut MocapActor, sim_w: &MocapActor, y_action: YAct, dt: f32, _vclock: f32) {
        let dt = dt.max(1e-4);
        let yg = fk_globals(&world.y_skel, &sim_y.render_pose.locals);
        let wg = fk_globals(&world.w_skel, &sim_w.pose.locals);
        let y_head = joint_pos_world(&world.y_skel, &yg, &sim_y.root_world, "head")
            .unwrap_or(sim_y.root_world.pos + Vec3::Y * 2.2);
        let w_chest = joint_pos_world(&world.w_skel, &wg, &sim_w.root_world, "chest")
            .unwrap_or(sim_w.root_world.pos + Vec3::Y * 1.4);
        let y_pelvis = joint_pos_world(&world.y_skel, &yg, &sim_y.root_world, "pelvis")
            .unwrap_or(sim_y.root_world.pos + Vec3::Y * 1.0);
        self.pelvis_world_y = y_pelvis.y;

        // ---- 1. Critically-damped live Neck/Head Look-At toward Warrior's chest (~30% shared) ----
        let to_t = w_chest - y_head;
        let hdist = Vec2::new(to_t.x, to_t.z).length().max(0.05);
        let desired_yaw = (-to_t.x).atan2(-to_t.z);
        let yaw_err = wrap_pi(desired_yaw - sim_y.yaw);
        let pitch_err = (to_t.y / hdist).atan();
        let want_fade = if matches!(y_action, YAct::Roar | YAct::Stagger) { 0.0 } else { 1.0 };
        self.look_fade += (want_fade - self.look_fade) * (1.0 - (-dt * 5.0).exp());
        let share_yaw = 0.30 * self.look_fade * yaw_err.clamp(-0.80, 0.80);
        let share_pitch = 0.30 * self.look_fade * pitch_err.clamp(-0.45, 0.45);
        crit_spring(&mut self.look_yaw, &mut self.look_vel_yaw, share_yaw, 6.5, 1.6, dt);
        crit_spring(&mut self.look_pitch, &mut self.look_vel_pitch, share_pitch, 6.5, 1.6, dt);
        let share_w = [0.22f32, 0.26, 0.26, 0.26];
        for i in 0..4 {
            if let Some(ji) = self.head_idx[i] {
                let ry = self.look_yaw * share_w[i];
                let rx = self.look_pitch * share_w[i];
                let delta = Quat::from_rotation_x(rx) * Quat::from_rotation_y(ry);
                let cur = &mut sim_y.render_pose.locals[ji];
                cur.rot = (delta * cur.rot).normalize();
            }
        }

        // ---- 2. Smooth tail & wing-tip dynamic inertia ----
        let yaw_vel = wrap_pi(sim_y.yaw - self.prev_yaw) / dt;
        self.prev_yaw = sim_y.yaw;
        self.yaw_vel_s += (yaw_vel.clamp(-8.0, 8.0) - self.yaw_vel_s) * (1.0 - (-dt * 9.0).exp());
        if !self.initialized_y {
            self.prev_pelvis_y = self.pelvis_world_y;
            self.initialized_y = true;
        }
        let vy = (self.pelvis_world_y - self.prev_pelvis_y) / dt;
        let ay = ((vy - self.vel_y) / dt).clamp(-30.0, 30.0);
        self.prev_pelvis_y = self.pelvis_world_y;
        self.vel_y += (vy - self.vel_y) * (1.0 - (-dt * 12.0).exp());
        self.acc_y_s += (ay - self.acc_y_s) * (1.0 - (-dt * 10.0).exp());

        let tail_yaw_target = (self.yaw_vel_s * 0.42).clamp(-0.24, 0.24);
        let tail_pitch_target = (self.acc_y_s * 0.010).clamp(-0.15, 0.15);
        crit_spring(&mut self.tail_yaw, &mut self.tail_yaw_v, tail_yaw_target, 5.2, 2.2, dt);
        crit_spring(&mut self.tail_pitch, &mut self.tail_pitch_v, tail_pitch_target, 5.2, 2.2, dt);
        let n_tail = self.tail_idx.len().max(1) as f32;
        let mut w_sum = 0.0f32;
        for i in 0..self.tail_idx.len() {
            w_sum += 0.35 + 1.20 * (i as f32 / (n_tail - 1.0).max(1.0));
        }
        for (i, &ji) in self.tail_idx.iter().enumerate() {
            let w = (0.35 + 1.20 * (i as f32 / (n_tail - 1.0).max(1.0))) / w_sum.max(1e-4);
            let rx = self.tail_pitch * w;
            let ry = self.tail_yaw * w;
            let delta = Quat::from_rotation_x(rx) * Quat::from_rotation_y(ry);
            let cur = &mut sim_y.render_pose.locals[ji];
            cur.rot = (delta * cur.rot).normalize();
        }

        let wing_target = (-self.acc_y_s * 0.0075).clamp(-0.14, 0.14);
        crit_spring(&mut self.wing_up, &mut self.wing_up_v, wing_target, 6.0, 2.5, dt);
        for (side, idx_opt) in self.wing_tip_idx.iter().enumerate() {
            if let Some(ji) = *idx_opt {
                let sign = if side == 0 { -1.0 } else { 1.0 };
                let rz = self.wing_up * sign;
                let cur = &mut sim_y.render_pose.locals[ji];
                cur.rot = (Quat::from_rotation_z(rz) * cur.rot).normalize();
            }
        }
        for (side, idx_opt) in self.wing_claw_idx.iter().enumerate() {
            if let Some(ji) = *idx_opt {
                let sign = if side == 0 { -1.0 } else { 1.0 };
                let rz = self.wing_up * 0.65 * sign;
                let cur = &mut sim_y.render_pose.locals[ji];
                cur.rot = (Quat::from_rotation_z(rz) * cur.rot).normalize();
            }
        }

        // ---- 3. Live head anti-jitter telemetry (max frame-to-frame angular delta & oscillation) ----
        for i in 0..4 {
            if let Some(ji) = self.head_idx[i] {
                let q = sim_y.render_pose.locals[ji].rot.normalize();
                if let Some(prev) = self.head_state[i].prev_q {
                    let mut dq = q * prev.conjugate();
                    if dq.w < 0.0 {
                        dq = -dq;
                    }
                    let xyz = Vec3::new(dq.x, dq.y, dq.z);
                    let s = xyz.length();
                    let ang_deg = (2.0 * s.atan2(dq.w.max(1e-9))).to_degrees();
                    self.head_max_step_deg = self.head_max_step_deg.max(ang_deg);
                    let rv = if s > 1e-9 { xyz * (ang_deg / s) } else { Vec3::ZERO };
                    for c in 0..3 {
                        let cur = rv[c];
                        let prev_d = self.head_state[i].prev_delta[c];
                        if cur * prev_d < 0.0 {
                            let m = self.head_state[i].max_delta[c].abs().max(cur.abs()).max(prev_d.abs());
                            if m > 0.12 && cur.abs() > 0.40 * m && prev_d.abs() > 0.40 * m {
                                self.head_osc_reversals += 1;
                            }
                        }
                        if cur.abs() > self.head_state[i].max_delta[c].abs() {
                            self.head_state[i].max_delta[c] = cur;
                        }
                    }
                    self.head_state[i].prev_delta = rv;
                }
                self.head_state[i].prev_q = Some(q);
            }
        }
    }
}

struct Sim {
    w: MocapActor,
    y: MocapActor,
    y_brain: WyvernBrain,
    w_brain: WarriorBrain,
    fluid: WyvernFluidity,
    cclock: f32,
    vclock: f32,
    hitstop_left: f32,
    y_dist_m: f32,
    w_dist_m: f32,
    prev_y_pos: Vec3,
    prev_w_pos: Vec3,
    // cloth (separate cloak & banner worlds so cloak aerodynamics never distort banners)
    cloak_cloth: ClothWorld,
    banner_cloth: ClothWorld,
    cloak: ClothHandle,
    banners: Vec<ClothHandle>,
    cloak_pen_max_mm: f32,
    cloak_pen_avg_mm: f64,
    cloak_pen_samples: u64,
    cloak_pen_over_1mm: u64,
    cloak_colliders: Vec<BodyCollider>,
    cloak_drape_angle_idle_deg: f32,
    cloak_drape_angle_action_deg: f32,
    // trails
    tr_sword: DenseTrail,
    tr_claw_r: DenseTrail,
    tr_claw_l: DenseTrail,
    tr_tail: DenseTrail,
    // fx / audio
    bursts: Vec<FxBurst>,
    cues: Vec<AudioCue>,
    trauma: f32,
    flash_extra: f32,
    flash_pos: Vec3,
    // telemetry landmarks
    parry_clash_pos: Option<Vec3>,
    parry_vtime: f32,
    cleave_impact_pos: Option<Vec3>,
    cleave_impact_vtime: f32,
    events: Vec<String>,
    hitstops_triggered: u32,
    min_separation_m: f32,
    next_step_sound_w: f32,
    next_step_sound_y: f32,
}

impl Sim {
    fn new(world: &World) -> Result<Self, String> {
        let w_cmd = ActionCmd::loop_clip("Jog_Fwd_Loop", 2.40, 0.0, 0.20);
        let y_cmd = ActionCmd::loop_clip("Wyvern_Stalk_Walk", 2.45, 0.0, 0.20);
        let w = MocapActor::new(&world.w_skel, &world.w_clips, false, w_cmd, Vec3::new(0.0, 0.0, 5.8), 0.0)?;
        let y = MocapActor::new(&world.y_skel, &world.y_clips, true, y_cmd, Vec3::new(0.0, 0.0, -5.2), PI)?;

        let mut rest0 = Vec::new();
        let pins0 = cloak_capture(
            &world.w_skel,
            &w.pose,
            &w.root_world,
            CLOAK_COLS,
            CLOAK_ROWS,
            CLOAK_W_TOP,
            CLOAK_W_HEM,
            CLOAK_HEIGHT,
            Some(&mut rest0),
        );
        let colliders0 = cloak_colliders(&world.w_skel, &w.pose, &w.root_world, false);
        let cmesh = build_tapered_cloth(CLOAK_COLS, CLOAK_ROWS, CLOAK_W_TOP, CLOAK_W_HEM, CLOAK_HEIGHT, Vec3::ZERO);

        let cloak_wind = WindField::new(Vec3::new(1.30, -0.05, 0.55), 0.32, 0.85, 0.58, 0.4);
        let banner_wind = WindField::new(Vec3::new(1.45, 0.04, 0.85), 0.36, 0.90, 0.65, 0.4);
        let mut cloak_cloth = ClothWorld::new(cloak_wind);
        let mut banner_cloth = ClothWorld::new(banner_wind);
        let cloak = cloak_cloth.add_cloth(ClothDesc {
            rest: rest0,
            faces: cmesh.faces.clone(),
            pinned: cmesh.pinned.clone(),
            material: cloak_material(),
            backend: ClothBackend::XpbdFast,
            config: cloak_config(),
            pin_targets: Some(pins0.clone()),
        })?;
        cloak_cloth.set_garment_colliders(cloak, Some(colliders0.clone()))?;

        let mut banners = Vec::new();
        for b in &world.banners {
            let pinned: Vec<bool> = (0..b.rest.len()).map(|i| i < 13).collect();
            let h = banner_cloth.add_cloth(ClothDesc {
                rest: b.rest.clone(),
                faces: b.faces.clone(),
                pinned,
                material: ClothMaterial::BANNER_CANVAS,
                backend: ClothBackend::XpbdFast,
                config: ClothConfig::default(),
                pin_targets: Some(b.pins.clone()),
            })?;
            banner_cloth.set_garment_colliders(h, Some(banner_colliders(b)))?;
            banners.push(h);
        }
        for _ in 0..30 {
            let _ = cloak_cloth.set_pin_targets(cloak, &pins0);
            let _ = cloak_cloth.step(TICK_DT);
            let _ = banner_cloth.step(TICK_DT);
        }

        let y_yaw = y.yaw;
        let w_pos = w.root_world.pos;
        let y_pos = y.root_world.pos;
        let mut sim = Self {
            w,
            y,
            y_brain: WyvernBrain::new(),
            w_brain: WarriorBrain::new(),
            fluid: WyvernFluidity::new(&world.y_skel, y_yaw),
            cclock: 0.0,
            vclock: 0.0,
            hitstop_left: 0.0,
            y_dist_m: 0.0,
            w_dist_m: 0.0,
            prev_y_pos: y_pos,
            prev_w_pos: w_pos,
            cloak_cloth,
            banner_cloth,
            cloak,
            banners,
            cloak_pen_max_mm: 0.0,
            cloak_pen_avg_mm: 0.0,
            cloak_pen_samples: 0,
            cloak_pen_over_1mm: 0,
            cloak_colliders: colliders0,
            cloak_drape_angle_idle_deg: 0.0,
            cloak_drape_angle_action_deg: 0.0,
            tr_sword: DenseTrail::new(0.115, 2.8, 7.2, [0.22, 0.13, 0.03], [0.85, 0.66, 0.34]),
            tr_claw_r: DenseTrail::new(0.085, 4.2, 9.8, [0.18, 0.03, 0.28], [0.42, 0.12, 0.62]),
            tr_claw_l: DenseTrail::new(0.085, 4.2, 9.8, [0.16, 0.03, 0.25], [0.38, 0.10, 0.56]),
            tr_tail: DenseTrail::new(0.080, 5.2, 11.5, [0.12, 0.02, 0.20], [0.30, 0.09, 0.44]),
            bursts: Vec::new(),
            cues: Vec::new(),
            trauma: 0.0,
            flash_extra: 0.0,
            flash_pos: Vec3::ZERO,
            parry_clash_pos: None,
            parry_vtime: 0.0,
            cleave_impact_pos: None,
            cleave_impact_vtime: 0.0,
            events: Vec::new(),
            hitstops_triggered: 0,
            min_separation_m: f32::INFINITY,
            next_step_sound_w: 0.18,
            next_step_sound_y: 0.25,
        };
        sim.update_trails(world);
        Ok(sim)
    }

    fn combat_dist(&self) -> f32 {
        Vec2::new(
            self.w.root_world.pos.x - self.y.root_world.pos.x,
            self.w.root_world.pos.z - self.y.root_world.pos.z,
        )
        .length()
    }

    fn add_burst(&mut self, kind: FxKind, pos: Vec3, dir: Vec3, intensity: f32, seed: u32) {
        self.bursts.push(FxBurst {
            kind,
            t: self.vclock,
            pos,
            dir: dir.normalize_or_zero(),
            intensity,
            seed,
        });
        if self.bursts.len() > 96 {
            let drop = self.bursts.len() - 96;
            self.bursts.drain(0..drop);
        }
    }

    fn add_cue(&mut self, tag: &str, intensity: f32, source: &'static str) {
        self.cues.push(AudioCue {
            t: self.vclock,
            tag: tag.to_string(),
            intensity,
            source,
        });
    }

    fn trigger_hitstop(&mut self, dur: f32) {
        if self.hitstop_left <= 1e-4 && dur > 0.0 {
            self.hitstop_left = dur;
            self.hitstops_triggered += 1;
        }
    }

    fn start_y_action(&mut self, world: &World, act: YAct, cmd: ActionCmd) {
        let _ = self.y.switch_to(&world.y_skel, &world.y_clips, cmd);
        let b = &mut self.y_brain;
        b.action = act;
        b.action_seq += 1;
        b.ev = [false; 10];
        b.breather_t = 0.0;
    }

    fn force_wyvern_stagger(&mut self, world: &World, cause: &str) {
        let cmd = ActionCmd::once("Wyvern_Stagger_Recoil", 1.0, 0.12);
        let _ = self.y.switch_to(&world.y_skel, &world.y_clips, cmd);
        let b = &mut self.y_brain;
        b.action = YAct::Stagger;
        b.action_seq += 1;
        b.ev = [false; 10];
        b.n_stagger += 1;
        b.poise = 100.0;
        b.breather_t = 0.0;
        b.circle_t = 0.0;
        b.attack_cd = 0.65;
        self.w_brain.parry_seq = None;
        self.events.push(format!(
            "{:.2}s Wyvern STAGGERED ({cause}) -> Wyvern_Stagger_Recoil +1.6m knockback",
            self.vclock
        ));
    }

    fn set_w_loop(&mut self, world: &World, clip: &'static str, fwd_speed: f32, yaw_offset: f32, blend_s: f32) {
        if self.w.clip_name != clip {
            let cmd = ActionCmd::loop_clip(clip, fwd_speed, yaw_offset, blend_s);
            let _ = self.w.switch_to(&world.w_skel, &world.w_clips, cmd);
        } else {
            self.w.fwd_speed = fwd_speed;
            self.w.yaw_offset = yaw_offset;
            self.w.speed = 1.0;
        }
    }

    fn wyvern_decide(&mut self, world: &World, dist: f32) {
        if !self.y_brain.opening_done {
            if self.cclock >= 0.85 {
                let cmd = ActionCmd::once("Wyvern_Roar_WingFlare", 0.92, 0.24);
                self.start_y_action(world, YAct::Roar, cmd);
                self.y_brain.opening_done = true;
                self.y_brain.n_roar += 1;
                self.y_brain.roar_cd = 7.5;
                self.events.push(format!("{:.2}s Wyvern AI -> Wyvern_Roar_WingFlare (opening dominance)", self.vclock));
            }
            return;
        }
        // 1. Active defence: Warrior pressing inside sword reach -> wing-leap backstep!
        if dist < 3.2 && self.y_brain.backstep_cd <= 0.0 {
            let cmd = ActionCmd::once("Wyvern_Backstep_WingDash", 1.0, 0.14);
            self.start_y_action(world, YAct::Backstep, cmd);
            self.y_brain.n_backstep += 1;
            self.y_brain.backstep_cd = 2.1;
            self.y_brain.circle_t = 0.0;
            self.events.push(format!(
                "{:.2}s Wyvern AI -> Wyvern_Backstep_WingDash defensive 3.4m wing-leap (pressed at {:.2}m)",
                self.vclock, dist
            ));
            return;
        }
        // 2. Far range (> 7.8 m): dynamic aerial pounce aimed at Warrior's live position.
        if dist > 7.8 && self.y_brain.attack_cd <= 0.0 {
            let rm = ((dist - 1.6) / 4.4).clamp(0.72, 1.0);
            let cmd = ActionCmd::once("Wyvern_WingPounce_Leap", rm, 0.20);
            self.start_y_action(world, YAct::Pounce, cmd);
            self.y_brain.n_pounce += 1;
            self.y_brain.attack_cd = 0.85;
            self.events.push(format!(
                "{:.2}s Wyvern AI -> Wyvern_WingPounce_Leap aimed pounce from {:.2}m (rm {:.2})",
                self.vclock, dist, rm
            ));
            return;
        }
        // 3. Dominance mid-range roar once both lunge types have been showcased (creates shockwave spacing).
        if self.y_brain.roar_cd <= 0.0
            && self.y_brain.attack_cd <= 0.0
            && self.y_brain.n_claw >= 1
            && self.y_brain.n_bite >= 1
            && dist > 4.2
            && dist < 6.9
        {
            let cmd = ActionCmd::once("Wyvern_Roar_WingFlare", 0.90, 0.22);
            self.start_y_action(world, YAct::Roar, cmd);
            self.y_brain.n_roar += 1;
            self.y_brain.roar_cd = 8.5;
            self.events.push(format!("{:.2}s Wyvern AI -> dominance Wyvern_Roar_WingFlare", self.vclock));
            return;
        }
        // 4. Close-mid range (3.2..7.4 m): alternate explosive DoubleClaw lunge & Bite snap lunge.
        if dist >= 3.2 && dist <= 7.4 && self.y_brain.attack_cd <= 0.0 {
            if self.y_brain.next_bite {
                let rm = ((dist - 1.9) / 2.6).clamp(0.68, 1.0);
                let cmd = ActionCmd::once("Wyvern_Bite_Lunge", rm, 0.16);
                self.start_y_action(world, YAct::Bite, cmd);
                self.y_brain.n_bite += 1;
                self.events.push(format!(
                    "{:.2}s Wyvern AI -> Wyvern_Bite_Lunge serpentine snap from {:.2}m (rm {:.2})",
                    self.vclock, dist, rm
                ));
            } else {
                let rm = ((dist - 2.1) / 2.9).clamp(0.66, 1.0);
                let cmd = ActionCmd::once("Wyvern_DoubleClaw_Swipe", rm, 0.16);
                self.start_y_action(world, YAct::Claw, cmd);
                self.y_brain.n_claw += 1;
                self.events.push(format!(
                    "{:.2}s Wyvern AI -> Wyvern_DoubleClaw_Swipe 2.9m lunge from {:.2}m (rm {:.2})",
                    self.vclock, dist, rm
                ));
            }
            self.y_brain.next_bite = !self.y_brain.next_bite;
            self.y_brain.attack_cd = 0.85;
            return;
        }
        // 5. Otherwise prowl/circle to set up spacing for the next strike.
        if self.y_brain.action != YAct::Stalk {
            self.y_brain.circle_dir = -self.y_brain.circle_dir;
            let dir = self.y_brain.circle_dir;
            let cmd = ActionCmd::loop_clip("Wyvern_Stalk_Walk", 2.15, dir * 1.2, 0.20);
            self.start_y_action(world, YAct::Stalk, cmd);
            self.y_brain.circle_t = 0.42;
        } else {
            self.y_brain.circle_t = 0.32;
        }
    }

    fn update_wyvern_ai(&mut self, world: &World, dt: f32) {
        self.y_brain.attack_cd = (self.y_brain.attack_cd - dt).max(0.0);
        self.y_brain.backstep_cd = (self.y_brain.backstep_cd - dt).max(0.0);
        self.y_brain.roar_cd = (self.y_brain.roar_cd - dt).max(0.0);
        self.y_brain.circle_t = (self.y_brain.circle_t - dt).max(0.0);
        self.y_brain.breather_t = (self.y_brain.breather_t - dt).max(0.0);
        let act = self.y_brain.action;
        let yt = self.y.clip_time_s;
        let ydur = self.y.clip_dur_s.max(0.05);
        let dist = self.combat_dist();

        if !act.looping() {
            if yt >= ydur - 0.025 {
                match act {
                    YAct::Backstep => {
                        self.y_brain.circle_dir = -self.y_brain.circle_dir;
                        let dir = self.y_brain.circle_dir;
                        let cmd = ActionCmd::loop_clip("Wyvern_Stalk_Walk", 2.15, dir * 1.25, 0.20);
                        self.start_y_action(world, YAct::Stalk, cmd);
                        self.y_brain.circle_t = 0.52;
                        self.y_brain.backstep_cd = 1.65;
                    }
                    YAct::Stagger => {
                        let dir = self.y_brain.circle_dir;
                        let cmd = ActionCmd::loop_clip("Wyvern_Stalk_Walk", 2.05, dir * 0.9, 0.22);
                        self.start_y_action(world, YAct::Stalk, cmd);
                        self.y_brain.circle_t = 0.34;
                    }
                    _ => {
                        // < 0.4 s prowl breather = real punish recovery window before next decision.
                        let cmd = ActionCmd::loop_clip("Wyvern_Prowl_Idle", 0.0, 0.0, 0.20);
                        self.start_y_action(world, YAct::ProwlIdle, cmd);
                        self.y_brain.breather_t = 0.34;
                    }
                }
            }
            return;
        }

        match act {
            YAct::ProwlIdle => {
                if self.y_brain.breather_t > 0.0 {
                    return;
                }
                self.wyvern_decide(world, dist);
            }
            YAct::Stalk => {
                if self.y_brain.circle_t > 0.0 {
                    let radial_err = dist - 5.9;
                    let ang = if radial_err > 0.8 {
                        0.72
                    } else if radial_err < -0.8 {
                        1.95
                    } else {
                        1.38
                    };
                    let dir = self.y_brain.circle_dir;
                    self.y.fwd_speed = 2.15;
                    self.y.yaw_offset = dir * ang;
                } else {
                    self.y.fwd_speed = 2.45;
                    self.y.yaw_offset = 0.0;
                    self.wyvern_decide(world, dist);
                }
            }
            _ => {}
        }
    }

    /// Returns `Some((attack_action, impact_clip_time))` during the Wyvern's live telegraph window.
    fn wyvern_threat_window(&self) -> Option<(YAct, f32)> {
        let t = self.y.clip_time_s;
        match self.y_brain.action {
            YAct::Claw if (0.14..=0.30).contains(&t) => Some((YAct::Claw, 0.55)),
            YAct::Bite if (0.14..=0.38).contains(&t) => Some((YAct::Bite, 0.72)),
            YAct::Pounce if (0.22..=0.44).contains(&t) => Some((YAct::Pounce, 1.56)),
            _ => None,
        }
    }

    /// Remaining seconds during which the Wyvern is stationary/vulnerable (recovery, breather, stagger).
    fn wyvern_vuln_remaining(&self) -> f32 {
        let t = self.y.clip_time_s;
        let d = self.y.clip_dur_s.max(0.1);
        match self.y_brain.action {
            YAct::Stagger => {
                if t >= 0.58 {
                    (d - t).max(0.0) + 0.34
                } else {
                    0.0
                }
            }
            YAct::ProwlIdle => self.y_brain.breather_t.max(0.0),
            YAct::Claw => {
                if t >= 1.45 {
                    (d - t).max(0.0) + 0.34
                } else {
                    0.0
                }
            }
            YAct::Bite => {
                if t >= 1.05 {
                    (d - t).max(0.0) + 0.34
                } else {
                    0.0
                }
            }
            YAct::Pounce => {
                if t >= 1.72 {
                    (d - t).max(0.0) + 0.34
                } else {
                    0.0
                }
            }
            YAct::Roar => {
                if t >= 1.95 {
                    (d - t).max(0.0) + 0.34
                } else {
                    0.0
                }
            }
            _ => 0.0,
        }
    }

    fn update_warrior_ai(&mut self, world: &World, dt: f32) {
        self.w_brain.evade_cd = (self.w_brain.evade_cd - dt).max(0.0);
        self.w_brain.parry_cd = (self.w_brain.parry_cd - dt).max(0.0);
        self.w_brain.attack_cd = (self.w_brain.attack_cd - dt).max(0.0);
        self.w_brain.roar_guard_t = (self.w_brain.roar_guard_t - dt).max(0.0);
        let dist = self.combat_dist();
        let w_clip = self.w.clip_name.clone();
        let w_t = self.w.clip_time_s;
        let w_dur = self.w.clip_dur_s.max(0.05);
        let y_act = self.y_brain.action;
        let y_t = self.y.clip_time_s;
        let y_seq = self.y_brain.action_seq;

        // 1. Non-looping Warrior actions (Roll_RM, Sword_Attack_RM) play out fully.
        if !self.w.looping {
            if w_t >= w_dur - 0.025 {
                if w_clip == "Sword_Attack_RM" {
                    self.w_brain.attack_cd = 0.10;
                }
                self.set_w_loop(world, "Sword_Idle", 0.0, 0.0, 0.20);
            }
            return;
        }

        // 2. Active parry brace: hold guard until the claw/bite impact resolves.
        if let Some(pseq) = self.w_brain.parry_seq {
            let still_same = pseq == y_seq && matches!(y_act, YAct::Bite | YAct::Claw);
            if still_same && y_t < self.w_brain.parry_impact_t + 0.25 {
                self.set_w_loop(world, "Sword_Idle", 0.0, 0.0, 0.12);
                return;
            }
            self.w_brain.parry_seq = None;
        }

        // 3. Live threat reaction: flanking/under Roll_RM or head-on Golden Parry at impact.
        if let Some((tact, impact_t)) = self.wyvern_threat_window() {
            if self.w_brain.defended_seq != y_seq && self.w_brain.evade_cd <= 0.0 && dist < 8.8 {
                let can_parry = self.w_brain.parry_cd <= 0.0 && dist < 5.4;
                if tact == YAct::Bite && can_parry {
                    let cmd = ActionCmd::loop_clip("Sword_Idle", 0.0, 0.0, 0.10);
                    let _ = self.w.switch_to(&world.w_skel, &world.w_clips, cmd);
                    self.w_brain.parry_seq = Some(y_seq);
                    self.w_brain.parry_impact_t = impact_t;
                    self.w_brain.defended_seq = y_seq;
                    self.w_brain.evade_cd = 0.60;
                    self.w_brain.parry_cd = 2.4;
                    self.w_brain.ev = [false; 10];
                    self.add_cue("parry_ready", 0.9, "warrior");
                    self.events.push(format!(
                        "{:.2}s Warrior AI -> head-on parry brace vs Wyvern {}",
                        self.vclock,
                        tact.label()
                    ));
                    return;
                } else {
                    let side = if self.w_brain.circle_dir >= 0.0 { 1.0 } else { -1.0 };
                    let cmd = ActionCmd {
                        clip: "Roll_RM",
                        looping: false,
                        speed: 1.04,
                        blend_s: 0.14,
                        rm_scale: 0.66,
                        fwd_speed: 0.0,
                        yaw_offset: side * 1.32,
                    };
                    let _ = self.w.switch_to(&world.w_skel, &world.w_clips, cmd);
                    self.w_brain.defended_seq = y_seq;
                    self.w_brain.circle_dir = -self.w_brain.circle_dir;
                    self.w_brain.evade_cd = 1.15;
                    self.w_brain.n_rolls += 1;
                    self.w_brain.ev = [false; 10];
                    self.add_cue("dodge_roll_side", 0.9, "warrior");
                    self.events.push(format!(
                        "{:.2}s Warrior AI -> Roll_RM lateral flank evade vs Wyvern {}",
                        self.vclock,
                        tact.label()
                    ));
                    return;
                }
            }
        }

        // 4. Roar shockwave pressure: yield ground to 9 m then brace guard head-on
        //    (guard lingers briefly so Wyvern's <0.4 s breather opens into an aimed pounce).
        if y_act == YAct::Roar && y_t > 0.30 && y_t < 2.08 {
            self.w_brain.roar_guard_t = 0.60;
            if dist < 8.75 {
                self.set_w_loop(world, "Sprint_Loop", 3.05, PI * 0.97, 0.16);
            } else {
                self.set_w_loop(world, "Sword_Idle", 0.0, 0.0, 0.18);
            }
            return;
        }
        if self.w_brain.roar_guard_t > 0.0 && dist > 6.0 {
            self.set_w_loop(world, "Sword_Idle", 0.0, 0.0, 0.18);
            return;
        }

        // 5. Punish live Recovery / Stagger windows with genuine in-reach Sword_Attack_RM hits.
        let vuln_rem = self.wyvern_vuln_remaining();
        if vuln_rem > 0.0 {
            if vuln_rem >= 0.62 && self.w_brain.attack_cd <= 0.0 && dist <= 4.35 {
                let cmd = ActionCmd {
                    clip: "Sword_Attack_RM",
                    looping: false,
                    speed: 1.02,
                    blend_s: 0.14,
                    rm_scale: 0.85,
                    fwd_speed: 0.0,
                    yaw_offset: 0.0,
                };
                let _ = self.w.switch_to(&world.w_skel, &world.w_clips, cmd);
                self.w_brain.n_attacks += 1;
                self.w_brain.ev = [false; 10];
                self.w_brain.swing_connect = false;
                self.events.push(format!(
                    "{:.2}s Warrior AI -> Sword_Attack_RM punish at {:.2}m (window {:.2}s)",
                    self.vclock, dist, vuln_rem
                ));
                return;
            }
            if dist > 4.05 {
                let (clip, spd) = if dist > 5.8 { ("Sprint_Loop", 3.15) } else { ("Jog_Fwd_Loop", 2.45) };
                self.set_w_loop(world, clip, spd, 0.0, 0.16);
                return;
            }
            if dist < 3.9 {
                self.set_w_loop(world, "Jog_Fwd_Loop", 2.10, self.w_brain.circle_dir * 1.65, 0.18);
                return;
            }
        }

        // 6. Between exchanges: Souls-like circling at 4.5..6.5 m matched to live spacing.
        let target_r = if y_act == YAct::Backstep { 6.0 } else { 5.55 };
        let radial_err = dist - target_r;
        let (clip, spd, yaw_mag) = if radial_err > 1.0 {
            if dist > 8.0 {
                ("Sprint_Loop", 3.0, 0.60)
            } else {
                ("Jog_Fwd_Loop", 2.45, 0.62)
            }
        } else if radial_err < -0.9 {
            ("Jog_Fwd_Loop", 2.25, 2.05)
        } else {
            ("Jog_Fwd_Loop", 2.05, 1.38)
        };
        let yaw_off = self.w_brain.circle_dir * yaw_mag;
        self.set_w_loop(world, clip, spd, yaw_off, 0.18);
    }

    fn update_ai(&mut self, world: &World, dt: f32) {
        self.update_wyvern_ai(world, dt);
        self.update_warrior_ai(world, dt);
    }

    /// Prevents combatants from interpenetrating while keeping crisp melee strike distance (`~3.1–3.8 m`).
    fn resolve_separation(&mut self) {
        let delta = Vec3::new(
            self.w.root_world.pos.x - self.y.root_world.pos.x,
            0.0,
            self.w.root_world.pos.z - self.y.root_world.pos.z,
        );
        let dist = delta.length();
        let min_sep = if self.w.clip_name.starts_with("Roll") || self.y_brain.action == YAct::Pounce {
            2.65
        } else {
            3.15
        };
        if dist < min_sep && dist > 1e-4 {
            let push = (min_sep - dist) * (delta / dist);
            self.w.root_world.pos += push * 0.72;
            self.y.root_world.pos -= push * 0.28;
        }
        let final_dist = Vec2::new(
            self.w.root_world.pos.x - self.y.root_world.pos.x,
            self.w.root_world.pos.z - self.y.root_world.pos.z,
        )
        .length();
        self.min_separation_m = self.min_separation_m.min(final_dist);
    }

    fn tick(&mut self, world: &World) {
        self.vclock += TICK_DT;
        if self.hitstop_left > 0.0 {
            self.hitstop_left -= TICK_DT;
            self.trauma = (self.trauma - 0.7 * TICK_DT).max(0.0);
            return;
        }
        let y_pos_before = self.y.root_world.pos;
        let w_pos_before = self.w.root_world.pos;
        self.update_ai(world, TICK_DT);
        self.w.step(&world.w_skel, &world.w_clips, TICK_DT, y_pos_before);
        self.y.step(&world.y_skel, &world.y_clips, TICK_DT, w_pos_before);
        self.resolve_separation();

        self.cclock += TICK_DT;
        self.y.render_pose = self.y.pose.clone();
        self.fluid.step(world, &mut self.y, &self.w, self.y_brain.action, TICK_DT, self.vclock);
        self.process_combat_events(world);
        self.step_cloth(world);
        self.w.rebuild_gpu_bones(&world.w_skel);
        self.y.rebuild_gpu_bones(&world.y_skel);
        self.update_trails(world);

        self.y_dist_m += Vec2::new(
            self.y.root_world.pos.x - self.prev_y_pos.x,
            self.y.root_world.pos.z - self.prev_y_pos.z,
        )
        .length();
        self.w_dist_m += Vec2::new(
            self.w.root_world.pos.x - self.prev_w_pos.x,
            self.w.root_world.pos.z - self.prev_w_pos.z,
        )
        .length();
        self.prev_y_pos = self.y.root_world.pos;
        self.prev_w_pos = self.w.root_world.pos;

        self.trauma = (self.trauma - 1.05 * TICK_DT).max(0.0);
        self.flash_extra = (self.flash_extra - 2.4 * TICK_DT).max(0.0);
    }

    fn process_combat_events(&mut self, world: &World) {
        let seed = 13000 + (self.vclock * 1000.0) as u32;
        let yg = fk_globals(&world.y_skel, &self.y.pose.locals);
        let y_chest = joint_pos_world(&world.y_skel, &yg, &self.y.root_world, "chest")
            .unwrap_or(self.y.root_world.pos + Vec3::Y * 1.4);
        let y_pelvis = joint_pos_world(&world.y_skel, &yg, &self.y.root_world, "pelvis")
            .unwrap_or(self.y.root_world.pos + Vec3::Y * 1.0);
        let y_mouth = socket_or_joint_world(&world.y_skel, &yg, &self.y.root_world, "mouth_vfx")
            .unwrap_or(y_chest + Vec3::Y * 0.8);
        let y_claw_r = joint_pos_world(&world.y_skel, &yg, &self.y.root_world, "claw_front_r").unwrap_or(y_chest);
        let y_claw_l = joint_pos_world(&world.y_skel, &yg, &self.y.root_world, "claw_front_l").unwrap_or(y_chest);
        let (sword_base, sword_tip) = sword_blade_endpoints(world, &self.w);
        let dist = self.combat_dist();
        let yt = self.y.clip_time_s;
        let act = self.y_brain.action;
        let y_seq = self.y_brain.action_seq;

        // Rhythmic footstep cues during Warrior jog/sprint and Wyvern stalk walk.
        if (self.w.clip_name == "Jog_Fwd_Loop" || self.w.clip_name == "Sprint_Loop") && self.vclock >= self.next_step_sound_w {
            let period = if self.w.clip_name == "Sprint_Loop" { 0.30 } else { 0.42 };
            self.next_step_sound_w = self.vclock + period;
            let left = ((self.vclock / period) as u32) % 2 == 0;
            self.add_cue(if left { "sprint_step_l" } else { "sprint_step_r" }, 0.68, "warrior");
            self.add_burst(FxKind::DustSmall, self.w.root_world.pos + Vec3::Y * 0.05, Vec3::Y, 0.38, seed + 1);
        }
        if self.y.clip_name == "Wyvern_Stalk_Walk" && self.vclock >= self.next_step_sound_y {
            self.next_step_sound_y = self.vclock + 0.56;
            self.add_cue("wyvern_prowl_breath", 0.5, "wyvern");
            self.add_burst(FxKind::DustSmall, Vec3::new(y_claw_r.x, 0.06, y_claw_r.z), Vec3::Y, 0.55, seed + 2);
        }

        // ---- Parry deflect resolution (timed to the exact live claw/bite impact frame) ----
        let mut parried_now = false;
        if let Some(pseq) = self.w_brain.parry_seq {
            if pseq == y_seq && matches!(act, YAct::Claw | YAct::Bite) && yt >= self.w_brain.parry_impact_t && dist < 5.6 {
                let blade_mid = sword_base.lerp(sword_tip, 0.55);
                let claw_hit = if act == YAct::Bite { y_mouth } else { y_claw_r };
                let clash = blade_mid.lerp(claw_hit, 0.25);
                let clash = Vec3::new(clash.x, clash.y.clamp(0.95, 1.75), clash.z);
                self.parry_clash_pos = Some(clash);
                self.parry_vtime = self.vclock;
                self.add_burst(FxKind::ParryBurst, clash, (claw_hit - sword_tip).normalize_or_zero(), 1.25, seed + 65);
                self.add_cue("parry_clang", 1.20, "impact");
                self.add_cue("wyvern_poise_break_roar", 1.0, "wyvern");
                self.trigger_hitstop(0.065);
                self.trauma = (self.trauma + 0.55).min(1.0);
                self.flash_extra = 1.0;
                self.flash_pos = clash;
                self.w_brain.parry_seq = None;
                self.w_brain.n_parries += 1;
                self.events.push(format!(
                    "{:.2}s Golden Parry Deflect clash (65ms hit-stop) -> Wyvern stagger",
                    self.vclock
                ));
                self.force_wyvern_stagger(world, "parried strike");
                parried_now = true;
            }
        }

        // ---- Wyvern live action FX events ----
        if !parried_now {
            match act {
                YAct::Roar => {
                    if !self.y_brain.ev[0] && yt >= 0.72 {
                        self.y_brain.ev[0] = true;
                        let dir = (self.w.root_world.pos - y_mouth).normalize_or_zero();
                        self.add_burst(FxKind::RoarMotes, y_mouth, dir, 1.15, seed + 10);
                        self.add_burst(FxKind::WingGust, self.y.root_world.pos + Vec3::Y * 1.4, Vec3::NEG_Y, 0.95, seed + 11);
                        self.add_cue("wyvern_rear_roar", 1.15, "wyvern");
                        self.add_cue("wyvern_wing_downbeat", 0.85, "wyvern");
                        self.trauma = (self.trauma + 0.42).min(1.0);
                        self.flash_extra = 0.35;
                        self.flash_pos = y_mouth;
                        self.events.push(format!("{:.2}s Wyvern_Roar_WingFlare unleashed", self.vclock));
                    }
                    if !self.y_brain.ev[1] && yt >= 1.56 {
                        self.y_brain.ev[1] = true;
                        let gp = Vec3::new((y_claw_l.x + y_claw_r.x) * 0.5, 0.08, (y_claw_l.z + y_claw_r.z) * 0.5);
                        self.add_burst(FxKind::DustBig, gp, Vec3::Y, 1.0, seed + 12);
                        self.add_cue("wyvern_claw_slam", 1.0, "wyvern");
                        self.trauma = (self.trauma + 0.24).min(1.0);
                        self.events.push(format!("{:.2}s Wyvern heavy forepaw slam (-0.7 m forward lunge)", self.vclock));
                    }
                }
                YAct::Claw => {
                    if !self.y_brain.ev[0] && yt >= 0.46 {
                        self.y_brain.ev[0] = true;
                        self.add_burst(FxKind::DustBig, Vec3::new(y_claw_r.x, 0.08, y_claw_r.z), Vec3::Y, 0.95, seed + 20);
                        self.add_cue("wyvern_claw_slam", 1.0, "wyvern");
                        self.trauma = (self.trauma + 0.22).min(1.0);
                    }
                    if !self.y_brain.ev[1] && yt >= 0.98 {
                        self.y_brain.ev[1] = true;
                        self.add_burst(FxKind::DustBig, Vec3::new(y_claw_l.x, 0.08, y_claw_l.z), Vec3::Y, 1.0, seed + 21);
                        self.add_cue("wyvern_claw_rend", 1.0, "wyvern");
                        self.trauma = (self.trauma + 0.22).min(1.0);
                    }
                }
                YAct::Bite => {
                    if !self.y_brain.ev[0] && yt >= 0.40 {
                        self.y_brain.ev[0] = true;
                        self.add_burst(FxKind::WingGust, self.y.root_world.pos + Vec3::Y * 1.1, Vec3::NEG_Y, 0.95, seed + 33);
                        self.add_cue("wyvern_wing_downbeat", 0.9, "wyvern");
                        self.add_cue("wyvern_pounce_launch", 0.85, "wyvern");
                        self.events.push(format!("{:.2}s Wyvern_Bite_Lunge serpentine snap launch (2.6 m)", self.vclock));
                    }
                    if !self.y_brain.ev[1] && yt >= 0.68 {
                        self.y_brain.ev[1] = true;
                        self.add_burst(FxKind::DustSmall, y_mouth, Vec3::NEG_Y, 0.7, seed + 34);
                        self.add_cue("wyvern_bite_snap", 1.05, "wyvern");
                        self.trauma = (self.trauma + 0.16).min(1.0);
                    }
                }
                YAct::Backstep => {
                    if !self.y_brain.ev[0] && yt >= 0.34 {
                        self.y_brain.ev[0] = true;
                        let gust_p = self.y.root_world.pos + Vec3::Y * 1.25;
                        self.add_burst(FxKind::WingGust, gust_p, Vec3::new(0.0, 0.25, 1.0), 1.15, seed + 44);
                        self.add_cue("wyvern_backstep_gust", 1.1, "wyvern");
                        self.add_cue("wyvern_wing_downbeat", 1.0, "wyvern");
                    }
                    if !self.y_brain.ev[1] && yt >= 1.08 {
                        self.y_brain.ev[1] = true;
                        let gp = Vec3::new((y_claw_l.x + y_claw_r.x) * 0.5, 0.08, (y_claw_l.z + y_claw_r.z) * 0.5);
                        self.add_burst(FxKind::DustBig, gp, Vec3::Y, 0.95, seed + 45);
                        self.add_cue("wyvern_pounce_land", 0.75, "wyvern");
                        self.trauma = (self.trauma + 0.28).min(1.0);
                        self.events.push(format!("{:.2}s Wyvern_Backstep_WingDash deep landing slide", self.vclock));
                    }
                }
                YAct::Pounce => {
                    if !self.y_brain.ev[0] && yt >= 0.50 {
                        self.y_brain.ev[0] = true;
                        self.add_burst(FxKind::WingGust, self.y.root_world.pos + Vec3::Y * 1.2, Vec3::NEG_Y, 1.2, seed + 50);
                        self.add_cue("wyvern_wing_downbeat", 1.1, "wyvern");
                        self.add_cue("wyvern_pounce_launch", 1.0, "wyvern");
                        self.events.push(format!("{:.2}s Wyvern_WingPounce_Leap airborne launch", self.vclock));
                    }
                    if !self.y_brain.ev[1] && yt >= 1.54 {
                        self.y_brain.ev[1] = true;
                        let gp = Vec3::new((y_claw_r.x + y_claw_l.x) * 0.5, 0.08, (y_claw_r.z + y_claw_l.z) * 0.5);
                        self.add_burst(FxKind::SlamImpact, gp, Vec3::Y, 1.25, seed + 55);
                        self.add_burst(FxKind::DustBig, gp, Vec3::Y, 1.35, seed + 56);
                        self.add_cue("wyvern_pounce_land", 1.15, "wyvern");
                        self.trauma = 0.95;
                        self.flash_extra = 0.45;
                        self.flash_pos = gp + Vec3::Y * 0.6;
                        self.events.push(format!("{:.2}s Wyvern_WingPounce_Leap shockwave landing", self.vclock));
                    }
                }
                YAct::Stagger => {
                    if !self.y_brain.ev[0] && yt >= 0.12 {
                        self.y_brain.ev[0] = true;
                        self.add_cue("wyvern_stagger_recover", 0.8, "wyvern");
                    }
                }
                _ => {}
            }
        }

        // ---- Warrior greatsword swing events & REAL physical blade-vs-torso hit detection ----
        if self.w.clip_name == "Sword_Attack_RM" {
            if !self.w_brain.ev[0] && self.w.clip_time_s >= 0.34 {
                self.w_brain.ev[0] = true;
                let tag = if self.w_brain.n_attacks % 2 == 0 { "greatsword_backhand" } else { "greatsword_swing_heavy" };
                self.add_cue(tag, 1.0, "warrior");
            }
            if self.w.clip_time_s >= 0.40 && self.w.clip_time_s <= 0.86 && !self.w_brain.swing_connect {
                let d = segment_segment_dist(sword_base, sword_tip, y_pelvis, y_chest);
                self.w_brain.min_swing_dist = self.w_brain.min_swing_dist.min(d);
                if d < 1.15 {
                    self.w_brain.swing_connect = true;
                    self.w_brain.n_hits += 1;
                    let hit_n = self.w_brain.n_hits;
                    let impact = sword_tip.lerp(y_chest, 0.45);
                    let impact = Vec3::new(impact.x, impact.y.clamp(0.85, 1.85), impact.z);
                    self.cleave_impact_pos = Some(impact);
                    self.cleave_impact_vtime = self.vclock;
                    if hit_n % 2 == 0 {
                        self.add_burst(FxKind::SlamImpact, impact, Vec3::Y, 1.0, seed + 40);
                        self.add_burst(FxKind::SparksHeavy, impact, (impact - y_chest).normalize_or_zero(), 1.35, seed + 41);
                        self.add_cue("lions_claw_impact_boom", 1.05, "impact");
                        self.add_cue("wyvern_poise_break_roar", 0.95, "wyvern");
                    } else {
                        self.add_burst(FxKind::SparksHeavy, impact, (impact - y_chest).normalize_or_zero(), 1.15, seed + 30);
                        self.add_cue("hit_heavy_armor_1", 1.05, "impact");
                    }
                    self.trigger_hitstop(0.055);
                    self.trauma = (self.trauma + 0.38).min(1.0);
                    self.flash_extra = 0.72;
                    self.flash_pos = impact;
                    self.events.push(format!(
                        "{:.2}s Warrior Sword_Attack_RM blade HIT #{} (55ms hit-stop, blade-torso {:.2}m)",
                        self.vclock, hit_n, d
                    ));
                    self.y_brain.poise -= 55.0;
                    if self.y_brain.poise <= 0.0 {
                        self.add_burst(FxKind::Pierce, impact, (impact - y_chest).normalize_or_zero(), 1.25, seed + 76);
                        self.add_cue("riposte_pierce_impact", 1.0, "impact");
                        self.force_wyvern_stagger(world, "greatsword poise break");
                    }
                }
            }
            if !self.w_brain.ev[1] && self.w.clip_time_s > 0.86 && !self.w_brain.swing_connect {
                self.w_brain.ev[1] = true;
                self.w_brain.n_misses += 1;
                self.events.push(format!("{:.2}s Warrior Sword_Attack_RM MISSED (blade missed Wyvern torso)", self.vclock));
            }
        }
    }

    fn step_cloth(&mut self, world: &World) {
        let rolling = self.w.clip_name.starts_with("Roll");
        let pins = cloak_capture(
            &world.w_skel,
            &self.w.pose,
            &self.w.root_world,
            CLOAK_COLS,
            CLOAK_ROWS,
            CLOAK_W_TOP,
            CLOAK_W_HEM,
            CLOAK_HEIGHT,
            None,
        );
        let colliders = cloak_colliders(&world.w_skel, &self.w.pose, &self.w.root_world, rolling);
        let _ = self.cloak_cloth.set_pin_targets(self.cloak, &pins);
        let _ = self.cloak_cloth.set_garment_colliders(self.cloak, Some(colliders.clone()));
        let back = self.w.root_world.rot * Vec3::Z;
        let roll_slip = if rolling {
            back * 2.8
        } else if self.w.clip_name == "Sword_Attack_RM" {
            back * 2.3
        } else {
            Vec3::ZERO
        };
        self.cloak_cloth.wind.base = Vec3::new(1.30, -0.05, 0.55) + roll_slip;

        if let Err(e) = self.cloak_cloth.step(TICK_DT) {
            if self.events.len() < 64 {
                self.events.push(format!("cloak step error: {e}"));
            }
        }
        if let Err(e) = self.banner_cloth.step(TICK_DT) {
            if self.events.len() < 64 {
                self.events.push(format!("banner step error: {e}"));
            }
        }
        self.cloak_colliders = colliders;
        if let Some(pos) = self.cloak_cloth.positions(self.cloak) {
            let top_mid = pos[CLOAK_COLS / 2];
            let hem_mid = pos[(CLOAK_ROWS - 1) * CLOAK_COLS + CLOAK_COLS / 2];
            let v = hem_mid - top_mid;
            let horiz = (v.x * v.x + v.z * v.z).sqrt();
            let drape_deg = horiz.atan2((-v.y).max(1e-4)).to_degrees();
            if self.w.clip_name == "Sword_Idle" {
                self.cloak_drape_angle_idle_deg = if self.cloak_drape_angle_idle_deg == 0.0 {
                    drape_deg
                } else {
                    self.cloak_drape_angle_idle_deg * 0.95 + drape_deg * 0.05
                };
            } else if self.w.clip_name == "Sprint_Loop" || self.w.clip_name == "Sword_Attack_RM" {
                self.cloak_drape_angle_action_deg = self.cloak_drape_angle_action_deg.max(drape_deg);
            }

            let mut worst = 0.0f32;
            let mut sum = 0.0f32;
            let mut n = 0u64;
            for (i, p) in pos.iter().enumerate() {
                if i < CLOAK_COLS {
                    continue;
                }
                let mut dmin = f32::INFINITY;
                for c in &self.cloak_colliders {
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
        let (base, tip) = sword_blade_endpoints(world, &self.w);
        let sword_boost = if self.w.clip_name == "Sword_Attack_RM" { 1.25 } else { 0.35 };
        self.tr_sword.push_frame(base, tip, now, TICK_DT, sword_boost);

        let yg = fk_globals(&world.y_skel, &self.y.render_pose.locals);
        let claw_pts = |side: &str| -> (Vec3, Vec3) {
            let toe = joint_pos_world(&world.y_skel, &yg, &self.y.root_world, &format!("toe_front_{side}")).unwrap_or(self.y.root_world.pos);
            let claw = joint_pos_world(&world.y_skel, &yg, &self.y.root_world, &format!("claw_front_{side}")).unwrap_or(toe + Vec3::NEG_Z * 0.2);
            let dir = (claw - toe).normalize_or_zero();
            (toe.lerp(claw, 0.35), claw + dir * 0.32)
        };
        let claw_boost = if self.y_brain.action.is_attack() { 1.2 } else { 0.4 };
        let (rb, rt) = claw_pts("r");
        let (lb, lt) = claw_pts("l");
        self.tr_claw_r.push_frame(rb, rt, now, TICK_DT, claw_boost);
        self.tr_claw_l.push_frame(lb, lt, now, TICK_DT, claw_boost);

        let tb = joint_pos_world(&world.y_skel, &yg, &self.y.root_world, "tail_5").unwrap_or(self.y.root_world.pos);
        let tt = socket_or_joint_world(&world.y_skel, &yg, &self.y.root_world, "tail_tip").unwrap_or(self.y.root_world.pos);
        self.tr_tail.push_frame(tb, tt, now, TICK_DT, 0.65);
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

fn point_segment_dist(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let ab = b - a;
    let len2 = ab.length_squared();
    let t = if len2 > 1e-8 { ((p - a).dot(ab) / len2).clamp(0.0, 1.0) } else { 0.0 };
    (a + ab * t - p).length()
}

fn segment_segment_dist(a0: Vec3, a1: Vec3, b0: Vec3, b1: Vec3) -> f32 {
    let mut d = f32::INFINITY;
    for k in 0..=10 {
        let t = k as f32 / 10.0;
        let p = a0.lerp(a1, t);
        d = d.min(point_segment_dist(p, b0, b1));
    }
    d
}


// ---------------------------------------------------------------------------
// Stateless Procedural Particle Effects (Braziers, Embers, Sparks, Parry, Dust)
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
    let a0 = (age - 0.032).max(0.0);
    let p_prev = pos + vel * a0 + Vec3::new(0.0, -gravity * a0 * a0, 0.0);
    let dirv = vel + Vec3::new(0.0, -2.0 * gravity * age, 0.0);
    let len = (p0 - p_prev).length().max(0.04);
    let axis = if dirv.length_squared() > 1e-6 { dirv.normalize() } else { Vec3::Y };
    let mut s = ParticleSprite::new(
        (p0 + p_prev) * 0.5,
        0.018 + 0.018 * hash01(seed as u64 * 31 + 7),
        [color[0], color[1], color[2], fade],
        ParticleKind::Stretched,
    );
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
    for b in &world.braziers {
        let flick = flame_flicker(b.seed, vtime);
        let base = b.pos + Vec3::new(0.0, 1.94, 0.0);
        push_glow(out, base + Vec3::new(0.0, 0.42, 0.0), 1.72 + 0.30 * flick, [0.34 * flick, 0.125 * flick, 0.034 * flick, 0.40], b.seed + 1);
        push_glow(out, base + Vec3::new(0.0, 0.30, 0.0), 0.68 + 0.12 * flick, [0.95 * flick, 0.48 * flick, 0.14 * flick, 0.24], b.seed + 2);
        for k in 0..4u32 {
            let life = 0.50 + 0.26 * hash2(b.seed, k + 7);
            let ph = (vtime / life + hash2(b.seed, k + 19) * 5.0).fract();
            let ang = hash2(b.seed, k + 43) * TAU + vtime * (1.1 + 0.3 * k as f32);
            let rad = 0.05 + 0.12 * ph;
            let pos = base
                + Vec3::new(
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
        for k in 0..30u32 {
            let h1 = hash2(b.seed, k * 3 + 1);
            let h2 = hash2(b.seed, k * 3 + 2);
            let h3 = hash2(b.seed, k * 3 + 3);
            let life = 1.05 + 1.70 * h1;
            let ph = ((vtime + h2 * 9.0) / life).fract();
            let ang = h3 * TAU + vtime * (0.55 + 0.8 * h1) + k as f32 * 0.7;
            let rad = 0.07 + (0.10 + 0.26 * h2) * ph + 0.035 * (vtime * 2.3 + k as f32).sin() * ph;
            let rise = (1.25 + 1.45 * h1) * ph.powf(0.88);
            let gust = (vtime * 1.55 + k as f32 * 1.3).sin() * 0.11 * ph;
            let pos = base
                + Vec3::new(
                    ang.cos() * rad + gust + 0.30 * ph * ph,
                    rise,
                    ang.sin() * rad + 0.18 * ph * ph + gust * 0.5,
                );
            let tw = 0.55 + 0.45 * (vtime * (9.5 + 2.0 * h1) + h2 * 27.0).sin();
            let fade = ((1.0 - ph).powf(1.20) * tw).max(0.0);
            let col = [4.7 * fade, 1.75 * fade, 0.42 * fade, fade];
            if k % 5 == 0 {
                push_glow(out, pos, 0.036 + 0.052 * h3, [4.2 * fade, 1.55 * fade, 0.42 * fade, fade], b.seed * 31 + k);
            } else if k % 2 == 0 {
                push_glow(out, pos, 0.015 + 0.026 * h3, col, b.seed * 31 + k);
            } else {
                let tail = Vec3::new(-0.07 - gust * 0.35, -0.075 - 0.07 * h1, -0.045);
                push_beam(out, pos + tail, pos, 0.008 + 0.006 * h2, [3.2 * fade, 1.10 * fade, 0.24 * fade, fade], b.seed * 31 + k);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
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
    let n = Vec3::Y;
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
                _ => [3.6, 2.95, 1.75],
            };
            let count = (36.0 * b.intensity) as usize + 12;
            emit_sparks(out, sb + 1, b.pos, b.dir, count, 2.4, 8.8, 0.26, 0.85, color, age, 0.78);
            if age < 0.18 {
                let fl = (1.0 - age / 0.18).powf(1.5);
                push_glow(out, b.pos, 0.42 + 0.65 * age / 0.18, [4.6 * fl, 3.2 * fl, 1.3 * fl, fl], sb + 101);
                push_ring(out, b.pos, 0.35 + age * 9.5, [3.8 * fl, 2.7 * fl, 1.2 * fl, fl * 0.8], sb + 103);
            }
        }
        FxKind::ParryBurst => {
            if age > 0.62 {
                return;
            }
            if age < 0.14 {
                let u = age / 0.14;
                let fl = (1.0 - u).powf(1.6);
                push_glow(out, b.pos, 0.24 + 0.52 * u, [9.5 * fl, 7.4 * fl, 3.6 * fl, fl], sb + 1);
                push_glow(out, b.pos, 0.58 + 0.80 * u, [4.6 * fl, 3.3 * fl, 1.45 * fl, fl * 0.55], sb + 2);
                push_ring(out, b.pos, 0.24 + u * 1.05, [4.8 * fl, 3.6 * fl, 1.55 * fl, fl * 0.55], sb + 3);
            }
            let axis = if b.dir.length_squared() > 0.1 { b.dir.normalize() } else { Vec3::new(0.0, 0.25, -1.0).normalize() };
            let side = axis.cross(Vec3::Y).normalize_or_zero();
            let side = if side.length_squared() > 0.5 { side } else { axis.cross(Vec3::X).normalize_or_zero() };
            let upv = axis.cross(side).normalize_or_zero();
            for i in 0..44usize {
                let h1 = hash01(sb as u64 + i as u64 * 7 + 11);
                let h2 = hash01(sb as u64 + i as u64 * 7 + 12);
                let h3 = hash01(sb as u64 + i as u64 * 7 + 13);
                let life_i = 0.16 + 0.26 * h1;
                if age > life_i {
                    continue;
                }
                let t = age / life_i;
                let fade = (1.0 - t).powf(1.35);
                let az = i as f32 / 44.0 * TAU + (h2 - 0.5) * 0.55;
                let deflect = side * az.cos() + upv * az.sin();
                let dir = (deflect * (0.82 + 0.30 * h1) + axis * (0.16 + 0.42 * h3)).normalize_or_zero();
                let speed = 9.5 + 11.5 * h1;
                let r = 0.035 + speed * age * (1.0 - 0.42 * t) + 0.12 * h3 * age;
                let len = (0.16 + 0.44 * h2) * (1.0 - 0.38 * t);
                let r_mid = (r - len * 0.42).max(0.0);
                let r_tail = (r - len).max(0.0);
                let head_a = b.pos + dir * r_mid;
                let head_b = b.pos + dir * r;
                let tail_a = b.pos + dir * r_tail;
                push_beam(out, head_a, head_b, (0.0068 + 0.0052 * h3) * (0.55 + 0.45 * fade), [7.4 * fade, 6.0 * fade, 3.3 * fade, fade * 0.95], sb + 10 + i as u32 * 2);
                push_beam(out, tail_a, head_a, (0.0026 + 0.0022 * h2) * (0.45 + 0.55 * fade), [4.2 * fade, 2.75 * fade, 1.05 * fade, fade * 0.58], sb + 11 + i as u32 * 2);
                if i % 2 == 0 {
                    push_glow(out, head_b, 0.018 + 0.020 * h3, [7.8 * fade, 6.2 * fade, 3.4 * fade, fade], sb + 120 + i as u32);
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
            }
            emit_sparks(out, sb + 301, b.pos, Vec3::Y, 40, 3.6, 10.5, 0.32, 0.95, [4.2, 2.9, 1.15], age, 1.0);
            for i in 0..16usize {
                let az = i as f32 / 16.0 * TAU + hash01(sb as u64 + i as u64 * 3) * 0.5;
                let speed = 3.2 + 2.8 * hash01(sb as u64 + i as u64 * 3 + 1);
                let vel = Vec3::new(az.cos() * speed, 0.50 + 0.45 * hash01(sb as u64 + i as u64 * 3 + 2), az.sin() * speed);
                let life = 0.95 + 0.55 * hash01(sb as u64 + i as u64 * 7 + 5);
                push_puff(out, b.pos + Vec3::new(az.cos() * 0.3, 0.20, az.sin() * 0.3), vel, age, life, 0.80 + 0.45 * hash01(sb as u64 + i as u64), [0.42, 0.40, 0.41], sb + 400 + i as u32, 0.90 * b.intensity);
            }
        }
        FxKind::DustSmall | FxKind::DustBig => {
            let big = matches!(b.kind, FxKind::DustBig);
            let life_max = if big { 1.2 } else { 0.58 };
            if age > life_max {
                return;
            }
            let n = if big { (12.0 * b.intensity).round().clamp(4.0, 16.0) as usize } else { 3 };
            for i in 0..n {
                let h1 = hash01(sb as u64 + i as u64 * 5 + 1);
                let h2 = hash01(sb as u64 + i as u64 * 5 + 2);
                let h3 = hash01(sb as u64 + i as u64 * 5 + 3);
                let az = h1 * TAU;
                let speed = (if big { 1.0 } else { 0.45 }) * (0.6 + 1.4 * h2);
                let vel = Vec3::new(az.cos() * speed, 0.18 + 0.35 * h3, az.sin() * speed);
                let life = (if big { 0.82 } else { 0.40 }) + 0.40 * h3;
                let size = (if big { 0.60 } else { 0.30 }) + 0.32 * h1;
                push_puff(out, b.pos + Vec3::new(az.cos() * 0.15, 0.05, az.sin() * 0.15), vel, age, life, size, [0.40, 0.385, 0.40], sb + 500 + i as u32, b.intensity);
            }
            if big && age < 0.2 {
                let fl = (1.0 - age / 0.2).powf(1.4);
                push_ring(out, b.pos + Vec3::new(0.0, 0.06, 0.0), 0.4 + age * 10.5, [1.5 * fl, 1.25 * fl, 0.95 * fl, fl * 0.55], sb + 9);
            }
        }
        FxKind::RoarMotes => {
            if age > 1.0 {
                return;
            }
            if age < 0.28 {
                let f2 = (1.0 - age / 0.28).powf(1.6);
                push_glow(out, b.pos, 0.45 + age * 0.9, [1.25 * f2, 0.85 * f2, 1.9 * f2, f2 * 0.45], sb + 2);
            }
            for i in 0..42usize {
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
                let pos = b.pos + dir * (0.5 + 4.5 * t * (0.5 + 0.6 * h1)) + Vec3::new(0.0, 0.45 * t, 0.0);
                let fade = ((1.0 - t) * (1.0 - t)) * 0.95;
                push_glow(out, pos, 0.045 + 0.07 * h3, [2.2 * fade * (0.5 + h2), 1.2 * fade, 3.2 * fade, fade], sb + 30 + i as u32);
            }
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
    let mut out = Vec::with_capacity(440);
    brazier_particles(world, vtime, &mut out);
    for b in &sim.bursts {
        burst_particles(b, vtime, &mut out);
    }
    for k in 0..24u32 {
        let h1 = hash2(4242, k * 5 + 1);
        let h2 = hash2(4242, k * 5 + 2);
        let h3 = hash2(4242, k * 5 + 3);
        let span = 46.0f32;
        let x = -23.0 + ((h1 * span + vtime * (0.8 + 1.1 * h3) * 0.45) % span);
        let z = -20.0 + ((h2 * span + vtime * (0.4 + 0.7 * h3) * 0.3) % span);
        let y = 0.7 + 2.8 * h3 + 0.35 * (vtime * (0.6 + h1) + h2 * 9.0).sin();
        let tw = 0.45 + 0.55 * (vtime * (1.3 + h2) + h1 * 17.0).sin().abs();
        let pos = Vec3::new(x, y, z);
        push_glow(&mut out, pos, 0.045 + 0.045 * h1, [1.85 * tw, 0.82 * tw, 0.28 * tw, tw * 0.70], 8100 + k);
    }
    out
}

// ---------------------------------------------------------------------------
// Frame Assembly
// ---------------------------------------------------------------------------

struct FrameData {
    instances: Vec<MeshInstance>,
    lights: Vec<Light>,
    particles: Vec<ParticleSprite>,
}

fn build_frame_data(world: &World, sim: &Sim, vtime: f32, camera: Camera) -> FrameData {
    let mut instances: Vec<MeshInstance> = Vec::with_capacity(world.instance_count + 180);
    for s in &world.statics {
        let mut inst = MeshInstance::new(s.mesh, s.mat, s.xf);
        inst.tint = s.tint;
        inst.emissive = s.emissive;
        inst.flags = s.flags;
        instances.push(inst);
    }
    for t in &world.trees {
        let mut inst = MeshInstance::new(t.mesh, t.mat, t.xf);
        inst.flags = if t.wind {
            InstanceFlags::CAST_SHADOW | InstanceFlags::WIND
        } else {
            InstanceFlags::CAST_SHADOW
        };
        instances.push(inst);
    }
    for b in &world.banners {
        let mut inst = MeshInstance::new(b.mesh_id, b.mat, Mat4::IDENTITY);
        inst.flags = InstanceFlags::CAST_SHADOW;
        instances.push(inst);
    }
    {
        let mut inst = MeshInstance::new(world.cloak_mesh, world.cloak_mat, Mat4::IDENTITY);
        inst.flags = InstanceFlags::CAST_SHADOW;
        instances.push(inst);
    }
    let sword_world = sword_world_matrix(world, &sim.w);
    for (mesh, mat, local) in &world.sword_parts {
        let mut inst = MeshInstance::new(*mesh, *mat, sword_world * *local);
        inst.flags = InstanceFlags::CAST_SHADOW;
        instances.push(inst);
    }

    let mut lights = Vec::with_capacity(world.braziers.len() + 4);
    for b in &world.braziers {
        let mut inst = MeshInstance::new(world.brazier_mesh, world.brazier_mat, Mat4::from_translation(b.pos) * Mat4::from_rotation_y(b.yaw));
        inst.flags = InstanceFlags::CAST_SHADOW;
        instances.push(inst);

        let bed_center = b.pos + Vec3::new(0.0, 1.872, 0.0);
        let bed_pulse = 0.88 + 0.16 * (vtime * 3.7 + b.seed as f32 * 0.21).sin();
        let bed_xf = Mat4::from_translation(bed_center) * Mat4::from_rotation_y(b.yaw) * Mat4::from_scale(Vec3::new(0.335, 0.058, 0.335));
        let mut bed = MeshInstance::new(world.ember_mesh, world.charcoal_mat, bed_xf);
        bed.prev_transform = bed_xf;
        bed.tint = [0.95, 0.78 * bed_pulse + 0.12, 0.82, 1.0];
        bed.flags = InstanceFlags::UNLIT;
        instances.push(bed);

        for k in 0..10u32 {
            let a = hash2(b.seed, k * 4 + 11) * TAU + b.yaw;
            let rr = 0.045 + 0.235 * hash2(b.seed, k * 4 + 12).sqrt();
            let s = 0.036 + 0.056 * hash2(b.seed, k * 4 + 13);
            let sy = 0.026 + 0.038 * hash2(b.seed, k * 4 + 14);
            let ember = k % 3 != 0;
            let xf = Mat4::from_translation(b.pos + Vec3::new(a.cos() * rr, 1.902 + sy * 0.42, a.sin() * rr))
                * Mat4::from_rotation_y(hash2(b.seed, k * 7 + 3) * TAU)
                * Mat4::from_scale(Vec3::new(s * 1.15, sy, s * 0.86));
            let pulse = 0.72 + 0.28 * (vtime * (4.1 + 1.3 * hash2(b.seed, k + 29)) + hash2(b.seed, k + 41) * 9.0).sin();
            let mut lump = MeshInstance::new(world.ember_mesh, if ember { world.ember_mat } else { world.charcoal_mat }, xf);
            lump.prev_transform = xf;
            lump.tint = if ember { [1.0, 0.62 + 0.34 * pulse, 0.72 + 0.20 * pulse, 1.0] } else { [0.82, 0.70 + 0.22 * pulse, 0.78, 1.0] };
            lump.emissive = if ember { 0.72 + 0.46 * pulse } else { 0.62 + 0.28 * pulse };
            lump.flags = InstanceFlags::UNLIT;
            instances.push(lump);
        }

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
            let f_slow = (vtime * (3.9 + 0.27 * jf) + phase).sin();
            let f_mid = (vtime * (7.4 + 0.43 * jf) + phase * 1.73 + 0.6).sin();
            let f_fast = (vtime * (12.9 + 0.71 * jf) + phase * 2.31 + 1.4).sin();
            let sway = 0.050 * f_slow + 0.032 * f_mid + 0.018 * f_fast;
            let lift_flick = (0.86 + 0.16 * f_mid + 0.08 * f_fast).clamp(0.62, 1.16);
            let width_f = (0.92 + 0.10 * f_fast + 0.05 * f_slow).clamp(0.74, 1.08);
            let base_pos = b.pos + rad_dir * radial + Vec3::new(0.0, 1.895 + 0.006 * (jf % 3.0), 0.0);
            let bend_yaw = b.yaw + jf * 1.37 + 0.62 * (vtime * 0.9 + phase * 0.41).sin();
            let xf = Mat4::from_translation(base_pos)
                * Mat4::from_rotation_y(bend_yaw)
                * Mat4::from_rotation_z(-lean * ang.cos() + sway * 0.7)
                * Mat4::from_rotation_x(lean * ang.sin() + sway * 0.65)
                * Mat4::from_scale(Vec3::new(width * width_f, height * lift_flick, width * width_f * 0.92));
            let (mat, tint, em) = match tier {
                0 => (world.flame_outer_mat, [0.95, 0.80 + 0.16 * lift_flick, 0.84, 1.0], 0.94),
                1 => (world.flame_mid_mat, [1.0, 0.90 + 0.08 * lift_flick, 0.92, 1.0], 0.96),
                _ => (world.flame_core_mat, [1.0, 0.96, 0.95, 1.0], 1.0),
            };
            let mut inst = MeshInstance::new(world.flame_mesh, mat, xf);
            inst.prev_transform = xf;
            inst.tint = tint;
            inst.emissive = em;
            inst.flags = InstanceFlags::UNLIT;
            instances.push(inst);
        }
        let lf = flame_flicker(b.seed ^ 0x55aa, vtime);
        lights.push(Light::point(b.pos + Vec3::new(0.0, 2.42, 0.0), [1.0, 0.50, 0.20], 52.0 * lf, 19.5));
    }

    if sim.flash_extra > 0.01 {
        lights.push(Light::point(sim.flash_pos, [1.0, 0.82, 0.55], 88.0 * sim.flash_extra, 22.0));
    }
    let focus = (sim.w.root_world.pos + sim.y.root_world.pos) * 0.5 + Vec3::new(0.0, 1.5, 0.0);
    let cam_dir = (camera.pos - focus).normalize_or_zero();
    lights.push(Light::point(focus + cam_dir * 4.5 + Vec3::new(0.0, 3.2, 0.0), [0.64, 0.76, 1.0], 128.0, 34.0));
    lights.push(Light::point(focus + Vec3::new(3.8, 2.2, 2.6), [1.0, 0.74, 0.46], 56.0, 27.0));

    let particles = collect_particles(world, sim, vtime);
    FrameData { instances, lights, particles }
}

fn skinned_instances(world: &World, sim: &Sim) -> [SkinnedInstance; 2] {
    [
        SkinnedInstance {
            mesh: world.w_skin,
            material: world.w_mat,
            transform: sim.w.root_world.matrix(),
            prev_transform: sim.w.prev_root_world.matrix(),
            tint: [1.30, 1.30, 1.36, 1.0],
            flags: InstanceFlags::CAST_SHADOW.0,
            emissive: 1.0,
            bones: sim.w.bones.clone(),
            prev_bones: sim.w.prev_bones.clone(),
        },
        SkinnedInstance {
            mesh: world.y_skin,
            material: world.y_mat,
            transform: sim.y.root_world.matrix(),
            prev_transform: sim.y.prev_root_world.matrix(),
            tint: [1.32, 1.27, 1.38, 1.0],
            flags: InstanceFlags::CAST_SHADOW.0,
            emissive: 1.0,
            bones: sim.y.bones.clone(),
            prev_bones: sim.y.prev_bones.clone(),
        },
    ]
}

impl World {
    fn sync_cloth(&mut self, sim: &Sim) {
        for (i, b) in self.banners.iter_mut().enumerate() {
            if let Some(pos) = sim.banner_cloth.positions(sim.banners[i]) {
                update_double_sided_mesh(&mut b.md, pos, &b.faces);
                if let Err(e) = self.renderer.update_mesh(b.mesh_id, &b.md) {
                    eprintln!("banner mesh update failed: {e}");
                }
            }
        }
        if let Some(pos) = sim.cloak_cloth.positions(sim.cloak) {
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
        self.grass.center_xz = [camera.pos.x, camera.pos.z];
        let ui = UiDrawList::default();
        let mut frame = RenderFrame::new(camera, self.env);
        frame.time = vtime;
        frame.dt = 1.0 / 30.0;
        frame.instances = &data.instances;
        frame.lights = &data.lights;
        frame.particles = &data.particles;
        frame.grass = Some(&self.grass);
        frame.ui = &ui;
        self.renderer.render_to_rgba8_with_stats(&frame)
    }
}

// ---------------------------------------------------------------------------
// Combatant-Tracked Cinematic Camera System
// ---------------------------------------------------------------------------

fn shake_camera(cam: Camera, trauma: f32, t: f32) -> Camera {
    let s = trauma.clamp(0.0, 1.0).powi(2);
    if s < 1e-5 {
        return cam;
    }
    let n = |k: f32| (t * (29.0 + k * 6.3) + k * 1.7).sin() * 0.62 + (t * (46.0 + k * 5.1) + k * 2.3).sin() * 0.38;
    let eye_off = Vec3::new(n(1.0), n(2.0), n(3.0)) * (0.18 * s);
    let tgt_off = Vec3::new(n(4.0), n(5.0), n(6.0)) * (0.11 * s);
    let mut out = cam;
    out.pos += cam.right() * eye_off.x + cam.up() * eye_off.y + cam.forward() * eye_off.z;
    let tgt = cam.pos + cam.forward() * 8.0 + cam.right() * tgt_off.x + cam.up() * tgt_off.y;
    let mut c2 = Camera::look_at(out.pos, tgt, cam.fov_y);
    c2.near = cam.near;
    out.rot = c2.rot;
    out
}

struct CameraSmoother {
    eye: Vec3,
    target: Vec3,
    fov_deg: f32,
    initialized: bool,
}

impl CameraSmoother {
    fn new() -> Self {
        Self { eye: Vec3::ZERO, target: Vec3::ZERO, fov_deg: 48.0, initialized: false }
    }

    fn eval_target(sim: &Sim, t: f32) -> (Vec3, Vec3, f32) {
        let wp = sim.w.root_world.pos;
        let yp = sim.y.root_world.pos;
        let sep = Vec2::new(wp.x - yp.x, wp.z - yp.z).length();
        let mid = wp.lerp(yp, 0.50);
        // Smooth slow cinematic pendulum orbit around the live midpoint, always framing both combatants.
        let orbit = (0.34 * t + 0.55).sin() * 56.0f32.to_radians()
            + (0.17 * t + 1.10).sin() * 14.0f32.to_radians()
            + 0.52;
        // Keep the orbit distance strictly in the 9.5..11.5 m showcase band, widening gently with spacing.
        let dist = (9.7 + 0.17 * sep.clamp(0.0, 10.5)).clamp(9.5, 11.5);
        // Follow the Wyvern's real vertical leap (pelvis world height above grounded stand).
        let lev = (sim.fluid.pelvis_world_y - 0.95).clamp(0.0, 1.8);
        let eye_y = 2.55 + 0.62 * lev + 0.18 * (0.31 * t + 0.4).sin();
        let tgt_y = 1.55 + 0.55 * lev;
        let offset = Vec3::new(orbit.cos(), 0.0, orbit.sin()) * dist;
        let mut eye = Vec3::new(mid.x + offset.x, eye_y, mid.z + offset.z);
        // Keep camera safely inside the sanctuary columns.
        let eh = Vec2::new(eye.x, eye.z);
        if eh.length() > 21.0 {
            let c = eh.normalize() * 21.0;
            eye.x = c.x;
            eye.z = c.y;
        }
        let target = Vec3::new(mid.x, tgt_y, mid.z);
        (eye, target, 49.5 + 2.0 * lev.min(1.0))
    }

    fn update(&mut self, sim: &Sim, t: f32, dt: f32) -> Camera {
        let (raw_eye, raw_tgt, raw_fov) = Self::eval_target(sim, t);
        if !self.initialized {
            self.eye = raw_eye;
            self.target = raw_tgt;
            self.fov_deg = raw_fov;
            self.initialized = true;
        } else {
            let alpha = 1.0 - (-dt * 3.6).exp();
            self.eye = self.eye.lerp(raw_eye, alpha);
            self.target = self.target.lerp(raw_tgt, alpha);
            self.fov_deg += (raw_fov - self.fov_deg) * alpha;
        }
        Camera::look_at(self.eye, self.target, self.fov_deg.to_radians())
    }
}

fn still_camera(tag: &str, world: &World, sim: &Sim) -> Camera {
    let wp = sim.w.root_world.pos;
    let yp = sim.y.root_world.pos;
    let axis = Vec3::new(wp.x - yp.x, 0.0, wp.z - yp.z).normalize_or_zero();
    let axis = if axis.length_squared() > 0.5 { axis } else { Vec3::Z };
    let right = Vec3::Y.cross(axis).normalize();
    let mid = (wp + yp) * 0.5;

    let base = match tag {
        "01_arena_standoff" => {
            let eye = mid + axis * 7.8 + right * 5.2 + Vec3::Y * 3.1;
            Camera::look_at(eye, mid + Vec3::Y * 1.85, 50.0f32.to_radians())
        }
        "02_closeup_hands_greatsword" => {
            // Unobstructed macro close-up of the Warrior's right steel gauntlet gripping the leather hilt & crossguard!
            let wg = fk_globals(&world.w_skel, &sim.w.pose.locals);
            let hand_w = joint_pos_world(&world.w_skel, &wg, &sim.w.root_world, "hand_r").unwrap_or(wp + Vec3::Y * 1.0);
            let (base_w, tip_w) = sword_blade_endpoints(world, &sim.w);
            let fwd = sim.w.root_world.rot * Vec3::NEG_Z;
            let r_dir = sim.w.root_world.rot * Vec3::X;
            let focus = hand_w.lerp(base_w, 0.35);
            let eye = hand_w + r_dir * 0.62 - fwd * 0.68 + Vec3::Y * 0.24;
            let _ = tip_w;
            Camera::look_at(eye, focus, 36.0f32.to_radians())
        }
        "03_wyvern_roar_wing_flare" => {
            let eye = yp + axis * 5.6 + right * 4.8 + Vec3::Y * 1.65;
            Camera::look_at(eye, yp + Vec3::Y * 2.45, 44.0f32.to_radians())
        }
        "04_dodge_roll_under_claws" => {
            let eye = mid + right * 6.4 + axis * 1.4 + Vec3::Y * 1.05;
            Camera::look_at(eye, wp.lerp(yp, 0.35) + Vec3::Y * 1.15, 47.0f32.to_radians())
        }
        "05_lions_claw_mid_flip" => {
            // Dynamic right-front 3/4 hero shot showcasing the full lunging Sword_Attack_RM cleave & greatsword arc!
            let eye = mid - right * 5.6 + axis * 2.1 + Vec3::Y * 1.38;
            Camera::look_at(eye, wp.lerp(yp, 0.44) + Vec3::Y * 1.25, 46.0f32.to_radians())
        }
        "06_lions_claw_impact_hitstop" => {
            // Dramatic impact hit-stop shot on the second heavy cleave & sparks!
            let eye = mid - right * 5.6 + axis * 1.8 + Vec3::Y * 1.32;
            Camera::look_at(eye, wp.lerp(yp, 0.52) + Vec3::Y * 1.35, 46.0f32.to_radians())
        }
        "07_parry_deflect_clash" => {
            // Clean 3/4 side profile showing BOTH bracing knight, lunging Wyvern, and blinding golden parry spark burst!
            let eye = mid + right * 6.8 + axis * 1.5 + Vec3::Y * 1.62;
            Camera::look_at(eye, mid + Vec3::Y * 1.48, 44.0f32.to_radians())
        }
        "08_riposte_and_cloak_back" => {
            // Over-the-shoulder rear-3/4 view highlighting the naturally draped crimson-gold cloak & decisive follow-through!
            let w_back = sim.w.root_world.rot * Vec3::Z;
            let w_left = sim.w.root_world.rot * Vec3::NEG_X;
            let eye = wp + w_back * 3.1 + w_left * 1.85 + Vec3::Y * 1.82;
            Camera::look_at(eye, wp.lerp(yp, 0.45) + Vec3::Y * 1.18, 43.0f32.to_radians())
        }
        _ => CameraSmoother::new().update(sim, 0.0, 1.0),
    };
    shake_camera(base, sim.trauma * 0.65, sim.vclock)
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
        "01_arena_standoff" => sim.cclock >= 0.70,
        "02_closeup_hands_greatsword" => sim.cclock >= 2.20,
        "03_wyvern_roar_wing_flare" => {
            sim.y_brain.action == YAct::Roar && sim.y.clip_time_s >= 0.98 && sim.y.clip_time_s <= 1.40
        }
        "04_dodge_roll_under_claws" => {
            sim.w.clip_name.starts_with("Roll")
                && sim.y_brain.action == YAct::Claw
                && sim.y.clip_time_s >= 0.38
                && sim.y.clip_time_s <= 1.10
        }
        "05_lions_claw_mid_flip" => {
            sim.w.clip_name == "Sword_Attack_RM" && sim.w.clip_time_s >= 0.32 && sim.w.clip_time_s <= 0.50
        }
        "06_lions_claw_impact_hitstop" => {
            sim.cleave_impact_pos.is_some() && sim.vclock >= sim.cleave_impact_vtime + 0.03
        }
        "07_parry_deflect_clash" => {
            sim.parry_clash_pos.is_some() && sim.vclock >= sim.parry_vtime + 0.03
        }
        "08_riposte_and_cloak_back" => sim.cclock >= 18.55,
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// Offline Stereo 48 kHz DSP Soundtrack Synthesizer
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
            f_start * (f_peak / f_start.max(1.0)).powf(smoothstep01(u * 2.0))
        } else {
            f_peak * (f_end / f_peak.max(1.0)).powf(smoothstep01((u - 0.5) * 2.0))
        };
        let f = 2.0 * (PI * fc.min(sr * 0.45) / sr).sin();
        let x = noise_at(seed, n);
        low += f * band;
        let high = x - low - damp * band;
        band += f * high;
        let s = band * env(u) * gain;
        buf.add(i as usize, s * gl, s * gr);
    }
}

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

#[allow(clippy::too_many_arguments)]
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
    add_saw(buf, t0, 0.20, 0.90 * gain, pan, 96.0, 46.0, 3, 0.0, 0.0, &|u| (1.0 - u).powf(2.2), seed);
    add_band_noise(buf, t0, 0.12, 0.50 * gain, pan, 1100.0, 1000.0, 260.0, 1.1, &|u| (1.0 - u).powf(3.0), seed + 3);
    add_partial(buf, t0 + 0.004, 0.10, 0.09 * gain, pan, 1960.0 + 220.0 * hash01(seed), 36.0, None, 0.0);
    if heavy {
        add_band_noise(buf, t0 + 0.02, 0.16, 0.24 * gain, pan, 2400.0, 2000.0, 900.0, 1.6, &|u| (1.0 - u).powf(2.5), seed + 7);
    }
}

fn sfx_sword_whoosh(buf: &mut StereoBuf, t0: f32, gain: f32, pan0: f32, pan1: f32, f_peak: f32, dur: f32, seed: u64) {
    let mid = (pan0 + pan1) * 0.5;
    add_band_noise(buf, t0, dur, 0.62 * gain, mid, 420.0, f_peak, 360.0, 1.4, &env_arch(1.6), seed);
    add_band_noise(buf, t0 + dur * 0.08, dur * 0.8, 0.34 * gain, pan1, f_peak * 1.6, f_peak * 2.4, f_peak * 0.9, 2.4, &env_arch(2.2), seed + 11);
    add_partial(buf, t0 + dur * 0.25, dur * 0.9, 0.07 * gain, pan1, 2350.0 + 400.0 * hash01(seed), 16.0, Some((58.0, 0.5)), 0.0);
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
        smoothstep01(u / 0.10) * (1.0 - smoothstep01((u - 0.65) / 0.35))
    };
    add_saw(buf, t0, dur, 0.75 * gain, 0.0, f_lo, f_hi, 7, if painful { 31.0 } else { 24.0 }, 0.45, &env, seed);
    add_saw(buf, t0 + 0.03, dur * 0.94, 0.42 * gain, -0.25, f_lo * 1.5, f_hi * 1.42, 5, 19.0, 0.35, &env, seed + 3);
    add_band_noise(buf, t0, dur, 0.75 * gain, -0.15, 520.0, 760.0, 320.0, 1.8, &env, seed + 13);
    add_band_noise(buf, t0 + 0.02, dur * 0.95, 0.50 * gain, 0.18, 1150.0, 1650.0, 700.0, 2.2, &env, seed + 17);
}

fn sfx_parry_clang(buf: &mut StereoBuf, t0: f32, gain: f32, seed: u64) {
    add_band_noise(buf, t0, 0.045, 0.95 * gain, 0.05, 5200.0, 6000.0, 3200.0, 0.8, &|u| (1.0 - u).powf(2.4), seed);
    let partials = [523.0f32, 1187.0, 1733.0, 2569.0, 3410.0, 4620.0, 5890.0, 7150.0];
    for (k, f) in partials.iter().enumerate() {
        let dec = 11.0 + 3.2 * k as f32;
        let p = (k as f32 - 3.0) * 0.10;
        add_partial(buf, t0, 1.25, 0.22 * gain / (1.0 + 0.28 * k as f32), p, *f, dec, Some((13.0 + k as f32, 0.22)), 0.0);
        add_partial(buf, t0, 0.90, 0.10 * gain / (1.0 + 0.30 * k as f32), -p, *f * 1.006, dec * 1.4, None, 0.0);
    }
    add_saw(buf, t0, 0.30, 0.65 * gain, 0.0, 150.0, 70.0, 3, 0.0, 0.0, &|u| (1.0 - u).powf(2.8), seed + 1);
}

fn sfx_impact_boom(buf: &mut StereoBuf, t0: f32, gain: f32, seed: u64, big: bool) {
    let dur = if big { 1.3 } else { 0.7 };
    add_saw(buf, t0, dur, 1.05 * gain, 0.0, if big { 68.0 } else { 84.0 }, 28.0, 4, 0.0, 0.0, &|u| (1.0 - u).powf(2.3), seed);
    add_band_noise(buf, t0, if big { 1.5 } else { 0.8 }, 0.9 * gain, 0.0, 2600.0, 1800.0, 110.0, 0.7, &|u| (1.0 - u).powf(2.0), seed + 1);
    add_band_noise(buf, t0, 0.07, 1.0 * gain, 0.1, 3800.0, 4200.0, 2400.0, 0.9, &|u| (1.0 - u).powf(2.2), seed + 3);
    for (k, f) in [640.0f32, 911.0, 1447.0, 2318.0, 3260.0].iter().enumerate() {
        add_partial(buf, t0 + 0.004, if big { 1.3 } else { 0.7 }, 0.13 * gain / (1.0 + 0.25 * k as f32), (k as f32 - 2.0) * 0.12, *f, 6.0 + 1.6 * k as f32, Some((9.0 + k as f32, 0.3)), 0.0);
    }
}

fn synth_soundtrack(cues: &[AudioCue], duration: f32, wav_path: &Path) -> Result<(f32, f32), String> {
    let sr = 48000u32;
    let mut buf = StereoBuf::new(duration, sr);
    let dur = duration;
    let fade_io = |u: f32| smoothstep01(u / 0.03) * (1.0 - smoothstep01((u - 0.955) / 0.045));
    let wind_env = move |u: f32| fade_io(u) * (0.62 + 0.24 * (u * dur * 0.45 * TAU).sin() + 0.14 * (u * dur * 0.19 * TAU + 1.1).sin());
    add_band_noise(&mut buf, 0.0, dur, 0.18, -0.55, 150.0, 440.0, 170.0, 0.75, &wind_env, 101);
    add_band_noise(&mut buf, 0.0, dur, 0.18, 0.55, 190.0, 360.0, 140.0, 0.75, &|u| wind_env(u) * (0.8 + 0.2 * (u * dur * 0.7 * TAU).cos()), 202);
    add_band_noise(&mut buf, 0.0, dur, 0.30, 0.0, 48.0, 92.0, 42.0, 0.8, &|u| fade_io(u) * (0.7 + 0.3 * (u * dur * 0.23 * TAU).sin()), 303);
    for (f, g, pan) in [(55.0f32, 0.095f32, -0.3f32), (82.5, 0.065, 0.3), (110.0, 0.04, 0.0)] {
        add_saw(&mut buf, 0.0, dur, g, pan, f, f * 1.004, 4, 0.0, 0.0, &|u| fade_io(u) * (0.72 + 0.28 * (u * 0.5 * TAU).sin()), 606 + f as u64);
    }
    for (tt, pan, seed) in [(0.35f32, -0.4f32, 11u64), (10.6, 0.45, 23), (17.4, -0.1, 37)] {
        add_band_noise(&mut buf, tt, 2.6, 0.32, pan, 86.0, 74.0, 42.0, 0.8, &|u| smoothstep01(u / 0.08) * (1.0 - u).powf(1.9), 700 + seed);
    }
    for k in 0..220u32 {
        let tt = hash01(9000 + k as u64) * (dur - 0.2) + 0.05;
        let pan = (hash01(9500 + k as u64) - 0.5) * 1.7;
        let f = 2400.0 + 3200.0 * hash01(9800 + k as u64);
        add_band_noise(&mut buf, tt, 0.035, 0.11 + 0.11 * hash01(9900 + k as u64), pan, f, f, f * 0.7, 1.8, &|u| (1.0 - u).powf(2.5), 1200 + k as u64);
    }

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
            "sprint_step_l" | "sprint_step_r" => {
                sfx_footstep(&mut buf, t, 0.48 * inten, pan + if cue.tag.ends_with("_l") { -0.2 } else { 0.2 }, false, seed);
            }
            "dodge_roll_fwd" | "dodge_roll_side" => {
                add_band_noise(&mut buf, t, 0.62, 0.42 * inten, pan + 0.15, 280.0, 980.0, 260.0, 1.1, &env_arch(1.3), seed);
                sfx_footstep(&mut buf, t + 0.74, 0.52 * inten, pan, true, seed + 9);
            }
            "greatsword_swing_heavy" => sfx_sword_whoosh(&mut buf, t, 0.88 * inten, -0.35, 0.35, 2100.0, 0.34, seed),
            "greatsword_backhand" => sfx_sword_whoosh(&mut buf, t, 0.86 * inten, 0.3, -0.3, 2500.0, 0.30, seed),
            "lions_claw_impact_boom" => sfx_impact_boom(&mut buf, t, 1.0 * inten, seed, true),
            "hit_heavy_armor_1" | "hit_heavy_armor_2" => sfx_armor_hit(&mut buf, t, 0.88 * inten, seed, 105.0),
            "parry_ready" => {
                add_partial(&mut buf, t, 0.22, 0.10 * inten, -0.2, 3350.0, 26.0, Some((44.0, 0.5)), 0.0);
            }
            "parry_clang" => sfx_parry_clang(&mut buf, t, 1.05 * inten, seed),
            "riposte_pierce_impact" => {
                add_saw(&mut buf, t, 0.36, 0.88 * inten, 0.0, 130.0, 54.0, 4, 0.0, 0.0, &|u| (1.0 - u).powf(2.5), seed);
                sfx_impact_boom(&mut buf, t, 0.85 * inten, seed + 2, true);
            }
            "wyvern_rear_roar" => sfx_roar(&mut buf, t, 0.95 * inten, 1.35, 88.0, 126.0, false, seed),
            "wyvern_poise_break_roar" => sfx_roar(&mut buf, t, 0.95 * inten, 1.15, 132.0, 82.0, true, seed),
            "wyvern_stagger_recover" => sfx_roar(&mut buf, t, 0.42 * inten, 0.72, 86.0, 70.0, true, seed),
            "wyvern_prowl_breath" => {
                add_band_noise(&mut buf, t, 0.65, 0.16 * inten, 0.25, 150.0, 230.0, 120.0, 1.1, &env_arch(1.3), seed);
                add_saw(&mut buf, t + 0.05, 0.55, 0.20 * inten, 0.2, 74.0, 62.0, 4, 15.0, 0.4, &env_arch(1.4), seed + 1);
            }
            "wyvern_claw_slam" | "wyvern_claw_rend" => {
                add_band_noise(&mut buf, t - 0.12, 0.32, 0.62 * inten, 0.25, 1600.0, 1300.0, 220.0, 1.4, &env_arch(1.6), seed);
                sfx_impact_boom(&mut buf, t, 0.52 * inten, seed + 3, false);
            }
            "wyvern_wing_downbeat" => {
                add_band_noise(&mut buf, t, 0.50, 0.72 * inten, 0.2, 170.0, 290.0, 110.0, 0.9, &env_arch(1.3), seed);
                add_saw(&mut buf, t + 0.03, 0.42, 0.82 * inten, 0.1, 78.0, 44.0, 3, 0.0, 0.0, &env_arch(1.5), seed + 1);
            }
            "wyvern_pounce_launch" => {
                sfx_roar(&mut buf, t, 0.72 * inten, 0.9, 96.0, 126.0, false, seed);
            }
            "wyvern_bite_snap" => {
                add_band_noise(&mut buf, t - 0.03, 0.10, 0.78 * inten, 0.2, 2200.0, 1600.0, 380.0, 1.6, &env_arch(1.5), seed);
                add_saw(&mut buf, t, 0.28, 0.85 * inten, 0.15, 150.0, 62.0, 4, 0.0, 0.0, &|u| (1.0 - u).powf(2.4), seed + 1);
                sfx_roar(&mut buf, t, 0.36 * inten, 0.42, 120.0, 88.0, false, seed + 2);
            }
            "wyvern_backstep_gust" => {
                add_band_noise(&mut buf, t, 0.55, 0.78 * inten, 0.22, 180.0, 340.0, 95.0, 0.85, &env_arch(1.25), seed);
                add_saw(&mut buf, t + 0.02, 0.46, 0.85 * inten, 0.1, 84.0, 40.0, 3, 0.0, 0.0, &env_arch(1.4), seed + 1);
                add_band_noise(&mut buf, t + 0.05, 0.35, 0.32 * inten, 0.15, 1200.0, 900.0, 300.0, 1.2, &env_arch(1.5), seed + 2);
            }
            "wyvern_pounce_land" => {
                sfx_impact_boom(&mut buf, t, 1.0 * inten, seed, true);
                sfx_footstep(&mut buf, t, 0.85 * inten, 0.2, true, seed + 4);
            }
            _ => {
                add_band_noise(&mut buf, t, 0.08, 0.08 * inten, pan, 500.0, 500.0, 400.0, 1.2, &env_arch(1.5), seed);
            }
        }
    }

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
    println!(
        "[audio] wrote {} ({:.2} s stereo 48 kHz, peak {:.3}, rms {:.4}, {} cues, {} tags)",
        wav_path.display(),
        duration,
        peak,
        rms,
        cues.len(),
        counts_by_tag.len()
    );
    Ok((peak, rms))
}

// ---------------------------------------------------------------------------
// Stills / Video / Probe Runners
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
    captured: Vec<(String, f32, f32, f32, f32)>,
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
    for _step in 0..1400usize {
        for tag in STILL_TAGS {
            if captured.iter().any(|(t, ..)| t == tag) || !should_capture(tag, &sim) {
                continue;
            }
            let cam = still_camera(tag, world, &sim);
            world.renderer.reset_history();
            for _ in 0..4 {
                let _ = world.render_sim(&sim, cam, sim.vclock);
            }
            let (px, st) = world.render_sim(&sim, cam, sim.vclock);
            let path = out.join(format!("{tag}.png"));
            write_png(&path, STILL_W, STILL_H, &px)?;
            let luma = mean_luma(&px);
            println!(
                "[still] {tag}.png  v={:.2}s c={:.2}s  w={} y={}  luma={:.1}  gpu={:.1}ms ({:.1}s)",
                sim.vclock, sim.cclock, sim.w.clip_name, sim.y.clip_name, luma, st.gpu_ms, t_start.elapsed().as_secs_f32()
            );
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
    s.post.contrast = 1.10;
    s.post.saturation = 1.12;
    s.post.bloom_strength = 0.085;
    s.sharpen = 0.26;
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
    cloak_pen_max_mm: f32,
    cloak_pen_avg_mm: f32,
    cloak_pen_samples: u64,
    cloak_pen_over_1mm: u64,
    cloak_drape_idle_deg: f32,
    cloak_drape_action_deg: f32,
    hitstops: u32,
    events: Vec<String>,
    warrior_clips_played: Vec<String>,
    wyvern_clips_played: Vec<String>,
    warrior_max_ground_lift_mm: f32,
    wyvern_max_ground_lift_mm: f32,
    min_separation_m: f32,
    y_dist_m: f32,
    w_dist_m: f32,
    y_backsteps: u32,
    y_claw: u32,
    y_bite: u32,
    y_pounces: u32,
    y_roars: u32,
    y_staggers: u32,
    w_rolls: u32,
    w_parries: u32,
    w_attacks: u32,
    w_hits: u32,
    w_misses: u32,
    head_max_step_deg: f32,
    head_osc_reversals: u32,
}

fn run_video(world: &mut World) -> Result<VideoReport, String> {
    let out = Path::new(OUT_DIR);
    world.renderer.resize(VIDEO_W, VIDEO_H);
    world.renderer.set_settings(video_settings());
    world.renderer.set_sync_timings(true);
    world.renderer.reset_history();
    let mut sim = Sim::new(world)?;
    let mut cam_smoother = CameraSmoother::new();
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
            let smooth_cam = cam_smoother.update(&sim, vtime, 1.0 / VIDEO_FPS as f32);
            let cam = shake_camera(smooth_cam, sim.trauma, sim.vclock);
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
                let wp = sim.w.root_world.pos;
                let yp = sim.y.root_world.pos;
                let sep = Vec2::new(wp.x - yp.x, wp.z - yp.z).length();
                println!(
                    "[video] {:3}/600 v={:.2}s c={:.2}s | w={}@{:.2} ({:+.1},{:+.1}) | y={}@{:.2} ({:+.1},{:+.1}) | sep={:.2}m gpu={:.1}ms ({:.1}s)",
                    f, sim.vclock, sim.cclock, sim.w.clip_name, sim.w.clip_time_s, wp.x, wp.z,
                    sim.y.clip_name, sim.y.clip_time_s, yp.x, yp.z, sep, st.gpu_ms, wall.elapsed().as_secs_f32()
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

    let (peak, rms) = synth_soundtrack(&sim.cues, DURATION, &wav)?;
    let mux = Command::new("nice")
        .args(["-n", "10", "ffmpeg", "-y", "-loglevel", "error", "-i"])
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

    print_sim_metrics(&sim, "video");
    validate_sim_invariants(&sim)?;

    let free_verts = (CLOAK_ROWS - 1) * CLOAK_COLS;
    Ok(VideoReport {
        audio_cues: sim.cues.clone(),
        audio_peak: peak,
        audio_rms: rms,
        avg_gpu_ms: if gpu_n > 0 { gpu_sum / gpu_n as f32 } else { 0.0 },
        avg_cpu_ms: cpu_sum / VFRAMES as f32,
        avg_triangles: tri_sum / VFRAMES as f64,
        frames: VFRAMES,
        cloak_pen_max_mm: sim.cloak_pen_max_mm,
        cloak_pen_avg_mm: if sim.cloak_pen_samples > 0 {
            (sim.cloak_pen_avg_mm / (sim.cloak_pen_samples as f64 / free_verts as f64)) as f32
        } else {
            0.0
        },
        cloak_pen_samples: sim.cloak_pen_samples,
        cloak_pen_over_1mm: sim.cloak_pen_over_1mm,
        cloak_drape_idle_deg: sim.cloak_drape_angle_idle_deg,
        cloak_drape_action_deg: sim.cloak_drape_angle_action_deg,
        hitstops: sim.hitstops_triggered,
        events: sim.events.clone(),
        warrior_clips_played: sim.w.clips_played.clone(),
        wyvern_clips_played: sim.y.clips_played.clone(),
        warrior_max_ground_lift_mm: sim.w.max_ground_lift_mm,
        wyvern_max_ground_lift_mm: sim.y.max_ground_lift_mm,
        min_separation_m: sim.min_separation_m,
        y_dist_m: sim.y_dist_m,
        w_dist_m: sim.w_dist_m,
        y_backsteps: sim.y_brain.n_backstep,
        y_claw: sim.y_brain.n_claw,
        y_bite: sim.y_brain.n_bite,
        y_pounces: sim.y_brain.n_pounce,
        y_roars: sim.y_brain.n_roar,
        y_staggers: sim.y_brain.n_stagger,
        w_rolls: sim.w_brain.n_rolls,
        w_parries: sim.w_brain.n_parries,
        w_attacks: sim.w_brain.n_attacks,
        w_hits: sim.w_brain.n_hits,
        w_misses: sim.w_brain.n_misses,
        head_max_step_deg: sim.fluid.head_max_step_deg,
        head_osc_reversals: sim.fluid.head_osc_reversals,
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

fn write_telemetry(
    world: &World,
    gpu: &nocturne_render::Gpu,
    stills: Option<&StillReport>,
    video: Option<&VideoReport>,
) -> Result<(), String> {
    let mut j = String::with_capacity(4096);
    let _ = writeln!(j, "{{");
    let _ = writeln!(j, "  \"showcase\": \"W8-4C Athletic Fluid Dragon Boss Duel (Autonomous Reactive AI, Matte Organic PBR, Zero Head-Shake)\",");
    let _ = writeln!(
        j,
        "  \"duration_s\": {:.1}, \"fps\": {}, \"frames\": {}, \"video_size\": [{}, {}], \"stills_size\": [{}, {}],",
        DURATION, VIDEO_FPS, VFRAMES, VIDEO_W, VIDEO_H, STILL_W, STILL_H
    );
    let _ = writeln!(j, "  \"gpu\": \"{}\", \"gpu_backend\": \"{:?}\", \"wgpu_errors\": {},", json_escape(&gpu.info.name), gpu.info.backend, gpu.errors());
    let _ = writeln!(
        j,
        "  \"assets\": {{\"warrior_glb\": \"{}\", \"wyvern_glb\": \"{}\", \"warrior_tris\": {}, \"wyvern_tris\": {}, \"warrior_joints\": {}, \"wyvern_joints\": {}, \"warrior_imported_clips\": {}, \"wyvern_imported_clips\": {}, \"greatsword_tris\": {}}},",
        WARRIOR_GLB, WYVERN_GLB, world.w_tris, world.y_tris, world.w_skel.joints.len(), world.y_skel.joints.len(), world.w_clips.len(), world.y_clips.len(), world.sword_tris
    );
    let _ = writeln!(
        j,
        "  \"arena\": {{\"size_m\": [100.0, 100.0], \"flagstone_radius_m\": {:.1}, \"ruined_columns\": 16, \"braziers\": {}, \"live_banners\": {}, \"glb_trees\": {}, \"gpu_grass_grid_n\": {}, \"static_tris\": {}, \"tree_library_tris\": {}, \"brazier_tris_each\": {}}},",
        ARENA_R, world.braziers.len(), world.banners.len(), world.tree_count, world.grass.grid_n, world.static_tris, world.tree_tris, world.brazier_tris
    );
    if let Some(v) = video {
        let _ = writeln!(j, "  \"animation\": {{");
        let _ = writeln!(j, "    \"source\": \"imported_gltf_mocap_direct\",");
        let _ = writeln!(j, "    \"warrior_clips_used\": {:?},", v.warrior_clips_played);
        let _ = writeln!(j, "    \"wyvern_clips_used\": {:?},", v.wyvern_clips_played);
        let _ = writeln!(j, "    \"warrior_max_ground_lift_mm\": {:.2},", v.warrior_max_ground_lift_mm);
        let _ = writeln!(j, "    \"wyvern_max_ground_lift_mm\": {:.2},", v.wyvern_max_ground_lift_mm);
        let _ = writeln!(j, "    \"min_combatant_separation_m\": {:.3},", v.min_separation_m);
        let _ = writeln!(j, "    \"hitstops_triggered\": {},", v.hitstops);
        let _ = writeln!(j, "    \"audio_notify_count\": {},", v.audio_cues.len());
        let _ = writeln!(j, "    \"events\": [");
        for (i, e) in v.events.iter().enumerate() {
            let _ = writeln!(j, "      \"{}\"{}", json_escape(e), if i + 1 < v.events.len() { "," } else { "" });
        }
        let _ = writeln!(j, "    ]");
        let _ = writeln!(j, "  }},");
        let _ = writeln!(
            j,
            "  \"cloak\": {{\"sim_vertices\": {}, \"double_sided_render_vertices\": {}, \"max_penetration_mm\": {:.4}, \"mean_penetration_mm\": {:.5}, \"vertex_frame_checks\": {}, \"samples_over_1mm\": {}, \"idle_drape_angle_deg\": {:.1}, \"action_billow_angle_deg\": {:.1}}},",
            CLOAK_COLS * CLOAK_ROWS, CLOAK_COLS * CLOAK_ROWS * 2, v.cloak_pen_max_mm, v.cloak_pen_avg_mm, v.cloak_pen_samples, v.cloak_pen_over_1mm, v.cloak_drape_idle_deg, v.cloak_drape_action_deg
        );
        let _ = writeln!(
            j,
            "  \"combat_ai\": {{\"driver\": \"autonomous_reactive_state_machines\", \"wyvern_total_distance_m\": {:.2}, \"warrior_total_distance_m\": {:.2}, \"wyvern_backsteps\": {}, \"wyvern_claw_lunges\": {}, \"wyvern_bite_lunges\": {}, \"wyvern_pounces\": {}, \"wyvern_roars\": {}, \"wyvern_staggers\": {}, \"warrior_roll_dodges\": {}, \"warrior_parries\": {}, \"warrior_sword_attacks\": {}, \"warrior_sword_hits\": {}, \"warrior_sword_misses\": {}, \"wyvern_head_max_frame_delta_deg\": {:.3}, \"wyvern_head_oscillation_reversals\": {}}},",
            v.y_dist_m, v.w_dist_m, v.y_backsteps, v.y_claw, v.y_bite, v.y_pounces, v.y_roars, v.y_staggers,
            v.w_rolls, v.w_parries, v.w_attacks, v.w_hits, v.w_misses, v.head_max_step_deg, v.head_osc_reversals
        );
        let _ = writeln!(
            j,
            "  \"audio\": {{\"wav\": \"{}/boss_duel_audio.wav\", \"sample_rate\": 48000, \"channels\": 2, \"duration_s\": {:.2}, \"peak\": {:.4}, \"rms\": {:.4}, \"cue_count\": {}}},",
            OUT_DIR, DURATION, v.audio_peak, v.audio_rms, v.audio_cues.len()
        );
        let _ = writeln!(
            j,
            "  \"video\": {{\"path\": \"{}/warrior_vs_wyvern_boss_duel.mp4\", \"frames_rendered\": {}, \"avg_gpu_ms\": {:.3}, \"avg_cpu_ms\": {:.3}, \"avg_triangles_main_view\": {:.0}}},",
            OUT_DIR, v.frames, v.avg_gpu_ms, v.avg_cpu_ms, v.avg_triangles
        );
    }
    if let Some(st) = stills {
        let _ = writeln!(j, "  \"stills\": [");
        for (i, (tag, v, c, luma, gpu_ms)) in st.captured.iter().enumerate() {
            let _ = writeln!(
                j,
                "    {{\"file\": \"{}/{}.png\", \"vclock_s\": {:.3}, \"cclock_s\": {:.3}, \"mean_luma\": {:.2}, \"gpu_ms\": {:.2}}}{}",
                OUT_DIR, tag, v, c, luma, gpu_ms, if i + 1 < st.captured.len() { "," } else { "" }
            );
        }
        let _ = writeln!(j, "  ],");
        let _ = writeln!(j, "  \"stills_avg_gpu_ms\": {:.3}, \"stills_avg_cpu_ms\": {:.3},", st.avg_gpu_ms, st.avg_cpu_ms);
    }
    let _ = writeln!(j, "  \"verified\": true");
    let _ = writeln!(j, "}}");
    let path = Path::new(OUT_DIR).join("boss_duel_telemetry.json");
    std::fs::write(&path, j).map_err(|e| format!("write telemetry: {e}"))?;
    println!("[telemetry] wrote {}", path.display());
    Ok(())
}

fn print_sim_metrics(sim: &Sim, prefix: &str) {
    let min_swing = if sim.w_brain.min_swing_dist.is_finite() { sim.w_brain.min_swing_dist } else { -1.0 };
    println!(
        "[{prefix}] AI METRICS: wyvern_dist={:.2}m warrior_dist={:.2}m | backsteps={} claw_lunges={} bite_lunges={} pounces={} roars={} staggers={} | roll_dodges={} parries={} sword_attacks={} sword_hits={} sword_misses={} min_blade_torso={:.2}m | wyvern_head_max_delta={:.3} deg/frame osc_reversals={} | min_sep={:.2}m hitstops={} cues={}",
        sim.y_dist_m, sim.w_dist_m, sim.y_brain.n_backstep, sim.y_brain.n_claw, sim.y_brain.n_bite,
        sim.y_brain.n_pounce, sim.y_brain.n_roar, sim.y_brain.n_stagger,
        sim.w_brain.n_rolls, sim.w_brain.n_parries, sim.w_brain.n_attacks, sim.w_brain.n_hits, sim.w_brain.n_misses,
        min_swing, sim.fluid.head_max_step_deg, sim.fluid.head_osc_reversals,
        sim.min_separation_m, sim.hitstops_triggered, sim.cues.len()
    );
}

fn validate_sim_invariants(sim: &Sim) -> Result<(), String> {
    let mut errs: Vec<String> = Vec::new();
    if sim.y_dist_m < 18.0 {
        errs.push(format!("wyvern total distance {:.2} m < 18.0 m", sim.y_dist_m));
    }
    if sim.fluid.head_max_step_deg >= 4.5 {
        errs.push(format!("wyvern head max frame delta {:.3} deg/frame >= 4.5", sim.fluid.head_max_step_deg));
    }
    if sim.fluid.head_osc_reversals > 0 {
        errs.push(format!("wyvern head oscillation reversals {} != 0", sim.fluid.head_osc_reversals));
    }
    if sim.w_brain.n_misses > 0 {
        errs.push(format!("warrior swung at empty air {} time(s)", sim.w_brain.n_misses));
    }
    if sim.w_brain.n_hits == 0 {
        errs.push("warrior landed 0 real sword hits".to_string());
    }
    if sim.w_brain.n_parries == 0 {
        errs.push("warrior timed 0 parries".to_string());
    }
    if sim.w_brain.n_rolls == 0 {
        errs.push("warrior performed 0 evasive rolls".to_string());
    }
    if sim.y_brain.n_backstep == 0 {
        errs.push("wyvern performed 0 defensive backsteps".to_string());
    }
    if errs.is_empty() {
        Ok(())
    } else {
        Err(format!("AI/motion invariants failed: {}", errs.join("; ")))
    }
}

fn run_probe_sim(world: &World) -> Result<(), String> {
    let mut sim = Sim::new(world)?;
    println!("[probe]   v     c   | warrior clip          t    pos(x,z)        | wyvern clip                 t    pos(x,z)        | sep   pelvisY(W,Y)");
    for step in 0..1210usize {
        if step % 30 == 0 {
            let wp = sim.w.root_world.pos;
            let yp = sim.y.root_world.pos;
            let sep = Vec2::new(wp.x - yp.x, wp.z - yp.z).length();
            println!(
                "{:5.2} {:5.2} | {:<18} {:.2} ({:+5.2},{:+5.2}) | {:<23} {:.2} ({:+5.2},{:+5.2}) | {:.2}m ({:.2},{:.2})",
                sim.vclock, sim.cclock, sim.w.clip_name, sim.w.clip_time_s, wp.x, wp.z,
                sim.y.clip_name, sim.y.clip_time_s, yp.x, yp.z, sep,
                sim.w.pose.locals[0].pos.y, sim.y.pose.locals[0].pos.y
            );
        }
        sim.tick(world);
    }
    println!(
        "[probe] cloak_pen_max={:.4}mm over1mm={} idle_drape={:.1}deg action_billow={:.1}deg",
        sim.cloak_pen_max_mm, sim.cloak_pen_over_1mm, sim.cloak_drape_angle_idle_deg,
        sim.cloak_drape_angle_action_deg
    );
    println!("[probe] wyvern clips played: {:?}", sim.y.clips_played);
    println!("[probe] warrior clips played: {:?}", sim.w.clips_played);
    for e in &sim.events {
        println!("  event: {e}");
    }
    print_sim_metrics(&sim, "probe");
    validate_sim_invariants(&sim)?;
    println!("[probe] ALL W8-4C AI/MOTION INVARIANTS PASS");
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
        match run_video(&mut world) {
            Ok(r) => {
                println!(
                    "[elden_boss_duel] video done: {} frames, avg gpu {:.2} ms, cloak max pen {:.4} mm, idle drape {:.1} deg, action billow {:.1} deg",
                    r.frames, r.avg_gpu_ms, r.cloak_pen_max_mm, r.cloak_drape_idle_deg, r.cloak_drape_action_deg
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
