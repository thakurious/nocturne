//! W7-2C: full 500x500 m walkable dual-city AAA GPU showcase.
//!
//! Renders two complete 500 m x 500 m cities built by the universal blueprint-over-grammar engine
//! (`nocturne_procgen::grammar` + `nocturne_procgen::texgen::graph`) in Nocturne's real-time renderer:
//!   1. City A "Neo-Kestrel" - a rainy neon-drenched sci-fi cyberpunk metropolis (night, HeavyRain, wet
//!      asphalt puddles, neon signage, skybridges, warm sheltered lobby/arcade interior).
//!   2. City B "Aurelia" - an ancient fantasy kingdom (golden hour, gothic citadel cathedral, grand
//!      steps, viaduct, curtain wall & gatehouse, cobbled market plaza, warm furnished hall interior).
//!
//! Run under the shared GPU lock:
//! `flock /data/nocturne/target/gpu.lock nice -n 10 cargo run --release -p nocturne_procgen --example cities_500m_showcase`
//!
//! Writes 8 x 1920x1200 PNGs and 2 x 8.0 s 960x600 30 fps H.264 MP4s to `/data/nocturne-scratch/w7-cities/`.

use glam::{Mat4, Quat, Vec2, Vec3, Vec3Swizzles};
use nocturne_asset::{build_lods, load_glb_file, load_pbr_pack, load_png_file, model_bounds, LodSettings};
use nocturne_core::{Aabb, Heightfield, MeshData, Obb, Rng, SurfaceKind, TextureData, TextureKind};
use nocturne_physics::{CharacterController, CharacterState, PhysicsWorld};
use nocturne_procgen::grammar::{
    cyberpunk_metropolis_500m, fantasy_kingdom_500m, synthesize_city, CityInstance, EnterableInterior, KitMesh, MatSlot,
    SignageAtlasLayout, SiteBlueprint, SynthesizedCity, WaypointKind,
};
use nocturne_procgen::interior::ColliderBox;
use nocturne_procgen::meshkit::{prims, MeshExt};
use nocturne_procgen::texgen::graph::{synthesize_material, MaterialBlueprint, PatternLayer, WearLayer};
use nocturne_procgen::texgen::{materials, TextureSet};
use nocturne_render::*;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::Instant;

const DEFAULT_OUT_DIR: &str = "/data/nocturne-scratch/w7-cities";
const CYBER_PBR_ROOT: &str = "/data/nocturne-scratch/w9-city-b4/pbr";
const SIGNAGE_DIR: &str = "/data/nocturne-scratch/w9-city-b4/signage";
const PNG_W: u32 = 1920;
const PNG_H: u32 = 1200;
const VID_W: u32 = 1280;
const VID_H: u32 = 800;
const VID_FRAMES: usize = 240;
const VID_FPS: usize = 30;

const CYBER_SEED: u64 = 0xC1BE_2026;
const FANTASY_SEED: u64 = 0xFA47_2026;

// The scene is pre-exposed at night (~47x). Unlit colours are authored as relative HDR radiance in 0..6 and
// scaled here so saturated neon stays saturated under AgX instead of clipping to solid white blocks.
const CYBER_UNLIT_SCALE: f32 = 0.024;
// Material emissive multiplier paired with atlas emissive albedo; instance emissive supplies the 1.8..2.4 boost.
const CYBER_SIGN_EMISSIVE: f32 = 0.032;
const CYBER_SIGN_TRIM_EMISSIVE: f32 = 0.0017;

static OUT_DIR_OVERRIDE: OnceLock<String> = OnceLock::new();

fn out_dir() -> &'static str {
    OUT_DIR_OVERRIDE.get().map(|s| s.as_str()).unwrap_or(DEFAULT_OUT_DIR)
}

fn set_out_dir(path: &str) {
    let _ = OUT_DIR_OVERRIDE.set(path.to_string());
}

// ------------------------------------------------------------------------------------------------
// Terrain height functions (deterministic, gently undulating for clean street/curb/step contact)
// ------------------------------------------------------------------------------------------------

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    if (e1 - e0).abs() < 1e-6 {
        return if x >= e1 { 1.0 } else { 0.0 };
    }
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn cyber_height(x: f32, z: f32) -> f32 {
    // Nearly level coastal basin: small gentle swells so wet asphalt catches long neon reflections.
    2.4 + 0.34 * (x * 0.024 + 0.3).sin() * (z * 0.021 + 0.7).cos()
        + 0.16 * (x * 0.058 + z * 0.041).sin()
        + 0.08 * (z * 0.105 - x * 0.047).cos()
}

const TERRACE_UPPER: f32 = 22.0;
const TERRACE_MIDDLE: f32 = 10.0;
const TERRACE_INNER_R: f32 = 76.0;
const TERRACE_INNER_OUTER_R: f32 = 96.0;
const TERRACE_OUTER_R: f32 = 156.0;
const TERRACE_OUTER_OUTER_R: f32 = 176.0;
const GRAND_STAIR_WIDTH: f32 = 14.0;

fn fantasy_terrace_mask(r: f32) -> f32 {
    let d1 = ((r - (TERRACE_INNER_R + TERRACE_INNER_OUTER_R) * 0.5).abs() - 10.0).max(0.0);
    let d2 = ((r - (TERRACE_OUTER_R + TERRACE_OUTER_OUTER_R) * 0.5).abs() - 10.0).max(0.0);
    smoothstep(0.0, 5.0, d1.min(d2))
}

fn fantasy_height(x: f32, z: f32) -> f32 {
    let r = (x * x + z * z).sqrt();
    let micro = 0.26 * (x * 0.045 + 0.3).sin() * (z * 0.041 + 0.8).cos()
        + 0.12 * (x * 0.093 - z * 0.077 + 1.4).sin();
    let lower = 0.8 + 0.24 * (x * 0.05 + 0.6).sin() * (z * 0.047 + 0.2).cos()
        + 1.5 * smoothstep(180.0, 238.0, r);
    let tier = if r < TERRACE_INNER_R {
        TERRACE_UPPER
    } else if r < TERRACE_INNER_OUTER_R {
        let t = (r - TERRACE_INNER_R) / (TERRACE_INNER_OUTER_R - TERRACE_INNER_R);
        TERRACE_UPPER + (TERRACE_MIDDLE - TERRACE_UPPER) * t
    } else if r < TERRACE_OUTER_R {
        TERRACE_MIDDLE
    } else if r < TERRACE_OUTER_OUTER_R {
        let t = (r - TERRACE_OUTER_R) / (TERRACE_OUTER_OUTER_R - TERRACE_OUTER_R);
        TERRACE_MIDDLE + (lower - TERRACE_MIDDLE) * t
    } else {
        lower
    };
    let mask = if r >= TERRACE_OUTER_OUTER_R {
        1.0
    } else {
        fantasy_terrace_mask(r)
    };
    let outer = smoothstep(252.0, 440.0, r)
        * (5.5
            + 2.6 * (x * 0.017 + 0.5).sin() * (z * 0.019 + 1.1).cos()
            + 1.4 * (x * 0.041 - z * 0.033).sin());
    tier + micro * mask + outer
}

/// Stair geometry spec for the +Z royal avenue: (low_z, high_z, low_y, high_y, n_steps, rise, tread).
fn fantasy_stair_spec(which: usize) -> (f32, f32, f32, f32, usize, f32, f32) {
    let (low_z, high_z) = if which == 0 {
        (TERRACE_OUTER_OUTER_R, TERRACE_OUTER_R)
    } else {
        (TERRACE_INNER_OUTER_R, TERRACE_INNER_R)
    };
    let low_y = fantasy_height(0.0, low_z);
    let high_y = fantasy_height(0.0, high_z);
    let n_steps = (((high_y - low_y) / 0.19).ceil() as usize).max(8);
    let rise = (high_y - low_y) / n_steps as f32;
    let tread = (low_z - high_z) / n_steps as f32;
    (low_z, high_z, low_y, high_y, n_steps, rise, tread)
}

/// Walkable surface height on the royal avenue including the overlay stone steps.
fn fantasy_ground_y(x: f32, z: f32) -> f32 {
    let mut y = fantasy_height(x, z);
    if z > 0.0 && x.abs() <= GRAND_STAIR_WIDTH * 0.5 + 0.05 {
        for which in 0..2 {
            let (low_z, high_z, low_y, _, n, rise, tread) = fantasy_stair_spec(which);
            if z >= high_z && z <= low_z {
                let k = ((low_z - z) / tread).floor() as f32;
                let top = low_y + (k + 1.0).min(n as f32) * rise;
                y = y.max(top);
            }
        }
    }
    y
}

// ------------------------------------------------------------------------------------------------
// Small utilities
// ------------------------------------------------------------------------------------------------

fn read_power_status() -> String {
    for path in [
        "/sys/class/power_supply/AC/online",
        "/sys/class/power_supply/ACAD/online",
        "/sys/class/power_supply/ADP1/online",
    ] {
        if let Ok(s) = std::fs::read_to_string(path) {
            return match s.trim() {
                "1" => "AC".into(),
                "0" => "battery".into(),
                other => other.into(),
            };
        }
    }
    let mut status = None;
    if let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") {
        for e in entries.flatten() {
            let p = e.path().join("status");
            if let Ok(s) = std::fs::read_to_string(p) {
                if s.trim() == "Discharging" {
                    return "battery".into();
                }
                status = Some(s.trim().to_string());
            }
        }
    }
    status.unwrap_or_else(|| "unknown".into())
}

fn save_png(path: &str, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    let need = (width * height * 4) as usize;
    if rgba.len() < need {
        return Err(format!("pixel buffer too short for {width}x{height}: {}", rgba.len()));
    }
    let file = File::create(path).map_err(|e| format!("create {path}: {e}"))?;
    let mut enc = png::Encoder::new(BufWriter::new(file), width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .map_err(|e| e.to_string())?
        .write_image_data(&rgba[..need])
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn image_stats(rgba: &[u8]) -> (f32, f32, f32) {
    let mut sum = 0.0f64;
    let mut n = 0usize;
    let mut dark = 0usize;
    let mut bright = 0usize;
    for p in rgba.chunks_exact(4) {
        let l = 0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32;
        sum += l as f64;
        if l < 12.0 {
            dark += 1;
        }
        if l > 235.0 {
            bright += 1;
        }
        n += 1;
    }
    let mean = (sum / n.max(1) as f64) as f32;
    (mean, dark as f32 / n.max(1) as f32, bright as f32 / n.max(1) as f32)
}

// ------------------------------------------------------------------------------------------------
// Collider / camera-clearance helpers
// ------------------------------------------------------------------------------------------------

fn collider_contains(c: &ColliderBox, p: Vec3, pad: f32) -> bool {
    let d = p - c.center;
    let (s, co) = c.yaw.sin_cos();
    let lx = d.x * co - d.z * s;
    let lz = d.x * s + d.z * co;
    lx.abs() <= c.half_extents.x + pad && d.y.abs() <= c.half_extents.y + pad && lz.abs() <= c.half_extents.z + pad
}

fn point_hits_collider(colliders: &[ColliderBox], p: Vec3, pad: f32) -> bool {
    colliders.iter().any(|c| collider_contains(c, p, pad))
}

// ------------------------------------------------------------------------------------------------
// Camera selection + validation
// ------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct ShotCam {
    cam: Camera,
    eye: Vec3,
    target: Vec3,
    fov_deg: f32,
}

fn validate_cam(city: &SynthesizedCity, label: &str, eye: Vec3, target: Vec3, eye_pad: f32, target_pad: f32) -> Result<(), String> {
    if !eye.is_finite() || !target.is_finite() {
        return Err(format!("{label}: non-finite camera"));
    }
    if let Some(c) = city.colliders.iter().find(|c| collider_contains(c, eye, eye_pad)) {
        return Err(format!(
            "{label}: eye {:?} clips collider center {:?} half {:?} yaw {:.2}",
            eye, c.center, c.half_extents, c.yaw
        ));
    }
    if let Some(c) = city.colliders.iter().find(|c| collider_contains(c, target, target_pad)) {
        return Err(format!(
            "{label}: target {:?} clips collider center {:?} half {:?} yaw {:.2}",
            target, c.center, c.half_extents, c.yaw
        ));
    }
    Ok(())
}

fn check_no_overlap_buildings(city: &SynthesizedCity, label: &str, eye: Vec3, min_top_clear: f32) -> Result<(), String> {
    // Building hull colliders are the tall boxes in `city.colliders`; reject eyes inside any tall box.
    for c in &city.colliders {
        if c.half_extents.y > 2.5 && collider_contains(c, eye, 0.35) {
            return Err(format!(
                "{label}: eye {:?} inside tall hull center {:?} half {:?} (need top clear {})",
                eye, c.center, c.half_extents, min_top_clear
            ));
        }
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------------
// Terrain mesh & heightfield
// ------------------------------------------------------------------------------------------------

fn build_terrain_mesh(
    height: &dyn Fn(f32, f32) -> f32,
    half_extent: f32,
    n: usize,
    weights: &dyn Fn(f32, f32, f32, f32) -> [f32; 3],
) -> MeshData {
    let cell = 2.0 * half_extent / (n - 1) as f32;
    let mut m = MeshData::default();
    let eps = 1.2f32;
    for iz in 0..n {
        for ix in 0..n {
            let x = -half_extent + ix as f32 * cell;
            let z = -half_extent + iz as f32 * cell;
            let h = height(x, z);
            let hx = (height(x + eps, z) - height(x - eps, z)) / (2.0 * eps);
            let hz = (height(x, z + eps) - height(x, z - eps)) / (2.0 * eps);
            let normal = Vec3::new(-hx, 1.0, -hz).normalize();
            let slope = 1.0 - normal.y;
            let w = weights(x, z, h, slope);
            m.positions.push([x, h, z]);
            m.normals.push(normal.to_array());
            m.tangents.push([1.0, 0.0, 0.0, 1.0]);
            m.uvs.push([x * 0.25, z * 0.25]);
            m.colors.push([w[0], w[1], w[2], 1.0]);
        }
    }
    for iz in 0..n - 1 {
        for ix in 0..n - 1 {
            let a = (iz * n + ix) as u32;
            let b = (iz * n + ix + 1) as u32;
            let c = ((iz + 1) * n + ix + 1) as u32;
            let d = ((iz + 1) * n + ix) as u32;
            m.indices.extend_from_slice(&[a, d, c, a, c, b]);
        }
    }
    m
}

fn make_heightfield(height: &dyn Fn(f32, f32) -> f32, half: f32, n: usize) -> Heightfield {
    let cell = 2.0 * half / (n - 1) as f32;
    let mut hf = Heightfield::new_flat(n, n, cell, Vec3::new(-half, 0.0, -half));
    for iz in 0..n {
        for ix in 0..n {
            let x = -half + ix as f32 * cell;
            let z = -half + iz as f32 * cell;
            hf.heights[iz * n + ix] = height(x, z);
        }
    }
    hf
}

// ------------------------------------------------------------------------------------------------
// Scene: procedural material palette, terrain, doors, fluttering banners, lights
// ------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CityKind {
    Cyber,
    Fantasy,
}

struct CityScene {
    kind: CityKind,
    city: SynthesizedCity,
    instances: Vec<MeshInstance>,
    lights: Vec<Light>,
    shelter_boxes: Vec<Aabb>,
    palette_mats: Vec<MaterialId>,
    triangle_count: usize,
    draw_batches: usize,
    // --- W7-2C-v3: live-motion rigs (sculpted hero props, AV traffic, monorail, flames, cloth, water) ---
    movers: Vec<Mover>,
    flickers: Vec<Flicker>,
    dyn_banners: Vec<DynBanner>,
    dyn_water: Option<DynWater>,
    cyber_fx: Option<CyberFx>,
    fantasy_fx: Option<FantasyFx>,
    view_lights: Vec<Light>,
    particles: Vec<ParticleSprite>,
    frame_count: u64,
    hero_props_loaded: Vec<String>,
    cyber_sign_mat: Option<MaterialId>,
    cyber_marking_mat: Option<MaterialId>,
    sign_cards: Vec<MeshId>,
}

// ------------------------------------------------------------------------------------------------
// Track B4 assets: CC0 photogrammetry PBR packs + 2048x2048 graphic signage / street-marking atlases
// ------------------------------------------------------------------------------------------------

struct TexTriple {
    albedo: TextureData,
    normal: TextureData,
    orm: TextureData,
}

struct CyberPbr {
    asphalt: TexTriple,
    concrete_wall: TexTriple,
    dark_metal: TexTriple,
}

struct SignageAssets {
    layout: SignageAtlasLayout,
    sign_mat: Option<MaterialId>,
    marking_mat: Option<MaterialId>,
}

fn fallback_blueprint(site: &SiteBlueprint, name: &str, label: &str) -> MaterialBlueprint {
    site.material_palette
        .iter()
        .find(|b| b.name == name)
        .cloned()
        .unwrap_or_else(|| {
            eprintln!("[cyber:pbr] warning: palette blueprint '{name}' missing for {label}; using generic");
            MaterialBlueprint {
                name: name.into(),
                base_color: [0.5, 0.52, 0.58],
                roughness: 0.7,
                metallic: 0.05,
                emissive_strength: 0.0,
                pattern: PatternLayer::WeatheredConcrete { panel_cols: 4, panel_rows: 3, joint_depth: 0.8, grime: 0.7, bolts: true },
                wear: vec![WearLayer::MicroRoughness { amplitude: 0.06 }],
                seed: 0x0B5_0001,
            }
        })
}

fn load_pack_or_fallback(root: &str, slot: &str, bp: &MaterialBlueprint, res: u32) -> TexTriple {
    let dir = Path::new(root).join(slot);
    match load_pbr_pack(&dir, res) {
        Ok(pack) => {
            eprintln!(
                "[cyber:pbr] loaded {slot} from {} ({}x{}, albedo {:?}, packed {:?})",
                dir.display(),
                pack.resolution,
                pack.resolution,
                pack.albedo_file,
                pack.packed_file
            );
            TexTriple { albedo: pack.albedo, normal: pack.normal, orm: pack.orm }
        }
        Err(e) => {
            eprintln!("[cyber:pbr] {slot}: pack unavailable ({e}); using procedural fallback '{}'", bp.name);
            let set: TextureSet = synthesize_material(bp, res as usize).to_texture_set();
            TexTriple { albedo: set.albedo, normal: set.normal, orm: set.orm }
        }
    }
}

fn load_cyber_pbr(site: &SiteBlueprint) -> CyberPbr {
    let asphalt_bp = fallback_blueprint(site, "cyber_wet_asphalt", "asphalt");
    let concrete_bp = fallback_blueprint(site, "cyber_concrete_dark", "concrete_wall");
    let metal_bp = fallback_blueprint(site, "cyber_dark_metal", "dark_metal");
    CyberPbr {
        asphalt: load_pack_or_fallback(CYBER_PBR_ROOT, "asphalt", &asphalt_bp, 1024),
        concrete_wall: load_pack_or_fallback(CYBER_PBR_ROOT, "concrete_wall", &concrete_bp, 1024),
        dark_metal: load_pack_or_fallback(CYBER_PBR_ROOT, "dark_metal", &metal_bp, 1024),
    }
}

fn load_signage_assets(renderer: &mut Renderer) -> SignageAssets {
    let layout = SignageAtlasLayout::grid(4, 4, [1.0, 1.0, 1.0]);
    let root = Path::new(SIGNAGE_DIR);
    let sign_albedo = load_png_file(&root.join("cyber_signage_albedo.png"), true);
    let sign_emissive = load_png_file(&root.join("cyber_signage_emissive.png"), true);
    let sign_orm = load_png_file(&root.join("cyber_signage_orm.png"), false);
    let mut sign_mat = None;
    if let (Ok(mut albedo), Ok(emissive), Ok(orm)) = (sign_albedo, sign_emissive, sign_orm) {
        // The engine forwards material albedo into the UNLIT emissive path, so fold the baked backing detail
        // from the albedo atlas into the emissive atlas (tube cores remain saturated, housing keeps surface detail).
        let n = albedo.pixels.len().min(emissive.pixels.len());
        for i in (0..n).step_by(4) {
            for c in 0..3 {
                let a = albedo.pixels[i + c] as f32;
                let e = emissive.pixels[i + c] as f32;
                albedo.pixels[i + c] = (e.max(a * 0.30)).round().clamp(0.0, 255.0) as u8;
            }
            albedo.pixels[i + 3] = 255;
        }
        albedo.kind = TextureKind::Srgb;
        let desc = ImportedMaterialDesc {
            albedo: Some(&albedo),
            normal: None,
            orm: Some(&orm),
            base_color: [1.0, 1.0, 1.0, 1.0],
            roughness: 1.0,
            metallic: 0.0,
            emissive: [CYBER_SIGN_EMISSIVE; 3],
            alpha_cutoff: None,
            double_sided: false,
            clearcoat: 0.0,
            clearcoat_roughness: 0.08,
        };
        sign_mat = Some(renderer.create_imported_material(&desc));
        eprintln!("[cyber:signage] loaded 2048x2048 graphic signage atlas (albedo+emissive+orm) as hero material");
    } else {
        eprintln!("[cyber:signage] signage atlas unavailable; falling back to solid neon materials");
    }
    let mut marking_mat = None;
    let mark_albedo = load_png_file(&root.join("street_markings_albedo.png"), true);
    let mark_orm = load_png_file(&root.join("street_markings_orm.png"), false);
    if let (Ok(albedo), Ok(orm)) = (mark_albedo, mark_orm) {
        let desc = ImportedMaterialDesc {
            albedo: Some(&albedo),
            normal: None,
            orm: Some(&orm),
            base_color: [1.0, 1.0, 1.0, 1.0],
            roughness: 0.88,
            metallic: 0.0,
            emissive: [0.0; 3],
            alpha_cutoff: Some(0.42),
            double_sided: false,
            clearcoat: 0.0,
            clearcoat_roughness: 0.08,
        };
        marking_mat = Some(renderer.create_imported_material(&desc));
        eprintln!("[cyber:signage] loaded 2048x2048 street-markings atlas (alpha-cutout hero material)");
    } else {
        eprintln!("[cyber:signage] street-markings atlas unavailable; skipping road decals");
    }
    SignageAssets { layout, sign_mat, marking_mat }
}

fn push_sign_face_yz(mesh: &mut MeshData, x: f32, normal_x: f32, cy: f32, cz: f32, size: f32, uv: [f32; 4], col: [f32; 4]) {
    let h = size * 0.5;
    let [u0, v0, u1, v1] = uv;
    let pts = if normal_x > 0.0 {
        [
            Vec3::new(x, cy + h, cz + h),
            Vec3::new(x, cy + h, cz - h),
            Vec3::new(x, cy - h, cz - h),
            Vec3::new(x, cy - h, cz + h),
        ]
    } else {
        [
            Vec3::new(x, cy + h, cz - h),
            Vec3::new(x, cy + h, cz + h),
            Vec3::new(x, cy - h, cz + h),
            Vec3::new(x, cy - h, cz - h),
        ]
    };
    let uvs = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
    add_oriented_quad(mesh, pts, Vec3::new(normal_x, 0.0, 0.0), uvs, col);
}

fn push_sign_face_xy(mesh: &mut MeshData, z: f32, normal_z: f32, cx: f32, cy: f32, size: f32, uv: [f32; 4], col: [f32; 4]) {
    let h = size * 0.5;
    let [u0, v0, u1, v1] = uv;
    let pts = if normal_z > 0.0 {
        [
            Vec3::new(cx - h, cy + h, z),
            Vec3::new(cx + h, cy + h, z),
            Vec3::new(cx + h, cy - h, z),
            Vec3::new(cx - h, cy - h, z),
        ]
    } else {
        [
            Vec3::new(cx + h, cy + h, z),
            Vec3::new(cx - h, cy + h, z),
            Vec3::new(cx - h, cy - h, z),
            Vec3::new(cx + h, cy - h, z),
        ]
    };
    let uvs = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
    add_oriented_quad(mesh, pts, Vec3::new(0.0, 0.0, normal_z), uvs, col);
}

/// Two-sided unit sign card in the local YZ plane (normals +/-X), UVs mapped to one atlas cell.
/// Non-uniformly scaled instances keep local X unscaled so the card thickness stays a constant ~5 cm.
fn build_sign_card_mesh(layout: &SignageAtlasLayout, slot: usize) -> MeshData {
    let uv = layout.uv_for_slot(slot);
    let mut m = MeshData::default();
    push_sign_face_yz(&mut m, 0.026, 1.0, 0.0, 0.0, 1.0, uv, [1.0, 1.0, 1.0, 1.0]);
    push_sign_face_yz(&mut m, -0.026, -1.0, 0.0, 0.0, 1.0, uv, [1.0, 1.0, 1.0, 1.0]);
    m.fill_missing();
    m.recompute_tangents();
    m
}

/// Rebuilds the Track B4 atlas-mapped kit meshes with aspect-correct square sign panels so every word stays
/// razor-sharp and readable (two stacked panels per neon blade, two 3.14 m panels per rooftop billboard).
fn rebuild_grammar_atlas_meshes(city: &mut SynthesizedCity, layout: &SignageAtlasLayout) {
    for km in &mut city.kit_meshes {
        if km.name == "neon_sign_blade_3" {
            let mut m = MeshData::default();
            // Original blade glow faces sat at local x = +/-0.21, y 2.17..5.93, z 1.02..2.70.
            let (cy_top, cy_bot, cz, s) = (4.93f32, 3.17f32, 1.86f32, 1.46f32);
            for (normal_x, slots) in [(1.0f32, [0usize, 3usize]), (-1.0f32, [4usize, 9usize])] {
                let x = 0.214 * normal_x;
                for (k, slot) in slots.iter().enumerate() {
                    let cy = if k == 0 { cy_top } else { cy_bot };
                    push_sign_face_yz(&mut m, x, normal_x, cy, cz, s, layout.uv_for_slot(*slot), [1.0, 1.0, 1.0, 1.0]);
                }
            }
            m.fill_missing();
            m.recompute_tangents();
            km.mesh = m;
        } else if km.name == "holo_billboard_3" {
            let mut m = MeshData::default();
            // Original billboard face sat at local z = +/-0.134, x within +/-3.43, y 1.63..4.77.
            let s = 3.12f32;
            let cy = 3.20f32;
            let panels = [
                (0.140f32, 1.0f32, -1.56f32, 2usize),
                (0.140, 1.0, 1.56, 5usize),
                (-0.140, -1.0, -1.56, 0usize),
                (-0.140, -1.0, 1.56, 3usize),
            ];
            for (z, nz, cx, slot) in panels {
                push_sign_face_xy(&mut m, z, nz, cx, cy, s, layout.uv_for_slot(slot), [1.0, 1.0, 1.0, 1.0]);
            }
            m.fill_missing();
            m.recompute_tangents();
            km.mesh = m;
        } else if km.name == "kiosk_3" {
            let mut m = MeshData::default();
            // Square RAMEN 99 fascia sign on the kiosk front face (service window front z ~ 0.58).
            push_sign_face_xy(&mut m, 0.612, 1.0, 0.0, 1.30, 1.04, layout.uv_for_slot(1), [1.0, 1.0, 1.0, 1.0]);
            // Small side sign panels on both flanks.
            push_sign_face_yz(&mut m, 1.005, 1.0, 1.30, 0.02, 0.62, layout.uv_for_slot(6), [1.0, 1.0, 1.0, 1.0]);
            push_sign_face_yz(&mut m, -1.005, -1.0, 1.30, 0.02, 0.62, layout.uv_for_slot(14), [1.0, 1.0, 1.0, 1.0]);
            m.fill_missing();
            m.recompute_tangents();
            km.mesh = m;
        } else if km.name == "vending_machine_3" {
            let mut m = MeshData::default();
            push_sign_face_xy(&mut m, 0.428, 1.0, -0.06, 1.44, 0.60, layout.uv_for_slot(13), [1.0, 1.0, 1.0, 1.0]);
            m.fill_missing();
            m.recompute_tangents();
            km.mesh = m;
        }
    }
}

fn cyber_unlit_material(renderer: &mut Renderer, hdr: [f32; 3]) -> MaterialId {
    let s = CYBER_UNLIT_SCALE;
    unlit_material(renderer, [hdr[0] * s, hdr[1] * s, hdr[2] * s])
}

fn palette_tuning(name: &str, kind: CityKind) -> (f32, f32, f32, f32, [f32; 3], f32, [f32; 3]) {
    // (uv_scale, detail_strength, height_scale, roughness_mul, base_tint, metallic_mul, emissive)
    match kind {
        CityKind::Cyber => match name {
            // Realistic dark weathered concrete: no grey washout tint; 1024 weathered panel
            // textures carry razor joints, form-bolts, grime streaks & pitted grain up close.
            // roughness mul 1.34 maps the authored wet-runoff/dry ORM range to 0.26..0.86.
            "cyber_concrete_dark" => (0.32, 0.54, 0.054, 1.34, [1.08, 1.12, 1.22], 1.0, [0.0; 3]),
            "cyber_concrete_light" => (0.34, 0.50, 0.050, 1.34, [1.16, 1.20, 1.28], 1.0, [0.0; 3]),
            "cyber_sidewalk_concrete" => (0.36, 0.44, 0.046, 1.30, [1.16, 1.20, 1.28], 1.0, [0.0; 3]),
            "cyber_brushed_steel" => (0.38, 0.46, 0.038, 0.82, [1.08, 1.14, 1.24], 1.0, [0.0; 3]),
            "cyber_dark_metal" => (0.34, 0.48, 0.042, 0.86, [1.10, 1.16, 1.26], 1.0, [0.0; 3]),
            // Dedicated dark reflective architectural glass slots (ready to flip to MaterialKind::InteriorGlass in 3 lines!).
            "cyber_curtain_glass" => (0.22, 0.04, 0.008, 0.06, [0.055, 0.082, 0.125], 0.42, [0.0; 3]),
            "cyber_office_glass" => (0.24, 0.04, 0.008, 0.06, [0.050, 0.075, 0.115], 0.40, [0.0; 3]),
            "cyber_apartment_glass" => (0.26, 0.04, 0.008, 0.06, [0.048, 0.068, 0.100], 0.36, [0.0; 3]),
            "cyber_storefront_glass" => (0.26, 0.0, 0.0, 1.0, [1.0, 1.0, 1.0], 1.0, [1.0, 1.0, 1.0]),
            "cyber_neon_magenta" => (0.42, 0.0, 0.0, 1.0, [1.0, 1.0, 1.0], 1.0, [0.80, 0.80, 0.80]),
            "cyber_neon_cyan" => (0.42, 0.0, 0.0, 1.0, [1.0, 1.0, 1.0], 1.0, [0.84, 0.84, 0.84]),
            "cyber_neon_amber" => (0.42, 0.0, 0.0, 1.0, [1.0, 1.0, 1.0], 1.0, [0.78, 0.78, 0.78]),
            "cyber_neon_vermilion" => (0.42, 0.0, 0.0, 1.0, [1.0, 1.0, 1.0], 1.0, [0.82, 0.82, 0.82]),
            "cyber_wet_asphalt" => (0.21, 0.36, 0.046, 0.74, [1.26, 1.32, 1.44], 1.0, [0.0; 3]),
            "cyber_plaza_plates" => (0.26, 0.36, 0.036, 0.90, [1.22, 1.30, 1.42], 1.0, [0.0; 3]),
            "cyber_roof_dark" => (0.22, 0.30, 0.032, 0.92, [1.20, 1.26, 1.36], 1.0, [0.0; 3]),
            "cyber_hazard_metal" => (0.30, 0.32, 0.030, 0.84, [1.15, 1.05, 0.72], 1.0, [0.0; 3]),
            "cyber_road_paint" => (0.20, 0.16, 0.02, 0.90, [3.2, 2.35, 0.55], 1.0, [0.0; 3]),
            "cyber_lane_paint" => (0.20, 0.16, 0.02, 0.90, [2.35, 2.40, 2.55], 1.0, [0.0; 3]),
            "cyber_banner_fabric" => (0.45, 0.24, 0.01, 0.92, [1.10, 0.92, 1.08], 1.0, [0.0; 3]),
            _ => (0.15, 0.25, 0.025, 0.92, [1.0, 1.0, 1.0], 1.0, [0.0; 3]),
        },
        CityKind::Fantasy => match name {
            "fantasy_ashlar_stone" => (0.38, 0.34, 0.035, 0.95, [1.16, 1.07, 0.91], 1.0, [0.0; 3]),
            "fantasy_carved_stone" => (0.46, 0.36, 0.040, 0.92, [1.18, 1.09, 0.93], 1.0, [0.0; 3]),
            "fantasy_stained_glass" => (0.15, 0.0, 0.0, 1.0, [1.0, 1.0, 1.0], 1.0, [1.0, 1.0, 1.0]),
            // Authentic medieval leaded glass: low-roughness amber-slate panes that reflect the
            // golden-hour sky cleanly with a subtle warm candlelit interior glow (no modern blinds).
            "fantasy_warm_windows" => (0.35, 0.06, 0.0, 0.11, [0.34, 0.30, 0.26], 0.14, [0.58, 0.38, 0.16]),
            "fantasy_slate_roof" => (0.28, 0.30, 0.032, 0.92, [0.88, 0.94, 1.06], 1.0, [0.0; 3]),
            "fantasy_gold_tile" => (0.42, 0.24, 0.032, 0.88, [1.30, 0.94, 0.36], 1.0, [0.0; 3]),
            "fantasy_plaster" => (0.42, 0.20, 0.028, 0.96, [1.22, 1.09, 0.86], 1.0, [0.0; 3]),
            "fantasy_flagstone_road" => (0.34, 0.30, 0.018, 0.90, [1.08, 0.99, 0.84], 1.0, [0.0; 3]),
            "fantasy_cobble_sidewalk" => (0.26, 0.28, 0.018, 0.90, [1.10, 1.02, 0.88], 1.0, [0.0; 3]),
            "fantasy_plaza_stone" => (0.38, 0.28, 0.018, 0.88, [1.10, 1.01, 0.86], 1.0, [0.0; 3]),
            "fantasy_oak_timber" => (0.50, 0.24, 0.02, 0.92, [0.92, 0.72, 0.50], 1.0, [0.0; 3]),
            "fantasy_wrought_iron" => (0.58, 0.14, 0.012, 0.80, [0.80, 0.82, 0.90], 1.0, [0.0; 3]),
            "fantasy_banner_cloth" => (0.55, 0.24, 0.012, 0.94, [1.28, 0.34, 0.28], 1.0, [0.0; 3]),
            "fantasy_cloth_gold" => (0.55, 0.24, 0.012, 0.94, [1.45, 1.02, 0.38], 1.0, [0.0; 3]),
            "fantasy_cloth_indigo" => (0.55, 0.24, 0.012, 0.94, [0.48, 0.58, 1.35], 1.0, [0.0; 3]),
            "fantasy_moss_stone" => (0.16, 0.32, 0.032, 0.95, [1.00, 1.02, 0.85], 1.0, [0.0; 3]),
            "fantasy_ember_glow" => (1.2, 0.0, 0.0, 0.8, [1.0, 1.0, 1.0], 0.0, [4.2, 1.15, 0.20]),
            "fantasy_water" => (0.24, 0.10, 0.0, 0.55, [0.74, 0.94, 1.0], 1.2, [0.0; 3]),
            _ => (0.16, 0.30, 0.03, 0.92, [1.0, 1.0, 1.0], 1.0, [0.0; 3]),
        },
    }
}

fn create_palette_material(
    renderer: &mut Renderer,
    bp: &MaterialBlueprint,
    kind: CityKind,
    pbr: Option<&CyberPbr>,
) -> MaterialId {
    // Hero Cyber architectural & neon materials synthesize at 1024x1024 for crisp up-close
    // concrete joints/form-bolts, riveted steel, wet asphalt and calligraphy signage; all other
    // slots (and every Fantasy slot) stay at 512 to keep startup fast.
    let hi_res = kind == CityKind::Cyber
        && matches!(
            bp.name.as_str(),
            "cyber_concrete_dark"
                | "cyber_concrete_light"
                | "cyber_sidewalk_concrete"
                | "cyber_brushed_steel"
                | "cyber_dark_metal"
                | "cyber_wet_asphalt"
                | "cyber_neon_magenta"
                | "cyber_neon_cyan"
                | "cyber_neon_amber"
                | "cyber_neon_vermilion"
        );
    // Track B5: old procedural pseudo-kanji sign slots become clean solid saturated neon trims. All readable
    // signage now comes from the Track B4 2048x2048 signage atlas mapped via SignageAtlasLayout cards.
    if kind == CityKind::Cyber
        && matches!(
            bp.name.as_str(),
            "cyber_neon_magenta" | "cyber_neon_cyan" | "cyber_neon_amber" | "cyber_neon_vermilion"
        )
    {
        let col = match bp.name.as_str() {
            "cyber_neon_magenta" => [1.0, 0.08, 0.62],
            "cyber_neon_cyan" => [0.05, 0.78, 1.0],
            "cyber_neon_amber" => [1.0, 0.52, 0.10],
            _ => [1.0, 0.12, 0.15],
        };
        // Clean solid neon trim: uniform emissive strips (the corrugated albedo painted rib stripes
        // across thin facade accents and huge awning/gantry panels that now map to dark concrete).
        let _ = pbr;
        let fallback_albedo = TextureData::solid(4, 4, TextureKind::Srgb, [255, 255, 255, 255]);
        let fallback_normal = TextureData::solid(4, 4, TextureKind::Linear, [128, 128, 255, 255]);
        let fallback_orm = TextureData::solid(4, 4, TextureKind::Linear, [255, 230, 0, 255]);
        let mut d = MaterialDesc::standard(&fallback_albedo, &fallback_normal, &fallback_orm);
        d.base_color = [1.0, 1.0, 1.0, 1.0];
        d.emissive = [
            col[0] * CYBER_SIGN_TRIM_EMISSIVE,
            col[1] * CYBER_SIGN_TRIM_EMISSIVE,
            col[2] * CYBER_SIGN_TRIM_EMISSIVE,
        ];
        d.uv_scale = 1.0 / 3.0;
        d.triplanar = false;
        d.detail_strength = 0.0;
        d.height_scale = 0.0;
        d.roughness = 1.0;
        d.metallic = 1.0;
        return renderer.create_material(&d);
    }
    // Track B5: real CC0 Poly Haven photogrammetry packs for asphalt, interlocking pavers, brutalist
    // concrete walls/piers and industrial steel trim/viaducts. World UVs are mesh planar coordinates in
    // metres, so uv_scale = 1 / tile_metres gives razor-sharp real-world texel density at street level.
    if kind == CityKind::Cyber {
        if let Some(p) = pbr {
            let pbr_spec: Option<(&TexTriple, f32, [f32; 4], f32, f32, f32)> = match bp.name.as_str() {
                // (tex, tile_m, tint, detail_strength, roughness_mul, metallic_mul)
                "cyber_wet_asphalt" => Some((&p.asphalt, 4.0, [0.58, 0.62, 0.74, 1.0], 0.12, 1.0, 1.0)),
                // Dark weathered wet poured concrete for sidewalks, curbs, plinths and all architectural trim
                // (no corrugated-iron zebra stripes or bright pink concrete slabs).
                "cyber_sidewalk_concrete" => Some((&p.concrete_wall, 2.5, [0.34, 0.37, 0.41, 1.0], 0.10, 1.0, 1.0)),
                "cyber_concrete_dark" => Some((&p.concrete_wall, 4.5, [0.34, 0.37, 0.41, 1.0], 0.10, 1.0, 1.0)),
                "cyber_concrete_light" => Some((&p.concrete_wall, 4.0, [0.42, 0.45, 0.50, 1.0], 0.10, 1.0, 1.0)),
                // Rain-soaked gunmetal charcoal steel with clean metric texel density (~2 m tile).
                "cyber_dark_metal" => Some((&p.dark_metal, 2.0, [0.22, 0.25, 0.29, 1.0], 0.12, 1.15, 1.0)),
                "cyber_brushed_steel" => Some((&p.dark_metal, 2.5, [0.36, 0.42, 0.52, 1.0], 0.10, 1.0, 1.0)),
                "cyber_roof_dark" => Some((&p.concrete_wall, 4.0, [0.22, 0.25, 0.29, 1.0], 0.10, 1.0, 1.0)),
                _ => None,
            };
            if let Some((tex, tile_m, tint, detail, rough, metal)) = pbr_spec {
                let mut d = MaterialDesc::standard(&tex.albedo, &tex.normal, &tex.orm);
                d.base_color = tint;
                d.uv_scale = 1.0 / tile_m;
                d.triplanar = false;
                d.detail_scale = 4.0;
                d.detail_strength = detail;
                d.height_scale = 0.0;
                d.roughness = rough;
                d.metallic = metal;
                d.emissive = [0.0; 3];
                return renderer.create_material(&d);
            }
        }
    }
    let set = synthesize_material(bp, if hi_res { 1024 } else { 512 });
    let (uv, detail, height, rough, tint, metal, emissive) = palette_tuning(&bp.name, kind);
    let mut d = MaterialDesc::standard(&set.albedo, &set.normal, &set.orm);
    // Dedicated reflective architectural glass slots using W8-1A analytical 3D ray-box
    // interior parallax mapping + Schlick Fresnel sky/neon glass reflections.
    if matches!(
        bp.name.as_str(),
        "cyber_curtain_glass"
            | "cyber_office_glass"
            | "cyber_apartment_glass"
            | "cyber_storefront_glass"
    ) {
        let (room_depth, lit_ratio, mullion_width, glass_uv, base_col, rough_v) = match bp.name.as_str() {
            "cyber_curtain_glass" => (0.95, 0.25, 0.068, 0.34, [0.88, 0.94, 1.0, 1.0], 0.07),
            "cyber_office_glass" => (0.88, 0.29, 0.075, 0.36, [0.88, 0.94, 1.0, 1.0], 0.07),
            "cyber_apartment_glass" => (1.05, 0.22, 0.082, 0.38, [0.88, 0.94, 1.0, 1.0], 0.07),
            _ => (1.15, 0.62, 0.055, 0.34, [1.0, 0.94, 0.86, 1.0], 0.06),
        };
        d.base_color = base_col;
        d.uv_scale = glass_uv;
        d.triplanar = false;
        d.detail_scale = 4.0;
        d.detail_strength = 0.02;
        d.height_scale = 0.0;
        d.roughness = rough_v;
        d.metallic = 0.10;
        d.emissive = [0.0; 3];
        d.kind = MaterialKind::InteriorGlass { room_depth, lit_ratio, mullion_width };
        return renderer.create_material(&d);
    }
    if bp.name == "fantasy_warm_windows" {
        // Authentic medieval leaded glass: true Schlick Fresnel sky reflections + recessed dark
        // 3D room depth with zero modern office fixtures/blinds (lit_ratio = 0.0) and a subtle
        // warm candlelit hearth undertone.
        d.base_color = [0.86, 0.78, 0.66, 1.0];
        d.uv_scale = 0.42;
        d.triplanar = false;
        d.detail_scale = 4.0;
        d.detail_strength = 0.02;
        d.height_scale = 0.0;
        d.roughness = 0.08;
        d.metallic = 0.10;
        d.emissive = [0.32, 0.19, 0.07];
        d.kind = MaterialKind::InteriorGlass {
            room_depth: 0.95,
            lit_ratio: 0.0,
            mullion_width: 0.095,
        };
        return renderer.create_material(&d);
    }
    d.base_color = [tint[0], tint[1], tint[2], 1.0];
    d.uv_scale = uv;
    // Palette materials use the mesh's per-face planar UVs (not triplanar ground mapping), so
    // buildings stay out of the terrain wetness/puddle/season-tint path reserved for ground.
    d.triplanar = false;
    d.detail_scale = 6.0;
    d.detail_strength = detail;
    d.height_scale = height;
    d.roughness = rough;
    d.metallic = metal;
    d.emissive = emissive;
    renderer.create_material(&d)
}

fn standard_material(
    renderer: &mut Renderer,
    set: &TextureSet,
    base: [f32; 4],
    uv_scale: f32,
    detail: f32,
    height_scale: f32,
    rough: f32,
    metal: f32,
    emissive: [f32; 3],
    triplanar: bool,
    double_sided: bool,
) -> MaterialId {
    let mut d = MaterialDesc::standard(&set.albedo, &set.normal, &set.orm);
    d.base_color = base;
    d.uv_scale = uv_scale;
    d.triplanar = triplanar;
    d.detail_scale = 6.0;
    d.detail_strength = detail;
    d.height_scale = height_scale;
    d.roughness = rough;
    d.metallic = metal;
    d.emissive = emissive;
    d.double_sided = double_sided;
    renderer.create_material(&d)
}

fn add_oriented_quad(mesh: &mut MeshData, pts: [Vec3; 4], normal: Vec3, uvs: [[f32; 2]; 4], col: [f32; 4]) {
    let mut p = pts;
    let mut uv = uvs;
    if (p[1] - p[0]).cross(p[2] - p[0]).dot(normal) < 0.0 {
        p.swap(1, 3);
        uv.swap(1, 3);
    }
    let base = mesh.positions.len() as u32;
    for i in 0..4 {
        mesh.positions.push(p[i].to_array());
        mesh.normals.push(normal.to_array());
        mesh.tangents.push([1.0, 0.0, 0.0, 1.0]);
        mesh.uvs.push(uv[i]);
        mesh.colors.push(col);
    }
    mesh.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

/// Builds all cloth banners of a city into one world-space mesh. Vertex alpha carries the wind weight
/// (`InstanceFlags::WIND`): 0 at the crossbar, 1 at the free bottom edge.
fn build_banner_mesh(city: &SynthesizedCity) -> MeshData {
    let mut m = MeshData::default();
    let cols = 4usize;
    let rows = 8usize;
    for (bi, a) in city.banner_anchors.iter().enumerate() {
        let w = a.width.max(0.6);
        let h = a.height.max(0.8);
        let n = Vec3::new(a.normal.x, 0.0, a.normal.z).normalize_or_zero();
        let n = if n.length_squared() < 0.5 { Vec3::Z } else { n };
        let right = Vec3::Y.cross(n).normalize();
        let seed = (bi as f32 * 0.37).sin() * 0.5 + 0.5;
        for r in 0..rows {
            let v0 = r as f32 / rows as f32;
            let v1 = (r + 1) as f32 / rows as f32;
            for c in 0..cols {
                let u0 = c as f32 / cols as f32;
                let u1 = (c + 1) as f32 / cols as f32;
                let pos_at = |u: f32, v: f32| -> Vec3 {
                    let x = (u - 0.5) * w;
                    let z_curve = 0.10 * ((u - 0.5) * 2.0).powi(2) * (0.25 + v) + 0.05 * seed * v;
                    a.position + right * x + Vec3::Y * (-v * h) + n * z_curve
                };
                // Tiny asymmetric wave baked into the rest shape gives the cloth a natural drape.
                let p00 = pos_at(u0, v0) + n * (0.04 * (v0 * 7.0 + u0 * 3.0 + seed * 6.0).sin());
                let p10 = pos_at(u1, v0) + n * (0.04 * (v0 * 7.0 + u1 * 3.0 + seed * 6.0).sin());
                let p11 = pos_at(u1, v1) + n * (0.04 * (v1 * 7.0 + u1 * 3.0 + seed * 6.0).sin());
                let p01 = pos_at(u0, v1) + n * (0.04 * (v1 * 7.0 + u0 * 3.0 + seed * 6.0).sin());
                let uvt = |u: f32, v: f32| [u * w * 0.55 + seed, v * h * 0.45];
                let w0 = (0.16 + 0.84 * v0).min(1.0);
                let w1 = (0.16 + 0.84 * v1).min(1.0);
                let (c00, c10, c11, c01) = ([1.0, 1.0, 1.0, w0], [1.0, 1.0, 1.0, w0], [1.0, 1.0, 1.0, w1], [1.0, 1.0, 1.0, w1]);
                let _ = (c00, c01);
                add_oriented_quad(
                    &mut m,
                    [p00, p10, p11, p01],
                    n,
                    [uvt(u0, v0), uvt(u1, v0), uvt(u1, v1), uvt(u0, v1)],
                    [1.0, 1.0, 1.0, (w0 + w1) * 0.5],
                );
                let _ = c10;
                let _ = c11;
            }
        }
    }
    m.fill_missing();
    m.recompute_tangents();
    m
}

fn terrain_mesh_for_city(
    renderer: &mut Renderer,
    kind: CityKind,
    site: &SiteBlueprint,
    pbr: Option<&CyberPbr>,
) -> (MeshId, MaterialId) {
    match kind {
        CityKind::Cyber => {
            let height = cyber_height;
            let weights = |x: f32, z: f32, _h: f32, slope: f32| -> [f32; 3] {
                let n1 = 0.5 + 0.5 * (x * 0.043 + 0.4).sin() * (z * 0.039 + 0.9).cos();
                let n2 = 0.5 + 0.5 * (x * 0.087 - z * 0.061 + 1.7).sin();
                let r = (x * x + z * z).sqrt();
                let paved = smoothstep(250.0, 320.0, r) * (1.0 - smoothstep(430.0, 560.0, r) * 0.35);
                let w0 = (0.50 + 0.30 * n1 + 0.25 * paved).clamp(0.05, 1.0);
                let w1 = (0.22 + 0.28 * n2).clamp(0.02, 1.0);
                let w2 = (0.14 + 0.35 * smoothstep(0.02, 0.25, slope)).clamp(0.02, 1.0);
                let s = w0 + w1 + w2;
                [w0 / s, w1 / s, w2 / s]
            };
            // Extend the basin far past the 500 m city and 280-460 m skyline ring so no diorama edge is visible.
            let mesh = build_terrain_mesh(&height, 1600.0, 224, &weights);
            let mesh_id = renderer.upload_mesh(&mesh);
            let synth_bp = |name: &str| site.material_palette.iter().find(|b| b.name == name).expect("cyber terrain blueprint");
            let fallback_sets: Vec<TextureSet> = ["cyber_concrete_dark", "cyber_wet_asphalt", "cyber_concrete_light"]
                .iter()
                .map(|n| synthesize_material(synth_bp(n), 512).to_texture_set())
                .collect();
            let albedo0: [&TextureData; 3] = [
                pbr.map(|p| &p.concrete_wall.albedo).unwrap_or(&fallback_sets[0].albedo),
                pbr.map(|p| &p.asphalt.albedo).unwrap_or(&fallback_sets[1].albedo),
                pbr.map(|p| &p.concrete_wall.albedo).unwrap_or(&fallback_sets[2].albedo),
            ];
            let normal0: [&TextureData; 3] = [
                pbr.map(|p| &p.concrete_wall.normal).unwrap_or(&fallback_sets[0].normal),
                pbr.map(|p| &p.asphalt.normal).unwrap_or(&fallback_sets[1].normal),
                pbr.map(|p| &p.concrete_wall.normal).unwrap_or(&fallback_sets[2].normal),
            ];
            let orm0: [&TextureData; 3] = [
                pbr.map(|p| &p.concrete_wall.orm).unwrap_or(&fallback_sets[0].orm),
                pbr.map(|p| &p.asphalt.orm).unwrap_or(&fallback_sets[1].orm),
                pbr.map(|p| &p.concrete_wall.orm).unwrap_or(&fallback_sets[2].orm),
            ];
            let base_tints = [
                ([0.40, 0.43, 0.50, 1.0], 1.0 / 6.0),
                ([0.55, 0.58, 0.66, 1.0], 1.0 / 4.0),
                ([0.58, 0.62, 0.70, 1.0], 1.0 / 6.0),
            ];
            let mut layer_ids = Vec::new();
            for i in 0..3 {
                let mut d = MaterialDesc::standard(albedo0[i], normal0[i], orm0[i]);
                d.base_color = base_tints[i].0;
                d.uv_scale = base_tints[i].1;
                d.triplanar = true;
                d.detail_scale = 4.0;
                d.detail_strength = 0.08;
                d.height_scale = 0.0;
                d.roughness = 1.0;
                d.metallic = 1.0;
                d.emissive = [0.0; 3];
                layer_ids.push(renderer.create_material(&d));
            }
            let mut td = MaterialDesc::standard(albedo0[0], normal0[0], orm0[0]);
            td.base_color = [1.0, 1.0, 1.0, 1.0];
            td.uv_scale = 1.0 / 6.0;
            td.triplanar = true;
            td.detail_strength = 0.08;
            td.detail_scale = 4.0;
            td.kind = MaterialKind::Terrain { layers: [layer_ids[0], layer_ids[1], layer_ids[2]] };
            let mat = renderer.create_material(&td);
            (mesh_id, mat)
        }
        CityKind::Fantasy => {
            let height = fantasy_height;
            let weights = |x: f32, z: f32, _h: f32, slope: f32| -> [f32; 3] {
                let r = (x * x + z * z).sqrt();
                let n1 = 0.5 + 0.5 * (x * 0.041 + 0.2).sin() * (z * 0.046 + 0.7).cos();
                let n2 = 0.5 + 0.5 * (x * 0.093 - z * 0.081 + 0.9).sin();
                // Worn dirt/cobble apron along the +Z royal avenue (gate -> citadel), around the citadel plaza,
                // and across the secondary Market Plaza so green grass never bleeds beneath stone plazas.
                let avenue = (1.0 - smoothstep(6.5, 12.0, x.abs())) * smoothstep(14.0, 30.0, z) * smoothstep(262.0, 236.0, z);
                let citadel = 1.0 - smoothstep(24.0, 42.0, r);
                let market_d = ((x - 109.8).powi(2) + (z - 73.2).powi(2)).sqrt();
                let market = 1.0 - smoothstep(16.0, 26.0, market_d);
                let grass = ((0.84 + 0.12 * n1) * (1.0 - 0.88 * avenue) * (1.0 - 0.78 * citadel) * (1.0 - 0.92 * market)).clamp(0.02, 1.0);
                let dirt = (0.04 + 0.08 * n2 + 0.88 * avenue + 0.65 * citadel + 0.75 * market).clamp(0.0, 1.0);
                let rock = (0.04 + 0.26 * smoothstep(0.04, 0.22, slope) + 0.18 * avenue + 0.30 * market + 0.12 * smoothstep(300.0, 400.0, r)).clamp(0.01, 1.0);
                let s = grass + dirt + rock;
                [grass / s, dirt / s, rock / s]
            };
            let mesh = build_terrain_mesh(&height, 440.0, 184, &weights);
            let mesh_id = renderer.upload_mesh(&mesh);
            // Natural organic meadow turf (fine granite/moss grain — never herringbone woven_cloth!).
            let grass_set = materials::granite_rock(256, 0xFA17_4701);
            let dirt_set = materials::cracked_mud(256, 0xFA17_4702);
            let rock_set = materials::granite_rock(256, 0xFA17_4703);
            // Lush sunlit meadow turf on hillsides; warm sandstone dirt/rock along avenues & plazas.
            let l0 = standard_material(renderer, &grass_set, [0.34, 0.56, 0.20, 1.0], 0.22, 0.24, 0.0, 0.94, 0.0, [0.0; 3], true, false);
            let l1 = standard_material(renderer, &dirt_set, [0.58, 0.48, 0.34, 1.0], 0.24, 0.24, 0.0, 0.92, 0.0, [0.0; 3], true, false);
            let l2 = standard_material(renderer, &rock_set, [0.62, 0.57, 0.48, 1.0], 0.22, 0.26, 0.0, 0.92, 0.0, [0.0; 3], true, false);
            let mut td = MaterialDesc::standard(&grass_set.albedo, &grass_set.normal, &grass_set.orm);
            td.base_color = [1.0, 1.0, 1.0, 1.0];
            td.uv_scale = 0.20;
            td.triplanar = true;
            td.detail_strength = 0.20;
            td.detail_scale = 4.0;
            td.kind = MaterialKind::Terrain { layers: [l0, l1, l2] };
            let mat = renderer.create_material(&td);
            (mesh_id, mat)
        }
    }
}

fn extra_theme_lights(kind: CityKind, city: &SynthesizedCity, height: &dyn Fn(f32, f32) -> f32) -> Vec<Light> {
    let mut out = Vec::new();
    match kind {
        CityKind::Cyber => {
            // Film-style fill palette: warm sodium-amber balanced against cool cyan-teal. Vivid magenta,
            // coral and amber stay on the neon signage faces and thin accent strips instead of washing
            // whole concrete facades hot pink.
            let sodium_amber = [1.0, 0.72, 0.38];
            let cyan_teal = [0.32, 0.85, 1.0];
            let warm_amber = [1.0, 0.58, 0.30];
            let deep_teal = [0.16, 0.68, 0.92];
            let colors = [cyan_teal, sodium_amber, deep_teal, warm_amber];
            // Saturated pools around the central megatower plaza.
            let base = height(0.0, 0.0);
            for j in 0..8 {
                let a = j as f32 * std::f32::consts::TAU / 8.0 + 0.2;
                let c = colors[j % colors.len()];
                out.push(Light::point(
                    Vec3::new(a.cos() * 26.5, base + 7.0, a.sin() * 26.5),
                    c,
                    0.40,
                    11.0,
                ));
            }
            // Saturated storefront-awning / streetlamp pools lining both sidewalks of the central
            // boulevard (x = 48) and the west boulevard (x = -48), alternating all four neon hues
            // so the wet asphalt, puddles, concrete walls and parked AVs pick up vivid color wash.
            for (bi, &bx) in [48.0f32, -48.0f32].iter().enumerate() {
                let step = if bi == 0 { 18.0f32 } else { 24.0f32 };
                let z_start = if bi == 0 { 44.0f32 } else { 54.0f32 };
                let z_end = if bi == 0 { 186.0f32 } else { 162.0f32 };
                let mut z = z_start;
                let mut k = bi * 2;
                while z <= z_end {
                    let sgn = if k % 2 == 0 { -1.0f32 } else { 1.0f32 };
                    // Hang the fill light over the carriageway edge (2.6 m off the facade) instead of
                    // 0.8 m from the wall so it paints soft warm/cool pools without washing the concrete.
                    let x = bx + sgn * 6.3;
                    let jitter = ((k as f32) * 1.71).sin() * 1.1;
                    let zz = z + jitter;
                    let y = height(x, zz) + 3.45;
                    let c = colors[k % colors.len()];
                    let inten = 0.22 + 0.08 * (((k as f32) * 0.83).sin() * 0.5 + 0.5);
                    out.push(Light::point(Vec3::new(x, y, zz), c, inten, 9.5));
                    z += step;
                    k += 1;
                }
            }
            // Warm pools inside the hero lobbies and just outside their doorways.
            for h in &city.hero_enterables {
                let c = h.center;
                out.push(Light::point(c + Vec3::Y * 2.4, [1.0, 0.66, 0.34], 0.45, 8.5));
                let front = Mat4::from_rotation_y(hero_yaw(h)).transform_vector3(Vec3::Z);
                out.push(Light::point(
                    c + front * (h.footprint_m[1] * 0.5 + 2.2) + Vec3::Y * 2.4,
                    [1.0, 0.56, 0.24],
                    0.35,
                    8.0,
                ));
            }
        }
        CityKind::Fantasy => {
            // Warm flickering torch/brazier runners along the +Z royal avenue and around the market plaza.
            let mut z = 52.0f32;
            let mut k = 0usize;
            while z <= 234.0 {
                let side = if k % 2 == 0 { 5.9 } else { -5.9 };
                let x = side;
                let y = fantasy_ground_y(x, z) + 2.55;
                let col = if k % 2 == 0 { [1.0, 0.58, 0.24] } else { [1.0, 0.48, 0.17] };
                out.push(Light::point(Vec3::new(x, y, z), col, 24.0, 14.0));
                k += 1;
                z += 11.5;
            }
            // Grand stair / cathedral forecourt braziers.
            let base = height(0.0, 14.0);
            for (x, z, inten) in [
                (-5.6, 17.5, 42.0),
                (5.6, 17.5, 42.0),
                (-4.8, 11.8, 38.0),
                (4.8, 11.8, 38.0),
                (-16.0, 24.0, 34.0),
                (16.0, 24.0, 34.0),
            ] {
                out.push(Light::point(Vec3::new(x, height(x, z) + 2.8, z), [1.0, 0.52, 0.20], inten, 17.0));
            }
            let _ = base;
            // Market plaza ring (locate secondary plaza waypoints).
            let mut sx = 0.0f32;
            let mut sz = 0.0f32;
            let mut n = 0usize;
            for w in city.walkable_waypoints.iter().filter(|w| w.kind == WaypointKind::Plaza) {
                if w.position.xz().length() > 40.0 {
                    sx += w.position.x;
                    sz += w.position.z;
                    n += 1;
                }
            }
            if n > 0 {
                let cx = sx / n as f32;
                let cz = sz / n as f32;
                let gy = height(cx, cz);
                for j in 0..8 {
                    let a = j as f32 * std::f32::consts::TAU / 8.0 + 0.25;
                    out.push(Light::point(
                        Vec3::new(cx + a.cos() * 7.4, gy + 2.6, cz + a.sin() * 7.4),
                        [1.0, 0.56, 0.22],
                        34.0,
                        16.0,
                    ));
                }
            }
            // Hero hall interior warm chandelier / hearth fills.
            for h in &city.hero_enterables {
                let c = h.center;
                out.push(Light::point(c + Vec3::Y * 2.6, [1.0, 0.74, 0.44], 34.0, 12.0));
                out.push(Light::point(c + Vec3::Y * 1.5, [1.0, 0.48, 0.20], 20.0, 11.0));
                let front = Mat4::from_rotation_y(hero_yaw(h)).transform_vector3(Vec3::Z);
                out.push(Light::point(
                    c + front * (h.footprint_m[1] * 0.5 + 2.4) + Vec3::Y * 2.6,
                    [1.0, 0.70, 0.40],
                    22.0,
                    12.0,
                ));
            }
        }
    }
    out
}

fn hero_yaw(h: &EnterableInterior) -> f32 {
    h.doors
        .first()
        .map(|d| d.closed_yaw)
        .unwrap_or_else(|| h.transform.to_scale_rotation_translation().1.to_euler(glam::EulerRot::YXZ).0)
}

/// Separates large flat accent-material slabs (rooftop holo-gantry panels, backlit awning undersides)
/// from thin neon trim strips. The slabs move to dark wet concrete so no solid magenta square sits on
/// a roof or under an awning; the thin strips keep their crisp saturated neon emission.
fn split_cyber_accent_panels(city: &mut SynthesizedCity) {
    let mut panel_meshes: Vec<(usize, KitMesh)> = Vec::new();
    for ki in 0..city.kit_meshes.len() {
        if city.kit_meshes[ki].mat_slot != MatSlot(3) || city.kit_meshes[ki].mesh.indices.is_empty() {
            continue;
        }
        let src_name = city.kit_meshes[ki].name.clone();
        // Atlas-mapped sign blades, rooftop holo billboards, kiosks and vending screens also carry
        // MatSlot(3) faces, but those UVs map the SignageAtlas graphics and must never be split off
        // into dark concrete panels.
        if src_name.starts_with("holo_billboard_")
            || src_name.starts_with("neon_sign_blade_")
            || src_name.starts_with("kiosk_")
            || src_name.starts_with("vending_machine_")
        {
            continue;
        }
        let src = &city.kit_meshes[ki].mesh;
        let mut neon = MeshData::default();
        let mut panel = MeshData::default();
        let mut panel_tris = 0usize;
        let copy_tri = |dst: &mut MeshData, ids: [usize; 3]| {
            let base = dst.positions.len() as u32;
            for &vi in &ids {
                dst.positions.push(src.positions[vi]);
                dst.normals.push(src.normals[vi]);
                dst.tangents.push(src.tangents[vi]);
                dst.uvs.push(src.uvs[vi]);
                dst.colors.push(src.colors[vi]);
            }
            dst.indices.extend_from_slice(&[base, base + 1, base + 2]);
        };
        for tri in src.indices.chunks_exact(3) {
            let ids = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
            if ids.iter().any(|&i| i >= src.positions.len()) {
                continue;
            }
            let p0 = Vec3::from_array(src.positions[ids[0]]);
            let p1 = Vec3::from_array(src.positions[ids[1]]);
            let p2 = Vec3::from_array(src.positions[ids[2]]);
            let e1 = p1 - p0;
            let e2 = p2 - p0;
            let cross = e1.cross(e2);
            let area = 0.5 * cross.length();
            let n = cross.normalize_or_zero();
            let max_edge = e1.length().max(e2.length()).max((p2 - p1).length());
            let min_alt = if max_edge > 1e-5 { 2.0 * area / max_edge } else { 0.0 };
            // A flat accent triangle with width AND height both over 0.35 m is a wide panel (e.g.
            // projecting neon-fin faces, glass-elevator cab faces or sign boxes) and moves to weathered
            // concrete. Only thin neon accent rails (one in-plane dimension <= 0.35 m) keep emitting.
            let mut wide_2d = false;
            for (a, b) in [(p0, p1), (p1, p2), (p2, p0)] {
                let edge = b - a;
                let el = edge.length();
                if el <= 1e-5 {
                    continue;
                }
                let u = edge / el;
                let v = n.cross(u);
                let (mut min_u, mut max_u, mut min_v, mut max_v) = (f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY);
                for p in [p0, p1, p2] {
                    let pu = p.dot(u);
                    let pv = p.dot(v);
                    min_u = min_u.min(pu);
                    max_u = max_u.max(pu);
                    min_v = min_v.min(pv);
                    max_v = max_v.max(pv);
                }
                if (max_u - min_u).min(max_v - min_v) > 0.35 {
                    wide_2d = true;
                    break;
                }
            }
            // Downward-facing wide strips are backlit awning undersides; compact faces wider than
            // 2.2 m are roof gantry/fascia slabs. Long thin corner strips & narrow sign blades stay neon.
            let is_panel = wide_2d
                || (n.y < -0.55 && min_alt > 0.28 && area > 0.25)
                || (min_alt > 2.2 && area > 1.5)
                || (area > 3.2 && min_alt > 1.5)
                || area > 12.0;
            if is_panel {
                copy_tri(&mut panel, ids);
                panel_tris += 1;
            } else {
                copy_tri(&mut neon, ids);
            }
        }
        if panel_tris == 0 {
            continue;
        }
        for m in [&mut neon, &mut panel] {
            m.fill_missing();
            m.recompute_tangents();
        }
        city.kit_meshes[ki].mesh = neon;
        let aabb = panel.aabb();
        let new_ki = city.kit_meshes.len() + panel_meshes.len();
        panel_meshes.push((
            ki,
            KitMesh {
                name: format!("{src_name}_panel"),
                mesh: panel,
                mat_slot: MatSlot(0),
                aabb,
                local_aabb: aabb,
            },
        ));
        let _ = new_ki;
    }
    if panel_meshes.is_empty() {
        return;
    }
    let first_new = city.kit_meshes.len();
    let mut remap: Vec<(usize, usize)> = Vec::new();
    for (i, (src_ki, km)) in panel_meshes.into_iter().enumerate() {
        city.kit_meshes.push(km);
        remap.push((src_ki, first_new + i));
    }
    let mut extra: Vec<CityInstance> = Vec::new();
    for inst in &city.instances {
        if let Some(&(_, new_ki)) = remap.iter().find(|&&(src_ki, _)| src_ki == inst.kit_mesh) {
            let mut ci = inst.clone();
            ci.kit_mesh = new_ki;
            extra.push(ci);
        }
    }
    city.instances.extend(extra);
    eprintln!("[cyber] split {} large accent slabs from neon trim kits", city.kit_meshes.len() - first_new);
}

fn build_scene(renderer: &mut Renderer, site: SiteBlueprint, kind: CityKind) -> Result<CityScene, String> {
    let t0 = Instant::now();
    let height: fn(f32, f32) -> f32 = match kind {
        CityKind::Cyber => cyber_height,
        CityKind::Fantasy => fantasy_height,
    };
    let mut city = synthesize_city(&site, height);
    eprintln!(
        "[scene:{}] synthesized in {:.1} ms: {} buildings, {} instances, {} unique meshes, {} heroes, {} colliders, {} lights, {} banners",
        match kind { CityKind::Cyber => "cyber", CityKind::Fantasy => "fantasy" },
        t0.elapsed().as_secs_f64() * 1000.0,
        city.buildings.len(),
        city.instances.len(),
        city.unique_meshes.len(),
        city.hero_enterables.len(),
        city.colliders.len(),
        city.lights.len(),
        city.banner_anchors.len(),
    );

    let pbr = if kind == CityKind::Cyber { Some(load_cyber_pbr(&site)) } else { None };
    let signage = if kind == CityKind::Cyber {
        load_signage_assets(renderer)
    } else {
        SignageAssets { layout: SignageAtlasLayout::default(), sign_mat: None, marking_mat: None }
    };
    if kind == CityKind::Cyber {
        rebuild_grammar_atlas_meshes(&mut city, &signage.layout);
        split_cyber_accent_panels(&mut city);
    }
    let sign_cards: Vec<MeshId> = if kind == CityKind::Cyber {
        (0..16usize)
            .map(|slot| {
                let m = build_sign_card_mesh(&signage.layout, slot);
                renderer.upload_mesh(&m)
            })
            .collect()
    } else {
        Vec::new()
    };

    // 1) Palette materials (CC0 photogrammetry PBR packs + procedural graph -> renderer materials).
    let mut palette_mats = Vec::with_capacity(site.material_palette.len());
    for bp in &site.material_palette {
        palette_mats.push(create_palette_material(renderer, bp, kind, pbr.as_ref()));
    }

    // 2) Kit meshes + instanced buildings/props.
    let mut kit_ids = Vec::with_capacity(city.kit_meshes.len());
    let mut kit_mats = Vec::with_capacity(city.kit_meshes.len());
    for km in &city.kit_meshes {
        kit_ids.push(renderer.upload_mesh(&km.mesh));
        let mut mat = palette_mats[km.mat_slot.index()];
        if kind == CityKind::Cyber
            && km.mat_slot == MatSlot(12)
            && (km.name.ends_with("_foundation")
                || km.name.starts_with("bridge_")
                || site.archetypes.iter().any(|a| km.name.starts_with(a.name.as_str())))
        {
            // Architectural trim (awnings, ledges, lower bases, foundation plinths, bridge piers) is dark
            // weathered wet poured concrete; only street props keep the gunmetal corrugated steel.
            mat = palette_mats[0];
        }
        kit_mats.push(mat);
    }
    let hash_mat = |m: &Mat4, salt: u32| -> u32 {
        let a = m.to_cols_array();
        let mut h = 2166136261u32 ^ salt.wrapping_mul(0x9E37_79B9);
        for &v in &[a[12], a[13], a[14], a[0], a[2], a[8], a[10]] {
            h ^= v.to_bits();
            h = h.wrapping_mul(16_777_619);
        }
        h ^= h >> 13;
        h = h.wrapping_mul(0x85EB_CA6B);
        h ^ (h >> 16)
    };
    let cyber_dark_glass = [MatSlot(2), MatSlot(10), MatSlot(19)];
    let cyber_lit_rooms = MatSlot(17);
    let cyber_signs = [MatSlot(3), MatSlot(8), MatSlot(15), MatSlot(16)];
    let fantasy_windows = [MatSlot(2), MatSlot(15)];
    let mut instances: Vec<MeshInstance> = Vec::with_capacity(city.instances.len() + city.unique_meshes.len() + 64);
    for inst in &city.instances {
        // Sculpted hero props replace the blocky procedural fountains/braziers in Aurelia.
        match kind {
            CityKind::Fantasy => {
                let kname = city.kit_meshes[inst.kit_mesh].name.as_str();
                // Sculpted hero props replace the blocky procedural fountains/braziers.
                if kname.starts_with("fountain_") || kname.starts_with("brazier_") {
                    continue;
                }
            }
            CityKind::Cyber => {
                // Sculpted GLB spinner AVs replace the low-poly procedural hover cars.
                if city.kit_meshes[inst.kit_mesh].name.starts_with("cyber_vehicle_") {
                    continue;
                }
            }
        }
        let mesh = kit_ids[inst.kit_mesh];
        let kit_name = city.kit_meshes[inst.kit_mesh].name.as_str();
        let slot = city.kit_meshes[inst.kit_mesh].mat_slot;
        let mut mat = kit_mats[inst.kit_mesh];
        let mut emissive = 0.0f32;
        let mut flags = if inst.cast_shadow { InstanceFlags::CAST_SHADOW } else { InstanceFlags::NONE };
        let mut tint = inst.tint;
        match kind {
            CityKind::Cyber => {
                let h = hash_mat(&inst.transform, 0x51u32);
                let bright = (h >> 24) as f32 / 255.0;
                let atlas_kit = kit_name.starts_with("neon_sign_blade_")
                    || kit_name.starts_with("holo_billboard_")
                    || kit_name.starts_with("kiosk_")
                    || kit_name.starts_with("vending_machine_");
                if cyber_dark_glass.contains(&slot) {
                    // InteriorGlass 3D parallax rooms: reflective dark curtain wall with selective lit rooms.
                    mat = palette_mats[slot.index()];
                    emissive = 0.55 + 0.45 * bright;
                    flags = InstanceFlags::NONE;
                    tint = [1.0, 1.0, 1.0, 1.0];
                } else if atlas_kit && slot == MatSlot(3) && signage.sign_mat.is_some() {
                    // Track B4 2048x2048 graphic signage atlas mapped through SignageAtlasLayout UVs.
                    mat = signage.sign_mat.unwrap_or(palette_mats[3]);
                    // Rooftop hero billboards face the darker aerial exposure and mist, so they carry
                    // a stronger HDR emissive boost than street-level blades and kiosk panels.
                    emissive = if kit_name.starts_with("holo_billboard_") {
                        3.55 + 0.55 * bright
                    } else {
                        1.75 + 0.55 * bright
                    };
                    flags = InstanceFlags::UNLIT;
                    tint = [1.0, 1.0, 1.0, 1.0];
                } else if slot == cyber_lit_rooms {
                    // Selective recessed lit office/apartment windows & storefronts: warm/cool interior glow.
                    mat = palette_mats[17];
                    emissive = 0.36 + 0.22 * bright;
                    flags = InstanceFlags::NONE;
                    tint = [1.0, 0.92, 0.82, 1.0];
                } else if cyber_signs.contains(&slot) {
                    // Clean solid saturated neon trims (no procedural pseudo-kanji glyphs).
                    mat = palette_mats[slot.index()];
                    emissive = 0.94 + 0.28 * bright;
                    flags = InstanceFlags::UNLIT;
                    tint = [1.0, 1.0, 1.0, 1.0];
                }
            }
            CityKind::Fantasy => {
                let h = hash_mat(&inst.transform, 0x77u32);
                let bright = (h >> 24) as f32 / 255.0;
                if fantasy_windows.contains(&slot) {
                    mat = palette_mats[slot.index()];
                    emissive = if slot == MatSlot(2) { 8.5 } else { 6.2 } + 1.0 * bright;
                    flags = InstanceFlags::UNLIT;
                    tint = [1.0, 1.0, 1.0, 1.0];
                } else if slot == MatSlot(11) {
                    emissive = 1.0;
                    flags = InstanceFlags::NONE;
                }
            }
        }
        let mut mi = MeshInstance::new(mesh, mat, inst.transform);
        mi.tint = tint;
        mi.emissive = emissive;
        mi.flags = flags;
        instances.push(mi);
    }

    // 3) Unique world-space meshes (roads, curbs, plazas, perimeter walls, hero shells, landmarks, viaducts).
    for (ui, (slot, mesh)) in city.unique_meshes.iter().enumerate() {
        let id = renderer.upload_mesh(mesh);
        let mut mat = palette_mats[slot.index()];
        let mut emissive = 0.0f32;
        let mut flags = InstanceFlags::NONE;
        let mut tint = [1.0f32; 4];
        match kind {
            CityKind::Cyber => {
                let _ = ui;
                if cyber_dark_glass.contains(slot) {
                    mat = palette_mats[slot.index()];
                    emissive = 0.62;
                    flags = InstanceFlags::NONE;
                } else if *slot == cyber_lit_rooms {
                    mat = palette_mats[17];
                    emissive = 0.42;
                    flags = InstanceFlags::NONE;
                } else if cyber_signs.contains(slot) {
                    mat = palette_mats[slot.index()];
                    emissive = 1.0;
                    flags = InstanceFlags::UNLIT;
                }
            }
            CityKind::Fantasy => {
                if fantasy_windows.contains(slot) {
                    mat = palette_mats[slot.index()];
                    emissive = if *slot == MatSlot(2) { 9.0 } else { 6.8 };
                    flags = InstanceFlags::UNLIT;
                } else if *slot == MatSlot(11) {
                    emissive = 1.0;
                }
                if std::env::var_os("W7_DEBUG_PLAZA").is_some() && *slot == MatSlot(6) {
                    let dbg = unlit_material(renderer, [6.0, 0.2, 6.0]);
                    let _ = dbg;
                    if let Some(n) = std::env::var("W7_DEBUG_PLAZA2").ok().and_then(|v| v.parse::<usize>().ok()) {
                        mat = palette_mats[n.min(palette_mats.len() - 1)];
                    } else {
                        mat = dbg;
                        flags = InstanceFlags::UNLIT;
                        emissive = 1.0;
                    }
                    tint = [1.0, 1.0, 1.0, 1.0];
                }
            }
        }
        let _ = &mut tint;
        let mut mi = MeshInstance::new(id, mat, Mat4::IDENTITY);
        mi.tint = tint;
        mi.emissive = emissive;
        mi.flags = flags;
        instances.push(mi);
    }

    // 4) Terrain mesh + material.
    let (terrain_id, terrain_mat) = terrain_mesh_for_city(renderer, kind, &site, pbr.as_ref());
    if std::env::var_os("W7_NO_TERRAIN").is_none() {
        let drop = if std::env::var_os("W7_TERRAIN_DROP").is_some() { -2.0 } else { 0.0 };
        instances.push(MeshInstance::new(terrain_id, terrain_mat, Mat4::from_translation(Vec3::new(0.0, drop, 0.0))));
    }

    // 5) Open hero doors (swung outward flat against the exterior, clear of the doorway).
    let door_mat = match kind {
        CityKind::Cyber => {
            let iron_set = materials::forged_iron(256, 0xC1BE_D001);
            standard_material(renderer, &iron_set, [0.42, 0.56, 0.68, 1.0], 1.6, 0.20, 0.02, 0.80, 0.95, [0.004, 0.012, 0.016], false, false)
        }
        CityKind::Fantasy => {
            let iron_set = materials::forged_iron(256, 0xFA17_D001);
            standard_material(renderer, &iron_set, [0.82, 0.58, 0.36, 1.0], 1.6, 0.22, 0.02, 0.88, 0.85, [0.0; 3], false, false)
        }
    };
    for hero in &city.hero_enterables {
        for d in &hero.doors {
            let id = renderer.upload_mesh(&d.mesh);
            let open = -2.06f32;
            let xf = Mat4::from_translation(d.hinge_pos_local) * Mat4::from_rotation_y(d.closed_yaw + open);
            let mut mi = MeshInstance::new(id, door_mat, xf);
            mi.tint = [1.0, 0.98, 0.95, 1.0];
            instances.push(mi);
        }
    }

    // 6) Fluttering cloth banners.
    if !city.banner_anchors.is_empty() {
        let banner_mesh = build_banner_mesh(&city);
        let banner_id = renderer.upload_mesh(&banner_mesh);
        let fabric_slot = site
            .material_palette
            .iter()
            .position(|b| b.name.ends_with("banner_fabric"))
            .unwrap_or_else(|| site.material_palette.len().saturating_sub(1));
        let fb = &site.material_palette[fabric_slot];
        let bset = synthesize_material(fb, 256);
        let (base, emis) = match kind {
            CityKind::Cyber => ([1.15, 0.85, 1.08, 1.0], [0.004, 0.002, 0.004]),
            CityKind::Fantasy => ([1.35, 0.46, 0.36, 1.0], [0.0, 0.0, 0.0]),
        };
        let bts = bset.to_texture_set();
        let bmat = standard_material(renderer, &bts, base, 1.0, 0.25, 0.02, 0.92, 1.0, emis, false, true);
        let mut mi = MeshInstance::new(banner_id, bmat, Mat4::IDENTITY);
        mi.emissive = 1.0;
        mi.flags = InstanceFlags::CAST_SHADOW | InstanceFlags::WIND;
        instances.push(mi);
    }

    // 7) Lights: grammar city lights (district/hero/prop) + handcrafted neon/brazier runners.
    let mut lights: Vec<Light> = Vec::with_capacity(city.lights.len() + 160);
    for l in &city.lights {
        let (inten, radius) = match kind {
            CityKind::Cyber => {
                // Low-intensity fills: concrete walls sit <1 m from many grammar anchors, so the old
                // 0.32/1.1 multipliers washed whole facades hot pink/cream. Keep subtle pools only.
                if l.radius <= 9.5 {
                    (l.intensity * 0.10, l.radius.max(6.5))
                } else {
                    (l.intensity * 0.26, l.radius.max(9.0))
                }
            }
            CityKind::Fantasy => {
                if l.radius <= 9.5 {
                    (l.intensity * 20.0, l.radius.max(11.0))
                } else {
                    (l.intensity * 12.0, l.radius.max(15.0))
                }
            }
        };
        if inten > 0.01 && radius > 0.1 && l.position.is_finite() {
            // The curated boulevard neon runners below own the central corridor, so skip duplicate
            // grammar prop lights there to keep the froxel light clusters under budget.
            let dense_corridor = kind == CityKind::Cyber
                && l.position.x > 37.0
                && l.position.x < 59.0
                && l.position.z > 34.0
                && l.position.z < 192.0;
            if !dense_corridor {
                lights.push(Light::point(l.position, l.color, inten, radius));
            }
        }
    }
    lights.extend(extra_theme_lights(kind, &city, &height));

    // 8) Shelter AABBs for the enterable hero interiors (rain stays outside).
    let mut shelter_boxes = Vec::new();
    for hero in &city.hero_enterables {
        for (mn, mx) in &hero.shelter_boxes {
            let b = Aabb::new(Vec3::from_array(*mn), Vec3::from_array(*mx));
            if b.is_valid() {
                shelter_boxes.push(b);
            }
        }
    }

    let triangle_count: usize = city.instances.iter().map(|i| city.kit_meshes[i.kit_mesh].mesh.triangle_count()).sum::<usize>()
        + city.unique_meshes.iter().map(|(_, m)| m.triangle_count()).sum::<usize>()
        + city
            .hero_enterables
            .iter()
            .map(|h| h.doors.iter().map(|d| d.mesh.triangle_count()).sum::<usize>())
            .sum::<usize>();
    let draw_batches = city.kit_meshes.len() + city.unique_meshes.len() + 4;

    let _ = &site;
    Ok(CityScene {
        kind,
        city,
        instances,
        lights,
        shelter_boxes,
        palette_mats,
        triangle_count,
        draw_batches,
        movers: Vec::new(),
        flickers: Vec::new(),
        dyn_banners: Vec::new(),
        dyn_water: None,
        cyber_fx: None,
        fantasy_fx: None,
        view_lights: Vec::new(),
        particles: Vec::new(),
        frame_count: 0,
        hero_props_loaded: Vec::new(),
        cyber_sign_mat: signage.sign_mat,
        cyber_marking_mat: signage.marking_mat,
        sign_cards,
    })
}

// ================================================================================================
// W7-2C-v3: Sculpted GLB hero props, live-motion rigs, animated cloth / water, flame rigs, particles
// ================================================================================================

const HERO_PROP_CAR: &str = "/data/nocturne-scratch/w7-models/city_props/normalized/cyber_spinner_car.glb";
const HERO_PROP_KIOSK: &str = "/data/nocturne-scratch/w7-models/city_props/normalized/cyber_ramen_kiosk.glb";
const HERO_PROP_FOUNTAIN: &str = "/data/nocturne-scratch/w7-models/city_props/normalized/fantasy_knight_fountain.glb";
const HERO_PROP_BRAZIER: &str = "/data/nocturne-scratch/w7-models/city_props/normalized/fantasy_gargoyle_brazier.glb";

#[derive(Clone, Copy)]
struct HeroPart {
    mesh: MeshId,
    local: Mat4,
    material: MaterialId,
}

struct HeroProp {
    parts: Vec<HeroPart>,
    /// Triangle count of the full-detail source mesh.
    tris: usize,
}

/// Loads a sculpted GLB hero prop once (PBR textures + GPU LOD chain) so it can be instanced anywhere.
/// The returned parts have a baked placement so a prop instance base sits at y = 0 and is centered on XZ.
fn load_hero_prop(
    renderer: &mut Renderer,
    path: &str,
    label: &str,
    rough_mul: f32,
    metal_add: f32,
    lod_ratios: &[f32],
) -> Result<HeroProp, String> {
    let p = std::path::Path::new(path);
    let model = load_glb_file(p).map_err(|e| format!("hero prop {label}: {e}"))?;
    if model.parts.is_empty() {
        return Err(format!("hero prop {label}: no parts"));
    }
    let bounds = model_bounds(&model);
    let cx = (bounds.min.x + bounds.max.x) * 0.5;
    let cz = (bounds.min.z + bounds.max.z) * 0.5;
    let placement = Mat4::from_translation(Vec3::new(-cx, -bounds.min.y, -cz));
    let mut mats = Vec::new();
    for m in &model.materials {
        let albedo = m
            .albedo
            .clone()
            .unwrap_or_else(|| TextureData::solid(8, 8, TextureKind::Srgb, [150, 150, 150, 255]));
        let normal = m
            .normal
            .clone()
            .unwrap_or_else(|| TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255]));
        let orm = m
            .orm
            .clone()
            .unwrap_or_else(|| TextureData::solid(8, 8, TextureKind::Linear, [255, 200, 0, 255]));
        let mut d = MaterialDesc::standard(&albedo, &normal, &orm);
        d.base_color = m.base_color;
        d.roughness = (m.roughness * rough_mul).clamp(0.10, 1.0);
        d.metallic = (m.metallic + metal_add).clamp(0.0, 1.0);
        d.emissive = m.emissive;
        d.uv_scale = 1.0;
        d.detail_strength = 0.10;
        d.detail_scale = 10.0;
        d.height_scale = 0.0;
        d.alpha_cutoff = m.alpha_cutoff;
        d.double_sided = m.double_sided;
        mats.push(renderer.create_material(&d));
    }
    let settings = LodSettings { ratios: lod_ratios.to_vec(), max_error: 0.035, lock_border: false };
    let mut parts = Vec::new();
    let mut tris = 0usize;
    let mut lod_tris = String::new();
    for part in &model.parts {
        let levels = build_lods(&part.mesh, &settings);
        tris += levels[0].triangles;
        lod_tris = levels.iter().map(|l| l.triangles.to_string()).collect::<Vec<_>>().join("/");
        let refs: Vec<&MeshData> = levels.iter().map(|l| &l.mesh).collect();
        let mesh = renderer.upload_mesh_lods(&refs);
        let material = mats
            .get(part.material)
            .copied()
            .or_else(|| mats.first().copied())
            .ok_or_else(|| format!("hero prop {label}: part has no material"))?;
        parts.push(HeroPart { mesh, local: placement * part.local.matrix(), material });
    }
    eprintln!(
        "[hero-prop] loaded {label}: {} parts, {} tris (LODs {lod_tris}), size ({:.2} x {:.2} x {:.2} m)",
        parts.len(),
        tris,
        bounds.max.x - bounds.min.x,
        bounds.max.y - bounds.min.y,
        bounds.max.z - bounds.min.z
    );
    Ok(HeroProp { parts, tris })
}

/// Opaque unlit HDR emissive material (lamps, neon strips, light trails). Colour is authored in linear HDR.
fn unlit_material(renderer: &mut Renderer, hdr: [f32; 3]) -> MaterialId {
    let albedo = TextureData::solid(4, 4, TextureKind::Srgb, [255, 255, 255, 255]);
    let normal = TextureData::solid(4, 4, TextureKind::Linear, [128, 128, 255, 255]);
    let orm = TextureData::solid(4, 4, TextureKind::Linear, [255, 220, 0, 255]);
    let mut d = MaterialDesc::standard(&albedo, &normal, &orm);
    d.base_color = [1.0, 1.0, 1.0, 1.0];
    d.emissive = hdr;
    d.uv_scale = 1.0;
    d.detail_strength = 0.0;
    d.height_scale = 0.0;
    d.roughness = 1.0;
    d.metallic = 0.0;
    d.double_sided = true;
    renderer.create_material(&d)
}

fn push_prop(renderer: &mut Renderer, scene: &mut CityScene, prop: &HeroProp, base: Mat4, tint: [f32; 4], emissive: f32) -> Vec<usize> {
    let _ = renderer;
    let mut out = Vec::with_capacity(prop.parts.len());
    for part in &prop.parts {
        let mut mi = MeshInstance::new(part.mesh, part.material, base * part.local);
        mi.tint = tint;
        mi.emissive = emissive;
        mi.flags = InstanceFlags::CAST_SHADOW;
        out.push(scene.instances.len());
        scene.instances.push(mi);
    }
    scene.triangle_count += prop.tris;
    out
}

#[derive(Clone, Copy)]
enum MoverKind {
    /// Flying AV cruising along a sky-lane (axis 0 = Z lane at x = lane, axis 1 = X lane at z = lane).
    Av {
        axis: u8,
        lane: f32,
        alt: f32,
        p0: f32,
        dir: f32,
        speed: f32,
        loop_len: f32,
        offset: f32,
        bob_phase: f32,
        bob_amp: f32,
    },
    /// Monorail car riding the top of the grounded viaduct along x = line_x.
    TrainCar {
        line_x: f32,
        z_min: f32,
        z_max: f32,
        speed: f32,
        dir: f32,
        offset: f32,
        car_slot: i32,
    },
    /// Flickering flame plume blade anchored in world space.
    Flame { anchor: Vec3, yaw: f32, w: f32, h: f32, phase: f32, speed: f32, sway: f32, layer: u8 },
}

#[derive(Clone, Copy)]
struct Mover {
    inst: usize,
    kind: MoverKind,
}

#[derive(Clone, Copy)]
struct Flicker {
    light: usize,
    base: f32,
    depth: f32,
    speed: f32,
    phase: f32,
}

fn cyber_av_transform(axis: u8, lane: f32, alt: f32, coord: f32, bob: f32, yaw: f32) -> Mat4 {
    if axis == 0 {
        let p = Vec3::new(lane, cyber_height(lane, coord) + alt + bob, coord);
        Mat4::from_translation(p) * Mat4::from_rotation_y(yaw)
    } else {
        let p = Vec3::new(coord, cyber_height(coord, lane) + alt + bob, lane);
        Mat4::from_translation(p) * Mat4::from_rotation_y(yaw)
    }
}

/// Computes the phase offset so a mover sits at `coord` at time `t0` (used to frame traffic in stills).
fn lane_offset(p0: f32, dir: f32, coord_at_t0: f32, speed: f32, t0: f32, loop_len: f32) -> f32 {
    let target = dir * (coord_at_t0 - p0);
    (target - speed * t0).rem_euclid(loop_len)
}

fn av_loop_pos(p0: f32, dir: f32, speed: f32, loop_len: f32, offset: f32, time: f32) -> f32 {
    let prog = (offset + speed * time).rem_euclid(loop_len);
    p0 + dir * prog
}

fn train_loop_z(z_min: f32, z_max: f32, speed: f32, dir: f32, offset: f32, time: f32) -> f32 {
    let loop_len = (z_max - z_min) + 80.0;
    let prog = (offset + speed * time).rem_euclid(loop_len);
    if dir > 0.0 {
        z_min - 40.0 + prog
    } else {
        z_max + 40.0 - prog
    }
}

fn train_car_y(line_x: f32, z: f32) -> f32 {
    cyber_height(line_x, z) + 10.0 + 0.075
}

fn flame_transform(anchor: Vec3, yaw: f32, w: f32, h: f32, phase: f32, speed: f32, sway: f32, time: f32) -> Mat4 {
    let t = time * speed + phase;
    let sx = sway * ((t * 2.3).sin() * 0.6 + (t * 4.1 + 1.3).sin() * 0.4);
    let sz = sway * 0.7 * ((t * 2.9 + 0.7).sin() * 0.55 + (t * 5.3).sin() * 0.35);
    let pulse_h = 1.0 + 0.16 * (t * 6.1).sin() + 0.08 * (t * 11.7 + 0.4).sin();
    let pulse_w = 1.0 + 0.10 * (t * 7.3 + 1.1).sin();
    let tilt = 0.10 * (t * 3.7).sin();
    Mat4::from_translation(anchor + Vec3::new(sx, 0.0, sz))
        * Mat4::from_rotation_y(yaw + 0.5 * (t * 1.9).sin())
        * Mat4::from_rotation_z(tilt)
        * Mat4::from_scale(Vec3::new(w * pulse_w, h * pulse_h, w * pulse_w))
}

/// Wave-displaced double-sided royal banner updated on the CPU every frame.
struct DynBanner {
    mesh: MeshId,
    cols: usize,
    rows: usize,
    top: Vec3,
    right: Vec3,
    normal: Vec3,
    width: f32,
    height: f32,
    phase: f32,
    seed: f32,
}

impl DynBanner {
    fn build_mesh(&self, time: f32) -> MeshData {
        let cols = self.cols;
        let rows = self.rows;
        let mut m = MeshData::default();
        let w = self.width;
        let h = self.height;
        let mut grid: Vec<Vec3> = Vec::with_capacity((cols + 1) * (rows + 1));
        for r in 0..=rows {
            let v = r as f32 / rows as f32; // 0 at crossbar, 1 at free bottom edge
            for c in 0..=cols {
                let u = c as f32 / cols as f32;
                let du = u - 0.5;
                // Travelling ripples grow toward the free hem (v), with a steady wind belly push.
                let t = time * 3.4 + self.phase;
                let w1 = ((du * 4.6 + v * 1.3 + t) * std::f32::consts::PI).sin();
                let w2 = ((du * 8.2 - v * 2.1 + t * 1.7 + self.seed) * std::f32::consts::PI).sin();
                let w3 = ((du * 2.4 + v * 1.7 + t * 0.6 + self.seed * 0.7) * std::f32::consts::PI).sin();
                let amp = v.powf(1.15);
                let billow = amp * (0.22 * w1 + 0.10 * w2 + 0.13 * w3 + 0.20);
                // Cloth pulls its free edge toward the pole and lifts a touch as it billows.
                let pull = 0.10 * amp * (0.35 + 0.65 * (t * 0.5 + du * 2.0).sin().abs());
                let lift = 0.10 * amp * (0.5 + 0.5 * (du * 3.1 + t * 1.1).sin());
                let p = self.top + self.right * (du * w * (1.0 - pull)) + Vec3::Y * (-v * h + lift) + self.normal * (billow * w);
                grid.push(p);
            }
        }
        let idx = |c: usize, r: usize| (r * (cols + 1) + c) as u32;
        // Smooth normals from finite differences across the grid.
        for r in 0..=rows {
            for c in 0..=cols {
                let p = grid[r * (cols + 1) + c];
                let du = grid[r * (cols + 1) + (c + 1).min(cols)] - grid[r * (cols + 1) + c.saturating_sub(1)];
                let dv = grid[((r + 1).min(rows)) * (cols + 1) + c] - grid[r.saturating_sub(1) * (cols + 1) + c];
                let mut n = du.cross(dv).normalize_or_zero();
                if n.dot(self.normal) < 0.0 {
                    n = -n;
                }
                let uv = [c as f32 / cols as f32, 1.0 - r as f32 / rows as f32];
                m.positions.push(p.to_array());
                m.normals.push(n.to_array());
                m.tangents.push([1.0, 0.0, 0.0, 1.0]);
                m.uvs.push(uv);
                m.colors.push([1.0, 1.0, 1.0, 1.0]);
            }
        }
        for r in 0..rows {
            for c in 0..cols {
                let a = idx(c, r);
                let b = idx(c + 1, r);
                let cc = idx(c + 1, r + 1);
                let d = idx(c, r + 1);
                m.indices.extend_from_slice(&[a, b, cc, a, cc, d]);
            }
        }
        m.recompute_tangents();
        m
    }
}

/// Shimmering analytical-ripple water surface inset into the sculpted royal fountain basin.
struct DynWater {
    mesh: MeshId,
    rings: usize,
    segs: usize,
    r_in: f32,
    r_out: f32,
    base_y: f32,
}

impl DynWater {
    fn build_mesh(&self, time: f32) -> MeshData {
        let rings = self.rings;
        let segs = self.segs;
        let mut m = MeshData::default();
        let tau = std::f32::consts::TAU;
        let n_verts = 1 + rings * segs;
        let mut pos: Vec<Vec3> = Vec::with_capacity(n_verts);
        let ripple = |r: f32, a: f32, t: f32| -> (f32, f32, f32) {
            // (height, dh/dr, dh/da): radial rings from the spout + cross chop.
            let k1 = 9.5f32;
            let k2 = 15.0f32;
            let k3 = 5.5f32;
            let p1 = k1 * r - 4.6 * t + 1.4 * a;
            let p2 = k2 * r - 7.1 * t - 2.0 * a + 0.8;
            let p3 = k3 * r + 2.0 * a + 2.4 * t;
            let env = 0.35 + 0.65 * ((r - self.r_in) / (self.r_out - self.r_in)).clamp(0.0, 1.0);
            let h = env * (0.020 * p1.sin() + 0.010 * p2.sin() + 0.016 * p3.sin()) + 0.030 * (r / 0.7).min(1.0) * (0.5 + 0.5 * (-10.0 * r + 5.2 * t).sin());
            let dhdr = env * (0.020 * k1 * p1.cos() + 0.010 * k2 * p2.cos() + 0.016 * k3 * p3.cos())
                + 0.030 * if r < 0.7 { 1.0 / 0.7 * (0.5 + 0.5 * (-10.0 * r + 5.2 * t).sin()) } else { 0.0 };
            let dhda = env * (0.020 * 1.4 * p1.cos() - 0.010 * 2.0 * p2.cos() + 0.016 * 2.0 * p3.cos());
            (h, dhdr, dhda)
        };
        // Center vertex.
        pos.push(Vec3::new(0.0, self.base_y + ripple(0.0, 0.0, time).0, 0.0));
        for ri in 1..=rings {
            let r = self.r_in + (self.r_out - self.r_in) * (ri as f32 / rings as f32);
            for s in 0..segs {
                let a = tau * s as f32 / segs as f32;
                let (h, _, _) = ripple(r, a, time);
                pos.push(Vec3::new(a.cos() * r, self.base_y + h, a.sin() * r));
            }
        }
        let vid = |ri: usize, s: usize| -> u32 {
            if ri == 0 {
                0
            } else {
                (1 + (ri - 1) * segs + (s % segs)) as u32
            }
        };
        let mut normals: Vec<Vec3> = Vec::with_capacity(n_verts);
        normals.push(Vec3::Y);
        for ri in 1..=rings {
            let r = self.r_in + (self.r_out - self.r_in) * (ri as f32 / rings as f32);
            for s in 0..segs {
                let a = tau * s as f32 / segs as f32;
                let (_, dhdr, dhda) = ripple(r, a, time);
                // Surface y = h(r, a): normal = (-dh/dx, 1, -dh/dz) with dh/dx = dhdr*cos(a) - dhda*sin(a)/r ...
                let dhdx = dhdr * a.cos() - dhda * a.sin() / r.max(0.2);
                let dhdz = dhdr * a.sin() + dhda * a.cos() / r.max(0.2);
                normals.push(Vec3::new(-dhdx, 1.0, -dhdz).normalize());
            }
        }
        for i in 0..n_verts {
            let p = pos[i];
            m.positions.push(p.to_array());
            m.normals.push(normals[i].to_array());
            m.tangents.push([1.0, 0.0, 0.0, 1.0]);
            m.uvs.push([p.x / (2.0 * self.r_out), p.z / (2.0 * self.r_out)]);
            m.colors.push([1.0, 1.0, 1.0, 1.0]);
        }
        for s in 0..segs {
            // center fan
            m.indices.extend_from_slice(&[0, vid(1, s + 1), vid(1, s)]);
        }
        for ri in 1..rings {
            for s in 0..segs {
                let a = vid(ri, s);
                let b = vid(ri, s + 1);
                let c = vid(ri + 1, s + 1);
                let d = vid(ri + 1, s);
                m.indices.extend_from_slice(&[a, b, c, a, c, d]);
            }
        }
        m.recompute_tangents();
        m
    }
}

struct SteamSource {
    pos: Vec3,
    kind: u8, // 0 = kiosk vent (warm, tight), 1 = street grate (tall, wide)
    phase: f32,
}

struct CyberFx {
    steam: Vec<SteamSource>,
    grates: usize,
    kiosks: usize,
    parked: usize,
    flying: usize,
    trains: usize,
}

struct BrazierHead {
    pos: Vec3, // flame base (top of bowl, world)
    phase: f32,
    scale: f32,
}

struct FantasyFx {
    brazier_heads: Vec<BrazierHead>,
    plaza_center: Vec2,
    plaza_gy: f32,
    fountain_base: Vec3,
    hearth_flame: Option<Vec3>,
    avenue_wind: Vec2,
}

fn make_water_material(renderer: &mut Renderer) -> MaterialId {
    // Deep clear basin water: smooth glossy teal with a faint caustic sheen.
    let n = 128usize;
    let mut albedo = TextureData::new(n as u32, n as u32, TextureKind::Srgb);
    let mut normal = TextureData::new(n as u32, n as u32, TextureKind::Linear);
    let mut orm = TextureData::new(n as u32, n as u32, TextureKind::Linear);
    for y in 0..n {
        for x in 0..n {
            let u = x as f32 / n as f32;
            let v = y as f32 / n as f32;
            let caust = ((u * 12.0 + (v * 9.0).sin() * 1.3).sin() * 0.5 + 0.5) * ((v * 10.0 + (u * 8.0).cos()).cos() * 0.5 + 0.5);
            let i = (y * n + x) * 4;
            albedo.pixels[i..i + 4].copy_from_slice(&[
                (24.0 + 16.0 * caust) as u8,
                (58.0 + 30.0 * caust) as u8,
                (74.0 + 34.0 * caust) as u8,
                255,
            ]);
            normal.pixels[i..i + 4].copy_from_slice(&[128, 128, 255, 255]);
            orm.pixels[i..i + 4].copy_from_slice(&[255, 44, 150, 255]);
        }
    }
    let mut d = MaterialDesc::standard(&albedo, &normal, &orm);
    d.base_color = [0.62, 0.92, 1.05, 1.0];
    d.roughness = 0.30;
    d.metallic = 1.15;
    d.emissive = [0.010, 0.028, 0.034];
    d.uv_scale = 1.0;
    d.detail_strength = 0.0;
    d.height_scale = 0.0;
    d.double_sided = true;
    renderer.create_material(&d)
}

fn make_gold_cloth_material(renderer: &mut Renderer) -> MaterialId {
    // Royal crimson banner with gold border, chevron and central crown-sun emblem, generated in code.
    let w = 128usize;
    let h = 256usize;
    let mut albedo = TextureData::new(w as u32, h as u32, TextureKind::Srgb);
    for y in 0..h {
        let v = 1.0 - (y as f32 + 0.5) / h as f32; // 0 bottom, 1 top
        for x in 0..w {
            let u = (x as f32 + 0.5) / w as f32;
            // Gentle woven fold shading so the flat cloth keeps depth even in shadow.
            let fold = 0.80 + 0.20 * ((u * 7.0 * std::f32::consts::PI + (v * 2.0).sin()).sin() * 0.5 + 0.5);
            let mut c = [0.50 * fold, 0.045 * fold, 0.055 * fold];
            let bx = u.min(1.0 - u);
            let by = v.min(1.0 - v);
            let border = bx < 0.085 || by < 0.045;
            let inner_line = ((bx - 0.110).abs() < 0.020 || (by - 0.062).abs() < 0.011) && bx > 0.06 && by > 0.03;
            // Gold diamond lattice band across the upper third.
            let band = (v - 0.74).abs() < 0.040 && bx > 0.12;
            let diamond = band && ((((u * 8.0).fract() - 0.5).abs() * 2.0 + ((v - 0.74).abs() / 0.040)).abs() < 0.9);
            // Central heraldic sun/crown emblem.
            let dx = (u - 0.5) * 2.0;
            let dy = (v - 0.47) * 2.4;
            let rr = (dx * dx + dy * dy).sqrt();
            let rays = ((dx.atan2(dy) * 6.0).cos().abs() > 0.55) && rr > 0.30 && rr < 0.52;
            let emblem = rr < 0.24 || rays;
            // Tapered swallow-tail lower edge (gold fringe).
            let gold = border || inner_line || diamond || emblem;
            if gold {
                let g = 0.80 + 0.20 * (0.5 + 0.5 * (u * 24.0 + v * 17.0).sin());
                c = [0.86 * g, 0.60 * g, 0.17 * g];
            } else if (v - 0.27).abs() < 0.018 && bx > 0.14 {
                c = [0.86, 0.60, 0.17];
            }
            let i = (y * w + x) * 4;
            albedo.pixels[i] = (c[0].clamp(0.0, 1.0) * 255.0) as u8;
            albedo.pixels[i + 1] = (c[1].clamp(0.0, 1.0) * 255.0) as u8;
            albedo.pixels[i + 2] = (c[2].clamp(0.0, 1.0) * 255.0) as u8;
            albedo.pixels[i + 3] = 255;
        }
    }
    let normal = TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255]);
    let orm = TextureData::solid(8, 8, TextureKind::Linear, [255, 218, 0, 255]);
    let mut d = MaterialDesc::standard(&albedo, &normal, &orm);
    d.base_color = [1.18, 1.02, 0.94, 1.0];
    d.roughness = 0.86;
    d.metallic = 0.0;
    d.emissive = [0.048, 0.016, 0.008];
    d.uv_scale = 1.0;
    d.detail_strength = 0.0;
    d.height_scale = 0.0;
    d.double_sided = true;
    renderer.create_material(&d)
}

// ---------- small mesh builders for glow / trail / train / flame pieces ----------

fn add_box_mesh(mesh: &mut MeshData, center: Vec3, half: Vec3) {
    mesh.merge_xf(&prims::box_(half), &Mat4::from_translation(center));
}

fn build_flame_mesh() -> MeshData {
    // Organic teardrop flame blade (base at y = 0, tip at y = 1), slightly twisted.
    let profile = [
        (0.02f32, 0.00f32),
        (0.13, 0.05),
        (0.21, 0.18),
        (0.22, 0.33),
        (0.17, 0.50),
        (0.10, 0.68),
        (0.04, 0.84),
        (0.0, 1.0),
    ];
    let mut m = prims::lathe(&profile, 8, false, 50.0);
    for p in &mut m.positions {
        let y = p[1];
        let a = y * 2.6;
        let (s, c) = a.sin_cos();
        let x = p[0];
        let z = p[2];
        p[0] = x * c - z * s + 0.07 * (y * 5.3).sin() * y;
        p[2] = x * s + z * c + 0.05 * (y * 4.1 + 0.7).sin() * y;
    }
    m.fill_missing();
    m.recompute_tangents();
    m
}

/// Adds a slim curved LED blade hugging a sampled surface strip. `xs`/`z_surf` are stations across
/// the lamp in car-local metres; `outward` is +1 for rear (+Z) lamps and -1 for front (-Z) lamps.
#[allow(clippy::too_many_arguments)]
fn add_led_blade(mesh: &mut MeshData, xs: &[f32], z_surf: &[f32], y: f32, half_h: f32, thick: f32, outward: f32) {
    let col = [1.0, 1.0, 1.0, 1.0];
    let n_out = Vec3::new(0.0, 0.0, outward);
    let n_in = -n_out;
    let back = -outward * 0.008;
    for k in 0..xs.len().saturating_sub(1) {
        let (xa, xb) = (xs[k], xs[k + 1]);
        let (za, zb) = (z_surf[k], z_surf[k + 1]);
        let fa = za + outward * thick;
        let fb = zb + outward * thick;
        let ba = za + back;
        let bb = zb + back;
        let top = y + half_h;
        let bot = y - half_h;
        // Outer glowing face.
        add_oriented_quad(
            mesh,
            [
                Vec3::new(xa, top, fa),
                Vec3::new(xb, top, fb),
                Vec3::new(xb, bot, fb),
                Vec3::new(xa, bot, fa),
            ],
            n_out,
            [[xa, top], [xb, top], [xb, bot], [xa, bot]],
            col,
        );
        // Back/embed face keeps it solid from grazing inner angles.
        add_oriented_quad(
            mesh,
            [
                Vec3::new(xb, top, bb),
                Vec3::new(xa, top, ba),
                Vec3::new(xa, bot, ba),
                Vec3::new(xb, bot, bb),
            ],
            n_in,
            [[xb, top], [xa, top], [xa, bot], [xb, bot]],
            col,
        );
        // Top & bottom bevel walls.
        add_oriented_quad(
            mesh,
            [
                Vec3::new(xa, top, ba),
                Vec3::new(xb, top, bb),
                Vec3::new(xb, top, fb),
                Vec3::new(xa, top, fa),
            ],
            Vec3::Y,
            [[xa, ba], [xb, bb], [xb, fb], [xa, fa]],
            col,
        );
        add_oriented_quad(
            mesh,
            [
                Vec3::new(xa, bot, fa),
                Vec3::new(xb, bot, fb),
                Vec3::new(xb, bot, bb),
                Vec3::new(xa, bot, ba),
            ],
            Vec3::NEG_Y,
            [[xa, fa], [xb, fb], [xb, bb], [xa, ba]],
            col,
        );
    }
    let last = xs.len().saturating_sub(1);
    if last == 0 {
        return;
    }
    for (k, sign) in [(0usize, -1.0f32), (last, 1.0)] {
        let x = xs[k];
        let z = z_surf[k];
        let f = z + outward * thick;
        let b = z + back;
        let top = y + half_h;
        let bot = y - half_h;
        add_oriented_quad(
            mesh,
            [
                Vec3::new(x, top, b),
                Vec3::new(x, bot, b),
                Vec3::new(x, bot, f),
                Vec3::new(x, top, f),
            ],
            Vec3::new(sign, 0.0, 0.0),
            [[b, top], [b, bot], [f, bot], [f, top]],
            col,
        );
    }
}

fn build_car_lamp_meshes() -> (MeshData, MeshData, MeshData, MeshData) {
    // All in car-local space: nose faces -Z, bounds x ±1.29, y 0..1.32, z ±2.425.
    // The GLB nose is at z ~ -2.35 (center) .. -2.18 (fenders) and the rear deck sweeps back from
    // z ~ 2.28 (fenders) to 2.42 (center), so every lamp follows that curved skin instead of
    // floating out in front of / behind the body.
    let front_z = |x: f32| -> f32 { -2.350 + 0.170 * (x / 0.90).powi(2) };
    let head_side = |side: f32| -> (Vec<f32>, Vec<f32>) {
        let xs = [0.56f32, 0.64, 0.72, 0.80, 0.865]
            .iter()
            .map(|x| x * side)
            .collect::<Vec<_>>();
        let zs = xs.iter().map(|&x| front_z(x)).collect::<Vec<_>>();
        (xs, zs)
    };
    // Rear deck curve measured from the sculpted body: flat center, sweeping forward at the corners.
    let rear_table = [
        (-0.94f32, 2.21f32),
        (-0.88, 2.275),
        (-0.78, 2.345),
        (-0.62, 2.395),
        (-0.40, 2.418),
        (-0.20, 2.423),
        (0.0, 2.425),
        (0.20, 2.423),
        (0.40, 2.418),
        (0.62, 2.395),
        (0.78, 2.345),
        (0.88, 2.275),
        (0.94, 2.21),
    ];
    let rear_z = |x: f32| -> f32 {
        if x <= rear_table[0].0 {
            return rear_table[0].1;
        }
        for w in rear_table.windows(2) {
            if x <= w[1].0 {
                let t = (x - w[0].0) / (w[1].0 - w[0].0);
                return w[0].1 + (w[1].1 - w[0].1) * t;
            }
        }
        rear_table[rear_table.len() - 1].1
    };
    let rear_xs: Vec<f32> = (-6..=6).map(|i| i as f32 * 0.155).collect();
    let rear_zs: Vec<f32> = rear_xs.iter().map(|&x| rear_z(x)).collect();

    // 1) Flying AV front: sleek recessed ice-blue LED blades tucked inside the front fascia width.
    let mut head = MeshData::default();
    for side in [-1.0f32, 1.0] {
        let (xs, zs) = head_side(side);
        add_led_blade(&mut head, &xs, &zs, 0.505, 0.0125, 0.010, -1.0);
    }
    // 2) Flying AV rear: continuous slim curved crimson LED blade.
    let mut tail = MeshData::default();
    add_led_blade(&mut tail, &rear_xs, &rear_zs, 0.805, 0.014, 0.014, 1.0);
    // 3) Parked car front: the same flush curved blades, no protruding center stick.
    let mut parked_head = MeshData::default();
    for side in [-1.0f32, 1.0] {
        let (xs, zs) = head_side(side);
        add_led_blade(&mut parked_head, &xs, &zs, 0.505, 0.013, 0.010, -1.0);
    }
    // 4) Parked car rear: one continuous slim curved crimson blade flush with the rear deck.
    let mut parked_tail = MeshData::default();
    add_led_blade(&mut parked_tail, &rear_xs, &rear_zs, 0.805, 0.013, 0.014, 1.0);
    for m in [&mut head, &mut tail, &mut parked_head, &mut parked_tail] {
        m.fill_missing();
        m.recompute_tangents();
    }
    (head, tail, parked_head, parked_tail)
}

struct TrainMeshes {
    body: MeshData,
    bellows: MeshData,
    glass: MeshData,
    nose: MeshData,
    nose_glass: MeshData,
    tail_cone: MeshData,
    cyan: MeshData,
    interior_bar: MeshData,
    head: MeshData,
    tail: MeshData,
    spacing: f32,
}

/// Lofts a multi-station symmetrical octagonal/chamfered cross-section along Z (for aerodynamic nose/tail cones).
fn add_lofted_wedge(mesh: &mut MeshData, stations: &[(f32, f32, f32, f32, f32, f32)]) {
    // Each station: (z, half_w_bot, half_w_mid, half_w_top, y_bot, y_top)
    let ring = |s: (f32, f32, f32, f32, f32, f32)| -> [Vec3; 8] {
        let (z, wb, wm, wt, yb, yt) = s;
        let ym_lo = yb + (yt - yb) * 0.28;
        let ym_hi = yb + (yt - yb) * 0.78;
        [
            Vec3::new(-wb, yb, z),
            Vec3::new(wb, yb, z),
            Vec3::new(wm, ym_lo, z),
            Vec3::new(wm, ym_hi, z),
            Vec3::new(wt, yt, z),
            Vec3::new(-wt, yt, z),
            Vec3::new(-wm, ym_hi, z),
            Vec3::new(-wm, ym_lo, z),
        ]
    };
    for i in 0..stations.len().saturating_sub(1) {
        let r0 = ring(stations[i]);
        let r1 = ring(stations[i + 1]);
        for k in 0..8 {
            let kn = (k + 1) % 8;
            let a = r0[k];
            let b = r0[kn];
            let c = r1[kn];
            let d = r1[k];
            let n = (b - a).cross(d - a).normalize_or_zero();
            let n = if n == Vec3::ZERO { Vec3::Y } else { n };
            // Ensure outward normal points away from car centerline (0, 1.5, z).
            let mid = (a + b + c + d) * 0.25;
            let out = Vec3::new(mid.x, mid.y - 1.45, 0.0);
            let n = if n.dot(out) < 0.0 { -n } else { n };
            add_oriented_quad(
                mesh,
                [a, b, c, d],
                n,
                [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
                [1.0, 1.0, 1.0, 1.0],
            );
        }
    }
    // Cap front tip cleanly.
    if let Some(&last) = stations.last() {
        let r = ring(last);
        let c = Vec3::new(0.0, 0.5 * (last.4 + last.5), last.0);
        let cap_n = if stations.len() >= 2 && last.0 < stations[0].0 { Vec3::NEG_Z } else { Vec3::Z };
        for k in 0..8 {
            let kn = (k + 1) % 8;
            add_oriented_quad(
                mesh,
                [r[k], r[kn], c, c],
                cap_n,
                [[0.0, 0.0], [1.0, 0.0], [0.5, 0.5], [0.5, 0.5]],
                [1.0, 1.0, 1.0, 1.0],
            );
        }
    }
}

fn build_train_meshes() -> TrainMeshes {
    // Sleek sculpted 3-car articulated cyber-monorail: per-car local origin at car center, base y = 0,
    // nose facing -Z. `spacing` is the distance between car centers.
    let car_len = 9.4f32;
    let half_len = car_len * 0.5;
    let spacing = car_len + 0.85;
    let mut body = MeshData::default();
    let mut bellows = MeshData::default();
    let mut glass = MeshData::default();

    // ---- 1) Sculpted chamfered body shell with carved recessed passenger window troughs ----
    // Lower chamfered hull skirt (below window sill y = 0.62..1.52).
    let lower_hull = prims::bevel_box(Vec3::new(1.24, 0.46, half_len), 0.16, 2);
    body.merge_xf(&lower_hull, &Mat4::from_translation(Vec3::new(0.0, 1.08, 0.0)));
    // Core structural cabin interior wall (recessed inward to x = ±1.06 behind the dark tinted glass!).
    add_box_mesh(&mut body, Vec3::new(0.0, 1.98, 0.0), Vec3::new(1.06, 0.52, half_len - 0.12));
    // Upper chamfered roof cant-rail & crown (above window header y = 2.42..3.06).
    let upper_hull = prims::bevel_box(Vec3::new(1.22, 0.34, half_len), 0.18, 2);
    body.merge_xf(&upper_hull, &Mat4::from_translation(Vec3::new(0.0, 2.74, 0.0)));
    // Aerodynamic roof spine fairing + low-profile HVAC pods with louvers.
    let roof_spine = prims::bevel_box(Vec3::new(0.84, 0.14, half_len - 0.55), 0.10, 2);
    body.merge_xf(&roof_spine, &Mat4::from_translation(Vec3::new(0.0, 3.12, 0.0)));
    for sz in [-2.1f32, 0.0, 2.1] {
        let pod = prims::bevel_box(Vec3::new(0.58, 0.09, 0.78), 0.05, 1);
        body.merge_xf(&pod, &Mat4::from_translation(Vec3::new(0.0, 3.30, sz)));
    }
    // End bulkheads + vertical structural window pillars & double sliding door mullions along both flanks.
    for sx in [-1.20f32, 1.20] {
        for &sz in &[-half_len + 0.24, -2.55, -0.85, 0.85, 2.55, half_len - 0.24] {
            let pw = if sz.abs() > half_len - 0.5 { 0.26 } else { 0.11 };
            add_box_mesh(&mut body, Vec3::new(sx, 1.98, sz), Vec3::new(0.055, 0.48, pw));
        }
        // Horizontal lower window sill ledge & upper rain drip gutter.
        add_box_mesh(&mut body, Vec3::new(sx, 1.53, 0.0), Vec3::new(0.06, 0.04, half_len - 0.08));
        add_box_mesh(&mut body, Vec3::new(sx, 2.43, 0.0), Vec3::new(0.06, 0.04, half_len - 0.08));
    }

    // ---- 2) Undercarriage maglev bogie shrouds + dark rubber accordion inter-car bellows ----
    for &bz in &[-2.65f32, 2.65] {
        let bogie = prims::bevel_box(Vec3::new(1.06, 0.30, 1.38), 0.09, 1);
        bellows.merge_xf(&bogie, &Mat4::from_translation(Vec3::new(0.0, 0.34, bz)));
        // Lower maglev guideway wrap-around caliper skates.
        for sx in [-0.94f32, 0.94] {
            add_box_mesh(&mut bellows, Vec3::new(sx, 0.14, bz), Vec3::new(0.14, 0.16, 1.12));
        }
    }
    // Central underbelly equipment shroud.
    add_box_mesh(&mut bellows, Vec3::new(0.0, 0.42, 0.0), Vec3::new(0.88, 0.22, 1.15));
    // Multi-ribbed dark rubber accordion articulation bellows at car ends.
    for sz_sign in [-1.0f32, 1.0] {
        for rib in 0..4 {
            let rz = sz_sign * (half_len + 0.09 + rib as f32 * 0.11);
            let rw = if rib % 2 == 0 { 0.96 } else { 0.88 };
            let rh = if rib % 2 == 0 { 0.92 } else { 0.84 };
            add_box_mesh(&mut bellows, Vec3::new(0.0, 1.80, rz), Vec3::new(rw, rh, 0.042));
        }
    }

    // ---- 3) Deeply recessed dark tinted passenger window strips (LIT PBR reflective glass!) ----
    for sx in [-1.145f32, 1.145] {
        let n = Vec3::new(sx.signum(), 0.0, 0.0);
        let z0 = -half_len + 0.42;
        let z1 = half_len - 0.42;
        add_oriented_quad(
            &mut glass,
            [
                Vec3::new(sx, 1.55, z0),
                Vec3::new(sx, 1.55, z1),
                Vec3::new(sx, 2.41, z1),
                Vec3::new(sx, 2.41, z0),
            ],
            n,
            [[0.0, 0.0], [4.0, 0.0], [4.0, 1.0], [0.0, 1.0]],
            [1.0, 1.0, 1.0, 1.0],
        );
    }

    // ---- 4) Aerodynamic sculpted wedge cab nose (lead car) & mirrored rear tail fairing ----
    let mut nose = MeshData::default();
    let nose_stations = [
        (-half_len, 1.04, 1.24, 0.94, 0.56, 3.04),
        (-half_len - 0.95, 0.96, 1.14, 0.78, 0.50, 2.66),
        (-half_len - 1.90, 0.78, 0.94, 0.54, 0.46, 1.88),
        (-half_len - 2.65, 0.50, 0.62, 0.34, 0.52, 1.18),
    ];
    add_lofted_wedge(&mut nose, &nose_stations);
    // Lower cowcatcher aerodynamic splitter & side cheek air-intake cowls.
    let splitter = prims::bevel_box(Vec3::new(0.84, 0.14, 0.68), 0.06, 1);
    nose.merge_xf(&splitter, &Mat4::from_translation(Vec3::new(0.0, 0.42, -half_len - 1.85)));
    for sx in [-0.94f32, 0.94] {
        add_box_mesh(&mut nose, Vec3::new(sx, 1.02, -half_len - 0.95), Vec3::new(0.10, 0.24, 0.72));
    }

    // Dark recessed sloped aerodynamic cockpit visor glass on the wedge nose (LIT PBR reflective glass!).
    let mut nose_glass = MeshData::default();
    let vw_top = 0.76f32;
    let vw_bot = 0.88f32;
    let vz_top = -half_len - 0.55;
    let vz_bot = -half_len - 1.82;
    let vy_top = 2.68f32;
    let vy_bot = 1.66f32;
    let visor_n = Vec3::new(0.0, vz_top - vz_bot, -(vy_top - vy_bot)).normalize();
    add_oriented_quad(
        &mut nose_glass,
        [
            Vec3::new(-vw_bot, vy_bot, vz_bot),
            Vec3::new(vw_bot, vy_bot, vz_bot),
            Vec3::new(vw_top, vy_top, vz_top),
            Vec3::new(-vw_top, vy_top, vz_top),
        ],
        visor_n,
        [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        [1.0, 1.0, 1.0, 1.0],
    );
    // Wraparound cockpit side glass wedges.
    for sx in [-1.0f32, 1.0] {
        let sn = Vec3::new(sx * 0.92, 0.18, -0.34).normalize();
        add_oriented_quad(
            &mut nose_glass,
            [
                Vec3::new(sx * vw_bot, vy_bot, vz_bot),
                Vec3::new(sx * 1.12, 1.62, -half_len - 0.18),
                Vec3::new(sx * 1.04, 2.48, -half_len - 0.18),
                Vec3::new(sx * vw_top, vy_top, vz_top),
            ],
            sn,
            [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            [1.0, 1.0, 1.0, 1.0],
        );
    }

    // Mirrored aerodynamic rear tail fairing for the trailing car.
    let mut tail_cone = MeshData::default();
    let tail_stations = [
        (half_len, 1.04, 1.24, 0.94, 0.56, 3.04),
        (half_len + 0.85, 0.96, 1.12, 0.78, 0.52, 2.70),
        (half_len + 1.65, 0.78, 0.92, 0.56, 0.56, 2.02),
    ];
    add_lofted_wedge(&mut tail_cone, &tail_stations);

    // ---- 5) Crisp thin cyan accent pinstripe + subtle recessed warm-cyan interior ceiling light bar ----
    let mut cyan = MeshData::default();
    for sx in [-1.25f32, 1.25] {
        // Sleek razor-thin lower chamfer accent line (2.6 cm tall).
        add_box_mesh(&mut cyan, Vec3::new(sx, 0.88, 0.0), Vec3::new(0.016, 0.022, half_len - 0.35));
    }
    // Subtle recessed warm-cyan interior light strip nestled along the top of the dark tinted windows,
    // plus a thin cockpit HUD rim glow inside the sloped aerodynamic windshield visor.
    let mut interior_bar = MeshData::default();
    for sx in [-1.158f32, 1.158] {
        for &sz in &[-3.40f32, -1.70, 0.0, 1.70, 3.40] {
            add_box_mesh(&mut interior_bar, Vec3::new(sx, 2.28, sz), Vec3::new(0.012, 0.055, 0.66));
        }
    }
    // Thin subtle cockpit HUD brow line under the sloped nose visor glass (attached to head mesh).
    let mut head = MeshData::default();
    for sx in [-0.54f32, 0.54] {
        // Recessed twin angular cyber-LED headlight pods in the wedge nose cheeks.
        add_box_mesh(&mut head, Vec3::new(sx, 0.96, -half_len - 2.48), Vec3::new(0.18, 0.055, 0.09));
        add_box_mesh(&mut head, Vec3::new(sx * 1.22, 1.06, -half_len - 2.34), Vec3::new(0.08, 0.042, 0.11));
    }
    // Crisp thin cockpit visor accent trim + nose brow LED bar so the sloped windshield silhouette reads cleanly.
    add_box_mesh(&mut head, Vec3::new(0.0, 1.66, -half_len - 1.85), Vec3::new(0.74, 0.028, 0.035));
    add_box_mesh(&mut head, Vec3::new(0.0, 2.66, -half_len - 0.54), Vec3::new(0.68, 0.022, 0.03));

    // Sleek full-width red LED tail bar across the rear fairing.
    let mut tail = MeshData::default();
    add_box_mesh(&mut tail, Vec3::new(0.0, 1.56, half_len + 1.66), Vec3::new(0.76, 0.042, 0.035));
    for sx in [-0.74f32, 0.74] {
        add_box_mesh(&mut tail, Vec3::new(sx, 1.24, half_len + 1.64), Vec3::new(0.12, 0.045, 0.04));
    }

    for m in [
        &mut body,
        &mut bellows,
        &mut glass,
        &mut nose,
        &mut nose_glass,
        &mut tail_cone,
        &mut cyan,
        &mut interior_bar,
        &mut head,
        &mut tail,
    ] {
        m.fill_missing();
        m.recompute_tangents();
    }
    TrainMeshes {
        body,
        bellows,
        glass,
        nose,
        nose_glass,
        tail_cone,
        cyan,
        interior_bar,
        head,
        tail,
        spacing,
    }
}

/// Finds the viaduct(s) built by the grammar: (line_x, z_min, z_max) for every grounded highway pier row.
fn find_viaduct_lines(city: &SynthesizedCity) -> Vec<(f32, f32, f32)> {
    let mut out: Vec<(f32, f32, f32)> = Vec::new();
    for c in &city.colliders {
        // Pier colliders: 1.8 x 1.56 m footprint, centered on an avenue line.
        if (c.half_extents.x - 0.90).abs() < 0.05
            && (c.half_extents.z - 0.78).abs() < 0.05
            && c.yaw.abs() < 0.01
            && c.center.x.abs() < 70.0
            && c.center.x.abs() > 30.0
        {
            let lx = c.center.x;
            if let Some(e) = out.iter_mut().find(|(x, _, _)| (x - lx).abs() < 1.0) {
                e.1 = e.1.min(c.center.z);
                e.2 = e.2.max(c.center.z);
            } else {
                out.push((lx, c.center.z, c.center.z));
            }
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

/// Point is clear of static colliders (expanded by `collider_pad`) and other prop kit instances
/// (within `prop_radius`). Building hulls are only ~`collider_pad` wide of margin, so sidewalk props
/// that sit tight against facades pass with a small collider pad while still avoiding kit furniture.
fn spot_is_free(scene: &CityScene, p: Vec2, collider_pad: f32, prop_radius: f32, check_y: Option<f32>) -> bool {
    let y = check_y.unwrap_or_else(|| cyber_height_or_fantasy(scene.kind, p.x, p.y) + 1.3);
    if point_hits_collider(&scene.city.colliders, Vec3::new(p.x, y, p.y), collider_pad) {
        return false;
    }
    for inst in &scene.city.instances {
        let name = scene.city.kit_meshes[inst.kit_mesh].name.as_str();
        // Only prop kit parts (underscore names) — building parts contain spaces.
        if !name.contains('_') || name.starts_with("bridge_") {
            continue;
        }
        let pos = inst.transform.transform_point3(Vec3::ZERO);
        let dx = pos.x - p.x;
        let dz = pos.z - p.y;
        if dx * dx + dz * dz < prop_radius * prop_radius {
            return false;
        }
    }
    true
}

fn cyber_height_or_fantasy(kind: CityKind, x: f32, z: f32) -> f32 {
    match kind {
        CityKind::Cyber => cyber_height(x, z),
        CityKind::Fantasy => fantasy_height(x, z),
    }
}

// ================================================================================================
// City A hero dressing: parked AVs, flying sky-lane traffic, elevated monorail, ramen kiosks, steam
// ================================================================================================

// ================================================================================================
// W8-4B: Neon canyon dressing — dense perpendicular neon blades, backlit awnings, catenary
// power cables & glowing street conduits, vending terminals, LED bollards, megatower edge strips
// and high-altitude twin-beacon craft.
// ================================================================================================

fn build_neon_unit_frame() -> MeshData {
    let mut m = MeshData::default();
    let x = 0.095f32;
    // Top & bottom dark steel border rails.
    for yc in [-0.028f32, 1.028] {
        add_box_mesh(&mut m, Vec3::new(0.0, yc, 0.72), Vec3::new(x, 0.05, 0.55));
    }
    // Outer & inner vertical rails.
    for zc in [0.205f32, 1.235] {
        add_box_mesh(&mut m, Vec3::new(0.0, 0.5, zc), Vec3::new(x, 0.55, 0.045));
    }
    // Cantilever arm, diagonal brace and wall mounting plates.
    add_box_mesh(&mut m, Vec3::new(0.0, 0.88, 0.10), Vec3::new(0.045, 0.030, 0.11));
    add_box_mesh(&mut m, Vec3::new(0.0, 0.64, 0.10), Vec3::new(0.035, 0.030, 0.14));
    add_box_mesh(&mut m, Vec3::new(0.0, 0.88, 0.02), Vec3::new(0.15, 0.12, 0.025));
    add_box_mesh(&mut m, Vec3::new(0.0, 0.16, 0.02), Vec3::new(0.15, 0.10, 0.025));
    m.fill_missing();
    m.recompute_tangents();
    m
}

fn add_catenary_cable(mesh: &mut MeshData, mount_y: f32, sag: f32, z_off: f32, half_span: f32, segs: usize, thick: f32) {
    let mut prev = Vec3::new(-half_span, mount_y, z_off);
    for i in 1..=segs {
        let t = i as f32 / segs as f32;
        let x = -half_span + 2.0 * half_span * t;
        let y = mount_y - sag * 4.0 * t * (1.0 - t);
        let p = Vec3::new(x, y, z_off);
        mesh.merge_xf(&prims::strut_box(prev, p, thick), &Mat4::IDENTITY);
        prev = p;
    }
}

fn build_boulevard_cables() -> MeshData {
    // Sagging dark catenary power & telecom cables spanning the full boulevard between facades.
    let mut m = MeshData::default();
    add_catenary_cable(&mut m, 9.05, 1.35, -0.24, 9.55, 9, 0.055);
    add_catenary_cable(&mut m, 8.55, 1.85, 0.10, 9.55, 9, 0.050);
    add_catenary_cable(&mut m, 7.95, 1.15, -0.08, 9.55, 9, 0.048);
    add_catenary_cable(&mut m, 7.15, 1.55, 0.22, 9.55, 9, 0.045);
    add_catenary_cable(&mut m, 6.35, 0.85, -0.16, 9.55, 9, 0.042);
    // Hanging junction pods and drop brackets along the cables.
    for (x, y_m, sag) in [(-4.2f32, 8.55f32, 1.85f32), (0.0, 7.95, 1.15), (4.3, 7.15, 1.55)] {
        let t = (x + 9.55) / 19.1;
        let yy = y_m - sag * 4.0 * t * (1.0 - t);
        add_box_mesh(&mut m, Vec3::new(x, yy - 0.24, 0.0), Vec3::new(0.03, 0.24, 0.03));
        add_box_mesh(&mut m, Vec3::new(x, yy - 0.52, 0.0), Vec3::new(0.24, 0.07, 0.14));
    }
    m.fill_missing();
    m.recompute_tangents();
    m
}

fn build_cyber_terminal() -> (MeshData, MeshData) {
    // Street-level cyber vending terminal (local +Z is the front face).
    let mut body = MeshData::default();
    add_box_mesh(&mut body, Vec3::new(0.0, 0.09, 0.0), Vec3::new(0.44, 0.09, 0.35));
    add_box_mesh(&mut body, Vec3::new(0.0, 1.12, 0.0), Vec3::new(0.38, 0.94, 0.28));
    add_box_mesh(&mut body, Vec3::new(0.0, 2.13, 0.0), Vec3::new(0.45, 0.11, 0.34));
    add_box_mesh(&mut body, Vec3::new(0.0, 0.56, 0.29), Vec3::new(0.28, 0.11, 0.03));
    // Side ventilation ribs.
    for sx in [-0.39f32, 0.39] {
        for k in 0..2 {
            let y = 0.62 + k as f32 * 0.46;
            add_box_mesh(&mut body, Vec3::new(sx, y, -0.04), Vec3::new(0.025, 0.16, 0.20));
        }
    }
    let mut screen = MeshData::default();
    add_box_mesh(&mut screen, Vec3::new(0.0, 1.27, 0.292), Vec3::new(0.30, 0.50, 0.020));
    add_box_mesh(&mut screen, Vec3::new(0.0, 1.94, 0.292), Vec3::new(0.33, 0.085, 0.023));
    add_box_mesh(&mut screen, Vec3::new(0.355, 1.15, 0.292), Vec3::new(0.028, 0.70, 0.018));
    for m in [&mut body, &mut screen] {
        m.fill_missing();
        m.recompute_tangents();
    }
    (body, screen)
}

fn build_led_bollard() -> (MeshData, MeshData) {
    let mut body = MeshData::default();
    add_box_mesh(&mut body, Vec3::new(0.0, 0.055, 0.0), Vec3::new(0.16, 0.055, 0.16));
    body.merge_xf(&prims::cylinder(0.10, 0.86, 8, 0.0), &Mat4::from_translation(Vec3::new(0.0, 0.49, 0.0)));
    body.merge_xf(&prims::cone(0.105, 0.10, 8), &Mat4::from_translation(Vec3::new(0.0, 0.97, 0.0)));
    let mut ring = MeshData::default();
    for y in [0.56f32, 0.72] {
        ring.merge_xf(&prims::cylinder(0.113, 0.048, 8, 0.0), &Mat4::from_translation(Vec3::new(0.0, y, 0.0)));
    }
    for m in [&mut body, &mut ring] {
        m.fill_missing();
        m.recompute_tangents();
    }
    (body, ring)
}

fn push_custom_instance(
    scene: &mut CityScene,
    mesh: MeshId,
    mat: MaterialId,
    xf: Mat4,
    emissive: f32,
    unlit: bool,
    cast_shadow: bool,
) {
    let mut mi = MeshInstance::new(mesh, mat, xf);
    mi.tint = [1.0, 1.0, 1.0, 1.0];
    mi.emissive = emissive;
    mi.flags = if unlit {
        InstanceFlags::UNLIT
    } else if cast_shadow {
        InstanceFlags::CAST_SHADOW
    } else {
        InstanceFlags::NONE
    };
    scene.instances.push(mi);
}

fn add_cyber_canyon_dressing(renderer: &mut Renderer, scene: &mut CityScene) {
    let metal_mat = scene.palette_mats[12];
    let atlas_mat = scene.cyber_sign_mat.unwrap_or(scene.palette_mats[3]);
    let sign_cards = scene.sign_cards.clone();
    // 4x4 atlas cell accent colours (matches atlas_info.json emissive_tint, lifted for local light pools).
    let sign_cols: [[f32; 3]; 16] = [
        [0.05, 0.82, 1.00], // 0  NEXUS cyan
        [1.00, 0.58, 0.12], // 1  RAMEN 99 amber
        [0.18, 1.00, 0.60], // 2  CLINIC emerald
        [1.00, 0.12, 0.68], // 3  OPTICS magenta
        [0.05, 0.82, 1.00], // 4  TRANSIT cyan
        [1.00, 0.72, 0.22], // 5  CYBERWARE yellow
        [1.00, 0.58, 0.12], // 6  NIGHT MARKET amber
        [1.00, 0.12, 0.68], // 7  SYNTH magenta
        [1.00, 0.72, 0.22], // 8  HOTEL yellow
        [1.00, 0.28, 0.16], // 9  KOWLOON coral
        [0.25, 0.92, 0.44], // 10 PHARMACY emerald
        [1.00, 0.58, 0.12], // 11 REPAIR amber
        [0.16, 0.55, 1.00], // 12 ORBITAL blue
        [0.05, 0.82, 1.00], // 13 DATA//NET cyan
        [1.00, 0.14, 0.18], // 14 BAR crimson
        [1.00, 0.14, 0.18], // 15 OPEN coral
    ];
    let t_ref = 30.0f32;
    let loop_len = 524.0f32;
    let card_tris = 4usize;

    // ===================== 1) Dense jutting perpendicular neon blade signs (atlas cards) =====================
    let frame_m = build_neon_unit_frame();
    let frame_tris = frame_m.triangle_count();
    let frame_id = renderer.upload_mesh(&frame_m);
    let mut back_m = prims::box_(Vec3::new(0.018, 0.5, 0.5));
    back_m.fill_missing();
    back_m.recompute_tangents();
    let back_tris = back_m.triangle_count();
    let back_id = renderer.upload_mesh(&back_m);
    let sides = [(38.25f32, std::f32::consts::FRAC_PI_2), (57.75f32, -std::f32::consts::FRAC_PI_2)];
    let mut sign_count = 0usize;
    for (si, &(wall_x, yaw)) in sides.iter().enumerate() {
        let inward = if wall_x < 48.0 { 1.0f32 } else { -1.0f32 };
        let mut z = 47.0f32 + si as f32 * 3.7;
        let mut k = si as u32;
        while z < 186.0 {
            let h1 = hash01(k * 7 + 3, 0x51A1);
            let h2 = hash01(k * 11 + 5, 0x51A2);
            let h3 = hash01(k * 13 + 9, 0x51A3);
            let horiz = h3 < 0.26;
            let (w, h, y_local) = if horiz {
                let w = 1.85 + 0.85 * h1;
                let h = 0.72 + 0.34 * h2;
                let y = 4.1 + (10.2 - h - 4.1) * (h3 / 0.26).clamp(0.0, 1.0);
                (w, h, y)
            } else {
                let w = 0.86 + 0.32 * h1;
                let h = 2.25 + 1.55 * h2;
                let y_min = 3.62f32;
                let y_max = (15.75 - h).max(y_min);
                let y = if k % 3 == 0 {
                    (3.7 + 1.3 * h1).min(y_max)
                } else {
                    y_min + (y_max - y_min) * (0.25 + 0.75 * h3)
                };
                (w, h, y)
            };
            let base_y = cyber_height(wall_x, z) + 0.24;
            let frame_xf = Mat4::from_translation(Vec3::new(wall_x, base_y + y_local, z))
                * Mat4::from_rotation_y(yaw);
            let xf_scaled = frame_xf * Mat4::from_scale(Vec3::new(1.0, h, w));
            push_custom_instance(scene, frame_id, metal_mat, xf_scaled, 0.0, false, true);
            // Thin dark steel backing plate behind the atlas cards so gaps never show sky.
            let back_xf = frame_xf
                * Mat4::from_translation(Vec3::new(0.0, 0.5, 0.72))
                * Mat4::from_scale(Vec3::new(1.0, 0.96, 0.94));
            push_custom_instance(scene, back_id, metal_mat, back_xf, 0.0, false, false);
            scene.triangle_count += frame_tris + back_tris;
            let (n_cols, n_rows) = if horiz {
                (((0.94 * w) / (0.95 * h)).round().clamp(1.0, 3.0) as usize, 1usize)
            } else {
                (1usize, ((0.95 * h) / (0.94 * w)).round().clamp(1.0, 4.0) as usize)
            };
            let cell_w = 0.94 * w / n_cols as f32;
            let cell_h = 0.95 * h / n_rows as f32;
            let sign_size = cell_w.min(cell_h) * 0.92;
            let mut first_slot = 0usize;
            for r in 0..n_rows {
                for c in 0..n_cols {
                    let slot = ((k as usize) * 5 + si * 7 + r * 3 + c * 2 + ((h1 * 9.0) as usize)) % 16;
                    if r == 0 && c == 0 {
                        first_slot = slot;
                    }
                    if let Some(&card_id) = sign_cards.get(slot) {
                        let cy_norm = 0.025 + (r as f32 + 0.5) / n_rows as f32 * 0.95;
                        let cz_norm = 0.25 + (c as f32 + 0.5) / n_cols as f32 * 0.94;
                        let card_xf = frame_xf
                            * Mat4::from_translation(Vec3::new(0.0, cy_norm, cz_norm))
                            * Mat4::from_scale(Vec3::new(1.0, sign_size / h, sign_size / w));
                        let boost = 1.80 + 0.50 * hash01(k * 17 + (r * 3 + c) as u32, 0x51B7);
                        push_custom_instance(scene, card_id, atlas_mat, card_xf, boost, true, false);
                        scene.triangle_count += card_tris;
                    }
                }
            }
            let li = scene.lights.len();
            let lp = frame_xf.transform_point3(Vec3::new(inward * 0.18, 0.5, 0.72 * w));
            let col = sign_cols[first_slot];
            let inten = 0.12 + 0.05 * h1;
            let radius = 7.5 + 1.5 * h2;
            scene.lights.push(Light::point(lp, col, inten, radius));
            if k % 5 == 2 {
                scene.flickers.push(Flicker {
                    light: li,
                    base: inten,
                    depth: 0.10,
                    speed: 1.5 + (k % 3) as f32 * 0.55,
                    phase: h2 * 6.283,
                });
            }
            sign_count += 1;
            z += 8.0 + 6.0 * h2;
            k += 1;
        }
    }
    eprintln!("[cyber] neon canyon atlas blades: {} (frame tris {} + card tris per panel)", sign_count, frame_tris);

    // ===================== 1b) Building-facade mounted square atlas signs =====================
    let facade_z = [54.0f32, 62.0, 70.0, 78.0, 86.0, 95.0, 108.0, 118.0, 127.0, 136.0, 147.0, 158.0, 169.0, 181.0];
    let mut facade_count = 0usize;
    for (i, &z) in facade_z.iter().enumerate() {
        let (wall_x, inward) = if i % 2 == 0 { (38.25f32, 1.0f32) } else { (57.75f32, -1.0f32) };
        let gy = cyber_height(wall_x, z) + 0.24;
        let hgt = 6.0 + 2.15 * ((i * 7) % 5) as f32;
        let s = 2.2 + 0.6 * ((i * 3) % 4) as f32;
        let slot = (i * 5 + 2) % 16;
        if let Some(&card_id) = sign_cards.get(slot) {
            let center = Vec3::new(wall_x + inward * 0.34, gy + hgt, z);
            let card_xf = Mat4::from_translation(center) * Mat4::from_scale(Vec3::new(1.0, s, s));
            let boost = 1.9 + 0.4 * hash01(i as u32, 0x51C3);
            push_custom_instance(scene, card_id, atlas_mat, card_xf, boost, true, false);
            scene.triangle_count += card_tris;
            let back_xf = Mat4::from_translation(Vec3::new(wall_x + inward * 0.29, gy + hgt, z))
                * Mat4::from_scale(Vec3::new(1.0, s * 1.08, s * 1.08));
            push_custom_instance(scene, back_id, metal_mat, back_xf, 0.0, false, false);
            scene.triangle_count += back_tris;
            if i % 2 == 0 {
                let col = sign_cols[slot];
                scene.lights.push(Light::point(
                    Vec3::new(wall_x + inward * 1.45, gy + hgt, z),
                    col,
                    0.10,
                    8.0,
                ));
            }
            facade_count += 1;
        }
    }
    eprintln!("[cyber] facade atlas signs: {}", facade_count);

    // ===================== 1c) Viaduct pier atlas signs =====================
    let mut piers: Vec<Vec3> = scene
        .city
        .colliders
        .iter()
        .filter(|c| {
            (c.half_extents.x - 0.90).abs() < 0.05
                && (c.half_extents.z - 0.78).abs() < 0.05
                && c.yaw.abs() < 0.01
                && c.center.x > 30.0
                && c.center.x < 66.0
                && c.center.z > 44.0
                && c.center.z < 190.0
        })
        .map(|c| c.center)
        .collect();
    piers.sort_by(|a, b| a.z.total_cmp(&b.z));
    let pier_slots = [4usize, 9, 0, 11, 2, 7];
    let mut pier_signs = 0usize;
    for (i, p) in piers.iter().take(6).enumerate() {
        let z = p.z;
        let x = p.x;
        let gy = cyber_height(x, z);
        let s = 1.36f32;
        let slot = pier_slots[i % pier_slots.len()];
        if let Some(&card_id) = sign_cards.get(slot) {
            let card_xf = Mat4::from_translation(Vec3::new(x, gy + 4.55, z + 0.84))
                * Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2)
                * Mat4::from_scale(Vec3::new(1.0, s, s));
            push_custom_instance(scene, card_id, atlas_mat, card_xf, 2.0, true, false);
            scene.triangle_count += card_tris;
            pier_signs += 1;
        }
    }
    eprintln!("[cyber] viaduct pier atlas signs: {}", pier_signs);

    // ===================== 2) Backlit shopfront awning neon strips + warm pools =====================
    let strip_box = prims::box_(Vec3::new(0.055, 0.032, 0.5));
    let strip_tris = strip_box.triangle_count();
    let strip_id = {
        let mut m = strip_box.clone();
        m.fill_missing();
        m.recompute_tangents();
        renderer.upload_mesh(&m)
    };
    let mat_strip_mag = cyber_unlit_material(renderer, [2.05, 0.13, 1.15]);
    let mat_strip_amber = cyber_unlit_material(renderer, [2.45, 0.96, 0.20]);
    for (si, &strip_x) in [39.05f32, 56.95f32].iter().enumerate() {
        let mut z = 46.0f32 + si as f32 * 3.1;
        let mut k = si as u32;
        while z < 186.0 {
            let h = hash01(k * 5 + 1, 0xA001);
            let len = 4.0 + 1.4 * h;
            let y = cyber_height(strip_x, z) + 0.24 + 3.52;
            // Keep Z-length parallel to the boulevard facade (yaw = 0) so backlit awning bars sit
            // snugly under the storefront canopies instead of poking perpendicular into the street.
            let xf = Mat4::from_translation(Vec3::new(strip_x, y, z)) * Mat4::from_scale(Vec3::new(1.0, 1.0, len));
            let amber = k % 2 == 0;
            let mat = if amber { mat_strip_amber } else { mat_strip_mag };
            push_custom_instance(scene, strip_id, mat, xf, 1.0, true, false);
            scene.triangle_count += strip_tris;
            {
                let col = if amber { [1.0, 0.68, 0.34] } else { [0.95, 0.36, 0.52] };
                let inward = if si == 0 { 1.15 } else { -1.15 };
                let lp = Vec3::new(strip_x + inward, y - 0.55, z + len * 0.5);
                scene.lights.push(Light::point(lp, col, 0.15 + 0.05 * h, 8.5));
            }
            z += 7.8;
            k += 1;
        }
    }

    // ===================== 3) Catenary power cables across the boulevard =====================
    let cable_m = build_boulevard_cables();
    let cable_tris = cable_m.triangle_count();
    let cable_id = renderer.upload_mesh(&cable_m);
    for (bi, &bx) in [48.0f32, -48.0f32].iter().enumerate() {
        let step = if bi == 0 { 17.5f32 } else { 23.0f32 };
        let z_start = if bi == 0 { 50.0f32 } else { 58.0f32 };
        let z_end = if bi == 0 { 184.0f32 } else { 168.0f32 };
        let mut z = z_start;
        let mut k = bi as u32;
        while z <= z_end {
            let zz = z + ((k as f32) * 2.3).sin() * 1.4;
            let base_y = cyber_height(bx, zz);
            let xf = Mat4::from_translation(Vec3::new(bx, base_y, zz));
            push_custom_instance(scene, cable_id, metal_mat, xf, 0.0, false, false);
            let cyan = (k + bi as u32) % 2 == 0;
            let col = if cyan { [0.08, 0.72, 1.0] } else { [1.0, 0.54, 0.16] };
            scene.lights.push(Light::point(Vec3::new(bx, base_y + 6.35, zz), col, 0.16, 9.5));
            scene.triangle_count += cable_tris;
            z += step;
            k += 1;
        }
    }

    // ===================== 4) Street-level cyber vending terminals =====================
    let (term_body, term_screen) = build_cyber_terminal();
    let term_body_tris = term_body.triangle_count();
    let term_screen_tris = term_screen.triangle_count();
    let term_body_id = renderer.upload_mesh(&term_body);
    let term_screen_id = renderer.upload_mesh(&term_screen);
    let mat_term_cyan = cyber_unlit_material(renderer, [0.16, 1.40, 1.85]);
    let mat_term_mag = cyber_unlit_material(renderer, [1.72, 0.16, 1.12]);
    let mat_term_amber = cyber_unlit_material(renderer, [1.9, 0.86, 0.18]);
    let mut term_count = 0usize;
    let term_sides = [(38.75f32, std::f32::consts::FRAC_PI_2), (57.25f32, -std::f32::consts::FRAC_PI_2)];
    for (si, &(x, yaw)) in term_sides.iter().enumerate() {
        let mut z = 58.0f32 + si as f32 * 6.5;
        let mut k = si as u32;
        while z < 182.0 {
            if hash01(k * 3 + 1, 0x7E11) < 0.72 {
                let y = cyber_height(x, z) + 0.24;
                let xf = Mat4::from_translation(Vec3::new(x, y, z)) * Mat4::from_rotation_y(yaw);
                push_custom_instance(scene, term_body_id, metal_mat, xf, 0.0, false, true);
                let (mat, col) = match k % 3 {
                    0 => (mat_term_cyan, [0.10, 0.72, 1.0]),
                    1 => (mat_term_mag, [1.0, 0.12, 0.66]),
                    _ => (mat_term_amber, [1.0, 0.56, 0.18]),
                };
                push_custom_instance(scene, term_screen_id, mat, xf, 1.0, true, false);
                scene.triangle_count += term_body_tris + term_screen_tris;
                let inward = if si == 0 { 0.85 } else { -0.85 };
                scene.lights.push(Light::point(Vec3::new(x + inward, y + 1.35, z), col, 0.14, 6.5));
                term_count += 1;
            }
            z += 15.5 + 5.0 * hash01(k * 9 + 7, 0x7E22);
            k += 1;
        }
    }
    eprintln!("[cyber] street vending terminals: {}", term_count);

    // ===================== 5) Amber / cyan LED-ring bollards along both curbs =====================
    let (boll_body, boll_ring) = build_led_bollard();
    let boll_body_tris = boll_body.triangle_count();
    let boll_ring_tris = boll_ring.triangle_count();
    let boll_body_id = renderer.upload_mesh(&boll_body);
    let boll_ring_id = renderer.upload_mesh(&boll_ring);
    let mat_led_amber = cyber_unlit_material(renderer, [2.45, 0.86, 0.12]);
    let mat_led_cyan = cyber_unlit_material(renderer, [0.10, 1.55, 2.10]);
    let mut boll_count = 0usize;
    for &x in &[40.75f32, 55.25f32] {
        let mut z = 46.5f32;
        let mut k = 0u32;
        while z < 186.0 {
            let y = cyber_height(x, z) + 0.24;
            let xf = Mat4::from_translation(Vec3::new(x, y, z));
            push_custom_instance(scene, boll_body_id, metal_mat, xf, 0.0, false, true);
            let mat = if k % 2 == 0 { mat_led_amber } else { mat_led_cyan };
            push_custom_instance(scene, boll_ring_id, mat, xf, 1.0, true, false);
            scene.triangle_count += boll_body_tris + boll_ring_tris;
            boll_count += 1;
            z += 9.5;
            k += 1;
        }
    }
    eprintln!("[cyber] LED-ring bollards: {}", boll_count);

    // ===================== 6) Megatower upper-corner neon edge light strips =====================
    let strip_mesh = {
        let mut m = MeshData::default();
        m.merge_xf(&prims::box_(Vec3::new(0.085, 0.5, 0.085)), &Mat4::IDENTITY);
        m.fill_missing();
        m.recompute_tangents();
        m
    };
    let strip2_tris = strip_mesh.triangle_count();
    let strip2_id = renderer.upload_mesh(&strip_mesh);
    let mat_edge_cyan = cyber_unlit_material(renderer, [0.10, 1.55, 2.20]);
    let mat_edge_mag = cyber_unlit_material(renderer, [2.15, 0.20, 1.40]);
    let mut tall: Vec<(f32, [f32; 2], f32, [[f32; 3]; 4])> = scene
        .city
        .buildings
        .iter()
        .filter(|b| b.height_m > 48.0)
        .map(|b| (b.height_m, b.center, b.base_y, b.footprint_corners_world))
        .collect();
    tall.sort_by(|a, b| b.0.total_cmp(&a.0));
    tall.truncate(18);
    let mut edge_strips = 0usize;
    for (i, (h, center, base_y, corners)) in tall.iter().enumerate() {
        let mat = if i % 2 == 0 { mat_edge_cyan } else { mat_edge_mag };
        let y_bottom = base_y + h * 0.18;
        let y_top = base_y + h * 0.50;
        let hh = (y_top - y_bottom).max(2.0);
        for ci in [0usize, 2] {
            let cpt = corners[ci];
            let dx = cpt[0] - center[0];
            let dz = cpt[2] - center[1];
            let len = (dx * dx + dz * dz).sqrt().max(1e-3);
            let ox = cpt[0] + dx / len * 0.14;
            let oz = cpt[2] + dz / len * 0.14;
            let xf = Mat4::from_translation(Vec3::new(ox, (y_bottom + y_top) * 0.5, oz))
                * Mat4::from_scale(Vec3::new(1.0, hh, 1.0));
            push_custom_instance(scene, strip2_id, mat, xf, 1.0, true, false);
            scene.triangle_count += strip2_tris;
            edge_strips += 1;
        }
    }
    eprintln!("[cyber] megatower edge light strips: {}", edge_strips);

    // ===================== 7) High-altitude twin red/cyan beacon craft =====================
    let mat_beacon_cyan = cyber_unlit_material(renderer, [0.16, 1.90, 2.60]);
    let mat_beacon_red = cyber_unlit_material(renderer, [3.00, 0.22, 0.12]);
    let sphere = prims::uv_sphere(0.36, 6, 4);
    let bmesh_cyan = {
        let mut m = MeshData::default();
        m.merge_xf(&sphere, &Mat4::from_translation(Vec3::new(-0.55, 0.0, 0.0)));
        m.fill_missing();
        m.recompute_tangents();
        m
    };
    let bmesh_red = {
        let mut m = MeshData::default();
        m.merge_xf(&sphere, &Mat4::from_translation(Vec3::new(0.55, 0.0, 0.0)));
        m.fill_missing();
        m.recompute_tangents();
        m
    };
    let beacon_tris = bmesh_cyan.triangle_count();
    let beacon_cyan_id = renderer.upload_mesh(&bmesh_cyan);
    let beacon_red_id = renderer.upload_mesh(&bmesh_red);
    let beacons: Vec<(u8, f32, f32, f32, f32, Vec<f32>)> = vec![
        (0, 44.5, 68.0, 1.0, 30.0, vec![130.0, 90.0, 50.0]),
        (0, 51.5, 74.0, -1.0, 26.0, vec![146.0, 78.0]),
        (0, -44.5, 82.0, -1.0, 24.0, vec![136.0, 62.0]),
        (0, -51.5, 76.0, 1.0, 28.0, vec![124.0, 44.0]),
        (1, 44.5, 72.0, 1.0, 27.0, vec![110.0, 30.0]),
        (1, -51.5, 86.0, -1.0, 25.0, vec![120.0, -20.0]),
        (1, 104.0, 78.0, 1.0, 29.0, vec![60.0]),
        (1, -104.0, 70.0, -1.0, 26.0, vec![40.0]),
    ];
    let mut beacon_crafts = 0usize;
    for (axis, lane, alt, dir, speed, coords) in beacons {
        let yaw = if axis == 0 {
            if dir < 0.0 {
                0.0
            } else {
                std::f32::consts::PI
            }
        } else if dir > 0.0 {
            -std::f32::consts::FRAC_PI_2
        } else {
            std::f32::consts::FRAC_PI_2
        };
        let p0 = if dir > 0.0 { -262.0 } else { 262.0 };
        for c_at in coords {
            let offset = lane_offset(p0, dir, c_at, speed, t_ref, loop_len);
            let base_t = cyber_av_transform(axis, lane, alt, c_at, 0.0, yaw);
            let ic = scene.instances.len();
            push_custom_instance(scene, beacon_cyan_id, mat_beacon_cyan, base_t, 1.0, true, false);
            let ir = scene.instances.len();
            push_custom_instance(scene, beacon_red_id, mat_beacon_red, base_t, 1.0, true, false);
            let kind = MoverKind::Av {
                axis,
                lane,
                alt,
                p0,
                dir,
                speed,
                loop_len,
                offset,
                bob_phase: beacon_crafts as f32 * 1.7,
                bob_amp: 0.35,
            };
            scene.movers.push(Mover { inst: ic, kind });
            scene.movers.push(Mover { inst: ir, kind });
            scene.triangle_count += beacon_tris * 2;
            beacon_crafts += 1;
        }
    }
    eprintln!("[cyber] high-altitude twin-beacon craft: {}", beacon_crafts);
}

fn add_cyber_hero_props(renderer: &mut Renderer, scene: &mut CityScene) {
    let t0 = Instant::now();
    let mut loaded: Vec<String> = Vec::new();
    let car = match load_hero_prop(renderer, HERO_PROP_CAR, "cyber_spinner_car", 0.82, 0.06, &[0.42, 0.16, 0.055]) {
        Ok(p) => {
            loaded.push("cyber_spinner_car.glb".into());
            Some(p)
        }
        Err(e) => {
            eprintln!("[cyber] hero prop warning: {e}");
            None
        }
    };
    let kiosk = match load_hero_prop(renderer, HERO_PROP_KIOSK, "cyber_ramen_kiosk", 0.92, 0.02, &[0.40, 0.15, 0.05]) {
        Ok(p) => {
            loaded.push("cyber_ramen_kiosk.glb".into());
            Some(p)
        }
        Err(e) => {
            eprintln!("[cyber] hero prop warning: {e}");
            None
        }
    };
    scene.hero_props_loaded = loaded;

    // ---- Unlit HDR emissive materials for lamps, trails, windows, kiosk signs ----
    let mat_head_av = cyber_unlit_material(renderer, [0.62, 1.20, 1.68]);
    let mat_tail_av = cyber_unlit_material(renderer, [0.72, 0.034, 0.018]);
    let mat_head_parked = cyber_unlit_material(renderer, [0.34, 0.80, 1.18]);
    let mat_tail_parked = cyber_unlit_material(renderer, [0.17, 0.005, 0.010]);
    let mat_ramen_amber = cyber_unlit_material(renderer, [2.5, 0.95, 0.19]);
    let mat_ramen_magenta = cyber_unlit_material(renderer, [1.9, 0.22, 1.0]);
    let mat_kiosk_lantern = cyber_unlit_material(renderer, [2.2, 0.72, 0.16]);
    let mat_train_cyan = cyber_unlit_material(renderer, [0.16, 1.05, 1.40]);
    let mat_train_warm = cyber_unlit_material(renderer, [0.34, 0.58, 0.68]);
    let mat_train_head = cyber_unlit_material(renderer, [1.85, 2.35, 2.85]);
    let mat_train_red = cyber_unlit_material(renderer, [2.4, 0.22, 0.075]);

    let mut fx = CyberFx {
        steam: Vec::new(),
        grates: 0,
        kiosks: 0,
        parked: 0,
        flying: 0,
        trains: 0,
    };

    // ================= 1) Parked curb-side AVs on the arterial boulevards =================
    let mut parked_spots: Vec<(f32, f32, f32)> = Vec::new(); // (x, z, yaw)
    // Main boulevard (x = +48, 14 m carriageway): both curbs.
    for z in [152.0f32, 138.0, 122.0, 92.0, 68.0, 60.0] {
        parked_spots.push((42.55, z, 0.0)); // west curb, nose toward -Z
    }
    for z in [146.0f32, 130.0, 114.0, 96.0, 72.0, 57.0] {
        parked_spots.push((53.45, z, std::f32::consts::PI)); // east curb, nose toward +Z
    }
    // West boulevard (x = -48): a few for aerial / walkthrough density.
    for (i, z) in [126.0f32, 100.0, 86.0, 68.0, 134.0].iter().enumerate() {
        let (x, yaw) = if i % 2 == 0 { (-42.55, 0.0) } else { (-53.45, std::f32::consts::PI) };
        parked_spots.push((x, *z, yaw));
    }
    if let Some(car) = &car {
        let (_, _, ph_m, pt_m) = build_car_lamp_meshes();
        let ph_id = {
            let mut m = ph_m.clone();
            m.fill_missing();
            m.recompute_tangents();
            renderer.upload_mesh(&m)
        };
        let pt_id = {
            let mut m = pt_m.clone();
            m.fill_missing();
            m.recompute_tangents();
            renderer.upload_mesh(&m)
        };
        for (x, z, yaw) in &parked_spots {
            let y = cyber_height(*x, *z) + 0.055;
            let base = Mat4::from_translation(Vec3::new(*x, y, *z)) * Mat4::from_rotation_y(*yaw);
            let tint = if (*z as i32) % 3 == 0 {
                [0.95, 0.97, 1.05, 1.0]
            } else if (*z as i32) % 3 == 1 {
                [1.06, 0.98, 0.94, 1.0]
            } else {
                [0.92, 0.94, 1.0, 1.0]
            };
            let _ = push_prop(renderer, scene, car, base, tint, 1.0);
            for (id, mat) in [(ph_id, mat_head_parked), (pt_id, mat_tail_parked)] {
                let mut mi = MeshInstance::new(id, mat, base);
                mi.emissive = 1.0;
                mi.flags = InstanceFlags::UNLIT;
                scene.instances.push(mi);
            }
            fx.parked += 1;
        }
        // Wet-asphalt light pools under a few prominent parked cars in the boulevard canyon.
        for (x, z, col, inten) in [
            (42.3, 138.0, [0.20, 0.80, 1.0], 0.30),
            (53.2, 130.0, [1.0, 0.22, 0.10], 0.24),
            (42.3, 122.0, [0.20, 0.80, 1.0], 0.28),
            (53.2, 114.0, [1.0, 0.22, 0.10], 0.22),
        ] {
            let p = Vec3::new(x, cyber_height(x, z) + 0.95, z);
            scene.lights.push(Light::point(p, col, inten, 9.0));
        }
        scene.triangle_count += (ph_m.triangle_count() + pt_m.triangle_count()) * parked_spots.len();
    }

    // ================= 2) Animated flying sky-lane AV traffic =================
    // Multi-altitude opposing lanes along both central avenues + cross-town skyline lanes.
    let t_ref = 30.0f32; // reference time used to place hero stills/video openings
    let mut lane_plan: Vec<(u8, f32, f32, f32, f32, f32, Vec<f32>)> = Vec::new();
    // (axis, lane, alt, dir, speed, p0, coords at t_ref)
    // axis 0: along Z at x = lane; p0 = start coord; dir = +1 from z=-262..+262, -1 from z=+262..-262.
    for &line_x in &[48.0f32, -48.0f32] {
        lane_plan.push((0, line_x - 1.35, 22.0, -1.0, 22.0, 262.0, vec![128.0, 76.0, 24.0]));
        lane_plan.push((0, line_x + 1.35, 22.0, 1.0, 19.0, -262.0, vec![132.0, 84.0, 36.0]));
        lane_plan.push((0, line_x - 1.75, 36.0, 1.0, 26.0, -262.0, vec![112.0, 44.0]));
        lane_plan.push((0, line_x + 1.75, 36.0, -1.0, 28.0, 262.0, vec![136.0, 58.0]));
        lane_plan.push((0, line_x - 2.75, 52.0, -1.0, 31.0, 262.0, vec![96.0, 20.0]));
        lane_plan.push((0, line_x + 2.75, 52.0, 1.0, 33.0, -262.0, vec![104.0, 30.0]));
    }
    // Cross-town lanes along X (axis 1) over the arterial/secondary corridors.
    for (lane_z, alt, dir, speed, coords) in [
        (48.0f32, 40.0f32, 1.0f32, 24.0f32, vec![-150.0f32, -20.0, 110.0]),
        (48.0, 54.0, -1.0, 29.0, vec![160.0, 30.0]),
        (-48.0, 46.0, -1.0, 26.0, vec![140.0, 20.0]),
        (-48.0, 60.0, 1.0, 31.0, vec![-120.0, 60.0]),
        (104.0, 34.0, 1.0, 23.0, vec![-110.0, 70.0]),
        (104.0, 50.0, -1.0, 27.0, vec![130.0, -30.0]),
        (-104.0, 38.0, -1.0, 25.0, vec![120.0, 10.0]),
        (-104.0, 54.0, 1.0, 30.0, vec![-140.0, 40.0]),
        (160.0, 44.0, 1.0, 28.0, vec![-100.0, 80.0]),
        (-160.0, 36.0, -1.0, 24.0, vec![110.0, 20.0]),
    ] {
        for &cx in coords.iter() {
            // Lateral lane offset so opposing streams pass each other side-by-side.
            let lat = if dir > 0.0 { 1.35 } else { -1.35 };
            lane_plan.push((1, lane_z + lat, alt, dir, speed, if dir > 0.0 { -262.0 } else { 262.0 }, vec![cx]));
        }
    }
    let loop_len = 524.0f32;
    if let Some(car) = &car {
        let (head_m, tail_m, _, _) = build_car_lamp_meshes();
        let head_id = {
            let mut m = head_m.clone();
            m.fill_missing();
            m.recompute_tangents();
            renderer.upload_mesh(&m)
        };
        let tail_id = {
            let mut m = tail_m.clone();
            m.fill_missing();
            m.recompute_tangents();
            renderer.upload_mesh(&m)
        };
        let head_tris = head_m.triangle_count();
        let tail_tris = tail_m.triangle_count();
        let mut av_idx = 0usize;
        for (axis, lane, alt, dir, speed, p0, coords) in lane_plan {
            let yaw = if axis == 0 {
                if dir < 0.0 { 0.0 } else { std::f32::consts::PI }
            } else if dir > 0.0 {
                -std::f32::consts::FRAC_PI_2
            } else {
                std::f32::consts::FRAC_PI_2
            };
            for c_at in coords {
                let offset = lane_offset(p0, dir, c_at, speed, t_ref, loop_len);
                let bob_phase = av_idx as f32 * 1.37;
                let base_t = cyber_av_transform(axis, lane, alt, c_at, 0.0, yaw);
                let tint = if av_idx % 4 == 0 {
                    [1.08, 0.94, 0.92, 1.0]
                } else if av_idx % 4 == 1 {
                    [0.92, 0.98, 1.1, 1.0]
                } else {
                    [1.0, 0.98, 0.95, 1.0]
                };
                let car_inst = push_prop(renderer, scene, car, base_t, tint, 1.0);
                let mut hmi = MeshInstance::new(head_id, mat_head_av, base_t);
                hmi.flags = InstanceFlags::UNLIT;
                let head_inst = scene.instances.len();
                scene.instances.push(hmi);
                let mut tmi = MeshInstance::new(tail_id, mat_tail_av, base_t);
                tmi.flags = InstanceFlags::UNLIT;
                let tail_inst = scene.instances.len();
                scene.instances.push(tmi);
                let kind = MoverKind::Av { axis, lane, alt, p0, dir, speed, loop_len, offset, bob_phase, bob_amp: 0.22 };
                for inst in car_inst.into_iter().chain([head_inst, tail_inst]) {
                    scene.movers.push(Mover { inst, kind });
                }
                av_idx += 1;
                fx.flying += 1;
            }
        }
        scene.triangle_count += (head_tris + tail_tris) * fx.flying;
    } else {
        // Even without the GLB, keep the lane plan for particles/lights.
        for (_, _, _, _, _, _, coords) in lane_plan {
            fx.flying += coords.len();
        }
    }

    // ================= 3) Elevated monorail trains on the viaduct decks =================
    let lines = find_viaduct_lines(&scene.city);
    eprintln!("[cyber] viaduct lines: {:?}", lines);
    if !lines.is_empty() {
        let tr = build_train_meshes();
        let body_mat = {
            let bp = scene
                .city
                .material_palette
                .iter()
                .find(|b| b.name == "cyber_brushed_steel")
                .cloned();
            if let Some(bp) = bp {
                let set = synthesize_material(&bp, 512);
                let ts = set.to_texture_set();
                standard_material(renderer, &ts, [0.52, 0.58, 0.68, 1.0], 0.28, 0.18, 0.012, 0.32, 0.88, [0.0; 3], false, false)
            } else {
                scene.palette_mats[1]
            }
        };
        let bellows_mat = {
            let set = materials::asphalt(256, 0xC1BE_B311);
            standard_material(renderer, &set, [0.14, 0.15, 0.17, 1.0], 0.35, 0.16, 0.0, 0.84, 0.12, [0.0; 3], false, false)
        };
        let glass_mat = {
            let set = materials::brushed_aluminum(128, 0xC1BE_61A5);
            standard_material(renderer, &set, [0.03, 0.05, 0.08, 1.0], 0.25, 0.02, 0.0, 0.05, 0.42, [0.0; 3], false, false)
        };
        let upload_part = |renderer: &mut Renderer, src: &MeshData| -> MeshId {
            let mut m = src.clone();
            m.fill_missing();
            m.recompute_tangents();
            renderer.upload_mesh(&m)
        };
        let body_id = upload_part(renderer, &tr.body);
        let bellows_id = upload_part(renderer, &tr.bellows);
        let glass_id = upload_part(renderer, &tr.glass);
        let nose_id = upload_part(renderer, &tr.nose);
        let nose_glass_id = upload_part(renderer, &tr.nose_glass);
        let tail_cone_id = upload_part(renderer, &tr.tail_cone);
        let cyan_id = upload_part(renderer, &tr.cyan);
        let interior_bar_id = upload_part(renderer, &tr.interior_bar);
        let head_id = upload_part(renderer, &tr.head);
        let tail_id = upload_part(renderer, &tr.tail);
        let per_train_tris = (tr.body.triangle_count()
            + tr.bellows.triangle_count()
            + tr.glass.triangle_count()
            + tr.cyan.triangle_count()
            + tr.interior_bar.triangle_count())
            * 3
            + tr.nose.triangle_count()
            + tr.nose_glass.triangle_count()
            + tr.tail_cone.triangle_count()
            + tr.head.triangle_count()
            + tr.tail.triangle_count();
        // Three trains: two +Z-bound on the main east avenue (one passes the street camera right
        // at the opening of the walkthrough, one approaches through the whole 8 s shot) and one
        // -Z-bound on the west avenue for the aerial.
        let mut train_plans: Vec<(f32, f32, f32, f32, f32, f32)> = Vec::new(); // lx, zmin, zmax, speed, dir, z_ref
        if let Some(&(lx, zmin, zmax)) = lines.iter().find(|(x, _, _)| *x > 0.0).or(lines.first()) {
            train_plans.push((lx, zmin, zmax, 13.5, 1.0, 128.0));
            train_plans.push((lx, zmin, zmax, 12.0, 1.0, 28.0));
        }
        if let Some(&(lx, zmin, zmax)) = lines.iter().find(|(x, _, _)| *x < 0.0) {
            train_plans.push((lx, zmin, zmax, 13.0, -1.0, 120.0));
        }
        let train_offsets: Vec<f32> = train_plans
            .iter()
            .map(|&(_, zmin, zmax, sp, dir, zref)| {
                let l = (zmax - zmin) + 80.0;
                let base = if dir > 0.0 { zmin - 40.0 } else { zmax + 40.0 };
                let prog_ref = dir * (zref - base);
                (prog_ref - sp * t_ref).rem_euclid(l)
            })
            .collect();
        for (ti, &(lx, zmin, zmax, sp, dir, _zref)) in train_plans.iter().enumerate() {
            let off = train_offsets[ti];
            let pc = av_loop_pos_t(zmin, zmax, sp, dir, off, t_ref);
            let yaw = if dir < 0.0 { 0.0 } else { std::f32::consts::PI };
            for car_k in [-1i32, 0, 1] {
                // car_k = +1 is the lead car (ahead along the travel direction).
                let car_z = pc + dir * car_k as f32 * tr.spacing;
                let xf = Mat4::from_translation(Vec3::new(lx, train_car_y(lx, car_z), car_z)) * Mat4::from_rotation_y(yaw);
                let mut push_car = |mesh: MeshId, mat: MaterialId, unlit: bool| -> usize {
                    let mut mi = MeshInstance::new(mesh, mat, xf);
                    mi.tint = [1.0, 1.0, 1.0, 1.0];
                    mi.emissive = if unlit { 1.0 } else { 0.0 };
                    mi.flags = if unlit { InstanceFlags::UNLIT } else { InstanceFlags::CAST_SHADOW };
                    let idx = scene.instances.len();
                    scene.instances.push(mi);
                    idx
                };
                let kind = MoverKind::TrainCar { line_x: lx, z_min: zmin, z_max: zmax, speed: sp, dir, offset: off, car_slot: car_k };
                let mut reg = |inst: usize| scene.movers.push(Mover { inst, kind });
                reg(push_car(body_id, body_mat, false));
                reg(push_car(bellows_id, bellows_mat, false));
                reg(push_car(glass_id, glass_mat, false));
                reg(push_car(cyan_id, mat_train_cyan, true));
                reg(push_car(interior_bar_id, mat_train_warm, true));
                if car_k == 1 {
                    reg(push_car(nose_id, body_mat, false));
                    reg(push_car(nose_glass_id, glass_mat, false));
                    reg(push_car(head_id, mat_train_head, true));
                }
                if car_k == -1 {
                    reg(push_car(tail_cone_id, body_mat, false));
                    reg(push_car(tail_id, mat_train_red, true));
                }
            }
            fx.trains += 1;
            scene.triangle_count += per_train_tris;
        }
    }

    // ================= 4) Street-level sculpted ramen kiosks + steam vents =================
    if let Some(kiosk) = &kiosk {
        // Sidewalk kiosk candidates along the central boulevard (x = 48): left curb x≈39.42, right x≈56.58.
        let mut kiosk_spots: Vec<(f32, f32, f32, f32)> = Vec::new(); // (x, z, yaw, scale)
        let mut left_z = [139.5f32, 124.0, 108.5, 98.0, 66.5, 59.5];
        let mut right_z = [143.0f32, 133.0, 118.5, 102.5, 88.0, 61.0];
        let try_sidewalk = |side_x: f32, yaw: f32, zs: &mut [f32], spots: &mut Vec<(f32, f32, f32, f32)>, want: usize| {
            let mut got = 0usize;
            for z in zs.iter_mut() {
                if got >= want {
                    break;
                }
                if spot_is_free(scene, Vec2::new(side_x, *z), 0.50, 2.2, None) {
                    spots.push((side_x, *z, yaw, 0.78));
                    got += 1;
                }
            }
        };
        try_sidewalk(39.42, std::f32::consts::FRAC_PI_2, &mut left_z, &mut kiosk_spots, 4);
        try_sidewalk(56.58, -std::f32::consts::FRAC_PI_2, &mut right_z, &mut kiosk_spots, 4);
        // A second pair on the west boulevard for aerial & walkthrough coverage.
        let mut west_left = [118.0f32, 72.0];
        let mut west_right = [110.0f32, 64.0];
        try_sidewalk(-39.42, std::f32::consts::FRAC_PI_2, &mut west_left, &mut kiosk_spots, 1);
        try_sidewalk(-56.58, -std::f32::consts::FRAC_PI_2, &mut west_right, &mut kiosk_spots, 1);
        // Plaza kiosks on the two public squares (west edge of the east plaza, inner rim).
        for (pc, rad) in [(Vec2::new(77.7f32, 130.3f32), 15.5f32), (Vec2::new(-77.7f32, -77.7f32), 15.5f32)] {
            for k in 0..16 {
                if kiosk_spots.len() >= 12 {
                    break;
                }
                let a = k as f32 * 0.41 + 0.7;
                let rr = rad - 3.0;
                let p = pc + Vec2::new(a.cos(), a.sin()) * rr;
                if spot_is_free(scene, p, 0.9, 2.6, Some(cyber_height(p.x, p.y) + 1.4)) {
                    kiosk_spots.push((p.x, p.y, -a + std::f32::consts::FRAC_PI_2, 0.92));
                }
            }
        }
        // Kiosk lantern glow mesh + atlas sign cards (baked in kiosk-local meters, scaled by each kiosk).
        let mut lanterns = MeshData::default();
        for sx in [-1.95f32, 1.95] {
            for sz in [-1.2f32, 1.85] {
                let s = prims::uv_sphere(0.11, 8, 5);
                lanterns.merge_xf(&s, &Mat4::from_translation(Vec3::new(sx, 2.95, sz)));
            }
        }
        lanterns.fill_missing();
        lanterns.recompute_tangents();
        let lantern_id = renderer.upload_mesh(&lanterns);
        let atlas_mat = scene.cyber_sign_mat.unwrap_or(scene.palette_mats[3]);
        let sign_cards = scene.sign_cards.clone();
        let kiosk_slots = [1usize, 6, 14, 15, 11, 9, 1, 6, 14, 15, 11, 9];
        let side_slots = [14usize, 15, 7, 3, 13, 4, 15, 14, 7, 6, 3, 13];
        for (ki, (x, z, yaw, sc)) in kiosk_spots.iter().enumerate() {
            let base_y = cyber_height(*x, *z) + 0.245 - 0.05; // sidewalk top (curb +0.24), embedded 5 cm
            let base = Mat4::from_translation(Vec3::new(*x, base_y, *z)) * Mat4::from_rotation_y(*yaw) * Mat4::from_scale(Vec3::splat(*sc));
            let _ = push_prop(renderer, scene, kiosk, base, [1.0, 0.98, 0.95, 1.0], 1.0);
            {
                let mut mi = MeshInstance::new(lantern_id, mat_kiosk_lantern, base);
                mi.emissive = 1.0;
                mi.flags = InstanceFlags::UNLIT;
                scene.instances.push(mi);
            }
            scene.triangle_count += lanterns.triangle_count();
            let slot_main = kiosk_slots[ki % kiosk_slots.len()];
            if let Some(&card_id) = sign_cards.get(slot_main) {
                let local_xf = Mat4::from_translation(Vec3::new(0.0, 2.62, 2.10))
                    * Mat4::from_rotation_y(-std::f32::consts::FRAC_PI_2)
                    * Mat4::from_scale(Vec3::new(1.0, 1.50, 1.50));
                let mut mi = MeshInstance::new(card_id, atlas_mat, base * local_xf);
                mi.emissive = 1.95;
                mi.flags = InstanceFlags::UNLIT;
                scene.instances.push(mi);
                scene.triangle_count += 4;
            }
            let slot_side = side_slots[ki % side_slots.len()];
            if let Some(&card_id) = sign_cards.get(slot_side) {
                for sx in [-1.0f32, 1.0] {
                    let local_xf = Mat4::from_translation(Vec3::new(sx * 1.96, 2.30, 1.15))
                        * Mat4::from_scale(Vec3::new(1.0, 0.86, 0.86));
                    let mut mi = MeshInstance::new(card_id, atlas_mat, base * local_xf);
                    mi.emissive = 1.85;
                    mi.flags = InstanceFlags::UNLIT;
                    scene.instances.push(mi);
                    scene.triangle_count += 4;
                }
            }
            let _ = (mat_ramen_amber, mat_ramen_magenta);
            // Warm amber counter light spilling onto the wet sidewalk + one vent steam source.
            let rot = Mat4::from_rotation_y(*yaw);
            let front = rot.transform_vector3(Vec3::new(0.0, 0.0, 2.9 * *sc));
            let lp = Vec3::new(*x, base_y, *z) + front + Vec3::Y * (2.15 * *sc);
            let li = scene.lights.len();
            scene.lights.push(Light::point(lp, [1.0, 0.62, 0.28], 0.15, 7.0));
            scene.flickers.push(Flicker { light: li, base: 0.15, depth: 0.03, speed: 2.2, phase: *x * 0.37 + *z * 0.21 });
            fx.steam.push(SteamSource {
                pos: Vec3::new(*x, base_y + 3.45 * *sc, *z) - front * 0.25,
                kind: 0,
                phase: *z * 0.173 + *x * 0.091,
            });
            fx.steam.push(SteamSource {
                pos: Vec3::new(*x, base_y, *z) + front * 0.95 + Vec3::Y * 0.35,
                kind: 0,
                phase: *z * 0.291 + 1.7,
            });
            fx.kiosks += 1;
        }
    }

    // Rising steam wisps from the street grates along the boulevards.
    let grate_kits: Vec<usize> = scene
        .city
        .kit_meshes
        .iter()
        .enumerate()
        .filter(|(_, k)| k.name.starts_with("grate_"))
        .map(|(i, _)| i)
        .collect();
    eprintln!(
        "[cyber] grate kits: {:?}",
        scene.city.kit_meshes.iter().filter(|k| k.name.contains("grate")).map(|k| k.name.as_str()).collect::<Vec<_>>()
    );
    let mut grate_sources: Vec<(f32, Vec3)> = Vec::new();
    if !grate_kits.is_empty() {
        for inst in &scene.city.instances {
            if !grate_kits.contains(&inst.kit_mesh) {
                continue;
            }
            let p = inst.transform.transform_point3(Vec3::ZERO);
            // Focus on the boulevard / center area visible in the street & aerial stills.
            if p.z > -40.0 && p.z < 185.0 && p.x > -110.0 && p.x < 110.0 {
                let d = (Vec2::new(p.x, p.z) - Vec2::new(45.4, 145.0)).length();
                grate_sources.push((d, Vec3::new(p.x, p.y + 0.10, p.z)));
            }
        }
        grate_sources.sort_by(|a, b| a.0.total_cmp(&b.0));
        grate_sources.truncate(16);
        for (i, (_, p)) in grate_sources.iter().enumerate() {
            fx.steam.push(SteamSource { pos: *p, kind: 1, phase: i as f32 * 0.83 });
        }
        fx.grates = grate_sources.len();
    }

    add_cyber_street_markings(renderer, scene, &fx);
    add_cyber_distant_skyline(renderer, scene);
    add_cyber_canyon_dressing(renderer, scene);
    add_cyber_roof_beacons(renderer, scene);
    scene.cyber_fx = Some(fx);
    eprintln!(
        "[cyber] hero dressing: {} parked AVs, {} flying AVs, {} monorail trains on {} viaduct lines, {} ramen kiosks, {} steam grates, {} hero props [{}] in {:.0} ms",
        scene.cyber_fx.as_ref().map(|f| f.parked).unwrap_or(0),
        scene.cyber_fx.as_ref().map(|f| f.flying).unwrap_or(0),
        scene.cyber_fx.as_ref().map(|f| f.trains).unwrap_or(0),
        lines.len(),
        scene.cyber_fx.as_ref().map(|f| f.kiosks).unwrap_or(0),
        scene.cyber_fx.as_ref().map(|f| f.grates).unwrap_or(0),
        scene.hero_props_loaded.len(),
        scene.hero_props_loaded.join(", "),
        t0.elapsed().as_secs_f64() * 1000.0
    );
}

#[allow(clippy::too_many_arguments)]
fn push_ground_decal(
    mesh: &mut MeshData,
    layout: &SignageAtlasLayout,
    slot: usize,
    cx: f32,
    cz: f32,
    wx: f32,
    wz: f32,
    yaw: f32,
    lift: f32,
) {
    let [u0, v0, u1, v1] = layout.uv_for_slot(slot);
    let rot = Mat4::from_rotation_y(yaw);
    let n = ((wx.max(wz) / 1.6).ceil() as usize).clamp(1, 10);
    let base = mesh.positions.len() as u32;
    for iz in 0..=n {
        for ix in 0..=n {
            let fx = ix as f32 / n as f32;
            let fz = iz as f32 / n as f32;
            let lx = (fx - 0.5) * wx;
            let lz = (fz - 0.5) * wz;
            let w = rot.transform_point3(Vec3::new(lx, 0.0, lz));
            let x = cx + w.x;
            let z = cz + w.z;
            let y = cyber_height(x, z) + lift;
            mesh.positions.push([x, y, z]);
            mesh.normals.push([0.0, 1.0, 0.0]);
            mesh.tangents.push([1.0, 0.0, 0.0, 1.0]);
            mesh.uvs.push([u0 + fx * (u1 - u0), v0 + fz * (v1 - v0)]);
            mesh.colors.push([1.0, 1.0, 1.0, 1.0]);
        }
    }
    for iz in 0..n {
        for ix in 0..n {
            let a = base + (iz * (n + 1) + ix) as u32;
            let b = a + 1;
            let d = a + (n + 1) as u32;
            let c = d + 1;
            mesh.indices.extend_from_slice(&[a, d, c, a, c, b]);
        }
    }
}

fn add_cyber_street_markings(renderer: &mut Renderer, scene: &mut CityScene, fx: &CyberFx) {
    let Some(mark_mat) = scene.cyber_marking_mat else { return };
    let layout = SignageAtlasLayout::grid(4, 4, [1.0, 1.0, 1.0]);
    let mut m = MeshData::default();
    let lift = 0.082f32;
    // Intersections on the two inner arterial boulevards (x = +/-48): secondary cross street at z = 104,
    // arterial cross street at z = 48. Skip markings inside the crossing carriageways.
    let cross_z = [(104.0f32, 4.0f32), (48.0f32, 7.0f32)];
    for &bx in &[48.0f32, -48.0f32] {
        // Double-yellow centerline segments.
        let mut z = 14.0f32;
        while z < 190.0 {
            let zc = z + 3.0;
            let mut skip = false;
            for &(cz, half) in &cross_z {
                if (zc - cz).abs() < half + 5.0 {
                    skip = true;
                }
            }
            if !skip {
                push_ground_decal(&mut m, &layout, 6, bx, zc, 0.95, 5.85, 0.0, lift);
            }
            z += 6.2;
        }
        // Dashed white lane dividers either side of the viaduct median.
        for &lx in &[bx - 3.65, bx + 3.65] {
            let mut z = 16.0f32;
            while z < 188.0 {
                let zc = z + 3.25;
                let mut skip = false;
                for &(cz, half) in &cross_z {
                    if (zc - cz).abs() < half + 5.5 {
                        skip = true;
                    }
                }
                if !skip {
                    push_ground_decal(&mut m, &layout, 7, lx, zc, 0.58, 6.2, 0.0, lift);
                }
                z += 6.8;
            }
        }
        // Crosswalks across the boulevard at both approaches to each intersection.
        for &(cz, half) in &cross_z {
            for sign in [-1.0f32, 1.0] {
                let zc = cz + sign * (half + 2.15);
                push_ground_decal(&mut m, &layout, 0, bx, zc, 13.1, 3.35, 0.0, lift);
            }
        }
        // Stop bars on both approach halves.
        for &(cz, half) in &cross_z {
            push_ground_decal(&mut m, &layout, 8, bx + 3.35, cz - half - 4.0, 6.0, 1.45, 0.0, lift);
            push_ground_decal(&mut m, &layout, 8, bx - 3.35, cz + half + 4.0, 6.0, 1.45, 0.0, lift);
        }
        // Lane direction arrows.
        let arrow_rows = [
            (136.0f32, 1usize, 4usize),
            (128.0, 4, 1),
            (90.0, 1, 2),
            (82.0, 4, 1),
            (74.0, 1, 4),
            (34.0, 1, 2),
        ];
        for &(z, slot_w, slot_e) in &arrow_rows {
            push_ground_decal(&mut m, &layout, slot_w, bx - 4.75, z, 1.15, 3.0, std::f32::consts::PI, lift);
            push_ground_decal(&mut m, &layout, slot_e, bx - 1.95, z, 1.15, 3.0, std::f32::consts::PI, lift);
            push_ground_decal(&mut m, &layout, slot_e, bx + 1.95, z, 1.15, 3.0, 0.0, lift);
            push_ground_decal(&mut m, &layout, slot_w, bx + 4.75, z, 1.15, 3.0, 0.0, lift);
        }
        // Hatching islands near the intersections.
        push_ground_decal(&mut m, &layout, 9, bx + 3.65, 113.5, 1.9, 3.4, 0.0, lift);
        push_ground_decal(&mut m, &layout, 9, bx - 3.65, 37.0, 1.9, 3.4, 0.0, lift);
        // Cast-iron manhole covers scattered in the lanes.
        for &(mx, mz) in &[
            (bx - 3.9, 133.0f32),
            (bx + 4.1, 116.0),
            (bx - 4.3, 90.0),
            (bx + 2.0, 76.0),
            (bx - 2.0, 66.0),
            (bx + 4.2, 56.0),
            (bx + 4.0, 158.0),
        ] {
            push_ground_decal(&mut m, &layout, 10, mx, mz, 1.02, 1.02, 0.0, lift);
        }
        // Storm-drain grates in both gutters.
        for &gx in &[bx - 6.55, bx + 6.55] {
            let mut gz = 54.0f32;
            while gz < 168.0 {
                let mut skip = false;
                for &(cz, half) in &cross_z {
                    if (gz - cz).abs() < half + 4.5 {
                        skip = true;
                    }
                }
                if !skip {
                    push_ground_decal(&mut m, &layout, 11, gx, gz, 0.82, 1.25, 0.0, lift);
                }
                gz += 15.5;
            }
        }
        // Painted road text near the intersection approach.
        push_ground_decal(&mut m, &layout, 15, bx + 2.0, 142.0, 1.35, 1.85, 0.0, lift);
        push_ground_decal(&mut m, &layout, 15, bx - 2.0, 70.0, 1.35, 1.85, std::f32::consts::PI, lift);
    }
    // Align storm-grate decals with the actual rising-steam vent positions from the grammar grates.
    for s in &fx.steam {
        if s.kind == 1 {
            push_ground_decal(&mut m, &layout, 11, s.pos.x, s.pos.z, 1.08, 1.08, 0.0, lift + 0.004);
        }
    }
    m.fill_missing();
    m.recompute_tangents();
    let tris = m.triangle_count();
    let id = renderer.upload_mesh(&m);
    let mut mi = MeshInstance::new(id, mark_mat, Mat4::IDENTITY);
    mi.tint = [1.0, 1.0, 1.0, 1.0];
    mi.emissive = 0.0;
    mi.flags = InstanceFlags::NONE;
    scene.instances.push(mi);
    scene.triangle_count += tris;
    eprintln!("[cyber] street-marking atlas decals: {} tris (crosswalks, centerlines, arrows, manholes, grates aligned with steam vents)", tris);
}

fn add_cyber_distant_skyline(renderer: &mut Renderer, scene: &mut CityScene) {
    // Dense megalopolis silhouette ring stretching from the 500 m city edge towards the horizon.
    // 160 varied outer towers + 40 huge hazy far megablocks + a dark nocturnal ground skirt with sparse
    // warm/cyan pinprick city lights so aerial views never show a flat pale ground-plane edge.
    let concrete_mat = scene.palette_mats[0];
    let mut rng = Rng::new(0x9C17_5A11);
    let eye_az = 132.0f32.atan2(112.0);
    let aerial_eye = Vec3::new(112.0, 126.0, 132.0);
    let mut towers = MeshData::default();
    let mut strips_amber = MeshData::default();
    let mut strips_cyan = MeshData::default();
    let mut strips_mag = MeshData::default();
    let mut beacons_red = MeshData::default();
    let mut ground_amber = MeshData::default();
    let mut ground_cyan = MeshData::default();
    let mut placed: Vec<(Vec2, f32)> = Vec::new();
    let mut tower_count = 0usize;
    let mut attempts = 0usize;
    let mut far_count = 0usize;

    let spawn_tower = |rng: &mut Rng, r: f32, far: bool, towers: &mut MeshData, placed: &mut Vec<(Vec2, f32)>,
                           strips_amber: &mut MeshData, strips_cyan: &mut MeshData, strips_mag: &mut MeshData,
                           beacons_red: &mut MeshData, ground_amber: &mut MeshData, ground_cyan: &mut MeshData| -> bool {
        let a = rng.range(0.0, std::f32::consts::TAU);
        let cx = a.cos() * r;
        let cz = a.sin() * r;
        let az = cz.atan2(cx);
        let mut daz = az - eye_az;
        while daz > std::f32::consts::PI {
            daz -= std::f32::consts::TAU;
        }
        while daz < -std::f32::consts::PI {
            daz += std::f32::consts::TAU;
        }
        // Keep the aerial camera corridor and its near foreground clear of obstructions.
        if daz.abs() < 0.58 {
            return false;
        }
        if (Vec3::new(cx, 0.0, cz) - Vec3::new(aerial_eye.x, 0.0, aerial_eye.z)).length() < 145.0 {
            return false;
        }
        let wide = rng.range(0.60, 1.30);
        let slender = if rng.f32() < 0.35 { rng.range(0.52, 0.78) } else { rng.range(0.90, 1.35) };
        let hw = rng.range(5.0, 15.0) * (0.82 + r * 0.0008) * wide;
        let hd = rng.range(4.8, 13.5) * (0.82 + r * 0.0008) * slender;
        let p2 = Vec2::new(cx, cz);
        let rad = hw.max(hd) * 1.12;
        if placed.iter().any(|&(q, pr)| (q - p2).length() < rad + pr + if far { 6.0 } else { 2.0 }) {
            return false;
        }
        placed.push((p2, rad));
        let height = if far {
            if rng.f32() < 0.28 { rng.range(92.0, 142.0) } else { rng.range(42.0, 108.0) }
        } else if r < 340.0 {
            rng.range(22.0, 68.0)
        } else if r < 440.0 {
            let big = rng.f32() < 0.22;
            if big { rng.range(72.0, 122.0) } else { rng.range(28.0, 82.0) }
        } else {
            let big = rng.f32() < 0.26;
            if big { rng.range(78.0, 132.0) } else { rng.range(30.0, 88.0) }
        };
        let base_y = -9.0f32;
        let yaw = -a + rng.range(-0.35, 0.35);
        let rot = Mat4::from_rotation_y(yaw);
        let body = prims::box_(Vec3::new(hw, height * 0.5, hd));
        towers.merge_xf(&body, &(Mat4::from_translation(Vec3::new(cx, base_y + height * 0.5, cz)) * rot));
        // Stepped megastructure crown and antenna spire / rooftop mechanical penthouse.
        let upper_h = height * rng.range(0.06, 0.18);
        let bw = hw * rng.range(0.38, 0.68);
        let bd = hd * rng.range(0.38, 0.68);
        let crown = prims::box_(Vec3::new(bw, upper_h * 0.5, bd));
        towers.merge_xf(&crown, &(Mat4::from_translation(Vec3::new(cx, base_y + height + upper_h * 0.5, cz)) * rot));
        if !far && height > 34.0 && rng.f32() < 0.6 {
            // Small rooftop mech housing + twin vents silhouette against the storm deck.
            let mx = hw * rng.range(0.20, 0.34);
            let mz = hd * rng.range(0.20, 0.34);
            let mech = prims::box_(Vec3::new(mx, 1.9, mz));
            towers.merge_xf(&mech, &(Mat4::from_translation(Vec3::new(cx + bw * 0.25, base_y + height + upper_h + 1.9, cz)) * rot));
        }
        if height > 30.0 {
            let sp_h = rng.range(4.5, 11.5) + if height > 88.0 { rng.range(8.0, 18.0) } else { 0.0 };
            let spire = prims::box_(Vec3::new(0.42, sp_h * 0.5, 0.42));
            let sx = cx + rot.transform_vector3(Vec3::X * (bw * 0.28)).x;
            let sz = cz + rot.transform_vector3(Vec3::Z * (bd * 0.28)).z;
            towers.merge_xf(&spire, &Mat4::from_translation(Vec3::new(sx, base_y + height + upper_h + sp_h * 0.5, sz)));
        }
        // Sparse tiny amber / cyan / magenta window bands and rooftop lights on the skyline silhouettes.
        let strip_colors = rng.next_u32() % 3;
        let n_strips = if far { 1 + (rng.next_u32() % 2) as usize } else { 2 + (rng.next_u32() % 3) as usize };
        for k in 0..n_strips {
            let y = base_y + height * (0.16 + 0.72 * (k as f32 + rng.f32()) / n_strips as f32);
            let len = hw * rng.range(0.16, 0.44);
            let half = Vec3::new(len, 0.20, 0.22);
            let face = (rng.next_u32() % 4) as usize;
            let off = match face {
                0 => Vec3::new(rng.range(-hw * 0.35, hw * 0.35), 0.0, -hd - 0.24),
                1 => Vec3::new(rng.range(-hw * 0.35, hw * 0.35), 0.0, hd + 0.24),
                2 => Vec3::new(-hw - 0.24, 0.0, rng.range(-hd * 0.35, hd * 0.35)),
                _ => Vec3::new(hw + 0.24, 0.0, rng.range(-hd * 0.35, hd * 0.35)),
            };
            let c = Vec3::new(cx, y, cz) + rot.transform_vector3(off);
            let mesh = match strip_colors {
                0 => &mut *strips_amber,
                1 => &mut *strips_cyan,
                _ => &mut *strips_mag,
            };
            let strip = prims::box_(if face >= 2 { Vec3::new(0.22, 0.20, len) } else { half });
            mesh.merge_xf(&strip, &(Mat4::from_translation(c) * rot));
        }
        // Tiny red aviation beacon dots on tall roofs.
        if height > 78.0 && rng.f32() < 0.62 {
            let bl = Vec3::new(cx, base_y + height + upper_h + 0.8, cz);
            let dot = prims::uv_sphere(0.44, 5, 3);
            let _ = &dot;
            beacons_red.merge_xf(&dot, &Mat4::from_translation(bl));
        }
        // Sparse pinprick city lights scattered on the dark horizon basin outside the city so no
        // oversized emissive block ever lands on the boulevard sidewalks or rooftops.
        if !far && rng.f32() < 0.95 {
            let n = 4 + (rng.next_u32() % 6) as usize;
            for _ in 0..n {
                let rr = rng.range(120.0, 1120.0);
                let aa = rng.range(0.0, std::f32::consts::TAU);
                let gx = aa.cos() * rr;
                let gz = aa.sin() * rr;
                let hw0 = rng.range(0.9, 2.6) * 0.52;
                let hh0 = rng.range(0.22, 0.60) * 0.42;
                let depth_mul = rng.range(0.8, 1.4);
                let use_amber = rng.f32() < 0.58;
                if rr < 300.0 || (gx.abs() < 280.0 && gz.abs() < 280.0) {
                    continue;
                }
                let gy = if rr < 780.0 {
                    cyber_height(gx, gz) + hh0 + 0.05
                } else {
                    1.2 + hh0
                };
                let dot = prims::box_(Vec3::new(hw0, hh0, hw0 * depth_mul));
                let dst = if use_amber { &mut *ground_amber } else { &mut *ground_cyan };
                dst.merge_xf(&dot, &Mat4::from_translation(Vec3::new(gx, gy, gz)));
            }
        }
        true
    };

    while tower_count < 160 && attempts < 6000 {
        attempts += 1;
        let r = rng.range(282.0, 548.0);
        if spawn_tower(
            &mut rng, r, false, &mut towers, &mut placed,
            &mut strips_amber, &mut strips_cyan, &mut strips_mag,
            &mut beacons_red, &mut ground_amber, &mut ground_cyan,
        ) {
            tower_count += 1;
        }
    }
    let mut far_attempts = 0usize;
    while far_count < 40 && far_attempts < 800 {
        far_attempts += 1;
        let r = rng.range(585.0, 980.0);
        if spawn_tower(
            &mut rng, r, true, &mut towers, &mut placed,
            &mut strips_amber, &mut strips_cyan, &mut strips_mag,
            &mut beacons_red, &mut ground_amber, &mut ground_cyan,
        ) {
            far_count += 1;
        }
    }
    for mesh in [
        &mut towers,
        &mut strips_amber,
        &mut strips_cyan,
        &mut strips_mag,
        &mut beacons_red,
        &mut ground_amber,
        &mut ground_cyan,
    ] {
        mesh.fill_missing();
        mesh.recompute_tangents();
    }
    let tower_tris = towers.triangle_count();
    let towers_id = renderer.upload_mesh(&towers);
    let mut mi = MeshInstance::new(towers_id, concrete_mat, Mat4::IDENTITY);
    mi.tint = [0.110, 0.145, 0.215, 1.0];
    mi.flags = InstanceFlags::NONE;
    scene.instances.push(mi);
    scene.triangle_count += tower_tris;
    for (mesh, col) in [
        (&strips_amber, [2.4, 1.15, 0.28f32]),
        (&strips_cyan, [0.18, 1.05, 1.55f32]),
        (&strips_mag, [1.45, 0.16, 0.86f32]),
        (&beacons_red, [3.4, 0.14, 0.08f32]),
        (&ground_amber, [0.80, 0.46, 0.17f32]),
        (&ground_cyan, [0.18, 0.50, 0.82f32]),
    ] {
        if mesh.indices.is_empty() {
            continue;
        }
        let tris = mesh.triangle_count();
        let id = renderer.upload_mesh(mesh);
        let mat = cyber_unlit_material(renderer, col);
        let mut bi = MeshInstance::new(id, mat, Mat4::IDENTITY);
        bi.tint = [1.0, 1.0, 1.0, 1.0];
        bi.emissive = 1.0;
        bi.flags = InstanceFlags::UNLIT;
        scene.instances.push(bi);
        scene.triangle_count += tris;
    }
    // Extend a dark charcoal-indigo ground skirt far beyond the detailed terrain so its straight edge
    // never cuts the horizon with a pale ground band.
    let mut skirt = MeshData::default();
    let sx = 9000.0f32;
    let sy = 1.2f32;
    skirt.positions.extend_from_slice(&[[-sx, sy, -sx], [sx, sy, -sx], [sx, sy, sx], [-sx, sy, sx]]);
    skirt.normals.extend_from_slice(&[[0.0, 1.0, 0.0]; 4]);
    skirt.tangents.extend_from_slice(&[[1.0, 0.0, 0.0, 1.0]; 4]);
    skirt.uvs.extend_from_slice(&[[0.0, 0.0], [sx, 0.0], [sx, sx], [0.0, sx]]);
    skirt.colors.extend_from_slice(&[[1.0, 1.0, 1.0, 1.0]; 4]);
    skirt.indices.extend_from_slice(&[0, 3, 2, 0, 2, 1]);
    skirt.fill_missing();
    skirt.recompute_tangents();
    let skirt_tris = skirt.triangle_count();
    let skirt_id = renderer.upload_mesh(&skirt);
    let skirt_mat = cyber_unlit_material(renderer, [0.026, 0.035, 0.048]);
    let mut ski = MeshInstance::new(skirt_id, skirt_mat, Mat4::IDENTITY);
    ski.tint = [1.0, 1.0, 1.0, 1.0];
    ski.emissive = 1.0;
    ski.flags = InstanceFlags::UNLIT;
    scene.instances.push(ski);
    scene.triangle_count += skirt_tris;
    eprintln!(
        "[cyber] distant megalopolis skyline ring: {} outer + {} far megablocks ({} tris) + dark horizon ground skirt & pinprick lights",
        tower_count, far_count, tower_tris
    );
}

/// Tiny crisp red aviation beacons dotted across the tallest city roofs (replaces the old flat magenta
/// roof slabs with proper nocturnal rooftop punctuation).
fn add_cyber_roof_beacons(renderer: &mut Renderer, scene: &mut CityScene) {
    let mut roofs: Vec<(f32, f32, f32)> = scene
        .city
        .buildings
        .iter()
        .filter(|b| b.height_m > 26.0 && !b.enterable)
        .map(|b| (b.height_m, b.center[0], b.center[1]))
        .collect();
    roofs.sort_by(|a, b| b.0.total_cmp(&a.0));
    roofs.truncate(84);
    if roofs.is_empty() {
        return;
    }
    let dot = prims::uv_sphere(0.24, 6, 3);
    let mut beacons = MeshData::default();
    for (i, &(h, cx, cz)) in roofs.iter().enumerate() {
        let base_y = scene
            .city
            .buildings
            .iter()
            .find(|b| (b.center[0] - cx).abs() < 0.01 && (b.center[1] - cz).abs() < 0.01)
            .map_or(2.4, |b| b.base_y);
        let top = base_y + h + 0.35 + (i % 3) as f32 * 0.12;
        beacons.merge_xf(&dot, &Mat4::from_translation(Vec3::new(cx, top, cz)));
    }
    beacons.fill_missing();
    beacons.recompute_tangents();
    let tris = beacons.triangle_count();
    let id = renderer.upload_mesh(&beacons);
    let mat = cyber_unlit_material(renderer, [3.15, 0.16, 0.085]);
    let mut mi = MeshInstance::new(id, mat, Mat4::IDENTITY);
    mi.tint = [1.0, 1.0, 1.0, 1.0];
    mi.emissive = 1.0;
    mi.flags = InstanceFlags::UNLIT;
    scene.instances.push(mi);
    scene.triangle_count += tris;
    eprintln!("[cyber] rooftop red aviation beacons: {} ({} tris)", roofs.len(), tris);
}

#[allow(clippy::too_many_arguments)]
fn push_hero_spot(
    scene: &mut CityScene,
    pos: Vec3,
    dir: Vec3,
    color: [f32; 3],
    intensity: f32,
    radius: f32,
    inner: f32,
    outer: f32,
) -> usize {
    let mut l = Light::spot(pos, dir, inner, outer, color, intensity, radius);
    l.casts_shadow = true;
    let idx = scene.lights.len();
    scene.lights.push(l);
    idx
}

fn add_sag_cable(mesh: &mut MeshData, a: Vec3, b: Vec3, sag: f32, thick: f32, segs: usize) {
    let mut prev = a;
    for i in 1..=segs {
        let t = i as f32 / segs as f32;
        let p = a.lerp(b, t) - Vec3::Y * (sag * 4.0 * t * (1.0 - t));
        mesh.merge_xf(&prims::strut_box(prev, p, thick), &Mat4::IDENTITY);
        prev = p;
    }
}

/// Dresses the skybridge alley with gritty Blade-Runner street texture: wall-mounted AC condensers,
/// bundled conduit pipes, beveled crates/barrels/dumpsters tucked against the walls, sagging overhead
/// cables, a warm hanging lantern, and a steaming ground vent lit by soft warm/cyan cones that mirror
/// in the wet alley puddles.
fn add_cyber_alley_dressing(renderer: &mut Renderer, scene: &mut CityScene, shots: &CyberShots) {
    let eye = shots.skybridge.eye;
    let target = shots.skybridge.target;
    let d2 = Vec2::new(target.x - eye.x, target.z - eye.z).normalize_or_zero();
    if d2.length_squared() < 0.25 {
        return;
    }
    let perp = Vec2::new(-d2.y, d2.x);
    let metal = scene.palette_mats[12];
    let colliders = scene.city.colliders.clone();
    let timber = materials::timber_planks(256, 0xC1BE_A11E);
    let crate_mat = standard_material(renderer, &timber, [0.30, 0.23, 0.16, 1.0], 0.9, 0.16, 0.015, 0.84, 0.04, [0.0; 3], false, false);
    let iron = materials::forged_iron(256, 0xC1BE_B221);
    let barrel_mat = standard_material(renderer, &iron, [0.24, 0.19, 0.13, 1.0], 1.7, 0.18, 0.02, 0.72, 0.82, [0.0; 3], false, false);
    let led_mat = cyber_unlit_material(renderer, [1.35, 0.68, 0.20]);
    let lantern_mat = cyber_unlit_material(renderer, [2.6, 1.15, 0.32]);

    let wall_at = |along: f32, side: f32, h_probe: f32, max_dist: f32| -> Option<(Vec2, Vec2)> {
        let c = Vec2::new(eye.x, eye.z) + d2 * along;
        let mut step = 1;
        while (step as f32) * 0.12 <= max_dist {
            let dist = step as f32 * 0.12;
            let p = c + perp * side * dist;
            let probe = Vec3::new(p.x, cyber_height(p.x, p.y) + h_probe, p.y);
            if point_hits_collider(&colliders, probe, 0.06) {
                return Some((p, -perp * side));
            }
            step += 1;
        }
        None
    };
    let yaw_for_inward = |inw: Vec2| -> f32 { inw.x.atan2(inw.y) };

    // ---- 1) Wall AC condenser kit + grille + amber status LED ----
    let mut ac_body = MeshData::default();
    ac_body.merge_xf(&prims::bevel_box(Vec3::new(0.46, 0.30, 0.20), 0.032, 1), &Mat4::from_translation(Vec3::new(0.0, 0.0, 0.20)));
    for sx in [-0.41f32, 0.41] {
        ac_body.merge_xf(&prims::bevel_box(Vec3::new(0.035, 0.05, 0.30), 0.01, 1), &Mat4::from_translation(Vec3::new(sx, -0.28, 0.28)));
        ac_body.merge_xf(&prims::box_(Vec3::new(0.025, 0.30, 0.025)), &Mat4::from_translation(Vec3::new(sx, -0.02, 0.06)));
    }
    // drip pipe falling down the wall
    ac_body.merge_xf(&prims::cylinder(0.028, 1.4, 6, 0.0), &Mat4::from_translation(Vec3::new(0.38, -1.02, 0.06)));
    ac_body.fill_missing();
    ac_body.recompute_tangents();
    let mut ac_grille = MeshData::default();
    ac_grille.merge_xf(
        &prims::cylinder(0.215, 0.03, 12, 0.01),
        &(Mat4::from_translation(Vec3::new(0.0, 0.0, 0.408)) * Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2)),
    );
    for k in 0..4 {
        let a = k as f32 * std::f32::consts::FRAC_PI_4;
        ac_grille.merge_xf(
            &prims::box_(Vec3::new(0.030, 0.19, 0.016)),
            &(Mat4::from_translation(Vec3::new(0.0, 0.0, 0.424)) * Mat4::from_rotation_z(a)),
        );
    }
    ac_grille.fill_missing();
    ac_grille.recompute_tangents();
    let ac_body_id = renderer.upload_mesh(&ac_body);
    let ac_grille_id = renderer.upload_mesh(&ac_grille);
    let ac_body_tris = ac_body.triangle_count();
    let ac_grille_tris = ac_grille.triangle_count();
    let mut ac_led = MeshData::default();
    ac_led.merge_xf(&prims::box_(Vec3::new(0.040, 0.012, 0.012)), &Mat4::from_translation(Vec3::new(-0.34, 0.20, 0.412)));
    ac_led.fill_missing();
    ac_led.recompute_tangents();
    let ac_led_id = renderer.upload_mesh(&ac_led);
    let ac_led_tris = ac_led.triangle_count();
    let mut ac_count = 0usize;
    for (si, side) in [-1.0f32, 1.0].iter().enumerate() {
        for (k, along) in [3.1f32, 5.9, 8.8, 11.7].iter().enumerate() {
            if (k + si) % 3 == 2 {
                continue;
            }
            let Some((wp, inw)) = wall_at(*along + (k as f32 * 0.37), *side, 2.2, 3.2) else { continue };
            let base_y = cyber_height(wp.x, wp.y);
            let h = 3.0 + 0.55 * (((k + si) % 2) as f32);
            let yaw = yaw_for_inward(inw);
            let xf = Mat4::from_translation(Vec3::new(wp.x, base_y + h, wp.y)) * Mat4::from_rotation_y(yaw);
            push_custom_instance(scene, ac_body_id, scene.palette_mats[0], xf, 0.0, false, true);
            push_custom_instance(scene, ac_grille_id, metal, xf, 0.0, false, false);
            push_custom_instance(scene, ac_led_id, led_mat, xf, 1.0, true, false);
            scene.triangle_count += ac_body_tris + ac_grille_tris + ac_led_tris;
            ac_count += 1;
        }
    }

    // ---- 2) Vertical + horizontal bundled conduit pipes along both walls ----
    let mut pipes = MeshData::default();
    for (k, &px) in [-0.34f32, -0.15, 0.06, 0.24].iter().enumerate() {
        let r = if k == 1 { 0.068 } else { 0.044 };
        pipes.merge_xf(&prims::cylinder(r, 6.2, 7, 0.0), &Mat4::from_translation(Vec3::new(px, 3.15, 0.11 + k as f32 * 0.012)));
    }
    for (py, r) in [(4.12f32, 0.052f32), (4.27, 0.036)] {
        pipes.merge_xf(
            &prims::cylinder(r, 3.5, 7, 0.0),
            &(Mat4::from_translation(Vec3::new(0.0, py, 0.14)) * Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2)),
        );
    }
    for cy in [0.65f32, 1.8, 3.3, 4.2, 5.6] {
        pipes.merge_xf(&prims::box_(Vec3::new(0.44, 0.045, 0.045)), &Mat4::from_translation(Vec3::new(-0.04, cy, 0.16)));
    }
    pipes.fill_missing();
    pipes.recompute_tangents();
    let pipes_id = renderer.upload_mesh(&pipes);
    let pipes_tris = pipes.triangle_count();
    let mut pipe_count = 0usize;
    for (si, side) in [-1.0f32, 1.0].iter().enumerate() {
        for (k, along) in [1.9f32, 4.5, 7.3, 9.9, 12.9].iter().enumerate() {
            if (k + si) % 2 == 1 {
                continue;
            }
            let Some((wp, inw)) = wall_at(*along, *side, 2.0, 3.2) else { continue };
            let base_y = cyber_height(wp.x, wp.y);
            let yaw = yaw_for_inward(inw);
            let xf = Mat4::from_translation(Vec3::new(wp.x, base_y + 0.15, wp.y)) * Mat4::from_rotation_y(yaw);
            push_custom_instance(scene, pipes_id, metal, xf, 0.0, false, true);
            scene.triangle_count += pipes_tris;
            pipe_count += 1;
        }
    }

    // ---- 3) Stacked crates, oil barrels and a grimy dumpster against the walls ----
    let mut crate_wood = MeshData::default();
    crate_wood.merge_xf(&prims::bevel_box(Vec3::new(0.30, 0.30, 0.30), 0.035, 1), &Mat4::from_translation(Vec3::new(0.0, 0.30, 0.0)));
    // slat ribs on all four sides
    for (off, sz) in [(Vec3::new(0.0, 0.30, 0.305), Vec3::new(0.26, 0.055, 0.025)), (Vec3::new(0.0, 0.30, -0.305), Vec3::new(0.26, 0.055, 0.025))] {
        crate_wood.merge_xf(&prims::box_(sz), &Mat4::from_translation(off));
    }
    crate_wood.fill_missing();
    crate_wood.recompute_tangents();
    let mut crate_bands = MeshData::default();
    for sx in [-0.292f32, 0.292] {
        for sz in [-0.292f32, 0.292] {
            crate_bands.merge_xf(&prims::box_(Vec3::new(0.032, 0.315, 0.032)), &Mat4::from_translation(Vec3::new(sx, 0.30, sz)));
        }
    }
    crate_bands.merge_xf(&prims::box_(Vec3::new(0.305, 0.028, 0.305)), &Mat4::from_translation(Vec3::new(0.0, 0.58, 0.0)));
    crate_bands.fill_missing();
    crate_bands.recompute_tangents();
    let crate_wood_id = renderer.upload_mesh(&crate_wood);
    let crate_band_id = renderer.upload_mesh(&crate_bands);
    let crate_wood_tris = crate_wood.triangle_count();
    let crate_band_tris = crate_bands.triangle_count();

    let mut barrel = MeshData::default();
    barrel.merge_xf(&prims::cylinder(0.29, 0.92, 12, 0.02), &Mat4::from_translation(Vec3::new(0.0, 0.46, 0.0)));
    for y in [0.15f32, 0.47, 0.78] {
        barrel.merge_xf(&prims::cylinder(0.305, 0.045, 12, 0.008), &Mat4::from_translation(Vec3::new(0.0, y, 0.0)));
    }
    barrel.merge_xf(&prims::cylinder(0.30, 0.03, 12, 0.01), &Mat4::from_translation(Vec3::new(0.0, 0.925, 0.0)));
    barrel.fill_missing();
    barrel.recompute_tangents();
    let barrel_id = renderer.upload_mesh(&barrel);
    let barrel_tris = barrel.triangle_count();

    let mut dumpster = MeshData::default();
    dumpster.merge_xf(&prims::bevel_box(Vec3::new(0.88, 0.46, 0.56), 0.05, 1), &Mat4::from_translation(Vec3::new(0.0, 0.50, 0.0)));
    dumpster.merge_xf(&prims::bevel_box(Vec3::new(0.92, 0.07, 0.60), 0.03, 1), &(Mat4::from_translation(Vec3::new(0.0, 1.00, 0.02)) * Mat4::from_rotation_x(-0.16)));
    for sx in [-0.65f32, -0.22, 0.22, 0.65] {
        dumpster.merge_xf(&prims::box_(Vec3::new(0.045, 0.42, 0.03)), &Mat4::from_translation(Vec3::new(sx, 0.50, 0.575)));
    }
    for sx in [-0.70f32, 0.70] {
        dumpster.merge_xf(&prims::cylinder(0.11, 0.16, 8, 0.01), &(Mat4::from_translation(Vec3::new(sx, 0.10, -0.42)) * Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2)));
    }
    dumpster.fill_missing();
    dumpster.recompute_tangents();
    let dumpster_id = renderer.upload_mesh(&dumpster);
    let dumpster_tris = dumpster.triangle_count();

    let mut prop_count = 0usize;
    for (si, side) in [-1.0f32, 1.0].iter().enumerate() {
        for (k, along) in [2.4f32, 4.4, 6.7, 8.5, 10.7, 13.0].iter().enumerate() {
            let h = hash01(k as u32 * 7 + si as u32 * 13 + 3, 0xA11E);
            let h2 = hash01(k as u32 * 11 + si as u32 * 5 + 7, 0xA11F);
            let Some((wp, inw)) = wall_at(*along + h * 0.6, *side, 1.4, 3.2) else { continue };
            let center = Vec2::new(eye.x, eye.z) + d2 * (*along + h * 0.6);
            let wall_dist = (wp - center).length();
            if wall_dist > 4.0 {
                continue;
            }
            let kind = (k + si) % 5;
            let yaw = yaw_for_inward(inw) + (h - 0.5) * 0.9;
            if kind <= 1 {
                // Crate stack: 1 low crate plus a staggered second and optional top crate.
                let n = if kind == 0 { 2 } else { 3 };
                for c in 0..n {
                    let off_in = 0.42f32;
                    let off_side = (c as f32 - 0.5) * 0.46;
                    let along_vec = Vec2::new(-inw.y, inw.x);
                    let p = wp + inw * off_in + along_vec * off_side;
                    let gy = cyber_height(p.x, p.y);
                    let stack = if c == 2 { 0.60 } else { 0.0 };
                    let xf = Mat4::from_translation(Vec3::new(p.x, gy + stack, p.y))
                        * Mat4::from_rotation_y(yaw + c as f32 * 0.5)
                        * Mat4::from_scale(Vec3::splat(if c == 2 { 0.85 } else { 1.0 }));
                    push_custom_instance(scene, crate_wood_id, crate_mat, xf, 0.0, false, true);
                    push_custom_instance(scene, crate_band_id, metal, xf, 0.0, false, false);
                    scene.triangle_count += crate_wood_tris + crate_band_tris;
                }
                prop_count += 1;
            } else if kind <= 3 {
                // Barrel pair/trio clustered against the wall.
                let n = 2 + (if h2 > 0.55 { 1 } else { 0 });
                for b in 0..n {
                    let off_in = 0.38f32 + (b as f32) * 0.12;
                    let off_side = (b as f32 - 0.5) * 0.52;
                    let along_vec = Vec2::new(-inw.y, inw.x);
                    let p = wp + inw * off_in + along_vec * off_side;
                    let gy = cyber_height(p.x, p.y);
                    let tint = if b % 2 == 0 { [1.0, 0.96, 0.90, 1.0] } else { [0.86, 0.92, 1.0, 1.0] };
                    let mut mi = MeshInstance::new(
                        barrel_id,
                        barrel_mat,
                        Mat4::from_translation(Vec3::new(p.x, gy, p.y)) * Mat4::from_rotation_y(yaw + b as f32 * 1.3),
                    );
                    mi.tint = tint;
                    mi.flags = InstanceFlags::CAST_SHADOW;
                    scene.instances.push(mi);
                    scene.triangle_count += barrel_tris;
                }
                prop_count += 1;
            } else {
                // Dumpster nosed up to the wall with a dark tarp bundle beside it.
                let p = wp + inw * 0.62;
                let gy = cyber_height(p.x, p.y);
                let xf = Mat4::from_translation(Vec3::new(p.x, gy, p.y)) * Mat4::from_rotation_y(yaw + 0.12);
                push_custom_instance(scene, dumpster_id, metal, xf, 0.0, false, true);
                scene.triangle_count += dumpster_tris;
                prop_count += 1;
            }
        }
    }

    // ---- 4) Sagging overhead cables spanning the alley + one along-wall utility line ----
    let mut cables = MeshData::default();
    let mut cable_count = 0usize;
    for (k, along) in [2.6f32, 4.1, 5.8, 7.6, 9.4, 11.3, 13.1].iter().enumerate() {
        let h = hash01(k as u32 * 5 + 13, 0xCAB1);
        let Some((wl, inl)) = wall_at(*along, 1.0, 1.8, 3.4) else { continue };
        let Some((wr, inr)) = wall_at(*along + 0.2, -1.0, 1.8, 3.4) else { continue };
        let yl = cyber_height(wl.x, wl.y) + 4.5 + 1.5 * h;
        let yr = cyber_height(wr.x, wr.y) + 4.7 + 1.3 * (1.0 - h);
        let a = Vec3::new(wl.x, yl, wl.y) + Vec3::new(inl.x, 0.0, inl.y) * 0.05;
        let b = Vec3::new(wr.x, yr, wr.y) + Vec3::new(inr.x, 0.0, inr.y) * 0.05;
        add_sag_cable(&mut cables, a, b, 0.32 + 0.55 * h, 0.028 + 0.014 * h, 8);
        if k % 3 == 1 {
            // second thinner line slightly offset for a tangled cable-bundle look
            let off = d2 * 0.54;
            add_sag_cable(
                &mut cables,
                a + Vec3::new(off.x, 0.28, off.y),
                b + Vec3::new(off.x, 0.24, off.y),
                0.45 + 0.4 * h,
                0.020,
                8,
            );
        }
        cable_count += 1;
    }
    cables.fill_missing();
    cables.recompute_tangents();
    let cables_id = renderer.upload_mesh(&cables);
    let cable_tris = cables.triangle_count();
    push_custom_instance(scene, cables_id, metal, Mat4::IDENTITY, 0.0, false, true);
    scene.triangle_count += cable_tris;

    // ---- 5) Hanging warm lantern over the alley + steam vent in the wet center lane ----
    let vent_along = 4.9f32;
    let vent_center = Vec2::new(eye.x, eye.z) + d2 * vent_along;
    let vent_gy = cyber_height(vent_center.x, vent_center.y);
    // Grate frame mesh (merged slats) placed flush on the wet alley floor.
    let mut grate = MeshData::default();
    grate.merge_xf(&prims::box_(Vec3::new(0.62, 0.025, 0.82)), &Mat4::from_translation(Vec3::new(0.0, 0.03, 0.0)));
    for k in -4..=4i32 {
        grate.merge_xf(&prims::box_(Vec3::new(0.54, 0.020, 0.035)), &Mat4::from_translation(Vec3::new(0.0, 0.058, k as f32 * 0.17)));
    }
    grate.fill_missing();
    grate.recompute_tangents();
    let grate_id = renderer.upload_mesh(&grate);
    let grate_tris = grate.triangle_count();
    let gxf = Mat4::from_translation(Vec3::new(vent_center.x, vent_gy, vent_center.y))
        * Mat4::from_rotation_y(d2.x.atan2(d2.y));
    push_custom_instance(scene, grate_id, metal, gxf, 0.0, false, true);
    scene.triangle_count += grate_tris;
    // Small warm under-grate glow strip + point light pooling on the puddles.
    let glow_box = {
        let mut m = MeshData::default();
        m.merge_xf(&prims::box_(Vec3::new(0.46, 0.010, 0.035)), &Mat4::IDENTITY);
        m.fill_missing();
        m.recompute_tangents();
        renderer.upload_mesh(&m)
    };
    let vent_light_pos = Vec3::new(vent_center.x, vent_gy + 0.35, vent_center.y);
    for k in -3..=3i32 {
        let off = gxf.transform_vector3(Vec3::new(0.0, 0.0, k as f32 * 0.21));
        let xf = Mat4::from_translation(Vec3::new(vent_center.x, vent_gy + 0.068, vent_center.y) + off) * Mat4::from_rotation_y(d2.x.atan2(d2.y));
        push_custom_instance(scene, glow_box, led_mat, xf, 1.0, true, false);
        scene.triangle_count += 12;
    }
    scene.lights.push(Light::point(vent_light_pos, [1.0, 0.68, 0.32], 0.52, 3.6));

    // Hanging lantern on a drooping cable near the steam plume.
    let lan_along = 3.9f32;
    let lan_center = Vec2::new(eye.x, eye.z) + d2 * lan_along;
    let lan_gy = cyber_height(lan_center.x, lan_center.y);
    let lan_pos = Vec3::new(lan_center.x + perp.x * 0.35, lan_gy + 4.15, lan_center.y + perp.y * 0.35);
    let mut lantern = MeshData::default();
    lantern.merge_xf(&prims::uv_sphere(0.12, 8, 5), &Mat4::from_translation(lan_pos));
    lantern.fill_missing();
    lantern.recompute_tangents();
    let lantern_id = renderer.upload_mesh(&lantern);
    let mut lmi = MeshInstance::new(lantern_id, lantern_mat, Mat4::IDENTITY);
    lmi.tint = [1.0, 1.0, 1.0, 1.0];
    lmi.emissive = 1.0;
    lmi.flags = InstanceFlags::UNLIT;
    scene.instances.push(lmi);
    scene.triangle_count += lantern.triangle_count();
    let mut lantern_cage = MeshData::default();
    lantern_cage.merge_xf(&prims::cylinder(0.016, 1.2, 6, 0.0), &Mat4::from_translation(lan_pos + Vec3::Y * 0.68));
    lantern_cage.merge_xf(&prims::cylinder(0.145, 0.05, 8, 0.01), &Mat4::from_translation(lan_pos + Vec3::Y * 0.16));
    lantern_cage.fill_missing();
    lantern_cage.recompute_tangents();
    let cage_id = renderer.upload_mesh(&lantern_cage);
    push_custom_instance(scene, cage_id, metal, Mat4::IDENTITY, 0.0, false, false);
    scene.triangle_count += lantern_cage.triangle_count();
    let lli = scene.lights.len();
    scene.lights.push(Light::point(lan_pos + Vec3::Y * 0.55, [1.0, 0.66, 0.30], 0.56, 5.2));
    scene.flickers.push(Flicker { light: lli, base: 0.56, depth: 0.07, speed: 2.3, phase: 1.7 });

    // Rising steam plume rooted at the vent grate.
    if let Some(fx) = scene.cyber_fx.as_mut() {
        fx.steam.push(SteamSource {
            pos: Vec3::new(vent_center.x, vent_gy + 0.12, vent_center.y),
            kind: 2,
            phase: 0.37,
        });
    }
    eprintln!(
        "[cyber] skybridge alley dressing: {} AC units, {} pipe bundles, {} prop clusters, {} overhead cable spans",
        ac_count, pipe_count, prop_count, cable_count
    );
}

/// Mounts close-up atlas signage on the wall of the skybridge hero alley so the narrow canyon has clean,
/// readable neon lettering at eye level (in addition to the boulevard and viaduct sign programs).
fn add_cyber_hero_signage(scene: &mut CityScene, shots: &CyberShots) {
    let Some(atlas_mat) = scene.cyber_sign_mat else { return };
    let cards = scene.sign_cards.clone();
    if cards.is_empty() {
        return;
    }
    let eye2 = Vec2::new(shots.skybridge.eye.x, shots.skybridge.eye.z);
    let tgt2 = Vec2::new(shots.skybridge.target.x, shots.skybridge.target.z);
    let d = (tgt2 - eye2).normalize_or_zero();
    if d.length_squared() < 0.5 {
        return;
    }
    let perp = Vec2::new(-d.y, d.x);
    let slots = [14usize, 1, 15, 9, 7, 6];
    let cols = [
        [1.0, 0.14, 0.18],
        [1.0, 0.58, 0.12],
        [1.0, 0.14, 0.18],
        [1.0, 0.28, 0.16],
        [1.0, 0.12, 0.68],
        [1.0, 0.58, 0.12],
    ];
    let fracs = [0.18f32, 0.34, 0.50, 0.68, 0.82];
    let mut placed = 0usize;
    for (k, &frac) in fracs.iter().enumerate() {
        let c = eye2.lerp(tgt2, frac);
        let side = if k % 2 == 0 { 1.0f32 } else { -1.0f32 };
        let mut hit: Option<Vec2> = None;
        for step in 1..=18 {
            let dist = step as f32 * 0.20;
            let p = c + perp * side * dist;
            let probe = Vec3::new(p.x, cyber_height(p.x, p.y) + 3.0, p.y);
            if point_hits_collider(&scene.city.colliders, probe, 0.08) {
                hit = Some(p);
                break;
            }
        }
        let Some(wp) = hit else { continue };
        let slot = slots[(k + 1) % slots.len()];
        let Some(&card_id) = cards.get(slot) else { continue };
        let inward = -perp * side;
        let yaw = (-inward.y).atan2(inward.x);
        let s = 1.0 + 0.28 * ((k * 7 + 3) % 3) as f32;
        let hgt = 2.35 + 0.55 * ((k * 5 + 1) % 3) as f32;
        let pos = Vec3::new(
            wp.x + inward.x * 0.16,
            cyber_height(wp.x, wp.y) + hgt,
            wp.y + inward.y * 0.16,
        );
        let xf = Mat4::from_translation(pos)
            * Mat4::from_rotation_y(yaw)
            * Mat4::from_scale(Vec3::new(1.0, s, s));
        let mut mi = MeshInstance::new(card_id, atlas_mat, xf);
        mi.emissive = 1.9 + 0.35 * ((k % 3) as f32);
        mi.flags = InstanceFlags::UNLIT;
        scene.instances.push(mi);
        scene.triangle_count += 4;
        let col = cols[k % cols.len()];
        scene.lights.push(Light::point(
            pos + Vec3::new(inward.x * 1.25, 0.0, inward.y * 1.25),
            col,
            0.13,
            7.5,
        ));
        placed += 1;
    }
    if placed > 0 {
        eprintln!("[cyber] skybridge alley hero atlas signs: {placed}");
    }
}

/// Track B2 hero lighting: 16 shadow-casting spot lights across boulevard lamps, under-viaduct sodium/cyan
/// pools, the z=104 intersection, the skybridge alley, and parked spinner AV headlights -> 16-tile shadow atlas.
fn add_cyber_hero_lights(scene: &mut CityScene, shots: &CyberShots) {
    // Collect the actual gooseneck streetlamp luminaire positions placed by the grammar along the main boulevard.
    let mut lamp_heads: Vec<Vec3> = Vec::new();
    for inst in &scene.city.instances {
        let name = scene.city.kit_meshes[inst.kit_mesh].name.as_str();
        if name == "gooseneck_lamp_3" {
            let p = inst.transform.transform_point3(Vec3::new(0.0, 6.30, 2.05));
            if p.x > 38.0 && p.x < 58.0 && p.z > 40.0 && p.z < 190.0 {
                lamp_heads.push(p);
            }
        }
    }
    lamp_heads.sort_by(|a, b| a.z.total_cmp(&b.z));
    let mut used = vec![false; lamp_heads.len()];
    let targets = [138.0f32, 128.0, 118.0, 108.0, 96.0, 84.0];
    let mut street_spots = 0usize;
    let sodium_amber = [1.0, 0.72, 0.38];
    let cyan_teal = [0.32, 0.85, 1.0];
    for (i, &tz) in targets.iter().enumerate() {
        let side_x = if i % 2 == 0 { 40.4f32 } else { 55.6f32 };
        let mut best: Option<(f32, usize)> = None;
        for (k, p) in lamp_heads.iter().enumerate() {
            if used[k] {
                continue;
            }
            let d = (p.z - tz).abs() + (p.x - side_x).abs() * 0.5;
            if d < 7.0 && best.as_ref().map_or(true, |(bd, _)| d < *bd) {
                best = Some((d, k));
            }
        }
        let head = if let Some((_, k)) = best {
            used[k] = true;
            lamp_heads[k]
        } else {
            Vec3::new(side_x, cyber_height(side_x, tz) + 0.24 + 6.40, tz)
        };
        // Raise the boulevard goosenecks to ~8.5 m and shift the hero luminaire slightly forward and
        // inboard so its soft wide cone rakes across the parked car and wet puddles instead of dropping
        // a tight stage-light disc directly behind it.
        let gy = cyber_height(head.x, head.z);
        let forward_shift = if i == 0 { 2.0f32 } else { 1.0 };
        let inboard = (48.0 - head.x) * 0.18;
        let pos = Vec3::new(head.x + inboard, gy + 8.50, head.z - forward_shift);
        let aim_z = tz - if i == 0 { 3.0 } else { 0.5 };
        let aim_x = 48.0 + if i % 2 == 0 { 1.8 } else { -1.8 };
        let aim = Vec3::new(aim_x, cyber_height(aim_x, aim_z) + 0.04, aim_z);
        let dir = (aim - pos).normalize_or_zero();
        let color = if i % 2 == 0 { sodium_amber } else { cyan_teal };
        push_hero_spot(scene, pos, dir, color, 11.0 + (i as f32) * 0.8, 20.0, 0.36, 1.10);
        street_spots += 1;
    }
    // Under-viaduct sodium & cyan pools feathering across the rain mist around the piers.
    for (i, &z) in [122.0f32, 98.0].iter().enumerate() {
        let x = if i == 0 { 46.0 } else { 50.0 };
        let pos = Vec3::new(x, cyber_height(x, z) + 8.18, z);
        let color = if i == 0 { sodium_amber } else { cyan_teal };
        let dir = Vec3::new(if i == 0 { 0.10 } else { -0.10 }, -1.0, 0.0).normalize();
        push_hero_spot(scene, pos, dir, color, 12.0, 20.0, 0.36, 1.10);
    }
    // Hero intersection (main boulevard x = 48, secondary cross street z = 104): cyan + sodium pools.
    for (i, &x) in [43.6f32, 52.4].iter().enumerate() {
        let gy = cyber_height(x, 104.0);
        let pos = Vec3::new(x, gy + 9.6, 104.0);
        let target = Vec3::new(48.0 + if i == 0 { 2.0 } else { -2.0 }, gy + 0.2, 104.0);
        let color = if i == 0 { cyan_teal } else { sodium_amber };
        push_hero_spot(scene, pos, target - pos, color, 9.0, 20.0, 0.36, 1.10);
    }
    // Alley pools along the skybridge hero camera axis: soft warm-amber + cyan-teal feather cones
    // hanging under the overhead conduits and lighting the rising steam plume.
    let eye = shots.skybridge.eye;
    let target = shots.skybridge.target;
    let a_dir = Vec3::new(target.x - eye.x, 0.0, target.z - eye.z).normalize_or_zero();
    for (i, &frac) in [0.30f32, 0.66].iter().enumerate() {
        let p = eye.lerp(target, frac);
        let pos = Vec3::new(p.x, cyber_height(p.x, p.z) + 5.95, p.z);
        let color = if i == 0 { sodium_amber } else { cyan_teal };
        let dir = Vec3::new(-a_dir.x * 0.12, -1.0, -a_dir.z * 0.12).normalize();
        push_hero_spot(scene, pos, dir, color, if i == 0 { 2.4 } else { 1.9 }, 13.0, 0.38, 1.12);
    }
    // Parked spinner AV headlights along the central boulevard: cool volumetric cones cutting the wet asphalt.
    let cars: [(f32, f32, f32); 4] = [
        (42.55, 138.0, 0.0),
        (42.55, 122.0, 0.0),
        (53.45, 130.0, std::f32::consts::PI),
        (53.45, 114.0, std::f32::consts::PI),
    ];
    for (x, z, yaw) in cars {
        let base = Mat4::from_translation(Vec3::new(x, cyber_height(x, z) + 0.055, z)) * Mat4::from_rotation_y(yaw);
        let nose = base.transform_point3(Vec3::new(0.0, 0.52, -2.30));
        let dir = base.transform_vector3(Vec3::new(0.0, -0.075, -1.0)).normalize();
        push_hero_spot(scene, nose + dir * 0.28, dir, [0.62, 0.85, 1.0], 6.0, 14.0, 0.16, 0.55);
    }
    eprintln!(
        "[cyber] hero shadowed spot lights: {} ({} streetlamp goosenecks, 2 under-viaduct, 2 intersection, 2 alley, 4 AV headlights; 16-tile atlas)",
        street_spots + 10,
        street_spots
    );
}

/// Position of a train centre at time `time` (same loop as `MoverKind::TrainCar` with car_slot 0).
fn av_loop_pos_t(z_min: f32, z_max: f32, speed: f32, dir: f32, offset: f32, time: f32) -> f32 {
    train_loop_z(z_min, z_max, speed, dir, offset, time)
}

// ================================================================================================
// City B hero dressing: sculpted knight fountain + rippling water, sculpted gargoyle braziers with
// flame plumes, animated royal banners, golden-hour motes
// ================================================================================================

fn add_banner_support(
    poles_wood: &mut MeshData,
    poles_iron: &mut MeshData,
    top: Vec3,
    right: Vec3,
    width: f32,
    pole_side: f32,
    ground_y: f32,
) {
    let r = right.normalize_or_zero();
    let pole_base = top + r * (pole_side * (width * 0.5 + 0.08));
    let pole_bottom = Vec3::new(pole_base.x, ground_y - 0.18, pole_base.z);
    let pole_top = pole_base + Vec3::Y * 0.42;
    poles_wood.merge_xf(&prims::strut_cyl(pole_bottom, pole_top, 0.055, 7), &Mat4::IDENTITY);
    let bar_a = top - r * (width * 0.5 + 0.16);
    let bar_b = top + r * (width * 0.5 + 0.16);
    let bar_c = Vec3::new(bar_b.x, top.y + 0.07, bar_b.z);
    let bar_d = Vec3::new(bar_a.x, top.y + 0.07, bar_a.z);
    poles_wood.merge_xf(&prims::strut_cyl(bar_d, bar_c, 0.045, 7), &Mat4::IDENTITY);
    let fin = prims::cone(0.085, 0.32, 7);
    poles_iron.merge_xf(&fin, &Mat4::from_translation(pole_top));
    for s in [-1.0f32, 1.0] {
        let p = top + r * (s * (width * 0.5 + 0.16)) + Vec3::Y * 0.08;
        let cap = prims::uv_sphere(0.078, 8, 5);
        poles_iron.merge_xf(&cap, &Mat4::from_translation(p));
    }
}

#[allow(clippy::too_many_arguments)]
fn push_dyn_banner(
    renderer: &mut Renderer,
    scene: &mut CityScene,
    mat: MaterialId,
    top_center: Vec3,
    normal: Vec3,
    width: f32,
    height: f32,
    phase: f32,
    seed: f32,
    cols: usize,
    rows: usize,
) {
    let n = Vec3::new(normal.x, 0.0, normal.z).normalize_or_zero();
    let right = Vec3::Y.cross(n).normalize_or_zero();
    let b = DynBanner {
        mesh: MeshId(0),
        cols,
        rows,
        top: top_center,
        right,
        normal: n,
        width,
        height,
        phase,
        seed,
    };
    let mesh = b.build_mesh(0.0);
    let id = renderer.upload_mesh(&mesh);
    let mut mi = MeshInstance::new(id, mat, Mat4::IDENTITY);
    mi.tint = [1.0, 1.0, 1.0, 1.0];
    mi.emissive = 0.0;
    mi.flags = InstanceFlags::CAST_SHADOW;
    scene.instances.push(mi);
    scene.triangle_count += mesh.triangle_count();
    scene.dyn_banners.push(DynBanner { mesh: id, ..b });
}

fn add_fantasy_hero_props(renderer: &mut Renderer, scene: &mut CityScene, terrace_mounts: &[(Vec3, f32, f32)]) {
    let t0 = Instant::now();
    let mut loaded: Vec<String> = Vec::new();
    let fountain = match load_hero_prop(renderer, HERO_PROP_FOUNTAIN, "fantasy_knight_fountain", 0.95, 0.04, &[0.40, 0.16, 0.06]) {
        Ok(p) => {
            loaded.push("fantasy_knight_fountain.glb".into());
            Some(p)
        }
        Err(e) => {
            eprintln!("[fantasy] hero prop warning: {e}");
            None
        }
    };
    let brazier = match load_hero_prop(renderer, HERO_PROP_BRAZIER, "fantasy_gargoyle_brazier", 0.95, 0.03, &[0.45, 0.18, 0.07]) {
        Ok(p) => {
            loaded.push("fantasy_gargoyle_brazier.glb".into());
            Some(p)
        }
        Err(e) => {
            eprintln!("[fantasy] hero prop warning: {e}");
            None
        }
    };
    scene.hero_props_loaded = loaded;

    let mat_flame_core = unlit_material(renderer, [6.4, 4.1, 1.25]);
    let mat_flame_mid = unlit_material(renderer, [5.0, 2.15, 0.42]);
    let mat_flame_outer = unlit_material(renderer, [3.9, 1.05, 0.16]);
    let flame_base_mesh = build_flame_mesh();
    let flame_tris = flame_base_mesh.triangle_count();
    // One shared flame mesh per material layer; every brazier gets its own set of 4 animated blades.
    let flame_layer: Vec<(MeshId, MaterialId)> = [mat_flame_core, mat_flame_mid, mat_flame_outer]
        .iter()
        .map(|mat| {
            let mut fm = flame_base_mesh.clone();
            fm.fill_missing();
            fm.recompute_tangents();
            (renderer.upload_mesh(&fm), *mat)
        })
        .collect();

    // ---- 1) Sculpted knight fountain centerpiece + rippling basin water ----
    let plaza = find_secondary_plaza(&scene.city).unwrap_or((Vec2::new(109.8, 73.2), 12.0));
    let (pc, prad) = plaza;
    let pgy = fantasy_height(pc.x, pc.y) + 0.085;
    let mut dyn_water = None;
    if let Some(f) = &fountain {
        let base = Mat4::from_translation(Vec3::new(pc.x, pgy - 0.05, pc.y)) * Mat4::from_rotation_y(0.55);
        let _ = push_prop(renderer, scene, f, base, [1.04, 0.99, 0.93, 1.0], 1.0);
        let water_mat = make_water_material(renderer);
        // Shimmering basin water surface fitted to the sculpted octagonal basin (r 1.2..2.33, y ~0.95).
        let w = DynWater { mesh: MeshId(0), rings: 12, segs: 56, r_in: 1.24, r_out: 2.33, base_y: pgy + 0.955 };
        let mesh = w.build_mesh(0.0);
        let id = renderer.upload_mesh(&mesh);
        let mut mi = MeshInstance::new(id, water_mat, Mat4::from_translation(Vec3::new(pc.x, 0.0, pc.y)));
        mi.tint = [1.0, 1.0, 1.0, 1.0];
        mi.emissive = 0.0;
        mi.flags = InstanceFlags::NONE;
        scene.instances.push(mi);
        scene.triangle_count += mesh.triangle_count();
        dyn_water = Some(DynWater { mesh: id, ..w });
        // Soft cool rim glow + warm sunlit halo around the basin.
        let l1 = Vec3::new(pc.x, pgy + 1.6, pc.y);
        let li = scene.lights.len();
        scene.lights.push(Light::point(l1, [0.62, 0.86, 1.0], 8.5, 13.0));
        scene.flickers.push(Flicker { light: li, base: 8.5, depth: 0.10, speed: 1.7, phase: pc.x * 0.13 });
    }
    scene.dyn_water = dyn_water;
    let fountain_base = Vec3::new(pc.x, pgy, pc.y);

    // ---- 2) Sculpted gargoyle braziers + animated flame plumes ----
    let mut brazier_spots: Vec<(Vec3, f32, f32)> = Vec::new(); // (base position, yaw, scale)
    // Stair newel pedestal mounts supplied by the terrace builder (grounded piers).
    for (m, yaw, sc) in terrace_mounts {
        brazier_spots.push((*m, *yaw, *sc));
    }
    // Flanking the royal avenue at the three terrace wards.
    for &z in &[62.0f32, 72.0, 110.0, 138.0, 186.0, 198.0] {
        for sx in [-8.15f32, 8.15] {
            let gy = fantasy_height(sx, z);
            if spot_is_free(scene, Vec2::new(sx, z), 0.55, 1.35, Some(gy + 1.0)) {
                let yaw = (-sx).atan2(0.0); // face inward toward the avenue
                brazier_spots.push((Vec3::new(sx, gy - 0.06, z), yaw, 1.0));
            }
        }
    }
    // Four around the market plaza ring (between the camera orbit and the market stalls).
    let mut plaza_braziers = 0usize;
    for k in [0usize, 2, 4, 6] {
        if brazier_spots.len() >= 24 {
            break;
        }
        // Outer-rim stall gaps between every other pair of the 10 market stalls.
        let a = (k as f32 + 0.75) * std::f32::consts::TAU / 10.0;
        for rf in [0.97f32, 0.945, 0.92] {
            let r = prad * rf;
            let p = pc + Vec2::new(a.cos(), a.sin()) * r;
            let gy = fantasy_height(p.x, p.y) + 0.085;
            if spot_is_free(scene, p, 0.30, 1.25, Some(gy + 1.0)) {
                let yaw = (-a.cos()).atan2(-a.sin());
                brazier_spots.push((Vec3::new(p.x, gy - 0.05, p.y), yaw, 1.0));
                plaza_braziers += 1;
                break;
            }
        }
    }
    brazier_spots.truncate(24);
    let mut heads: Vec<BrazierHead> = Vec::new();
    if let Some(b) = &brazier {
        let mut bi = 0usize;
        for (pos, yaw, sc) in &brazier_spots {
            let base = Mat4::from_translation(*pos) * Mat4::from_rotation_y(*yaw) * Mat4::from_scale(Vec3::splat(*sc));
            let tint = if bi % 3 == 0 { [1.06, 1.0, 0.92, 1.0] } else if bi % 3 == 1 { [0.98, 0.97, 0.95, 1.0] } else { [1.02, 0.98, 0.90, 1.0] };
            let _ = push_prop(renderer, scene, b, base, tint, 1.0);
            let anchor = *pos + Vec3::Y * (2.02 * *sc);
            let phase = bi as f32 * 1.31 + pos.x * 0.21 + pos.z * 0.17;
            // Four layered flame blades (core, mid, outer A/B) per bowl.
            let layers: [(usize, f32, f32, f32, f32, f32); 4] = [
                // (flame material layer, w, h, dx, dz, phase)
                (0, 0.20, 0.66, 0.0, 0.0, 0.0),
                (1, 0.36, 1.05, 0.02, 0.02, 1.1),
                (2, 0.42, 0.98, 0.14, 0.07, 2.3),
                (2, 0.36, 0.88, -0.12, -0.09, 3.4),
            ];
            for (layer_slot, w, h, dx, dz, ph) in layers {
                let (mesh, mat) = flame_layer[layer_slot];
                let mut fmi = MeshInstance::new(mesh, mat, Mat4::from_scale(Vec3::splat(0.001)));
                fmi.tint = [1.0, 1.0, 1.0, 1.0];
                fmi.emissive = 1.0;
                fmi.flags = InstanceFlags::UNLIT;
                let inst = scene.instances.len();
                scene.instances.push(fmi);
                let a = *yaw + ph * 0.7;
                let off = Vec3::new(a.cos() * dx, 0.0, a.sin() * dz);
                scene.movers.push(Mover {
                    inst,
                    kind: MoverKind::Flame {
                        anchor: anchor + off,
                        yaw: *yaw,
                        w,
                        h: h * *sc,
                        phase: phase + ph,
                        speed: 4.2 + (bi % 3) as f32 * 0.35,
                        sway: 0.085,
                        layer: layer_slot as u8,
                    },
                });
                scene.triangle_count += flame_tris;
            }
            // Warm flickering brazier light.
            let li = scene.lights.len();
            let inten = 21.0;
            scene.lights.push(Light::point(anchor + Vec3::Y * 0.65, [1.0, 0.55, 0.20], inten, 14.5));
            scene.flickers.push(Flicker { light: li, base: inten, depth: 0.24, speed: 5.6 + (bi % 4) as f32 * 0.6, phase });
            heads.push(BrazierHead { pos: anchor, phase, scale: 1.0 + (bi % 3) as f32 * 0.04 });
            bi += 1;
        }
    }

    // ---- 3) Animated billowing royal crimson-and-gold banners ----
    let banner_mat = make_gold_cloth_material(renderer);
    let mut poles_wood = MeshData::default();
    let mut poles_iron = MeshData::default();
    let mut banner_count = 0usize;
    let add_banner = |renderer: &mut Renderer,
                          scene: &mut CityScene,
                          poles_wood: &mut MeshData,
                          poles_iron: &mut MeshData,
                          top: Vec3,
                          normal: Vec3,
                          width: f32,
                          height: f32,
                          pole_side: f32,
                          ground_y: f32,
                          phase: f32,
                          count: &mut usize| {
        let n = Vec3::new(normal.x, 0.0, normal.z).normalize_or_zero();
        let right = Vec3::Y.cross(n).normalize_or_zero();
        let cloth_top = top - Vec3::Y * 0.07;
        // Guard against building / collider clips by nudging along the normal before committing.
        let place_top = top;
        if point_hits_collider(&scene.city.colliders, Vec3::new(place_top.x, place_top.y - height * 0.55, place_top.z), 0.22) {
            return;
        }
        add_banner_support(poles_wood, poles_iron, place_top, right, width, pole_side, ground_y);
        push_dyn_banner(renderer, scene, banner_mat, place_top - Vec3::Y * 0.07, n, width, height, phase, *count as f32 * 1.7, 8, 14);
        *count += 1;
        let _ = cloth_top;
        let _ = place_top;
    };
    // Flanking the Grand Cathedral Stairway: banner standards along the flanks of both grand
    // flights (clear of the stair-foot/head newel brazier piers so the flames stay visible).
    for (zi, &z) in [170.5f32, 163.0, 90.0, 82.5].iter().enumerate() {
        for sx in [-8.45f32, 8.45] {
            let gy = fantasy_height(sx, z);
            let top = Vec3::new(sx, gy + 5.85, z);
            add_banner(renderer, scene, &mut poles_wood, &mut poles_iron, top, Vec3::Z, 1.10, 3.15, sx.signum(), gy, zi as f32 * 0.9 + sx * 0.13, &mut banner_count);
        }
    }
    // Around the Market Plaza (just outside the camera orbit, facing the fountain).
    let mut plaza_banners = 0usize;
    for k in [1usize, 3, 5, 7, 8, 9] {
        if plaza_banners >= 6 {
            break;
        }
        // Stall-gap midpoints on the outer plaza rim (clear of the stall ring and braziers).
        let a = (k as f32 + 0.75) * std::f32::consts::TAU / 10.0;
        let p = pc + Vec2::new(a.cos(), a.sin()) * (prad * 0.975);
        let gy = fantasy_height(p.x, p.y) + 0.085;
        if !spot_is_free(scene, p, 0.25, 1.25, Some(gy + 1.0)) {
            continue;
        }
        // Skip if too close to one of the sculpted braziers.
        if brazier_spots.iter().any(|(b, _, _)| (Vec2::new(b.x, b.z) - p).length() < 2.2) {
            continue;
        }
        let normal = Vec3::new(pc.x - p.x, 0.0, pc.y - p.y).normalize_or_zero();
        let top = Vec3::new(p.x, gy + 6.1, p.y);
        let before = banner_count;
        add_banner(renderer, scene, &mut poles_wood, &mut poles_iron, top, normal, 1.15, 3.15, -1.0, gy, k as f32 * 1.3, &mut banner_count);
        if banner_count > before {
            plaza_banners += 1;
        }
    }
    // Cathedral portal / acropolis forecourt (4 banners; alternate slots if props crowd the curb).
    let mut portal_placed = 0usize;
    for sx in [-8.35f32, 8.35] {
        let mut placed_side = 0usize;
        for &z in &[52.0f32, 44.5, 40.0, 48.0] {
            if placed_side >= 2 {
                break;
            }
            let gy = fantasy_height(sx, z);
            let top = Vec3::new(sx, gy + 5.9, z);
            let before = banner_count;
            add_banner(renderer, scene, &mut poles_wood, &mut poles_iron, top, Vec3::Z, 1.15, 3.15, sx.signum(), gy, z * 0.11 + sx * 0.07, &mut banner_count);
            if banner_count > before {
                placed_side += 1;
                portal_placed += 1;
            }
        }
    }
    let _ = portal_placed;
    for (mesh, slot) in [(&mut poles_wood, 7usize), (&mut poles_iron, 8usize)] {
        if mesh.positions.is_empty() {
            continue;
        }
        mesh.fill_missing();
        mesh.recompute_tangents();
        let id = renderer.upload_mesh(mesh);
        let mat = scene.palette_mats[slot.min(scene.palette_mats.len() - 1)];
        let mut mi = MeshInstance::new(id, mat, Mat4::IDENTITY);
        mi.tint = [0.95, 0.9, 0.85, 1.0];
        mi.emissive = 0.0;
        mi.flags = InstanceFlags::CAST_SHADOW;
        scene.instances.push(mi);
        scene.triangle_count += mesh.triangle_count();
    }

    scene.fantasy_fx = Some(FantasyFx {
        brazier_heads: heads,
        plaza_center: pc,
        plaza_gy: pgy,
        fountain_base,
        hearth_flame: None,
        avenue_wind: Vec2::new(2.6, 1.0),
    });
    eprintln!(
        "[fantasy] hero dressing: 1 sculpted fountain (7.4 m, rippling water), {} sculpted braziers w/ 4-layer flames ({} plaza), {} animated royal banners ({} plaza), {} hero props [{}] in {:.0} ms",
        brazier_spots.len().min(24),
        plaza_braziers,
        banner_count,
        plaza_banners,
        scene.hero_props_loaded.len(),
        scene.hero_props_loaded.join(", "),
        t0.elapsed().as_secs_f64() * 1000.0
    );
}

// ================================================================================================
// Per-frame animation: movers, flickering lights, CPU cloth & water, particle systems
// ================================================================================================

const TRAIN_CAR_SPACING: f32 = 10.2;

fn update_movers(scene: &mut CityScene, time: f32) {
    for m in &scene.movers {
        let new = match m.kind {
            MoverKind::Av { axis, lane, alt, p0, dir, speed, loop_len, offset, bob_phase, bob_amp } => {
                let coord = av_loop_pos(p0, dir, speed, loop_len, offset, time);
                let bob = bob_amp * (time * 0.85 + bob_phase).sin();
                let yaw = if axis == 0 {
                    if dir < 0.0 {
                        0.0
                    } else {
                        std::f32::consts::PI
                    }
                } else if dir > 0.0 {
                    -std::f32::consts::FRAC_PI_2
                } else {
                    std::f32::consts::FRAC_PI_2
                };
                cyber_av_transform(axis, lane, alt, coord, bob, yaw)
            }
            MoverKind::TrainCar { line_x, z_min, z_max, speed, dir, offset, car_slot } => {
                let center = av_loop_pos_t(z_min, z_max, speed, dir, offset, time);
                let z = center + dir * car_slot as f32 * TRAIN_CAR_SPACING;
                let yaw = if dir < 0.0 { 0.0 } else { std::f32::consts::PI };
                Mat4::from_translation(Vec3::new(line_x, train_car_y(line_x, z), z)) * Mat4::from_rotation_y(yaw)
            }
            MoverKind::Flame { anchor, yaw, w, h, phase, speed, sway, layer } => {
                let _ = layer;
                flame_transform(anchor, yaw, w, h, phase, speed, sway, time)
            }
        };
        let inst = &mut scene.instances[m.inst];
        let old = inst.transform;
        inst.prev_transform = old;
        inst.transform = new;
    }
}

fn update_flickers(scene: &mut CityScene, time: f32) {
    for f in &scene.flickers {
        let t = time * f.speed + f.phase;
        let wob = 0.55 * t.sin() + 0.30 * (t * 2.3 + 0.7).sin() + 0.15 * (t * 4.7 + 1.9).sin();
        let k = 1.0 - f.depth * (0.5 + 0.5 * wob);
        if let Some(l) = scene.lights.get_mut(f.light) {
            l.intensity = f.base * k;
        }
    }
}

fn hash01(i: u32, salt: u32) -> f32 {
    let mut h = i.wrapping_mul(0x9E37_79B1) ^ salt.wrapping_mul(0x85EB_CA6B);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h >> 8) as f32 / 16_777_216.0
}

#[allow(clippy::too_many_arguments)]
fn push_smoke(
    out: &mut Vec<ParticleSprite>,
    pos: Vec3,
    size: f32,
    color: [f32; 3],
    alpha: f32,
    age: f32,
    seed: u32,
    density: f32,
    softness: f32,
) {
    if alpha <= 0.002 || size <= 0.0 {
        return;
    }
    let mut p = ParticleSprite::new(pos, size, [color[0], color[1], color[2], alpha], ParticleKind::Smoke);
    p.shape = 0;
    p.rotation = hash01(seed, 11) * std::f32::consts::TAU;
    p.softness = softness;
    p.lit = true;
    p.age = age.clamp(0.0, 1.0);
    p.seed = seed;
    p.density = density;
    out.push(p);
}

fn push_glow(out: &mut Vec<ParticleSprite>, pos: Vec3, size: f32, color: [f32; 4], seed: u32) {
    if color[3] <= 0.002 || size <= 0.0 {
        return;
    }
    let mut p = ParticleSprite::new(pos, size, color, ParticleKind::Additive);
    p.shape = 1;
    p.rotation = hash01(seed, 23) * std::f32::consts::TAU;
    p.age = 0.2;
    p.seed = seed;
    out.push(p);
}

fn push_leaf(out: &mut Vec<ParticleSprite>, pos: Vec3, size: f32, len: f32, axis: Vec3, color: [f32; 4], seed: u32) {
    if color[3] <= 0.002 {
        return;
    }
    let mut p = ParticleSprite::new(pos, size, color, ParticleKind::Stretched);
    p.shape = 0;
    p.axis = axis.normalize_or_zero();
    p.length = len;
    p.seed = seed;
    p.age = 0.2;
    p.rotation = hash01(seed, 31) * std::f32::consts::TAU;
    out.push(p);
}

/// Rising translucent steam wisps from kiosk vents and wet street grates along the cyberpunk boulevard.
fn cyber_particles(fx: &CyberFx, time: f32, out: &mut Vec<ParticleSprite>) {
    for (si, s) in fx.steam.iter().enumerate() {
        let seed_base = (si as u32).wrapping_mul(97).wrapping_add(13);
        if s.kind == 0 {
            // Kiosk vent steam: tight warm translucent column drifting up and with the wind.
            for i in 0..6u32 {
                let life = 2.2 + 0.9 * hash01(i, seed_base);
                let cyc = (time / life + i as f32 / 6.0 + s.phase * 0.37).fract();
                let f = cyc;
                let fade_in = smoothstep(0.0, 0.14, f);
                let fade_out = (1.0 - f).powf(1.25);
                let sw = hash01(i + 7, seed_base) * std::f32::consts::TAU + time * 0.8;
                let rise = f * (2.6 + 0.5 * life);
                let drift = f * life * 0.42;
                let pos = s.pos
                    + Vec3::new(
                        (0.26 + 0.55 * f) * sw.cos() + 1.1 * drift,
                        rise,
                        (0.22 + 0.45 * f) * sw.sin() + 0.42 * drift,
                    );
                let size = 0.46 + 2.1 * f;
                let alpha = fade_in * fade_out * 0.40;
                push_smoke(out, pos, size, [0.86, 0.82, 0.76], alpha, f, seed_base + i, 0.42, 0.35);
            }
        } else if s.kind == 2 {
            // Alley vent plume: dense billowing lit steam column rising into the warm/cyan lamp cones.
            for i in 0..15u32 {
                let life = 3.4 + 1.3 * hash01(i, seed_base);
                let cyc = (time / life + i as f32 / 15.0 + s.phase).fract();
                let f = cyc;
                let fade_in = smoothstep(0.0, 0.12, f);
                let fade_out = (1.0 - f).powf(1.05);
                let sw = hash01(i + 5, seed_base) * std::f32::consts::TAU + time * 0.35 + f * 2.1;
                let rise = f * (4.4 + 1.6 * life);
                let rad = 0.16 + (0.45 + 1.35 * f) * (0.35 + 0.65 * hash01(i + 2, seed_base));
                let sway = (0.16 + 0.55 * f) * hash01(i + 9, seed_base);
                let pos = s.pos
                    + Vec3::new(
                        sw.cos() * rad * 0.48 + sway * 0.35,
                        rise,
                        sw.sin() * rad * 0.48 + 0.18 * f,
                    );
                let size = 0.72 + 3.25 * f;
                let alpha = fade_in * fade_out * 0.72;
                push_smoke(out, pos, size, [4.6, 3.9, 3.1], alpha, f, seed_base + i + 900, 0.55, 0.55);
            }
        } else {
            // Street-grate steam: taller, wider, cooler grey-blue wisps blowing down the avenue.
            for i in 0..5u32 {
                let life = 3.0 + 1.1 * hash01(i, seed_base);
                let cyc = (time / life + i as f32 / 5.0 + s.phase).fract();
                let f = cyc;
                let fade_in = smoothstep(0.0, 0.16, f);
                let fade_out = (1.0 - f).powf(1.15);
                let sw = hash01(i + 3, seed_base) * std::f32::consts::TAU + time * 0.55;
                let rise = f * (3.2 + 0.9 * life);
                let drift = f * life * 0.55;
                let pos = s.pos
                    + Vec3::new(
                        (0.40 + 0.95 * f) * sw.cos() + 1.3 * drift,
                        rise,
                        (0.36 + 0.80 * f) * sw.sin() + 0.50 * drift,
                    );
                let size = 0.85 + 2.9 * f;
                let alpha = fade_in * fade_out * 0.22;
                push_smoke(out, pos, size, [0.68, 0.74, 0.84], alpha, f, seed_base + i + 500, 0.34, 0.55);
            }
        }
    }
    // Fine warm steam sparkle / condensation glints rising near the kiosk lights.
    for (si, s) in fx.steam.iter().enumerate() {
        if s.kind != 0 {
            continue;
        }
        for i in 0..2u32 {
            let life = 1.8 + 0.6 * hash01(i, si as u32 + 71);
            let f = (time / life + hash01(i, si as u32 + 9) + s.phase).fract();
            let a = hash01(i, si as u32 + 33) * std::f32::consts::TAU + time * 1.2;
            let pos = s.pos + Vec3::new(a.cos() * (0.2 + 0.5 * f), f * 2.4, a.sin() * (0.2 + 0.5 * f));
            let alpha = ((1.0 - f).powf(1.4) * smoothstep(0.0, 0.12, f) * 0.55).clamp(0.0, 1.0);
            push_glow(out, pos, 0.045 + 0.04 * f, [1.6, 0.9, 0.35, alpha], 4000 + si as u32 * 7 + i);
        }
    }
}

/// Golden-hour motes and drifting leaves, fountain mist / water droplets, brazier embers and hearth sparks.
fn fantasy_particles(fx: &FantasyFx, time: f32, out: &mut Vec<ParticleSprite>) {
    let tau = std::f32::consts::TAU;
    // ---- Brazier embers + warm flame halos ----
    for (bi, h) in fx.brazier_heads.iter().enumerate() {
        let bseed = (bi as u32).wrapping_mul(131).wrapping_add(5);
        let flick = 0.5 + 0.5 * (time * 7.1 + h.phase * 2.0).sin() * (time * 4.3 + h.phase).cos();
        // Warm additive halo around the flame plume.
        let halo_y = h.pos.y + 0.42 + 0.06 * flick;
        push_glow(
            out,
            Vec3::new(h.pos.x, halo_y, h.pos.z),
            (0.62 + 0.20 * flick) * h.scale,
            [1.55, 0.62, 0.14, 0.36 + 0.14 * flick],
            bseed,
        );
        for i in 0..5u32 {
            let life = 1.15 + 0.75 * hash01(i, bseed);
            let f = (time / life + i as f32 * 0.213 + h.phase * 0.41).fract();
            let a = hash01(i + 3, bseed) * tau + time * (1.6 + 0.8 * hash01(i, bseed + 1));
            let rr = (0.10 + 0.34 * f) * (0.6 + 0.7 * hash01(i + 5, bseed));
            let rise = f * (1.9 + 1.1 * hash01(i, bseed + 2));
            let sway_x = 0.16 * (time * 2.2 + i as f32 * 1.7 + h.phase).sin() * f;
            let pos = h.pos + Vec3::new(a.cos() * rr + sway_x, 0.28 + rise, a.sin() * rr);
            let alpha = ((1.0 - f).powf(1.25) * smoothstep(0.0, 0.08, f)).clamp(0.0, 1.0);
            let size = (0.035 + 0.045 * hash01(i + 11, bseed)) * (1.0 - 0.3 * f);
            push_glow(out, pos, size, [5.2, 2.1, 0.42, alpha * 0.95], bseed + 100 + i);
        }
    }
    // ---- Sculpted fountain: shimmering spray glints + soft drifting basin mist ----
    let fb = fx.fountain_base;
    for i in 0..34u32 {
        let h1 = hash01(i, 901);
        let h2 = hash01(i, 907);
        let life = 1.4 + 1.1 * h1;
        let f = (time / life + h2).fract();
        let a0 = h2 * tau;
        // Water arcs out from the upper tier and falls into the basin ring.
        let rr = 0.75 + 1.55 * f.powf(0.7) * (0.5 + 0.5 * h1);
        let ang = a0 + f * 0.9 + time * 0.15;
        let y = 2.55 + 1.1 * (0.5 + 0.5 * h1) - 1.55 * f * f;
        let pos = Vec3::new(fb.x + ang.cos() * rr, fb.y + y, fb.z + ang.sin() * rr);
        let alpha = ((1.0 - f).powf(0.7) * smoothstep(0.0, 0.08, f) * (0.55 + 0.35 * (time * 9.0 + i as f32).sin().abs())).clamp(0.0, 1.0);
        push_glow(out, pos, 0.045 + 0.045 * h1, [3.4, 3.0, 1.85, alpha * 0.85], 9100 + i);
    }
    for i in 0..14u32 {
        let h1 = hash01(i, 921);
        let h2 = hash01(i, 929);
        let life = 3.6 + 1.2 * h1;
        let f = (time / life + h2).fract();
        let a = h2 * tau + time * 0.22 + i as f32 * 0.9;
        let rr = 1.1 + 1.1 * h1 + 0.5 * f;
        let pos = Vec3::new(fb.x + a.cos() * rr, fb.y + 1.35 + f * 2.3, fb.z + a.sin() * rr);
        let alpha = smoothstep(0.0, 0.22, f) * (1.0 - f).powf(1.2) * 0.16;
        push_smoke(out, pos, 0.75 + 1.7 * f, [0.86, 0.90, 0.94], alpha, f, 9500 + i, 0.35, 0.45);
    }
    // Bright ripple glints skittering across the water surface.
    for i in 0..8u32 {
        let h1 = hash01(i, 941);
        let h2 = hash01(i, 947);
        let a = h2 * tau + time * (0.25 + 0.15 * h1);
        let rr = 1.35 + 0.95 * hash01(i, 953);
        let pos = Vec3::new(fb.x + a.cos() * rr, fb.y + 1.03, fb.z + a.sin() * rr);
        let tw = (time * (3.2 + 2.5 * h1) + i as f32 * 2.1).sin();
        let alpha = (0.58 * tw.max(0.0)).clamp(0.0, 1.0);
        push_glow(out, pos, 0.09 + 0.08 * h1, [2.6, 2.45, 1.5, alpha], 9700 + i);
    }
    // ---- Drifting golden-hour motes & luminous golden leaves over avenue / market / acropolis ----
    let wind = fx.avenue_wind;
    for i in 0..168u32 {
        let h1 = hash01(i, 1401);
        let h2 = hash01(i, 1409);
        let h3 = hash01(i, 1417);
        let h4 = hash01(i, 1423);
        let h5 = hash01(i, 1429);
        let region = i % 3;
        let pos = if region == 0 {
            // Grand Cathedral avenue corridor, drifting down the +Z axis on the breeze.
            let z = 44.0 + ((i as f32 * 7.31 + h2 * 40.0 + time * (1.25 + 0.75 * h1)) % 176.0);
            let x = (h3 * 2.0 - 1.0) * 7.4 + 1.5 * (time * (0.55 + 0.3 * h4) + i as f32 * 0.61).sin();
            let gy = fantasy_ground_y(x, z);
            let y = gy + 0.85 + h5 * 8.2 + 0.45 * (time * (0.9 + 0.5 * h1) + i as f32 * 0.73).sin();
            Vec3::new(x, y, z)
        } else if region == 1 {
            // Swirling slowly above the Market Plaza around the fountain.
            let r = 1.6 + h2 * (fx.plaza_center.x * 0.0 + 13.2);
            let a = h1 * tau + time * (0.16 + 0.16 * h3) + i as f32 * 0.37;
            let x = fx.plaza_center.x + a.cos() * r + 0.8 * (time * 0.8 + i as f32).sin();
            let z = fx.plaza_center.y + a.sin() * r + 0.8 * (time * 0.7 + i as f32 * 1.3).cos();
            let y = fx.plaza_gy + 0.55 + h4 * 6.6 + 0.5 * (time * (1.0 + 0.5 * h5) + i as f32 * 0.9).sin();
            Vec3::new(x, y, z)
        } else {
            // High over the upper Royal Acropolis & cathedral forecourt.
            let a = h1 * tau + time * (0.14 + 0.10 * h3);
            let r = 2.5 + h2 * 21.0;
            let x = a.cos() * r;
            let z = 34.0 + h4 * 46.0 + ((time * (0.8 + 0.5 * h5)) % 6.0);
            let gy = fantasy_height(x, z);
            let y = gy + 0.7 + h3 * 9.5 + 0.55 * (time * (0.85 + 0.4 * h1) + i as f32 * 0.57).sin();
            Vec3::new(x, y, z)
        };
        let drift = Vec3::new(wind.x * 0.06 * (time + i as f32), 0.0, wind.y * 0.05 * (time + i as f32));
        let pos = pos + drift * 0.0; // (paths already embed wind drift)
        let twinkle = 0.62 + 0.38 * (time * (1.7 + 1.3 * h4) + i as f32 * 1.91).sin().abs();
        if i % 5 < 3 {
            // Luminous golden dust mote.
            let alpha = (twinkle * 0.82).clamp(0.0, 1.0);
            let size = 0.055 + 0.095 * h5;
            push_glow(out, pos, size, [3.3, 2.05, 0.55, alpha], 14_000 + i);
        } else {
            // Sunlit tumbling golden leaf flake.
            let a = time * (1.3 + 0.9 * h1) + i as f32 * 0.77;
            let axis = Vec3::new(a.cos(), (-0.55 + 0.5 * (time * 1.7 + i as f32).sin()) * 0.7, (a * 0.8).sin());
            let len = 0.10 + 0.09 * h5;
            let alpha = (0.55 + 0.35 * twinkle) * 0.9;
            push_leaf(out, pos, 0.045 + 0.03 * h4, len, axis, [2.75, 1.45, 0.34, alpha], 15_000 + i);
        }
    }
    // ---- Guild hall hearth: warm halo + rising embers/sparks inside the firebox ----
    if let Some(hb) = fx.hearth_flame {
        let flick = 0.5 + 0.5 * (time * 6.7).sin() * (time * 4.1 + 0.6).sin();
        push_glow(out, hb + Vec3::Y * 0.38, 0.66 + 0.16 * flick, [2.1, 0.86, 0.20, 0.44 + 0.12 * flick], 16_001);
        for i in 0..18u32 {
            let h1 = hash01(i, 1601);
            let h2 = hash01(i, 1607);
            let life = 0.7 + 0.6 * h1;
            let f = (time / life + h2 + i as f32 * 0.17).fract();
            let x = (h2 * 2.0 - 1.0) * 0.46 - 0.06 + 0.08 * (time * 3.1 + i as f32).sin() * f;
            let z = (h1 * 2.0 - 1.0) * 0.10;
            let y = 0.10 + f * (0.75 + 0.45 * h1);
            let alpha = ((1.0 - f).powf(1.1) * smoothstep(0.0, 0.10, f)).clamp(0.0, 1.0);
            push_glow(out, hb + Vec3::new(x, y, z), 0.028 + 0.028 * h2, [5.4, 2.2, 0.45, alpha], 16_100 + i);
        }
    }
}

/// Advances every animated element of the scene to `time` and primes view lights / particles for `eye`.
fn prepare_frame(scene: &mut CityScene, renderer: &mut Renderer, time: f32, eye: Vec3) {
    scene.frame_count += 1;
    update_movers(scene, time);
    update_flickers(scene, time);
    for b in &scene.dyn_banners {
        let mesh = b.build_mesh(time);
        if let Err(e) = renderer.update_mesh(b.mesh, &mesh) {
            if scene.frame_count % 60 == 1 {
                eprintln!("[banner] update_mesh failed: {e}");
            }
        }
    }
    if let Some(w) = &scene.dyn_water {
        let mesh = w.build_mesh(time);
        let _ = renderer.update_mesh(w.mesh, &mesh);
    }
    // Distance-attenuated light list for rain/sprite sanity (matches the v2 lights_for_view policy).
    scene.view_lights.clear();
    for l in &scene.lights {
        let d = (l.pos - eye).length();
        let near = if d < 4.5 {
            0.04
        } else if d < 7.5 {
            0.28
        } else {
            1.0
        };
        let mut l2 = *l;
        l2.intensity *= near;
        scene.view_lights.push(l2);
    }
    scene.particles.clear();
    match scene.kind {
        CityKind::Cyber => {
            if let Some(fx) = &scene.cyber_fx {
                cyber_particles(fx, time, &mut scene.particles);
            }
        }
        CityKind::Fantasy => {
            if let Some(fx) = &scene.fantasy_fx {
                fantasy_particles(fx, time, &mut scene.particles);
            }
        }
    }
}


// ------------------------------------------------------------------------------------------------
// Render helpers
// ------------------------------------------------------------------------------------------------

fn render_once(
    renderer: &mut Renderer,
    scene: &mut CityScene,
    cam: Camera,
    env: Environment,
    time: f32,
) -> (Vec<u8>, FrameStats) {
    prepare_frame(scene, renderer, time, cam.pos);
    let ui = UiDrawList::default();
    let mut frame = RenderFrame::new(cam, env);
    frame.time = time;
    frame.dt = 1.0 / 30.0;
    frame.instances = &scene.instances;
    frame.lights = &scene.view_lights;
    frame.particles = &scene.particles;
    frame.ui = &ui;
    renderer.render_to_rgba8_with_stats(&frame)
}

fn render_still(
    renderer: &mut Renderer,
    scene: &mut CityScene,
    cam: Camera,
    env: Environment,
    time: f32,
    warmup: usize,
) -> (Vec<u8>, FrameStats) {
    renderer.reset_history();
    let mut px = Vec::new();
    let mut stats = FrameStats::default();
    for _ in 0..warmup.max(1) {
        let (p, s) = render_once(renderer, scene, cam, env, time);
        px = p;
        stats = s;
    }
    (px, stats)
}

// Quick stats dump (only used when W7_CITIES_STATS_ONLY is set during proofing)
fn dump_city_stats(label: &str, site: &SiteBlueprint, height: &dyn Fn(f32, f32) -> f32) {
    let t0 = Instant::now();
    let city = synthesize_city(site, height);
    eprintln!(
        "[{label}] synth {:.1} ms | {} buildings | {} kit_meshes | {} instances | {} unique | {} heroes | {} colliders | {} lights | {} banners | {} waypoints | {} shelter boxes",
        t0.elapsed().as_secs_f64() * 1000.0,
        city.buildings.len(),
        city.kit_meshes.len(),
        city.instances.len(),
        city.unique_meshes.len(),
        city.hero_enterables.len(),
        city.colliders.len(),
        city.lights.len(),
        city.banner_anchors.len(),
        city.walkable_waypoints.len(),
        city.hero_enterables.iter().map(|h| h.shelter_boxes.len()).sum::<usize>()
    );
    let bridge_instances = city
        .instances
        .iter()
        .filter(|i| city.kit_meshes[i.kit_mesh].name.starts_with("bridge"))
        .count();
    eprintln!("[{label}] bridge instances: {bridge_instances}");
    let tallest = city.buildings.iter().max_by(|a, b| a.height_m.total_cmp(&b.height_m));
    if let Some(b) = tallest {
        eprintln!("[{label}] tallest: {} at ({:.1},{:.1}) h={:.1}m", b.name, b.center[0], b.center[1], b.height_m);
    }
    for (i, h) in city.hero_enterables.iter().enumerate() {
        eprintln!(
            "[{label}] hero {i}: {} center ({:.1},{:.1},{:.1}) floor_y {:.2} fp {:?} door {:?}",
            h.archetype,
            h.center.x,
            h.center.y,
            h.center.z,
            h.floor_y,
            h.footprint_m,
            h.doors.first().map(|d| (d.hinge_pos_local, d.closed_yaw)),
        );
    }
}

// ------------------------------------------------------------------------------------------------
// Camera placement (collider-validated)
// ------------------------------------------------------------------------------------------------

fn find_secondary_plaza(city: &SynthesizedCity) -> Option<(Vec2, f32)> {
    let mut sx = 0.0f32;
    let mut sz = 0.0f32;
    let mut n = 0usize;
    for w in city.walkable_waypoints.iter().filter(|w| w.kind == WaypointKind::Plaza) {
        if w.position.xz().length() > 40.0 {
            sx += w.position.x;
            sz += w.position.z;
            n += 1;
        }
    }
    if n == 0 {
        None
    } else {
        Some((Vec2::new(sx / n as f32, sz / n as f32), 12.0))
    }
}

fn collect_skybridges(city: &SynthesizedCity) -> Vec<(Vec3, f32)> {
    let mut groups: std::collections::BTreeMap<String, Vec<(Vec3, f32)>> = std::collections::BTreeMap::new();
    for w in &city.walkable_waypoints {
        if w.kind == WaypointKind::Skybridge {
            if let Some(rest) = w.name.strip_prefix("skybridge_") {
                if let Some((idx, _)) = rest.split_once('_') {
                    groups.entry(idx.to_string()).or_default().push((w.position, w.yaw));
                }
            }
        }
    }
    let mut out = Vec::new();
    for (_, pts) in groups {
        if pts.len() >= 2 {
            let c = pts.iter().fold(Vec3::ZERO, |a, p| a + p.0) / pts.len() as f32;
            out.push((c, pts[0].1));
        }
    }
    out
}

fn xf_is_cyber(hero: &EnterableInterior) -> bool {
    let a = hero.archetype.as_str();
    a.contains("Corporate") || a.contains("Arcade") || a.contains("Vendor")
}

/// Finds a clear interior camera inside `hero` looking out through the open doorway onto the street.
/// The camera stands in the double-height bay in front of the mezzanine so the doorway, dressing and
/// ceiling chandelier all read cleanly without clipping the gallery slab.
fn find_interior_shot(city: &SynthesizedCity, hero: &EnterableInterior, label: &str) -> Result<ShotCam, String> {
    let xf = hero.transform;
    let _hx = hero.footprint_m[0] * 0.5;
    let hz = hero.footprint_m[1] * 0.5;
    let floor_local = 0.18f32;
    let cyber = xf_is_cyber(hero);
    let desired_eye = if cyber {
        Vec3::new(-2.15f32, floor_local + 1.64, 1.55)
    } else {
        Vec3::new(0.35f32, floor_local + 1.56, 1.36)
    };
    let mut best: Option<(f32, Vec3, Vec3)> = None;
    let lx0 = -4.6f32;
    let lx1 = 4.6f32;
    let lz0 = 1.32f32;
    let lz1 = hz - 1.35;
    for iz in 0..=18 {
        for ix in 0..=28 {
            let cx = lx0 + (ix as f32 / 28.0) * (lx1 - lx0);
            let cz = lz0 + (iz as f32 / 18.0) * (lz1 - lz0);
            let eye_l = Vec3::new(cx, desired_eye.y, cz);
            let eye_w = xf.transform_point3(eye_l);
            if point_hits_collider(&city.colliders, eye_w, 0.26) {
                continue;
            }
            if city.lights.iter().any(|l| l.radius <= 9.6 && (l.position - eye_w).length() < 1.10) {
                continue;
            }
            // Aim between the doorway and the feature wall dressing (neon signs / hearth & banners).
            let tgt_l = if cyber {
                Vec3::new(-1.0, floor_local + 1.50, hz - 0.85)
            } else {
                Vec3::new(-1.15, floor_local + 1.15, hz - 0.55)
            };
            let tgt_w = xf.transform_point3(tgt_l);
            if point_hits_collider(&city.colliders, tgt_w, 0.08) {
                continue;
            }
            let score = (cx - desired_eye.x).abs() * 1.2 + (cz - desired_eye.z).abs() * 1.5;
            if best.as_ref().map_or(true, |(s, _, _)| score < *s) {
                best = Some((score, eye_l, tgt_l));
            }
        }
    }
    let (score, eye_l, tgt_l) = best.ok_or_else(|| format!("{label}: no clear interior camera found"))?;
    let eye = xf.transform_point3(eye_l);
    let target = xf.transform_point3(tgt_l);
    validate_cam(city, label, eye, target, 0.16, 0.06)?;
    let fov: f32 = if cyber { 70.0 } else { 86.0 };
    let cam = Camera::look_at(eye, target, fov.to_radians());
    eprintln!(
        "[{label}] interior eye local ({:.2},{:.2},{:.2}) -> target local ({:.2},{:.2},{:.2}) score {:.2} fov {:.0}",
        eye_l.x, eye_l.y, eye_l.z, tgt_l.x, tgt_l.y, tgt_l.z, score, fov
    );
    Ok(ShotCam { cam, eye, target, fov_deg: fov })
}

fn placeholder_cam(eye: Vec3, target: Vec3, fov_deg: f32) -> ShotCam {
    ShotCam {
        cam: Camera::look_at(eye, target, fov_deg.to_radians()),
        eye,
        target,
        fov_deg,
    }
}

// ------------------------------------------------------------------------------------------------
// Environments & weather
// ------------------------------------------------------------------------------------------------

fn cyber_env(aerial: bool) -> Environment {
    let mut env = Environment::at_time(21.85);
    // Track B3/B5: moody light-polluted megalopolis skyglow + under-lit storm deck (never a black void,
    // never a milky overcast afternoon). Track B2 froxel fog carves visible 3D lamp cones at street level.
    env.fog_density = if aerial { 0.00034 } else { 0.0022 };
    env.cloud_coverage = if aerial { 0.86 } else { 0.76 };
    env.wind = Vec2::new(4.4, 1.7);
    // Brooding midnight aerial exposure (the old +1.85 bias turned the night city into milky daytime);
    // street level keeps the calibrated -0.45 stop look.
    env.exposure_bias = if aerial { -0.55 } else { -0.45 };
    // Deep smoky teal-indigo horizon glow with subtle amber urban tint (not a bright daylight blue band).
    env.horizon_glow_color = Vec3::new(0.10, 0.18, 0.23);
    env.horizon_glow_intensity = if aerial { 0.14 } else { 0.26 };
    env.horizon_glow_falloff = 4.0;
    // Night: the sun is far below the horizon. Zero outer illuminance so the sky keeps a brooding
    // light-polluted urban glow rather than a grey twilight wash.
    env.sun_outer_illuminance = 0.0;
    env.celestial_sun_dir = Vec3::new(0.0, -1.0, 0.0);
    // At night the key light IS the moon: scale both fields together (the old code only scaled the moon
    // sky term, leaving the direct key light at full day-like strength). Aerial moon is cut hard so the
    // towers read as deep charcoal-navy silhouettes with glowing windows and neon strips.
    let moon_scale = if aerial { 0.62 } else { 0.42 };
    env.moon_illuminance *= moon_scale;
    // The neon city is lit by its own signage/lamps + skyglow; drop the direct moon key light so no
    // moon cascades are redrawn every frame (local lamp shadows stay fully active in the 16-tile atlas).
    env.sun_illuminance = Vec3::ZERO;
    // Deep indigo-teal smog zenith grading into a smoky teal horizon haze.
    env.sky_zenith = Vec3::new(0.0007, 0.0018, 0.0042);
    env.sky_horizon = Vec3::new(0.0016, 0.0040, 0.0066);
    env.ground_ambient = Vec3::new(0.0006, 0.0016, 0.0028);
    let fill = Vec3::new(0.22, 0.44, 0.78) * if aerial { 0.0135 } else { 0.0042 };
    // Subtle warm amber urban bounce instead of the old magenta smog wash that tinted concrete walls pink.
    let smog_bounce = Vec3::new(0.88, 0.48, 0.32) * if aerial { 0.00050 } else { 0.00055 };
    env.ambient_fill += fill + smog_bounce;
    for v in &mut env.ambient_cube {
        *v += fill + smog_bounce * 0.6;
    }
    env
}

fn cyber_weather(aerial: bool) -> WeatherState {
    // Track B5: crisp mirror puddles alongside damp cracked photogrammetry asphalt.
    if aerial {
        let mut w = WeatherState::from_params(0.10, 0.0, 0.90, 0.64, 0.0);
        w.fog_boost = 0.00002;
        w.cloud_coverage_override = Some(0.86);
        w.wind_boost = Vec2::new(-1.25, -0.55);
        return w;
    }
    let mut w = WeatherState::from_params(0.55, 0.0, 0.85, 0.58, 0.0);
    w.fog_boost = 0.0010;
    w.cloud_coverage_override = Some(0.76);
    w.wind_boost = Vec2::new(1.0, 0.45);
    w
}

fn fantasy_env() -> Environment {
    // Golden afternoon: sun ~43 deg up in the west, long warm light with short enough building
    // shadows that the cobbled market plaza, terraces and stairways stay richly sunlit.
    let mut env = Environment::at_time(15.35);
    env.fog_density = 0.00010;
    env.cloud_coverage = 0.18;
    env.wind = Vec2::new(2.4, 0.9);
    env.exposure_bias = 0.22;
    // Warm golden-hour sun with a hint of cool sky fill to keep shadows rich, not muddy.
    env.sun_illuminance *= Vec3::new(1.32, 0.96, 0.58);
    // Warm stone-bounce fill so shadowed cobbles/plaza flagstones stay weathered grey-ochre instead
    // of turning cool blue-teal under the blue zenith dome.
    let warm_fill = Vec3::new(3.6, 2.25, 1.05);
    env.ambient_fill += warm_fill;
    for v in &mut env.ambient_cube {
        *v += warm_fill;
    }
    env
}

fn fantasy_env_interior() -> Environment {
    let mut env = fantasy_env();
    env.fog_density = 0.00028;
    env.exposure_bias = 0.72;
    env
}

fn cyber_env_interior() -> Environment {
    let mut env = cyber_env(false);
    env.fog_density = 0.00065;
    env.exposure_bias = -0.32;
    env
}

fn fantasy_weather() -> WeatherState {
    let mut w = WeatherState::preset(WeatherPreset::Clear);
    w.wetness = 0.0;
    w.puddle_level = 0.0;
    w.cloud_coverage_override = Some(0.20);
    w
}

// ------------------------------------------------------------------------------------------------
// Physics walkability verification
// ------------------------------------------------------------------------------------------------

struct Walker {
    ctrl: CharacterController,
    state: CharacterState,
    vy: f32,
}

struct WalkLeg {
    name: String,
    target: Vec3,
}

struct WalkReport {
    legs: Vec<(String, bool, f32, f32, bool)>, // name, reached, final_dist, elevation_gain_along_leg, grounded
    start: Vec3,
    end: Vec3,
    frames: usize,
    nan_count: usize,
    fall_count: usize,
    min_y: f32,
    max_y: f32,
}

fn build_physics_world(city: &SynthesizedCity, height: &dyn Fn(f32, f32) -> f32) -> PhysicsWorld {
    let mut world = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    let hf = make_heightfield(height, 260.0, 131);
    world.set_heightfield(hf, SurfaceKind::Rock);
    for c in &city.colliders {
        world.add_static(
            Obb::new(c.center, c.half_extents, Quat::from_rotation_y(c.yaw)),
            SurfaceKind::Concrete,
            0,
        );
    }
    world
}

fn run_walk(city: &SynthesizedCity, height: &dyn Fn(f32, f32) -> f32, legs: &[WalkLeg]) -> Result<WalkReport, String> {
    let mut world = build_physics_world(city, height);
    let mut ctrl = CharacterController::default();
    ctrl.step_height = 0.42;
    ctrl.snap_to_ground = 0.40;
    let total_half = ctrl.half_height + ctrl.radius + 0.04;
    let start_ground = legs[0].target;
    let mut w = Walker {
        ctrl,
        state: CharacterState::new(start_ground + Vec3::Y * total_half),
        vy: 0.0,
    };
    let dt = 1.0 / 60.0;
    let mut frames = 0usize;
    let nan_count = 0usize;
    let fall_count = 0usize;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    // Settle onto the ground.
    for _ in 0..40 {
        let desired = Vec3::new(0.0, -0.5 * dt, 0.0);
        w.ctrl.move_and_slide(&mut world, &mut w.state, desired, dt);
        frames += 1;
        if !w.state.pos.is_finite() {
            return Err("walker: non-finite position during settle".into());
        }
    }
    min_y = min_y.min(w.state.pos.y);
    max_y = max_y.max(w.state.pos.y);
    let mut leg_results = Vec::new();
    let speed = 3.1f32;
    for leg in &legs[1..] {
        let mut arrived = false;
        let mut t_sec = 0.0f32;
        let max_secs = 75.0f32;
        let leg_start_y = w.state.pos.y;
        let mut leg_max_y = w.state.pos.y;
        let mut stalled = 0.0f32;
        let mut last_xz = Vec2::new(w.state.pos.x, w.state.pos.z);
        let mut trace: std::collections::VecDeque<String> = std::collections::VecDeque::new();
        while t_sec < max_secs {
            let p = w.state.pos;
            let d = Vec2::new(leg.target.x - p.x, leg.target.z - p.z);
            let dist = d.length();
            if dist < 0.42 {
                arrived = true;
                break;
            }
            let dir = d / dist.max(1e-5);
            if w.state.grounded {
                w.vy = -1.2;
            } else {
                w.vy = (w.vy - 20.0 * dt).max(-7.0);
            }
            let horiz = (speed * dt).min(dist);
            let desired = Vec3::new(dir.x * horiz, w.vy * dt, dir.y * horiz);
            w.ctrl.move_and_slide(&mut world, &mut w.state, desired, dt);
            if trace.len() >= 12 {
                trace.pop_front();
            }
            trace.push_back(format!(
                "p=({:.2},{:.3},{:.2}) gnd={} vy={:.2} moved=({:.3},{:.3},{:.3}) wall={:?}",
                w.state.pos.x,
                w.state.pos.y,
                w.state.pos.z,
                w.state.grounded,
                w.vy,
                w.state.moved.x,
                w.state.moved.y,
                w.state.moved.z,
                w.state.hit_wall
            ));
            frames += 1;
            t_sec += dt;
            if !w.state.pos.is_finite() {
                return Err(format!("walker: NaN at leg '{}' ({} frames)", leg.name, frames));
            }
            let ground_ref = height(w.state.pos.x, w.state.pos.z);
            if w.state.pos.y < ground_ref - 2.0 || w.state.pos.y < leg.target.y - 4.0 {
                return Err(format!(
                    "walker: fell through floor at leg '{}' pos {:?} ground {:.2}",
                    leg.name, w.state.pos, ground_ref
                ));
            }
            min_y = min_y.min(w.state.pos.y);
            max_y = max_y.max(w.state.pos.y);
            leg_max_y = leg_max_y.max(w.state.pos.y);
            let xz = Vec2::new(w.state.pos.x, w.state.pos.z);
            if (xz - last_xz).length() < 0.004 {
                stalled += dt;
                if stalled > 2.5 {
                    break;
                }
            } else {
                stalled = 0.0;
                last_xz = xz;
            }
        }
        let final_dist = (Vec2::new(leg.target.x - w.state.pos.x, leg.target.z - w.state.pos.z)).length();
        let gain = w.state.pos.y - leg_start_y;
        leg_results.push((leg.name.clone(), arrived, final_dist, gain, w.state.grounded));
        let _ = leg_max_y;
        if !arrived && final_dist > 0.8 {
            let mut near: Vec<String> = Vec::new();
            for c in &city.colliders {
                let dx = c.center.x - w.state.pos.x;
                let dz = c.center.z - w.state.pos.z;
                if dx * dx + dz * dz < 20.0 && c.center.y + c.half_extents.y > w.state.pos.y - 2.5 && c.center.y - c.half_extents.y < w.state.pos.y + 2.5 {
                    near.push(format!(
                        "c=({:.2},{:.2},{:.2}) h=({:.2},{:.2},{:.2}) yaw={:.2} top={:.2}",
                        c.center.x,
                        c.center.y,
                        c.center.z,
                        c.half_extents.x,
                        c.half_extents.y,
                        c.half_extents.z,
                        c.yaw,
                        c.center.y + c.half_extents.y
                    ));
                }
            }
            let mut pens = Vec::new();
            world.capsule_contacts(w.state.pos, w.ctrl.radius, w.ctrl.half_height, w.ctrl.filter, &mut pens);
            let ray_hit = world.raycast(nocturne_core::Ray::new(w.state.pos, Vec3::NEG_Y), 3.0, w.ctrl.filter);
            let mut pd = String::new();
            for p in &pens {
                pd.push_str(&format!(" pen(depth={:.3},normal={:?},point={:?})", p.depth, p.normal, p.point));
            }
            let cast_down = world.capsule_cast(w.state.pos, w.ctrl.radius + w.ctrl.skin, w.ctrl.half_height, Vec3::NEG_Y, 0.5, w.ctrl.filter);
            return Err(format!(
                "walker: stuck on leg '{}' at {:?} target {:?} dist {:.2} (grounded {}) near colliders [{}] contacts [{}] ray [{:?}] cast_down [{:?}] trace [{}]",
                leg.name,
                w.state.pos,
                leg.target,
                final_dist,
                w.state.grounded,
                near.join(" | "),
                pd,
                ray_hit.map(|r| (r.t, r.normal)),
                cast_down.map(|r| (r.t, r.normal)),
                trace.into_iter().collect::<Vec<_>>().join("; ")
            ));
        }
    }
    Ok(WalkReport {
        legs: leg_results,
        start: start_ground,
        end: w.state.pos,
        frames,
        nan_count,
        fall_count,
        min_y,
        max_y,
    })
}

// ------------------------------------------------------------------------------------------------
// Walk paths for both cities (real street -> curb -> plaza -> grand stairs -> doorway -> interior)
// ------------------------------------------------------------------------------------------------

struct CurbCrossing {
    street: Vec3,
    street_yaw: f32,
    sidewalk: Vec3,
}

fn find_curb_crossing_near(
    city: &SynthesizedCity,
    _height: &dyn Fn(f32, f32) -> f32,
    center: Vec3,
    approach: Vec3,
    max_radius: f32,
) -> Option<CurbCrossing> {
    let mut best: Option<(f32, CurbCrossing)> = None;
    for sw in city.walkable_waypoints.iter().filter(|w| w.kind == WaypointKind::Sidewalk) {
        let d_sw = (sw.position.xz() - center.xz()).length();
        if d_sw > max_radius {
            continue;
        }
        if !line_clear_for_walker(city, sw.position, approach, 0.30) {
            continue;
        }
        for st in city.walkable_waypoints.iter().filter(|w| w.kind == WaypointKind::Street) {
            let d_st = (st.position.xz() - sw.position.xz()).length();
            if !(1.8..=18.0).contains(&d_st) {
                continue;
            }
            if !line_clear_for_walker(city, st.position, sw.position, 0.38) {
                continue;
            }
            if point_hits_collider(&city.colliders, sw.position + Vec3::Y, 0.30) {
                continue;
            }
            let score = d_sw + (st.position.xz() - center.xz()).length() * 0.4;
            if best.as_ref().map_or(true, |(s, _)| score < *s) {
                best = Some((
                    score,
                    CurbCrossing {
                        street: st.position,
                        street_yaw: st.yaw,
                        sidewalk: sw.position,
                    },
                ));
            }
        }
    }
    best.map(|(_, c)| c)
}

fn line_clear_for_walker(city: &SynthesizedCity, a: Vec3, b: Vec3, pad: f32) -> bool {
    let len = (Vec2::new(b.x - a.x, b.z - a.z)).length();
    let steps = ((len / 0.35).ceil() as usize).max(1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let p = a.lerp(b, t) + Vec3::Y * 0.95;
        if city.colliders.iter().any(|c| collider_contains(c, p, pad)) {
            return false;
        }
    }
    true
}

fn cyber_walk_legs(scene: &CityScene) -> Result<Vec<WalkLeg>, String> {
    let city = &scene.city;
    let h = cyber_height;
    let hero = city
        .hero_enterables
        .iter()
        .find(|h| h.archetype.contains("Lobby"))
        .or_else(|| city.hero_enterables.first())
        .ok_or("cyber: no hero enterable")?;
    let approach = hero.waypoints[0];
    let inside = hero.waypoints[1];
    let crossing = find_curb_crossing_near(city, &h, approach, approach, 48.0)
        .ok_or("cyber: no clear curb crossing near lobby")?;
    let st = crossing.street;
    let st_yaw = crossing.street_yaw;
    let sw = crossing.sidewalk;
    let mut legs = Vec::new();
    legs.push(WalkLeg { name: "street_start_near_lobby".into(), target: st });
    legs.push(WalkLeg { name: "sidewalk_curb".into(), target: sw });
    legs.push(WalkLeg { name: "sidewalk_front_of_lobby".into(), target: approach });
    legs.push(WalkLeg { name: "hero0_doorway_approach".into(), target: approach });
    legs.push(WalkLeg { name: "hero0_inside_lobby".into(), target: inside });
    legs.push(WalkLeg { name: "exit_doorway".into(), target: approach });
    legs.push(WalkLeg { name: "exit_sidewalk".into(), target: sw });
    legs.push(WalkLeg { name: "exit_street".into(), target: st });
    // Walk 14 m along the boulevard lane (both directions sampled for a clear run).
    let dir = Vec3::new(st_yaw.cos(), 0.0, -st_yaw.sin());
    let mut advanced = false;
    for sign in [1.0f32, -1.0] {
        let target = st + dir * sign * 14.0;
        let tx = target.x;
        let tz = target.z;
        let ty = h(tx, tz) + 0.058;
        let target = Vec3::new(tx, ty, tz);
        if line_clear_for_walker(city, st, target, 0.42) {
            legs.push(WalkLeg { name: "boulevard_walk_east".into(), target });
            advanced = true;
            break;
        }
    }
    if !advanced {
        let dir2 = Vec3::new(-st_yaw.sin(), 0.0, -st_yaw.cos());
        let target = st + dir2 * 10.0;
        let target = Vec3::new(target.x, h(target.x, target.z) + 0.058, target.z);
        legs.push(WalkLeg { name: "boulevard_walk_lane".into(), target });
    }
    Ok(legs)
}

fn fantasy_walk_legs(scene: &CityScene) -> Result<Vec<WalkLeg>, String> {
    let city = &scene.city;
    let mut legs = Vec::new();
    let start_z = 226.0f32;
    let start = Vec3::new(0.0, fantasy_ground_y(0.0, start_z) + 0.058, start_z);
    legs.push(WalkLeg { name: "gatehouse_avenue_start".into(), target: start });
    let waypoints = [
        ("lower_ward_avenue", 204.0f32),
        ("lower_ward_mid", 188.0f32),
        ("lower_ward_approach", 180.0f32),
        ("lower_stair_foot", 174.0f32),
        ("lower_stair_mid", 166.0f32),
        ("lower_stair_top", 158.0f32),
        ("middle_terrace_south", 150.0f32),
        ("middle_terrace_mid", 130.0f32),
        ("middle_terrace_north", 110.0f32),
        ("upper_stair_foot", 100.0f32),
        ("upper_stair_mid", 88.0f32),
        ("upper_stair_top", 82.0f32),
        ("upper_avenue", 70.0f32),
        ("upper_avenue_north", 50.0f32),
        ("upper_avenue_plaza_edge", 36.0f32),
    ];
    for (name, z) in waypoints {
        let y = fantasy_ground_y(0.0, z) + 0.06;
        legs.push(WalkLeg {
            name: name.into(),
            target: Vec3::new(0.0, y, z),
        });
    }
    let entrance = city
        .walkable_waypoints
        .iter()
        .find(|w| w.kind == WaypointKind::Landmark)
        .map(|w| w.position)
        .unwrap_or(Vec3::new(0.0, fantasy_ground_y(0.0, 26.0) + 0.06, 26.0));
    legs.push(WalkLeg {
        name: "cathedral_forecourt".into(),
        target: Vec3::new(0.0, fantasy_ground_y(0.0, 32.0) + 0.06, 32.0),
    });
    legs.push(WalkLeg {
        name: "landmark_entrance".into(),
        target: entrance,
    });
    let top_step = city
        .walkable_waypoints
        .iter()
        .filter(|w| w.kind == WaypointKind::Stairway)
        .max_by(|a, b| a.position.y.total_cmp(&b.position.y))
        .map(|w| w.position)
        .ok_or("fantasy: no stairway waypoints")?;
    legs.push(WalkLeg {
        name: "cathedral_grand_steps_top".into(),
        target: top_step,
    });
    Ok(legs)
}

fn verify_walkability(scene: &CityScene, legs: &[WalkLeg], label: &str) -> Result<WalkReport, String> {
    let height: fn(f32, f32) -> f32 = match scene.kind {
        CityKind::Cyber => cyber_height,
        CityKind::Fantasy => fantasy_height,
    };
    let rep = run_walk(&scene.city, &height, legs)?;
    eprintln!(
        "[{label}] WALKABILITY OK: {} frames ({:.1} s sim), 0 NaN, 0 falls, elevation {:.2} -> {:.2} m (climb {:.2} m, range {:.2}..{:.2} m)",
        rep.frames,
        rep.frames as f32 / 60.0,
        rep.start.y,
        rep.end.y,
        rep.end.y - rep.start.y,
        rep.min_y,
        rep.max_y
    );
    for (name, reached, dist, gain, grounded) in &rep.legs {
        eprintln!(
            "[{label}]   leg {:<32} reached={} final_dist={:.2} m elev_gain={:+.2} m grounded={}",
            name, reached, dist, gain, grounded
        );
    }
    Ok(rep)
}

// ------------------------------------------------------------------------------------------------
// Videos
// ------------------------------------------------------------------------------------------------

fn ffmpeg_spawn(mp4_path: &str) -> Result<std::process::Child, String> {
    Command::new("nice")
        .args([
            "-n",
            "10",
            "ffmpeg",
            "-y",
            "-loglevel",
            "error",
            "-f",
            "rawvideo",
            "-pixel_format",
            "rgba",
            "-video_size",
            &format!("{VID_W}x{VID_H}"),
            "-framerate",
            "30",
            "-i",
            "-",
            "-c:v",
            "libx264",
            "-preset",
            "medium",
            "-crf",
            "17",
            "-pix_fmt",
            "yuv420p",
            "-r",
            "30",
            "-movflags",
            "+faststart",
            mp4_path,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("spawn ffmpeg: {e}"))
}

// ------------------------------------------------------------------------------------------------
// Shot definitions per city
// ------------------------------------------------------------------------------------------------

struct CyberShots {
    aerial: ShotCam,
    street: ShotCam,
    skybridge: ShotCam,
    viaduct: ShotCam,
    interior: ShotCam,
}

struct FantasyShots {
    aerial: ShotCam,
    avenue: ShotCam,
    plaza: ShotCam,
    interior: ShotCam,
}

fn cyber_shots(scene: &CityScene) -> Result<CyberShots, String> {
    let city = &scene.city;
    // 1) Elevated 3/4 aerial drone over the dense 500x500 m neon metropolis, looking across the
    //    lit district towards the distant megalopolis skyline ring and storm deck.
    let mut aerial: Option<ShotCam> = None;
    for (ex, ey, ez, tx, ty, tz, fov) in [
        (112.0f32, 126.0f32, 132.0f32, 0.0f32, 66.0f32, -24.0f32, 60.0f32),
        (142.0, 122.0, 168.0, 0.0, 62.0, -22.0, 60.0),
        (88.0, 132.0, 152.0, 0.0, 68.0, -20.0, 62.0),
        (176.0, 126.0, 194.0, 0.0, 58.0, -20.0, 58.0),
    ] {
        let eye = Vec3::new(ex, ey, ez);
        let target = Vec3::new(tx, ty, tz);
        if validate_cam(city, "cyber_aerial", eye, target, 1.5, 1.5).is_ok() {
            aerial = Some(placeholder_cam(eye, target, fov));
            break;
        }
    }
    let aerial = aerial.unwrap_or_else(|| placeholder_cam(Vec3::new(206.0, 132.0, 226.0), Vec3::new(0.0, 36.0, -4.0), 52.0));
    validate_cam(city, "cyber_aerial", aerial.eye, aerial.target, 1.0, 1.0)?;

    // 2) True first-person perspective (FPP, 1.75 m eye height) standing on the rain-slicked boulevard
    //    sidewalk: wet asphalt puddle reflections, parked spinner AV, steaming ramen kiosk, towering
    //    3D parallax-glass skyscrapers, and the sculpted beveled monorail gliding overhead!
    let mut street: Option<ShotCam> = None;
    for (ex, ez, lift, tx, ty, tz, fov) in [
        (43.8f32, 145.2f32, 1.75f32, 47.2f32, 5.4f32, 100.0f32, 66.0f32),
        (44.2, 145.0, 1.75, 47.0, 5.2, 100.0, 66.0),
        (45.2, 148.0, 1.78, 47.8, 5.6, 104.0, 66.0),
        (42.7, 154.0, 3.2, 47.0, 6.8, 112.0, 66.0),
    ] {
        let eye = Vec3::new(ex, cyber_height(ex, ez) + lift, ez);
        let target = Vec3::new(tx, cyber_height(tx, tz) + ty, tz);
        if validate_cam(city, "cyber_boulevard_street", eye, target, 0.12, 0.12).is_ok()
            && check_no_overlap_buildings(city, "cyber_boulevard_street", eye, 1.0).is_ok()
        {
            street = Some(placeholder_cam(eye, target, fov));
            break;
        }
    }
    let street = street.ok_or("cyber: no clear boulevard street camera found")?;
    validate_cam(city, "cyber_boulevard_street", street.eye, street.target, 0.12, 0.12)?;

    // 3) Dense narrow neon alley under overhead conduits & an anchored skybridge.
    let bridges = collect_skybridges(city);
    let alley_conduit_kit = city
        .kit_meshes
        .iter()
        .position(|k| k.name.starts_with("overhead_conduit"));
    let mut conduit_spots: Vec<Vec2> = Vec::new();
    if let Some(kidx) = alley_conduit_kit {
        for inst in &city.instances {
            if inst.kit_mesh != kidx {
                continue;
            }
            let (scale, _rot, pos) = inst.transform.to_scale_rotation_translation();
            if scale.x < 0.62 {
                conduit_spots.push(Vec2::new(pos.x, pos.z));
            }
        }
    }
    let alley_wps: Vec<&nocturne_procgen::grammar::WalkWaypoint> = city
        .walkable_waypoints
        .iter()
        .filter(|w| w.kind == WaypointKind::Alley)
        .collect();
    let mut best: Option<(f32, Vec3, Vec3)> = None;
    for w in &alley_wps {
        let eye = Vec3::new(
            w.position.x,
            cyber_height(w.position.x, w.position.z) + 1.76,
            w.position.z,
        );
        if point_hits_collider(&city.colliders, eye, 0.16) {
            continue;
        }
        let dir = Vec2::new(w.yaw.cos(), -w.yaw.sin());
        let perp = Vec2::new(-dir.y, dir.x);
        let mut ahead_conduit: Option<f32> = None;
        for sp in &conduit_spots {
            let rel = *sp - Vec2::new(eye.x, eye.z);
            let fwd = rel.dot(dir);
            let lat = rel.dot(perp).abs();
            if fwd > 4.0 && fwd < 19.0 && lat < 2.4 {
                ahead_conduit = Some(ahead_conduit.map_or(fwd, |f| f.min(fwd)));
            }
        }
        let Some(cfwd) = ahead_conduit else { continue };
        // Must actually be a tight alley (tall walls close on both sides).
        let side_probe_l = eye + Vec3::new(-perp.x, 0.6, -perp.y) * 3.1;
        let side_probe_r = eye + Vec3::new(perp.x, 0.6, perp.y) * 3.1;
        let wall_l = city
            .colliders
            .iter()
            .any(|c| c.half_extents.y > 2.5 && collider_contains(c, side_probe_l, 0.2));
        let wall_r = city
            .colliders
            .iter()
            .any(|c| c.half_extents.y > 2.5 && collider_contains(c, side_probe_r, 0.2));
        if !(wall_l && wall_r) {
            continue;
        }
        let d3 = Vec3::new(dir.x, 0.0, dir.y);
        let look = eye + d3 * 14.0 + Vec3::Y * 3.2;
        let target = if let Some((bc, _)) = bridges
            .iter()
            .filter(|(c, _)| {
                let rel = Vec3::new(c.x - eye.x, 0.0, c.z - eye.z);
                let fwd = rel.dot(d3);
                fwd > 8.0 && fwd < 32.0 && c.y > eye.y + 5.0
            })
            .min_by(|a, b| {
                let fa = Vec3::new(a.0.x - eye.x, 0.0, a.0.z - eye.z).dot(d3);
                let fb = Vec3::new(b.0.x - eye.x, 0.0, b.0.z - eye.z).dot(d3);
                fa.total_cmp(&fb)
            })
        {
            look.lerp(Vec3::new(bc.x, bc.y - 2.5, bc.z), 0.28)
        } else {
            look
        };
        let score = cfwd * 0.15 + (eye.xz().length() - 100.0).abs() * 0.04;
        if best.as_ref().map_or(true, |(s, _, _)| score < *s) {
            best = Some((score, eye, target));
        }
    }
    let (eye, target) = if let Some((_, e, t)) = best {
        (e, t)
    } else {
        let w = alley_wps.first().ok_or("cyber: no alley waypoints")?;
        let eye = Vec3::new(w.position.x, cyber_height(w.position.x, w.position.z) + 1.76, w.position.z);
        let dir = Vec3::new(w.yaw.cos(), 0.0, -w.yaw.sin());
        let target = eye + dir * 16.0 + Vec3::Y * 3.5;
        (eye, target)
    };
    let skybridge = placeholder_cam(eye, target, 78.0);
    validate_cam(city, "cyber_skybridge_alley", skybridge.eye, skybridge.target, 0.14, 0.12)?;
    check_no_overlap_buildings(city, "cyber_skybridge_alley", skybridge.eye, 1.0)?;

    // 4) Elevated highway / monorail viaduct overpass: deck, piers, monorail and neon canyon in one frame.
    let mut viaduct: Option<ShotCam> = None;
    for (ex, ey, ez, tx, ty, tz, fov) in [
        (51.6f32, 2.6f32, 139.5f32, 47.8f32, 9.6f32, 108.0f32, 64.0f32),
        (44.6, 3.2, 143.0, 48.2, 9.8, 110.0, 66.0),
        (52.2, 3.6, 130.0, 47.6, 9.4, 100.0, 66.0),
        (44.4, 2.2, 152.0, 48.0, 8.8, 120.0, 68.0),
    ] {
        let eye = Vec3::new(ex, cyber_height(ex, ez) + ey, ez);
        let target = Vec3::new(tx, cyber_height(tx, tz) + ty, tz);
        if validate_cam(city, "cyber_viaduct_overpass", eye, target, 0.14, 0.20).is_ok()
            && check_no_overlap_buildings(city, "cyber_viaduct_overpass", eye, 1.0).is_ok()
        {
            viaduct = Some(placeholder_cam(eye, target, fov));
            break;
        }
    }
    let viaduct = viaduct.unwrap_or_else(|| {
        let eye = Vec3::new(44.3, cyber_height(44.3, 137.5) + 6.0, 137.5);
        let target = Vec3::new(48.0, cyber_height(48.0, 106.0) + 10.2, 106.0);
        placeholder_cam(eye, target, 64.0)
    });
    validate_cam(city, "cyber_viaduct_overpass", viaduct.eye, viaduct.target, 0.10, 0.12)?;

    // 5) Sheltered dry corporate lobby looking out through the open doorway at the wet neon street.
    let hero_idx = city
        .hero_enterables
        .iter()
        .position(|h| h.archetype.contains("Lobby"))
        .unwrap_or(0);
    let interior = find_interior_shot(city, &city.hero_enterables[hero_idx], "cyber_interior_lobby")?;
    Ok(CyberShots { aerial, street, skybridge, viaduct, interior })
}

/// True if direct golden-hour sun reaches the ground at `p` (no building casts a shadow over it).
fn sunlit_from(city: &SynthesizedCity, p: Vec2, height: &dyn Fn(f32, f32) -> f32, sun_h: Vec2, sun_el: f32) -> bool {
    let gy = height(p.x, p.y);
    let tan_el = sun_el.tan();
    let max_d = 90.0f32;
    let dir = sun_h.normalize_or_zero();
    if dir.length_squared() < 0.5 {
        return true;
    }
    for b in &city.buildings {
        let c = Vec2::new(b.center[0], b.center[1]);
        let rel = c - p;
        let (s, co) = b.yaw.sin_cos();
        // World -> building local (matches the engine's rot_y convention).
        let lo_x = rel.x * co - rel.y * s;
        let lo_z = rel.x * s + rel.y * co;
        let dh_x = dir.x * co - dir.y * s;
        let dh_z = dir.x * s + dir.y * co;
        let hx = b.footprint_m[0] * 0.5;
        let hz = b.footprint_m[1] * 0.5;
        let mut tmin = 0.0f32;
        let mut tmax = max_d;
        let mut miss = false;
        for (o, d, h) in [(lo_x, dh_x, hx), (lo_z, dh_z, hz)] {
            if d.abs() < 1e-5 {
                if o.abs() > h {
                    miss = true;
                }
            } else {
                let t1 = (-h - o) / d;
                let t2 = (h - o) / d;
                tmin = tmin.max(t1.min(t2));
                tmax = tmax.min(t1.max(t2));
            }
        }
        if !miss && tmin <= tmax && tmin < max_d {
            // height_m is wall height; gable roofs/spires add ~3-4 m above it.
            let top = b.base_y + b.height_m + 3.4;
            if top > gy + tmin.max(0.05) * tan_el + 0.2 {
                return false;
            }
        }
    }
    true
}

fn fantasy_shots(scene: &CityScene) -> Result<FantasyShots, String> {
    let city = &scene.city;
    let env = fantasy_env();
    // 1) Sweeping golden-hour aerial across the dense 3-tier terraced walled kingdom.
    let aerial = placeholder_cam(
        Vec3::new(212.0, 148.0, 268.0),
        Vec3::new(0.0, 44.0, 26.0),
        47.0,
    );
    validate_cam(city, "fantasy_kingdom_aerial", aerial.eye, aerial.target, 1.0, 1.0)?;

    // 2) Eye-level royal avenue looking up the grand stone stairways to the Gothic cathedral.
    let eye = Vec3::new(0.0, fantasy_ground_y(0.0, 200.0) + 1.75, 200.0);
    let target = Vec3::new(0.0, 42.0, 17.0);
    let avenue = placeholder_cam(eye, target, 66.0);
    validate_cam(city, "fantasy_grand_avenue", avenue.eye, avenue.target, 0.12, 0.12)?;
    check_no_overlap_buildings(city, "fantasy_grand_avenue", avenue.eye, 1.0)?;

    // 3) Cobbled fountain market plaza close-up with stalls, carts, barrels, braziers and townhouses.
    let (pc, _pr) = find_secondary_plaza(city).ok_or("fantasy: secondary plaza waypoints not found")?;
    let sun_h = Vec3::new(env.sun_dir.x, 0.0, env.sun_dir.z).normalize_or_zero();
    let gy = fantasy_height(pc.x, pc.y);
    let target = Vec3::new(pc.x, gy + 0.085 + 3.10, pc.y);
    let sun_el = env.sun_dir.y.clamp(0.05, 0.995).asin();
    let sun_h2 = Vec2::new(sun_h.x, sun_h.z);
    let mut best: Option<(f32, Vec3)> = None;
    for k in 0..96 {
        let a = k as f32 * std::f32::consts::TAU / 96.0;
        for ri in 0..8 {
            let r = 9.4 + ri as f32 * 0.22;
            let ex = pc.x + a.cos() * r;
            let ez = pc.y + a.sin() * r;
            let eye = Vec3::new(ex, fantasy_height(ex, ez) + 0.16 + 1.80, ez);
            if point_hits_collider(&city.colliders, eye, 0.30) {
                continue;
            }
            // Sunlit fraction along the camera->fountain sight line: prefer compositions where
            // direct golden-hour sun lights the foreground cobbles and the fountain instead of
            // sitting in a long townhouse shadow.
            let mut lit = 0usize;
            for si in 0..=6 {
                let tt = si as f32 / 6.0;
                let qx = ex + (pc.x - ex) * tt;
                let qz = ez + (pc.y - ez) * tt;
                if sunlit_from(city, Vec2::new(qx, qz), &fantasy_height, sun_h2, sun_el) {
                    lit += 1;
                }
            }
            let lit_frac = lit as f32 / 7.0;
            let mut los_ok = true;
            for s in 1..=22 {
                let p = eye.lerp(target, s as f32 / 22.0);
                if point_hits_collider(&city.colliders, p, 0.11) {
                    los_ok = false;
                    break;
                }
            }
            if !los_ok {
                continue;
            }
            let to_eye = Vec3::new(eye.x - target.x, 0.0, eye.z - target.z).normalize_or_zero();
            let sun_align = to_eye.dot(sun_h);
            // Balance sunlit square + front-lit golden facades + a comfortable framing distance showing full sentinel wings.
            let score = -sun_align * 0.9 + (1.0 - lit_frac) * 4.2 + (r - 10.2).abs() * 0.45 + 0.10 * ((a - 0.5).sin());
            if best.as_ref().map_or(true, |(s, _)| score < *s) {
                best = Some((score, eye));
            }
        }
    }
    let (pscore, peye) = best.ok_or("fantasy: no clear plaza camera found")?;
    let plaza = placeholder_cam(peye, target, 66.0);
    validate_cam(city, "fantasy_plaza_market", plaza.eye, plaza.target, 0.20, 0.10)?;
    eprintln!(
        "[fantasy_plaza_market] center ({:.1},{:.1}) eye ({:.1},{:.1},{:.1}) score {:.2}",
        pc.x, pc.y, peye.x, peye.y, peye.z, pscore
    );

    // 4) Furnished royal guild hall looking out through the doorway onto the sunlit cobbled street.
    let hero_idx = city
        .hero_enterables
        .iter()
        .position(|h| h.archetype.contains("Guild"))
        .unwrap_or(0);
    let interior = find_interior_shot(city, &city.hero_enterables[hero_idx], "fantasy_interior_hall")?;
    Ok(FantasyShots { aerial, avenue, plaza, interior })
}

// ------------------------------------------------------------------------------------------------
// Telemetry helpers
// ------------------------------------------------------------------------------------------------

fn fmt_passes(st: &FrameStats) -> String {
    let wanted = [
        pass_names::SHADOWS,
        pass_names::PREPASS,
        pass_names::GTAO,
        pass_names::CLUSTERS,
        pass_names::ATMOSPHERE,
        pass_names::FORWARD,
        pass_names::SKY,
        pass_names::CLOUDS,
        pass_names::SHAFTS,
        pass_names::VOLUMETRIC_FOG,
        pass_names::HIZ,
        pass_names::SSR,
        pass_names::TRANSPARENT,
        pass_names::WEATHER,
        pass_names::TAA,
        pass_names::BLOOM,
        pass_names::POST,
    ];
    let mut parts = Vec::new();
    for name in wanted {
        if let Some(p) = st.passes.iter().find(|p| p.name == name) {
            if let Some(ms) = p.gpu_ms {
                parts.push(format!("{name} {ms:.2}ms"));
            }
        }
    }
    parts.join(" | ")
}

fn fmt_stats(st: &FrameStats) -> String {
    let fps = if st.gpu_ms > 1e-4 { 1000.0 / st.gpu_ms } else { 0.0 };
    format!(
        "size {}x{} | render {}x{} | GPU {:.2} ms ({:.1} FPS) | CPU {:.2} ms | draw_calls {} | triangles {} (main_view {}) | instances {} drawn / {} culled | batches {} | lights {} | timing={} | passes: {}",
        st.output_size.0,
        st.output_size.1,
        st.render_size.0,
        st.render_size.1,
        st.gpu_ms,
        fps,
        st.cpu_ms,
        st.draw_calls,
        st.triangles,
        st.triangles_main_view,
        st.instances_drawn,
        st.instances_culled,
        st.batches,
        st.lights,
        st.gpu_timing_available,
        fmt_passes(st)
    )
}

fn median_f32(mut v: Vec<f32>) -> f32 {
    v.sort_by(|a, b| a.total_cmp(b));
    if v.is_empty() {
        0.0
    } else {
        v[v.len() / 2]
    }
}

fn local_box(m: &mut MeshData, center: Vec3, half: Vec3) {
    m.merge_xf(&prims::box_(half), &Mat4::from_translation(center));
}

fn local_cyl(m: &mut MeshData, center: Vec3, radius: f32, height: f32, segs: usize) {
    m.merge_xf(&prims::cylinder(radius, height, segs, 0.04), &Mat4::from_translation(center));
}

fn upload_local_part(
    renderer: &mut Renderer,
    scene: &mut CityScene,
    mesh: &mut MeshData,
    mat: MaterialId,
    xf: Mat4,
    tint: [f32; 4],
    unlit: bool,
) {
    mesh.fill_missing();
    mesh.recompute_tangents();
    let id = renderer.upload_mesh(mesh);
    let mut mi = MeshInstance::new(id, mat, xf);
    mi.tint = tint;
    mi.emissive = if unlit { 0.20 } else { 1.0 };
    mi.flags = if unlit { InstanceFlags::UNLIT } else { InstanceFlags::CAST_SHADOW };
    scene.instances.push(mi);
}

/// Adds arcade/lobby neon dressing to the featured cyberpunk corporate lobby (world-facing interior).
fn dress_cyber_lobby(renderer: &mut Renderer, scene: &mut CityScene) {
    let Some(hero) = scene.city.hero_enterables.iter().find(|h| h.archetype.contains("Lobby")).or_else(|| scene.city.hero_enterables.first()).cloned() else { return };
    let xf = hero.transform;
    let hx = hero.footprint_m[0] * 0.5;
    let hz = hero.footprint_m[1] * 0.5;
    let iz1 = hz - 0.44;
    let ix1 = hx - 0.44;
    let floor = 0.18f32;
    let mats = scene.palette_mats.clone();
    if mats.len() < 13 {
        return;
    }
    let metal = mats[12];
    let steel = mats[1];
    let magenta = mats[3];
    let cyan = mats[8];

    let mut frame = MeshData::default();
    let mut mag = MeshData::default();
    let mut cy = MeshData::default();
    let mut steel_m = MeshData::default();
    // Track B4 signage atlas cards replace the old procedural pseudo-kanji wall/arcade screens.
    let mut atlas_local = MeshData::default();
    let atlas_layout = SignageAtlasLayout::grid(4, 4, [1.0, 1.0, 1.0]);
    // Subtle recessed cool-cyan floor trim strips (sleek dark polished slate lobby).
    let mut floor_trim = MeshData::default();

    // Wall displays flanking the doorway: far more screen real estate with full-tile UI.
    for (sx, half_w, mesh_kind) in [(-3.95f32, 1.78f32, 0u8), (3.95, 1.78, 1)] {
        let cy0 = floor + 2.72;
        let zf = iz1 - 0.115;
        // Slight inward-facing tilt (5 degrees) toward the room center so both displays read from the doorway.
        let tilt = if sx < 0.0 { 0.09 } else { -0.09 };
        let _ = tilt;
        let _ = half_w;
        let slot = if mesh_kind == 0 { 0usize } else { 5usize };
        push_sign_face_xy(
            &mut atlas_local,
            zf,
            -1.0,
            sx,
            cy0,
            1.46,
            atlas_layout.uv_for_slot(slot),
            [1.0, 1.0, 1.0, 1.0],
        );
        // Recessed square frame bars around each atlas lightbox.
        let half_w = 0.82f32;
        let half_h = 0.82f32;
        for dy in [-half_h - 0.085f32, half_h + 0.085] {
            local_box(&mut frame, Vec3::new(sx, cy0 + dy, iz1 - 0.10), Vec3::new(half_w + 0.15, 0.085, 0.075));
        }
        for dx in [-half_w - 0.075f32, half_w + 0.075] {
            local_box(&mut frame, Vec3::new(sx + dx, cy0, iz1 - 0.10), Vec3::new(0.085, half_h + 0.16, 0.075));
        }
        // Thin glowing accent trim under each display.
        let trim = if mesh_kind == 0 { &mut cy } else { &mut mag };
        local_box(trim, Vec3::new(sx, cy0 - half_h - 0.20, iz1 - 0.085), Vec3::new(half_w - 0.05, 0.022, 0.02));
    }
    // Header marquee + vertical door strips.
    local_box(&mut cy, Vec3::new(0.0, floor + 3.32, iz1 - 0.07), Vec3::new(1.55, 0.085, 0.035));
    local_box(&mut frame, Vec3::new(0.0, floor + 3.32, iz1 - 0.10), Vec3::new(1.68, 0.145, 0.04));
    for sx in [-1.55f32, 1.55] {
        local_box(&mut mag, Vec3::new(sx, floor + 1.95, iz1 - 0.07), Vec3::new(0.04, 1.05, 0.03));
        local_box(&mut frame, Vec3::new(sx, floor + 1.95, iz1 - 0.095), Vec3::new(0.085, 1.14, 0.035));
    }
    // Reception beam / soffit light across the ceiling edge near the front wall.
    local_box(&mut frame, Vec3::new(0.0, floor + 4.15, iz1 - 0.45), Vec3::new(hx - 0.6, 0.10, 0.24));
    local_box(&mut cy, Vec3::new(0.0, floor + 4.04, iz1 - 0.45), Vec3::new(hx - 0.9, 0.024, 0.12));

    // Two arcade cabinets against the right-front wall facing into the room.
    let cabs = [(4.55f32, 0u8), (5.30, 1u8)];
    for (cz, kind) in cabs {
        let cx = ix1 - 0.48;
        local_box(&mut frame, Vec3::new(cx, floor + 0.95, cz), Vec3::new(0.34, 0.95, 0.36));
        local_box(&mut steel_m, Vec3::new(cx - 0.36, floor + 0.78, cz), Vec3::new(0.05, 0.55, 0.30));
        // Square atlas screen card facing into the room (-X).
        let fx = cx - 0.402;
        let slot = if kind == 0 { 13usize } else { 7usize };
        push_sign_face_yz(
            &mut atlas_local,
            fx,
            -1.0,
            floor + 1.265,
            cz,
            0.50,
            atlas_layout.uv_for_slot(slot),
            [1.0, 1.0, 1.0, 1.0],
        );
        local_box(&mut frame, Vec3::new(cx - 0.39, floor + 1.70, cz), Vec3::new(0.03, 0.085, 0.28));
        local_box(&mut steel_m, Vec3::new(cx - 0.45, floor + 0.92, cz), Vec3::new(0.10, 0.035, 0.28));
    }

    // Sleek recessed floor light strips: two hairline cool-cyan runners flanking the approach to
    // the doorway (subtle, flush with the polished dark slate floor).
    for x in [-2.6f32, 2.6] {
        local_box(&mut floor_trim, Vec3::new(x, floor + 0.004, 0.5 * (hz - 0.9)), Vec3::new(0.022, 0.006, hz - 1.55));
    }
    local_box(&mut floor_trim, Vec3::new(0.0, floor + 0.004, hz - 0.95), Vec3::new(1.9, 0.006, 0.020));

    upload_local_part(renderer, scene, &mut frame, metal, xf, [0.95, 1.0, 1.08, 1.0], false);
    upload_local_part(renderer, scene, &mut mag, magenta, xf, [1.0, 1.0, 1.0, 1.0], true);
    upload_local_part(renderer, scene, &mut cy, cyan, xf, [1.0, 1.0, 1.0, 1.0], true);
    upload_local_part(renderer, scene, &mut steel_m, steel, xf, [1.0, 1.0, 1.0, 1.0], false);

    // Track B4 signage atlas lightboxes + subtle cool floor trim.
    if let Some(atlas_mat) = scene.cyber_sign_mat {
        if !atlas_local.positions.is_empty() {
            atlas_local.fill_missing();
            atlas_local.recompute_tangents();
            let id = renderer.upload_mesh(&atlas_local);
            let mut mi = MeshInstance::new(id, atlas_mat, xf);
            mi.tint = [1.0, 1.0, 1.0, 1.0];
            mi.emissive = 1.75;
            mi.flags = InstanceFlags::UNLIT;
            scene.instances.push(mi);
            scene.triangle_count += atlas_local.triangle_count();
        }
    }
    let trim_mat = cyber_unlit_material(renderer, [0.10, 0.52, 0.68]);
    upload_local_part(renderer, scene, &mut floor_trim, trim_mat, xf, [1.0, 1.0, 1.0, 1.0], true);

    let lp = |p: Vec3| xf.transform_point3(p);
    scene.lights.push(Light::point(lp(Vec3::new(-3.9, floor + 2.7, iz1 - 1.3)), [1.0, 0.22, 0.72], 0.30, 7.5));
    scene.lights.push(Light::point(lp(Vec3::new(3.9, floor + 2.7, iz1 - 1.3)), [0.16, 0.86, 1.0], 0.30, 7.5));
    scene.lights.push(Light::point(lp(Vec3::new(ix1 - 1.5, floor + 1.6, 4.9)), [0.20, 0.84, 1.0], 0.22, 6.0));
}

/// Adds a warm glowing stone hearth (charred logs, ember bed, layered live flames), royal banners
/// and barrels to the featured fantasy guild hall.
fn dress_fantasy_hall(renderer: &mut Renderer, scene: &mut CityScene) {
    let Some(hero) = scene.city.hero_enterables.iter().find(|h| h.archetype.contains("Guild")).or_else(|| scene.city.hero_enterables.first()).cloned() else { return };
    let xf = hero.transform;
    let hx = hero.footprint_m[0] * 0.5;
    let hz = hero.footprint_m[1] * 0.5;
    let iz1 = hz - 0.44;
    let ix1 = hx - 0.44;
    let floor = 0.18f32;
    let mats = scene.palette_mats.clone();
    if mats.len() < 12 {
        return;
    }
    let stone = mats[0];
    let carved = mats[1];
    let ember = mats[11];
    let cloth = mats[9];
    let wood = mats[7];
    let iron = mats[8];
    let gold_cloth = {
        let set = materials::woven_cloth(256, 0xFA17_601D, [0.78, 0.58, 0.18]);
        standard_material(renderer, &set, [1.22, 1.04, 0.62, 1.0], 0.60, 0.18, 0.0, 0.84, 0.08, [0.0; 3], false, true)
    };
    let brass_mat = {
        let set = materials::brushed_aluminum(128, 0xFA17_B4A5);
        standard_material(renderer, &set, [0.88, 0.68, 0.24, 1.0], 0.40, 0.10, 0.0, 0.26, 0.92, [0.0; 3], false, false)
    };

    let mut stone_m = MeshData::default();
    let mut carved_m = MeshData::default();
    let mut ember_m = MeshData::default();
    let mut wood_m = MeshData::default();
    let mut charred_m = MeshData::default();
    let mut cloth_m = MeshData::default();
    let mut gold_m = MeshData::default();
    let mut brass_m = MeshData::default();
    let mut iron_m = MeshData::default();
    let mut wax_m = MeshData::default();
    let mut candle_flame_m = MeshData::default();

    // Stone hearth on the front wall, left of the doorway.
    let hx_c = -4.25f32;
    let hz_c = iz1 - 0.36;
    for sx in [-1.02f32, 1.02] {
        local_box(&mut stone_m, Vec3::new(hx_c + sx, floor + 0.98, hz_c), Vec3::new(0.27, 0.98, 0.36));
    }
    local_box(&mut stone_m, Vec3::new(hx_c, floor + 2.02, hz_c), Vec3::new(1.38, 0.22, 0.40));
    local_box(&mut stone_m, Vec3::new(hx_c, floor + 0.07, hz_c - 0.16), Vec3::new(1.46, 0.07, 0.55));
    local_box(&mut carved_m, Vec3::new(hx_c, floor + 2.31, hz_c - 0.04), Vec3::new(1.56, 0.09, 0.48));
    local_box(&mut carved_m, Vec3::new(hx_c, floor + 2.50, hz_c), Vec3::new(0.42, 0.10, 0.30));
    // Dark firebox back.
    local_box(&mut stone_m, Vec3::new(hx_c, floor + 0.92, iz1 - 0.03), Vec3::new(0.74, 0.74, 0.05));
    // Glowing ember bed + individual coals (do NOT form triangle flames; live flame blades animate above).
    local_box(&mut ember_m, Vec3::new(hx_c, floor + 0.255, hz_c - 0.02), Vec3::new(0.72, 0.075, 0.25));
    let mut rng = Rng::new(0xFA17_F1AE);
    for i in 0..16 {
        let ox = -0.56 + 1.12 * (i as f32 + 0.5) / 16.0 + rng.range(-0.03, 0.03);
        let oz = rng.range(-0.15, 0.13);
        let r = rng.range(0.045, 0.085);
        let coal = prims::uv_sphere(r, 6, 4);
        ember_m.merge_xf(
            &coal,
            &(Mat4::from_translation(Vec3::new(hx_c + ox, floor + 0.33 + r * 0.3, hz_c - 0.02 + oz))
                * Mat4::from_scale(Vec3::new(1.0, 0.72, 1.0))),
        );
    }
    // Charred oak logs stacked in the firebox (dark, cracked, embers glowing beneath).
    for (ox, oy, oz, ry, tilt) in [
        (-0.16f32, 0.45f32, 0.02f32, 0.16f32, 0.04f32),
        (0.18, 0.44, -0.04, -0.20, -0.05),
        (0.02, 0.56, 0.0, 0.05, 0.0),
        (-0.30, 0.38, -0.10, 0.42, 0.08),
        (0.30, 0.38, 0.10, -0.38, -0.08),
    ] {
        let log = prims::cylinder(0.075, 0.98 - (oy - 0.38) * 0.3, 8, 0.02);
        charred_m.merge_xf(
            &log,
            &(Mat4::from_translation(Vec3::new(hx_c + ox, floor + oy, hz_c - 0.03 + oz))
                * Mat4::from_rotation_y(ry)
                * Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2 + tilt)),
        );
    }

    // Royal crimson banners on the front wall right of the door and on the right wall.
    let mut push_banner = |cx: f32, by: f32, cz: f32, w: f32, h: f32, right: Vec3, normal: Vec3| {
        let cols = 4usize;
        let rows = 6usize;
        for r in 0..rows {
            let v0 = r as f32 / rows as f32;
            let v1 = (r + 1) as f32 / rows as f32;
            for c in 0..cols {
                let u0 = c as f32 / cols as f32;
                let u1 = (c + 1) as f32 / cols as f32;
                let pos = |u: f32, v: f32| {
                    let fold = 0.035 * ((u * 3.0 + 0.3) * std::f32::consts::TAU).sin() * v;
                    Vec3::new(cx, by - v * h, cz) + right * ((u - 0.5) * w) + normal * (0.02 + fold)
                };
                let p00 = pos(u0, v0);
                let p10 = pos(u1, v0);
                let p11 = pos(u1, v1);
                let p01 = pos(u0, v1);
                let uvf = |u: f32, v: f32| [u * w * 0.7, v * h * 0.55];
                // Two-sided cloth (front + back).
                for nn in [normal, -normal] {
                    add_oriented_quad(
                        &mut cloth_m,
                        [p00, p10, p11, p01],
                        nn,
                        [uvf(u0, v0), uvf(u1, v0), uvf(u1, v1), uvf(u0, v1)],
                        [1.0, 1.0, 1.0, 1.0],
                    );
                }
            }
        }
        // Iron rod across the top.
        let rod_half = w * 0.5 + 0.12;
        wood_m.merge_xf(
            &prims::cylinder(0.035, rod_half * 2.0, 6, 0.01),
            &(Mat4::from_translation(Vec3::new(cx, by + 0.06, cz) + normal * 0.06)
                * Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2)
                * Mat4::from_rotation_y(right.x.atan2(right.z))),
        );
    };
    push_banner(-2.85, floor + 4.30, iz1 - 0.06, 0.98, 2.25, Vec3::X, Vec3::NEG_Z);
    push_banner(2.55, floor + 4.35, iz1 - 0.06, 1.05, 2.35, Vec3::X, Vec3::NEG_Z);
    push_banner(4.35, floor + 4.35, iz1 - 0.06, 1.05, 2.35, Vec3::X, Vec3::NEG_Z);
    push_banner(ix1 - 0.06, floor + 4.1, 1.4, 0.95, 2.1, Vec3::NEG_Z, Vec3::NEG_X);

    // Oak barrels near the front-right corner.
    for (bx, bz, r) in [(5.85f32, 4.55f32, 0.42f32), (5.75, 5.30, 0.38), (5.10, 5.15, 0.34)] {
        local_cyl(&mut wood_m, Vec3::new(bx, floor + 0.50, bz), r, 1.0, 10);
        local_cyl(&mut wood_m, Vec3::new(bx, floor + 1.0, bz), r * 0.9, 0.06, 10);
    }

    // ---- 1) Heavy oak ceiling tie-beams, cross-joists & wall corbels ----
    let beam_y = floor + 4.55;
    for &bz in &[-2.4f32, 0.2, 2.8, iz1 - 0.55] {
        // Main transverse timber beam spanning the hall.
        local_box(&mut wood_m, Vec3::new(0.0, beam_y, bz), Vec3::new(ix1 - 0.04, 0.16, 0.18));
        // Stone wall corbels & angled timber knee-braces at both walls.
        for sx in [-1.0f32, 1.0] {
            let wx = sx * (ix1 - 0.22);
            local_box(&mut carved_m, Vec3::new(wx, beam_y - 0.42, bz), Vec3::new(0.22, 0.28, 0.22));
            let brace = prims::box_(Vec3::new(0.11, 0.72, 0.12));
            wood_m.merge_xf(
                &brace,
                &(Mat4::from_translation(Vec3::new(sx * (ix1 - 0.58), beam_y - 0.48, bz))
                    * Mat4::from_rotation_z(-sx * 0.78)),
            );
        }
    }
    // Longitudinal oak purlins resting above the tie-beams.
    for &px in &[-2.8f32, 0.0, 2.8] {
        local_box(&mut wood_m, Vec3::new(px, beam_y + 0.24, 1.5), Vec3::new(0.12, 0.11, iz1 - 1.2));
    }

    // ---- 2) Woven crimson & gold royal floor runner rug along the hall axis ----
    let rug_z0 = 1.05f32;
    let rug_z1 = iz1 - 0.18;
    let rug_zc = 0.5 * (rug_z0 + rug_z1);
    let rug_hz = 0.5 * (rug_z1 - rug_z0);
    let rug_hx = 1.15f32;
    // Outer gold border trim + inner rich crimson woven carpet + central golden lozenge motifs.
    local_box(&mut gold_m, Vec3::new(0.0, floor + 0.012, rug_zc), Vec3::new(rug_hx, 0.012, rug_hz));
    local_box(&mut cloth_m, Vec3::new(0.0, floor + 0.019, rug_zc), Vec3::new(rug_hx - 0.16, 0.012, rug_hz - 0.16));
    local_box(&mut gold_m, Vec3::new(0.0, floor + 0.024, rug_zc), Vec3::new(rug_hx - 0.30, 0.008, rug_hz - 0.30));
    local_box(&mut cloth_m, Vec3::new(0.0, floor + 0.028, rug_zc), Vec3::new(rug_hx - 0.38, 0.008, rug_hz - 0.38));
    for k in 0..4 {
        let mz = rug_z0 + 0.72 + k as f32 * ((rug_z1 - rug_z0 - 1.44) / 3.0);
        let dia = prims::box_(Vec3::new(0.32, 0.009, 0.32));
        gold_m.merge_xf(
            &dia,
            &(Mat4::from_translation(Vec3::new(0.0, floor + 0.032, mz)) * Mat4::from_rotation_y(std::f32::consts::FRAC_PI_4)),
        );
    }

    // ---- 3) Carved medieval oak banquet table with benches, golden goblets & brass candelabra ----
    // Positioned cleanly on the left side of the hall (+X), leaving the central doorway axis clear.
    let tx = 2.02f32;
    let tz = 3.55f32;
    let tbl_hx = 0.54f32;
    let tbl_hz = 1.52f32;
    let tbl_y = floor + 0.78;
    // Heavy chamfered oak tabletop + carved apron + ornate trestle legs + lower stretcher beam.
    let top = prims::bevel_box(Vec3::new(tbl_hx, 0.048, tbl_hz), 0.018, 1);
    wood_m.merge_xf(&top, &Mat4::from_translation(Vec3::new(tx, tbl_y, tz)));
    local_box(&mut wood_m, Vec3::new(tx, tbl_y - 0.11, tz), Vec3::new(tbl_hx - 0.08, 0.065, tbl_hz - 0.14));
    for &lz in &[tz - tbl_hz + 0.34, tz + tbl_hz - 0.34] {
        local_box(&mut wood_m, Vec3::new(tx, floor + 0.38, lz), Vec3::new(0.11, 0.38, 0.09));
        local_box(&mut wood_m, Vec3::new(tx, floor + 0.06, lz), Vec3::new(tbl_hx - 0.06, 0.06, 0.10));
        local_box(&mut wood_m, Vec3::new(tx, tbl_y - 0.14, lz), Vec3::new(tbl_hx - 0.08, 0.05, 0.08));
    }
    local_box(&mut wood_m, Vec3::new(tx, floor + 0.22, tz), Vec3::new(0.06, 0.055, tbl_hz - 0.34));
    // Crimson/gold table runner + golden goblets + banquet platters + centerpiece brass candelabra.
    local_box(&mut cloth_m, Vec3::new(tx, tbl_y + 0.052, tz), Vec3::new(0.24, 0.008, tbl_hz + 0.06));
    local_box(&mut gold_m, Vec3::new(tx, tbl_y + 0.056, tz), Vec3::new(0.17, 0.006, tbl_hz + 0.02));
    for &(gx, gz) in &[(-0.26f32, -0.92f32), (-0.28, -0.30), (-0.25, 0.35), (-0.27, 0.94), (0.26, -0.68), (0.28, 0.56)] {
        let p = Vec3::new(tx + gx, tbl_y + 0.05, tz + gz);
        local_cyl(&mut brass_m, p + Vec3::Y * 0.015, 0.048, 0.03, 8);
        local_cyl(&mut brass_m, p + Vec3::Y * 0.065, 0.016, 0.08, 6);
        local_cyl(&mut brass_m, p + Vec3::Y * 0.135, 0.050, 0.09, 8);
    }
    // Centerpiece 3-branch brass candelabra with glowing wax candles on the banquet table.
    let cand_base = Vec3::new(tx, tbl_y + 0.06, tz - 0.10);
    local_cyl(&mut brass_m, cand_base + Vec3::Y * 0.02, 0.10, 0.04, 10);
    local_cyl(&mut brass_m, cand_base + Vec3::Y * 0.18, 0.022, 0.30, 8);
    local_box(&mut brass_m, cand_base + Vec3::Y * 0.30, Vec3::new(0.018, 0.018, 0.22));
    for &cz_off in &[-0.20f32, 0.0, 0.20] {
        let cp = cand_base + Vec3::new(0.0, 0.33, cz_off);
        local_cyl(&mut brass_m, cp, 0.042, 0.018, 8);
        local_cyl(&mut wax_m, cp + Vec3::Y * 0.095, 0.018, 0.17, 8);
        let tip = prims::uv_sphere(0.024, 6, 5);
        candle_flame_m.merge_xf(
            &tip,
            &(Mat4::from_translation(cp + Vec3::Y * 0.205) * Mat4::from_scale(Vec3::new(0.85, 1.85, 0.85))),
        );
    }
    // Two matching oak benches flanking the banquet table.
    for &bx in &[tx - tbl_hx - 0.34, tx + tbl_hx + 0.34] {
        let seat = prims::bevel_box(Vec3::new(0.19, 0.032, tbl_hz - 0.14), 0.012, 1);
        wood_m.merge_xf(&seat, &Mat4::from_translation(Vec3::new(bx, floor + 0.45, tz)));
        for &lz in &[tz - tbl_hz + 0.42, tz + tbl_hz - 0.42] {
            local_box(&mut wood_m, Vec3::new(bx, floor + 0.22, lz), Vec3::new(0.16, 0.22, 0.055));
        }
        local_box(&mut wood_m, Vec3::new(bx, floor + 0.16, tz), Vec3::new(0.035, 0.035, tbl_hz - 0.42));
    }

    // ---- 4) Forged wrought-iron wheel chandelier with 8 glowing wax candles ----
    // Lowered cleanly into frame so all 8 glowing candles and forged wheel spokes shine over the hall.
    let ch_c = Vec3::new(-1.15, floor + 2.74, 3.85);
    let ch_r = 0.86f32;
    let wheel = prims::torus(ch_r, 0.046, 20, 8);
    iron_m.merge_xf(&wheel, &Mat4::from_translation(ch_c));
    let inner_ring = prims::torus(ch_r * 0.30, 0.028, 12, 6);
    iron_m.merge_xf(&inner_ring, &Mat4::from_translation(ch_c));
    let chain_top = beam_y - 0.10;
    iron_m.merge_xf(
        &prims::strut_cyl(ch_c + Vec3::Y * 0.10, Vec3::new(ch_c.x, chain_top, ch_c.z), 0.026, 6),
        &Mat4::IDENTITY,
    );
    local_cyl(&mut iron_m, Vec3::new(ch_c.x, ch_c.y + 0.06, ch_c.z), 0.11, 0.16, 8);
    for k in 0..8 {
        let a = k as f32 * std::f32::consts::TAU / 8.0;
        let rim = ch_c + Vec3::new(a.cos() * ch_r, 0.0, a.sin() * ch_r);
        iron_m.merge_xf(&prims::strut_cyl(ch_c, rim, 0.018, 5), &Mat4::IDENTITY);
        if k % 2 == 0 {
            iron_m.merge_xf(
                &prims::strut_cyl(rim + Vec3::Y * 0.03, Vec3::new(ch_c.x, ch_c.y + 1.05, ch_c.z), 0.015, 5),
                &Mat4::IDENTITY,
            );
        }
        local_cyl(&mut brass_m, rim + Vec3::Y * 0.055, 0.072, 0.024, 8);
        local_cyl(&mut wax_m, rim + Vec3::Y * 0.165, 0.028, 0.20, 8);
        let tip = prims::uv_sphere(0.036, 6, 5);
        candle_flame_m.merge_xf(
            &tip,
            &(Mat4::from_translation(rim + Vec3::Y * 0.305) * Mat4::from_scale(Vec3::new(0.85, 1.85, 0.85))),
        );
    }

    upload_local_part(renderer, scene, &mut stone_m, stone, xf, [1.05, 1.0, 0.92, 1.0], false);
    upload_local_part(renderer, scene, &mut carved_m, carved, xf, [1.08, 1.02, 0.92, 1.0], false);
    upload_local_part(renderer, scene, &mut ember_m, ember, xf, [1.0, 1.0, 1.0, 1.0], false);
    upload_local_part(renderer, scene, &mut wood_m, wood, xf, [1.04, 0.94, 0.82, 1.0], false);
    upload_local_part(renderer, scene, &mut charred_m, wood, xf, [0.24, 0.20, 0.17, 1.0], false);
    upload_local_part(renderer, scene, &mut cloth_m, cloth, xf, [1.15, 0.9, 0.85, 1.0], false);
    upload_local_part(renderer, scene, &mut gold_m, gold_cloth, xf, [1.15, 1.02, 0.72, 1.0], false);
    upload_local_part(renderer, scene, &mut brass_m, brass_mat, xf, [1.0, 1.0, 1.0, 1.0], false);
    upload_local_part(renderer, scene, &mut iron_m, iron, xf, [0.85, 0.88, 0.94, 1.0], false);
    upload_local_part(renderer, scene, &mut wax_m, carved, xf, [1.22, 1.16, 0.98, 1.0], false);
    let mat_candle = unlit_material(renderer, [4.8, 2.75, 0.72]);
    upload_local_part(renderer, scene, &mut candle_flame_m, mat_candle, xf, [1.0, 1.0, 1.0, 1.0], true);
    // Warm golden chandelier light illuminating the banquet table, oak beams & runner rug.
    let chand_l = xf.transform_point3(ch_c - Vec3::Y * 0.25);
    let cli = scene.lights.len();
    scene.lights.push(Light::point(chand_l, [1.0, 0.72, 0.36], 46.0, 12.5));
    scene.flickers.push(Flicker { light: cli, base: 46.0, depth: 0.08, speed: 5.1, phase: 2.3 });

    // Layered live hearth flames (unlit HDR teardrops animated every frame) inside the firebox.
    let mat_core = unlit_material(renderer, [6.4, 4.1, 1.25]);
    let mat_mid = unlit_material(renderer, [5.0, 2.15, 0.42]);
    let mat_outer = unlit_material(renderer, [3.9, 1.05, 0.16]);
    let flame_base = build_flame_mesh();
    let layer_ids: Vec<(MeshId, usize)> = [mat_core, mat_mid, mat_outer]
        .iter()
        .map(|_m| {
            let mut fm = flame_base.clone();
            fm.fill_missing();
            fm.recompute_tangents();
            let tris = fm.triangle_count();
            (renderer.upload_mesh(&fm), tris)
        })
        .collect();
    // (material layer, local x, local z, w, h, phase, render yaw)
    let blades: [(usize, f32, f32, f32, f32, f32, f32); 8] = [
        (0, 0.00, -0.02, 0.20, 0.66, 0.0, 0.0),
        (1, -0.02, -0.04, 0.34, 0.98, 1.2, 0.4),
        (1, 0.20, -0.03, 0.28, 0.82, 2.6, -0.5),
        (2, -0.22, -0.02, 0.30, 0.86, 3.3, 0.6),
        (2, 0.38, -0.04, 0.28, 0.74, 4.1, -0.7),
        (2, -0.40, -0.03, 0.27, 0.70, 5.0, 0.5),
        (1, 0.08, 0.04, 0.24, 0.72, 5.9, -0.2),
        (2, -0.10, 0.03, 0.24, 0.62, 6.7, 0.9),
    ];
    let mut flame_anchor_world = Vec3::ZERO;
    for (bi, (layer, lx, lz, w, h, ph, yaw)) in blades.iter().enumerate() {
        let (mesh, tris) = layer_ids[*layer];
        let local_anchor = Vec3::new(hx_c + lx, floor + 0.38, hz_c - 0.05 + lz);
        let anchor = xf.transform_point3(local_anchor);
        if bi == 0 {
            flame_anchor_world = anchor;
        }
        let mut mi = MeshInstance::new(mesh, [mat_core, mat_mid, mat_outer][*layer], Mat4::from_scale(Vec3::splat(0.001)));
        mi.tint = [1.0, 1.0, 1.0, 1.0];
        mi.emissive = 1.0;
        mi.flags = InstanceFlags::UNLIT;
        let inst = scene.instances.len();
        scene.instances.push(mi);
        let base_yaw = xf_yaw(&xf);
        scene.movers.push(Mover {
            inst,
            kind: MoverKind::Flame {
                anchor,
                yaw: base_yaw + yaw + std::f32::consts::PI, // flame mesh is radial; face into the room
                w: *w,
                h: *h,
                phase: *ph,
                speed: 4.6,
                sway: 0.035,
                layer: *layer as u8,
            },
        });
        scene.triangle_count += tris;
    }
    if let Some(fx) = scene.fantasy_fx.as_mut() {
        fx.hearth_flame = Some(flame_anchor_world);
    }

    let hearth_l = xf.transform_point3(Vec3::new(hx_c, floor + 0.75, hz_c - 1.25));
    let li = scene.lights.len();
    scene.lights.push(Light::point(hearth_l, [1.0, 0.46, 0.16], 78.0, 13.5));
    scene.flickers.push(Flicker { light: li, base: 78.0, depth: 0.17, speed: 6.3, phase: 0.7 });
    let banner_l = xf.transform_point3(Vec3::new(4.2, floor + 2.8, iz1 - 1.2));
    scene.lights.push(Light::point(banner_l, [1.0, 0.62, 0.32], 22.0, 9.0));
}

fn xf_yaw(xf: &Mat4) -> f32 {
    let (_, r, _) = xf.to_scale_rotation_translation();
    r.to_euler(glam::EulerRot::YXZ).0
}

fn merge_box(mesh: &mut MeshData, center: Vec3, half: Vec3, yaw: f32) {
    mesh.merge_xf(
        &prims::box_(half),
        &(Mat4::from_translation(center) * Mat4::from_rotation_y(yaw)),
    );
}

/// Builds the 3-tier terraced kingdom's massive arched retaining walls and the two monumental
/// 14 m-wide grand stone stairways (with carved balustrades, glowing braziers and Rapier colliders)
/// climbing the +Z royal avenue between the Lower Ward, Middle Noble Terrace and Upper Acropolis.
fn add_fantasy_terraces(renderer: &mut Renderer, scene: &mut CityScene) -> Vec<(Vec3, f32, f32)> {
    let stone = scene.palette_mats[0];
    let trim = scene.palette_mats[1];
    let moss = scene.palette_mats[10];
    let ember = scene.palette_mats[11];
    let _ = ember;
    let mut mounts: Vec<(Vec3, f32, f32)> = Vec::new();
    let mut m_stone = MeshData::default();
    let mut m_trim = MeshData::default();
    let mut m_moss = MeshData::default();
    let mut m_ember = MeshData::default();
    let mut added_colliders: Vec<ColliderBox> = Vec::new();
    let mut tri_est = 0usize;

    // ---------------- Retaining wall rings at both terrace cliffs ----------------
    let rings = [
        (86.0f32, TERRACE_UPPER + 0.85, TERRACE_MIDDLE - 1.7),
        (166.0f32, TERRACE_MIDDLE + 0.75, -1.2f32),
    ];
    for (ring_idx, &(r_mid, top_y, bottom_y)) in rings.iter().enumerate() {
        let n_seg = 150usize;
        let mut blocked: Vec<(f32, f32)> = Vec::new();
        // Keep the radial avenues and radial alleys open through the cliff ring.
        for k in 0..8 {
            let ang = k as f32 * std::f32::consts::TAU / 8.0;
            let rw = if k % 2 == 0 { 12.0 * 0.78 } else { 8.0 };
            let is_grand_avenue = (ang - std::f32::consts::FRAC_PI_2).abs() < 0.01;
            let half_arc = if is_grand_avenue {
                (GRAND_STAIR_WIDTH * 0.5 + 1.5) / r_mid
            } else {
                (rw * 0.5 + 3.0 + 1.1) / r_mid
            };
            blocked.push((ang - half_arc, ang + half_arc));
            let ang_a = (k as f32 + 0.5) * std::f32::consts::TAU / 8.0;
            let half_a = (4.2 * 0.5 + 0.9) / r_mid;
            blocked.push((ang_a - half_a, ang_a + half_a));
        }
        let in_gap = |a: f32| -> bool {
            for &(b0, b1) in &blocked {
                let d = (a - (b0 + b1) * 0.5 + std::f32::consts::PI)
                    .rem_euclid(std::f32::consts::TAU)
                    - std::f32::consts::PI;
                if d.abs() < (b1 - b0) * 0.5 {
                    return true;
                }
            }
            false
        };
        let wall_h = top_y - bottom_y;
        for k in 0..n_seg {
            let a0 = std::f32::consts::TAU * k as f32 / n_seg as f32;
            let a1 = std::f32::consts::TAU * (k + 1) as f32 / n_seg as f32;
            let am = (a0 + a1) * 0.5;
            if in_gap(am) {
                continue;
            }
            let arc_len = r_mid * (a1 - a0);
            let yaw = -std::f32::consts::FRAC_PI_2 - am;
            let c = Vec3::new(am.cos() * r_mid, 0.0, am.sin() * r_mid);
            let radial = Vec3::new(am.cos(), 0.0, am.sin());
            // Massive battered retaining wall body.
            merge_box(&mut m_stone, Vec3::new(c.x, (top_y + bottom_y) * 0.5, c.z), Vec3::new(arc_len * 0.5 + 0.06, wall_h * 0.5, 1.35), yaw);
            // Battered skirt course with moss growth.
            merge_box(&mut m_moss, Vec3::new(c.x, bottom_y + 0.65, c.z) + radial * 0.25, Vec3::new(arc_len * 0.5 + 0.08, 0.65, 1.52), yaw);
            // Carved string course + coping.
            merge_box(&mut m_trim, Vec3::new(c.x, top_y - 0.55, c.z), Vec3::new(arc_len * 0.5 + 0.08, 0.16, 1.52), yaw);
            merge_box(&mut m_stone, Vec3::new(c.x, top_y + 0.35, c.z), Vec3::new(arc_len * 0.5 + 0.06, 0.42, 1.48), yaw);
            // Crenellated wall-walk merlons on alternating segments.
            if k % 4 != 1 {
                merge_box(&mut m_stone, Vec3::new(c.x, top_y + 1.02, c.z) + radial * 0.25, Vec3::new(arc_len * 0.27, 0.34, 0.52), yaw);
            }
            // Arched buttress pier projecting outward every third segment.
            if k % 3 == 0 {
                let bp = Vec3::new(c.x, bottom_y + wall_h * 0.40, c.z) + radial * 1.55;
                merge_box(&mut m_stone, bp, Vec3::new(0.62, wall_h * 0.40, 0.78), yaw);
                merge_box(&mut m_trim, bp + Vec3::Y * (wall_h * 0.40), Vec3::new(0.74, 0.22, 0.90), yaw);
                merge_box(&mut m_trim, bp + radial * 0.08 + Vec3::Y * (wall_h * 0.40 + 0.56), Vec3::new(0.46, 0.42, 0.46), yaw);
                tri_est += 4;
            }
            added_colliders.push(ColliderBox::new(
                Vec3::new(c.x, (top_y + bottom_y) * 0.5, c.z),
                Vec3::new(arc_len * 0.5 + 0.06, wall_h * 0.5, 1.48),
                yaw,
            ));
            tri_est += 5;
        }
        let _ = ring_idx;
    }

    // ---------------- Two monumental 14 m-wide grand stone stairways ----------------
    for which in 0..2 {
        let (low_z, high_z, low_y, high_y, n, rise, tread) = fantasy_stair_spec(which);
        let half_w = GRAND_STAIR_WIDTH * 0.5;
        for k in 0..n {
            let z1 = low_z - k as f32 * tread;
            let z0 = z1 - tread;
            let zc = (z0 + z1) * 0.5;
            let top = (low_y + (k + 1) as f32 * rise).min(high_y);
            let bottom = low_y - 2.2;
            let hy = (top - bottom) * 0.5;
            let cy = (top + bottom) * 0.5;
            merge_box(&mut m_stone, Vec3::new(0.0, cy, zc), Vec3::new(half_w, hy, tread * 0.5 + 0.02), 0.0);
            merge_box(&mut m_trim, Vec3::new(0.0, top + 0.01, z1 - 0.045), Vec3::new(half_w - 0.04, 0.035, 0.095), 0.0);
            added_colliders.push(ColliderBox::new(
                Vec3::new(0.0, cy, zc),
                Vec3::new(half_w, hy, tread * 0.5 + 0.02),
                0.0,
            ));
            tri_est += 2;
        }
        // Carved stone balustrade cheeks (chunked every 4 steps) + newel posts with braziers.
        let chunks = (n + 3) / 4;
        for sx in [-1.0f32, 1.0] {
            let x = sx * (half_w + 0.46);
            for c in 0..chunks {
                let k0 = c * 4;
                let k1 = ((c + 1) * 4).min(n);
                let zc_hi = low_z - k0 as f32 * tread;
                let zc_lo = low_z - k1 as f32 * tread;
                let zc = (zc_hi + zc_lo) * 0.5;
                let len = zc_hi - zc_lo;
                let step_top = low_y + k1 as f32 * rise;
                let h_top = step_top.min(high_y) + 1.02;
                let bottom = low_y - 2.2;
                let hy = (h_top - bottom) * 0.5;
                merge_box(&mut m_stone, Vec3::new(x, (h_top + bottom) * 0.5, zc), Vec3::new(0.42, hy, len * 0.5 + 0.02), 0.0);
                merge_box(&mut m_trim, Vec3::new(x, h_top + 0.10, zc), Vec3::new(0.52, 0.10, len * 0.5 + 0.05), 0.0);
                added_colliders.push(ColliderBox::new(
                    Vec3::new(x, (h_top + bottom) * 0.5, zc),
                    Vec3::new(0.46, hy, len * 0.5 + 0.02),
                    0.0,
                ));
                tri_est += 2;
            }
            // Grounded newel piers at the foot and head of each flight (embedded below terrain, ZERO
            // floating blocks). Sculpted gargoyle braziers are mounted on their caps later.
            for &(pz, top_y) in &[
                (low_z + 0.35f32, low_y + 1.62f32),
                (high_z - 0.35f32, high_y + 1.62f32),
            ] {
                let ground_y = fantasy_height(x, pz);
                let cap_top = top_y + 0.20;
                let bottom = ground_y.min(top_y - 0.4) - 0.30;
                let hy = (top_y - bottom) * 0.5;
                let cy = (top_y + bottom) * 0.5;
                merge_box(&mut m_stone, Vec3::new(x, cy, pz), Vec3::new(0.68, hy, 0.68), 0.0);
                merge_box(&mut m_trim, Vec3::new(x, top_y + 0.10, pz), Vec3::new(0.80, 0.10, 0.80), 0.0);
                // Carved base plinth seated on the terrain.
                merge_box(&mut m_trim, Vec3::new(x, ground_y + 0.12, pz), Vec3::new(0.82, 0.16, 0.82), 0.0);
                // Mount point for the sculpted gargoyle brazier (slightly embedded into the cap).
                mounts.push((Vec3::new(x, cap_top - 0.015, pz), sx * 0.25, 0.84));
                added_colliders.push(ColliderBox::new(
                    Vec3::new(x, (cap_top + bottom) * 0.5, pz),
                    Vec3::new(0.80, (cap_top - bottom) * 0.5, 0.80),
                    0.0,
                ));
            }
        }
    }

    // Upload the terrace geometry into the scene.
    let parts = [
        (&mut m_stone, stone, true),
        (&mut m_trim, trim, true),
        (&mut m_moss, moss, true),
        (&mut m_ember, ember, false),
    ];
    for (mesh, mat, casts) in parts {
        mesh.fill_missing();
        mesh.recompute_tangents();
        if mesh.positions.is_empty() {
            continue;
        }
        let tris = mesh.indices.len() / 3;
        scene.triangle_count += tris;
        let id = renderer.upload_mesh(mesh);
        let mut mi = MeshInstance::new(id, mat, Mat4::IDENTITY);
        mi.flags = if casts { InstanceFlags::CAST_SHADOW } else { InstanceFlags::NONE };
        scene.instances.push(mi);
    }
    let extra = added_colliders.len();
    scene.city.colliders.extend(added_colliders);
    scene.draw_batches += 4;
    let _ = tri_est;
    eprintln!(
        "[fantasy] terraced retaining walls + two grand stairways built ({} colliders, {} grounded brazier mounts; {} collider tri estimate)",
        scene.city.colliders.len(),
        mounts.len(),
        tri_est + extra
    );
    mounts
}

struct TreeLodPart {
    lods: Vec<MeshId>,
    local: Mat4,
    material: MaterialId,
    wind: bool,
}

struct TreeAsset {
    parts: Vec<TreeLodPart>,
    placement: Mat4,
    lods: usize,
}

fn load_tree_asset(renderer: &mut Renderer, path: &str, ratios: &[f32]) -> Result<TreeAsset, String> {
    let p = std::path::Path::new(path);
    let model = load_glb_file(p).map_err(|e| format!("load tree {}: {e}", path))?;
    if model.parts.is_empty() {
        return Err(format!("tree {}: no parts", path));
    }
    let bounds = model_bounds(&model);
    let mut mats = Vec::new();
    for m in &model.materials {
        let albedo = m.albedo.clone().unwrap_or_else(|| TextureData::solid(8, 8, TextureKind::Srgb, [104, 82, 54, 255]));
        let normal = m.normal.clone().unwrap_or_else(|| TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255]));
        let orm = m.orm.clone().unwrap_or_else(|| TextureData::solid(8, 8, TextureKind::Linear, [255, 205, 0, 255]));
        let mut d = MaterialDesc::standard(&albedo, &normal, &orm);
        d.base_color = m.base_color;
        d.roughness = m.roughness.clamp(0.08, 1.0);
        d.metallic = m.metallic;
        d.emissive = m.emissive;
        d.uv_scale = 1.0;
        d.detail_strength = 0.12;
        d.detail_scale = 8.0;
        d.height_scale = 0.0;
        d.alpha_cutoff = m.alpha_cutoff;
        d.double_sided = m.double_sided || m.alpha_cutoff.is_some();
        mats.push(renderer.create_material(&d));
    }
    let settings = LodSettings {
        ratios: ratios.to_vec(),
        max_error: 0.08,
        lock_border: false,
    };
    let mut parts = Vec::new();
    let mut n_lods = 1usize;
    for part in &model.parts {
        let levels = build_lods(&part.mesh, &settings);
        n_lods = n_lods.max(levels.len());
        let mut lods = Vec::new();
        for lvl in &levels {
            lods.push(renderer.upload_mesh(&lvl.mesh));
        }
        let material = mats
            .get(part.material)
            .copied()
            .or_else(|| mats.first().copied())
            .ok_or_else(|| format!("tree {}: part {} has no material", path, part.name))?;
        parts.push(TreeLodPart {
            lods,
            local: part.local.matrix(),
            material,
            wind: part.has_wind,
        });
    }
    let cx = (bounds.min.x + bounds.max.x) * 0.5;
    let cz = (bounds.min.z + bounds.max.z) * 0.5;
    let placement = Mat4::from_translation(Vec3::new(-cx, -bounds.min.y, -cz));
    Ok(TreeAsset { parts, placement, lods: n_lods })
}

fn place_tree_instance(scene: &mut CityScene, asset: &TreeAsset, pos: Vec3, yaw: f32, scale: f32, lod: usize) {
    let base = Mat4::from_translation(pos) * Mat4::from_rotation_y(yaw) * Mat4::from_scale(Vec3::splat(scale));
    for part in &asset.parts {
        let idx = lod.min(part.lods.len().saturating_sub(1));
        let mut mi = MeshInstance::new(part.lods[idx], part.material, base * asset.placement * part.local);
        mi.tint = [1.0, 1.0, 1.0, 1.0];
        mi.flags = InstanceFlags::CAST_SHADOW | if part.wind { InstanceFlags::WIND } else { InstanceFlags::NONE };
        scene.instances.push(mi);
    }
}

fn fantasy_road_clear(p: Vec2) -> bool {
    // Tree placement clearance: only stay off the paved carriageway + curb gutter so real .glb trees
    // can line the ward streets and fill the garden rings between buildings.
    let r = p.length();
    let ang = p.y.atan2(p.x);
    for (idx, rk) in [50.0f32, 116.0, 196.0, 222.0].iter().enumerate() {
        let rw = if idx == 1 { 12.0 } else { 8.0 };
        if (r - rk).abs() < rw * 0.5 + 2.3 {
            return false;
        }
    }
    for k in 0..8 {
        let a_road = k as f32 * std::f32::consts::TAU / 8.0;
        let rw = if k % 2 == 0 { 12.0 * 0.78 } else { 8.0 };
        let perp = r * (ang - a_road).sin().abs();
        if perp < rw * 0.5 + 2.0 && r > 30.0 {
            return false;
        }
        let a_alley = (k as f32 + 0.5) * std::f32::consts::TAU / 8.0;
        let perp_a = r * (ang - a_alley).sin().abs();
        if perp_a < 4.2 * 0.5 + 0.7 && r > 50.0 {
            return false;
        }
    }
    true
}

/// Clearance from paved roads for larger courtyard courts (needs room for a ~5 m pavilion pad).
fn fantasy_road_clearance(p: Vec2) -> f32 {
    let r = p.length();
    let ang = p.y.atan2(p.x);
    let mut best = f32::INFINITY;
    for (idx, rk) in [50.0f32, 116.0, 196.0, 222.0].iter().enumerate() {
        let rw = if idx == 1 { 12.0 } else { 8.0 };
        best = best.min((r - rk).abs() - (rw * 0.5 + 3.2));
    }
    for k in 0..8 {
        let a_road = k as f32 * std::f32::consts::TAU / 8.0;
        let rw = if k % 2 == 0 { 12.0 * 0.78 } else { 8.0 };
        let perp = r * (ang - a_road).sin().abs();
        if r > 30.0 {
            best = best.min(perp - (rw * 0.5 + 3.0));
        }
        let a_alley = (k as f32 + 0.5) * std::f32::consts::TAU / 8.0;
        let perp_a = r * (ang - a_alley).sin().abs();
        if r > 50.0 {
            best = best.min(perp_a - 4.2 * 0.5);
        }
    }
    best
}

fn point_in_building_footprint(city: &SynthesizedCity, p: Vec2, margin: f32) -> bool {
    for b in &city.buildings {
        let c = Vec2::new(b.center[0], b.center[1]);
        let rel = p - c;
        let (s, co) = b.yaw.sin_cos();
        let lx = rel.x * co - rel.y * s;
        let lz = rel.x * s + rel.y * co;
        if lx.abs() < b.footprint_m[0] * 0.5 + margin && lz.abs() < b.footprint_m[1] * 0.5 + margin {
            return true;
        }
    }
    false
}

fn add_fantasy_trees(renderer: &mut Renderer, scene: &mut CityScene, protected: &[(Vec3, Vec3)]) {
    let ratios = [0.34f32, 0.17, 0.085, 0.045];
    let specs = [
        ("/data/nocturne/assets/plants/english-oak/english-oak-42.glb", "english-oak"),
        ("/data/nocturne/assets/plants/european-beech/european-beech-53.glb", "european-beech"),
        ("/data/nocturne/assets/plants/blue-spruce/blue-spruce-107.glb", "blue-spruce"),
    ];
    let mut assets: Vec<TreeAsset> = Vec::new();
    for (path, name) in specs {
        match load_tree_asset(renderer, path, &ratios) {
            Ok(a) => {
                eprintln!("[fantasy] loaded real .glb tree {name} ({} parts, {} LOD levels)", a.parts.len(), a.lods);
                assets.push(a);
            }
            Err(e) => eprintln!("[fantasy] tree load warning: {e}"),
        }
    }
    if assets.is_empty() {
        eprintln!("[fantasy] no .glb trees loaded");
        return;
    }
    let h = fantasy_height;
    let mut placed: Vec<Vec2> = Vec::new();
    let mut rng = Rng::new(0xFA17_7EE5);
    let near_protected = |p: Vec3, eye_clear: f32, line_clear: f32| -> bool {
        for (eye, target) in protected {
            let dxz = Vec2::new(p.x - eye.x, p.z - eye.z).length();
            if eye.y < 30.0 && dxz < eye_clear {
                return true;
            }
            for k in 1..=20 {
                let sp = eye.lerp(*target, k as f32 / 20.0);
                if sp.y < h(sp.x, sp.z) + 16.0 {
                    let d = Vec2::new(p.x - sp.x, p.z - sp.z).length();
                    if d < line_clear {
                        return true;
                    }
                }
            }
        }
        false
    };
    let (plaza_c, plaza_r) = find_secondary_plaza(&scene.city).unwrap_or((Vec2::new(109.8, 73.2), 12.0));
    // Pre-collect hero-prop anchors so the placement closure does not borrow `scene`.
    let mut hero_keepout: Vec<(Vec2, f32)> = vec![(plaza_c, 4.6)];
    for b in &scene.dyn_banners {
        hero_keepout.push((Vec2::new(b.top.x, b.top.z), 1.5));
    }
    if let Some(fx) = &scene.fantasy_fx {
        for b in &fx.brazier_heads {
            hero_keepout.push((Vec2::new(b.pos.x, b.pos.z), 1.3));
        }
    }
    let hero_spot_clear = |p: Vec2, pad: f32| -> bool {
        // Keep sightlines clear around the sculpted fountain, braziers and animated banners.
        for (c, r) in &hero_keepout {
            if (p - *c).length() < *r + pad {
                return false;
            }
        }
        true
    };
    let mut tree_count = 0usize;

    // 1) Real trees inside the walled kingdom: lush inner-ward gardens, terrace slopes, street avenues
    //    and garden-ring woodlands filling every formerly empty ring band.
    let mut attempts = 0usize;
    let mut inside = 0usize;
    while attempts < 280_000 && inside < 196 {
        attempts += 1;
        let a = rng.range(0.0, std::f32::consts::TAU);
        let r = rng.range(34.0f32, 238.0);
        let p = Vec2::new(a.cos() * r, a.sin() * r);
        if !fantasy_road_clear(p) {
            continue;
        }
        if point_in_building_footprint(&scene.city, p, 0.85) {
            continue;
        }
        let gy = h(p.x, p.y);
        // Allow the terraced cliff embankments (r ~76..96 and ~156..176) to carry real slope trees;
        // trunks are planted below the surface so even steep terrace banks look rooted.
        if (h(p.x + 3.0, p.y) - h(p.x - 3.0, p.y)).abs() > 6.8
            || (h(p.x, p.y + 3.0) - h(p.x, p.y - 3.0)).abs() > 6.8
        {
            continue;
        }
        if point_hits_collider(&scene.city.colliders, Vec3::new(p.x, gy + 0.8, p.y), 0.75) {
            continue;
        }
        if near_protected(Vec3::new(p.x, gy, p.y), 5.0, 2.6) {
            continue;
        }
        if !hero_spot_clear(p, 1.6) {
            continue;
        }
        // Plaza interior is dressed by dedicated plaza trees below.
        if (p - plaza_c).length() < plaza_r + 0.4 {
            continue;
        }
        if placed.iter().any(|q| (*q - p).length() < 3.35) {
            continue;
        }
        placed.push(p);
        inside += 1;
        let idx = (rng.next_u32() as usize) % assets.len();
        let s = rng.range(0.60, 0.96);
        let yaw = rng.range(0.0, std::f32::consts::TAU);
        // Trees near the featured shots keep extra foliage detail; distant ring trees use lighter LODs.
        let near_detail = near_protected(Vec3::new(p.x, gy, p.y), 42.0, 22.0);
        let lod = if near_detail { 2 } else { 3 };
        place_tree_instance(scene, &assets[idx], Vec3::new(p.x, gy - 0.12, p.y), yaw, s, lod);
        tree_count += 1;
    }

    // 2) Courtyard / plaza trees inside the Royal Fountain Market square: placed on the far
    //    (west/north/south) rim so they frame the fountain instead of shading the sunlit square.
    let mut plaza_trees = 0usize;
    for k in [0usize, 2, 4, 6, 8] {
        if plaza_trees >= 2 {
            break;
        }
        // Trees framing the square from just outside the stall/banner rim.
        let a = (k as f32 + 0.75) * std::f32::consts::TAU / 10.0;
        let rr = plaza_r + 1.15;
        let p = plaza_c + Vec2::new(a.cos(), a.sin()) * rr;
        let gy = h(p.x, p.y);
        if point_in_building_footprint(&scene.city, p, 0.7) {
            continue;
        }
        if point_hits_collider(&scene.city.colliders, Vec3::new(p.x, gy + 1.1, p.y), 0.55) {
            continue;
        }
        if near_protected(Vec3::new(p.x, gy, p.y), 6.0, 3.2) {
            continue;
        }
        if placed.iter().any(|q| (*q - p).length() < 3.0) {
            continue;
        }
        placed.push(p);
        plaza_trees += 1;
        let idx = 0usize.min(assets.len() - 1);
        let s = rng.range(0.55, 0.68);
        place_tree_instance(scene, &assets[idx], Vec3::new(p.x, gy - 0.08, p.y), rng.range(0.0, 6.28), s, 2);
        tree_count += 1;
    }

    // 3) Thick forested green-gold hillside surrounding the kingdom walls.
    let mut outside = 0usize;
    attempts = 0;
    while attempts < 100_000 && outside < 221 {
        attempts += 1;
        let a = rng.range(0.0, std::f32::consts::TAU);
        let r = rng.range(256.0f32, 420.0);
        let p = Vec2::new(a.cos() * r, a.sin() * r);
        let gy = h(p.x, p.y);
        if near_protected(Vec3::new(p.x, gy, p.y), 10.0, 3.0) {
            continue;
        }
        if placed.iter().any(|q| (*q - p).length() < 3.5) {
            continue;
        }
        placed.push(p);
        outside += 1;
        // More spruce on higher colder outer slopes, oak/beech mixed nearer the walls.
        let idx = if r > 340.0 && (rng.next_u32() % 3 == 0) {
            2.min(assets.len() - 1)
        } else {
            (rng.next_u32() as usize) % assets.len().min(2)
        };
        let s = rng.range(1.10, 1.72);
        let yaw = rng.range(0.0, std::f32::consts::TAU);
        let near_hills = near_protected(Vec3::new(p.x, gy, p.y), 34.0, 10.0);
        let lod = if near_hills { 3 } else { 4 };
        place_tree_instance(scene, &assets[idx], Vec3::new(p.x, gy - 0.25, p.y), yaw, s, lod);
        tree_count += 1;
    }
    eprintln!(
        "[fantasy] REAL .glb trees placed: {tree_count} total ({inside} inside wards/gardens/terraces, {plaza_trees} plaza, {outside} outside walls)"
    );
}

/// Fills the empty terrace ring bands with noble garden courts: flagstone courtyard pads conforming
/// to the terrain, grounded low ashlar garden walls with carved caps, striped cloth market pavilions
/// on oak posts, plus tables and oak barrels. All geometry is planted into terrain / pads (ZERO floating).
fn add_fantasy_garden_courts(renderer: &mut Renderer, scene: &mut CityScene, protected: &[(Vec3, Vec3)]) {
    let h = fantasy_height;
    let (plaza_c, plaza_r) = find_secondary_plaza(&scene.city).unwrap_or((Vec2::new(109.8, 73.2), 12.0));
    // Buckets by material (one merged mesh each -> 7 draw batches total for all courts).
    let mut pavers = MeshData::default();
    let mut stone = MeshData::default();
    let mut trim = MeshData::default();
    let mut oak = MeshData::default();
    let mut red = MeshData::default();
    let mut gold = MeshData::default();
    let mut iron = MeshData::default();

    let mut centers: Vec<(Vec2, f32)> = Vec::new(); // (center, pad half-size)
    let mut rng = Rng::new(0xFA17_C0F7);
    let mut attempts = 0usize;
    let near_protected = |p: Vec2, clear: f32| -> bool {
        let p3 = Vec3::new(p.x, h(p.x, p.y), p.y);
        for (eye, target) in protected {
            if (Vec2::new(p.x - eye.x, p.y - eye.z)).length() < clear + 2.0 {
                return true;
            }
            for k in 1..=16 {
                let sp = eye.lerp(*target, k as f32 / 16.0);
                let d = Vec2::new(p.x - sp.x, p.y - sp.z).length();
                if d < clear && sp.y < h(sp.x, sp.z) + 14.0 {
                    return true;
                }
            }
            let _ = p3;
        }
        false
    };
    // Prefer the former bare ring bands: inner acropolis skirt, terrace ring gaps and outer ward rings.
    let band_centers = [62.0f32, 70.0, 86.0, 106.0, 126.0, 140.0, 150.0, 168.0, 184.0, 204.0, 226.0, 236.0];
    while attempts < 60_000 && centers.len() < 14 {
        attempts += 1;
        let band = band_centers[(rng.next_u32() as usize) % band_centers.len()];
        let r = band + rng.range(-5.0, 5.0);
        let a = rng.range(0.0, std::f32::consts::TAU);
        let p = Vec2::new(a.cos() * r, a.sin() * r);
        if r < 56.0 || r > 240.0 {
            continue;
        }
        // Keep the grand +Z avenue / stair corridor and the cathedral forecourt open.
        if p.y > 26.0 && p.x.abs() < 21.0 {
            continue;
        }
        if fantasy_road_clearance(p) < 4.2 {
            continue;
        }
        if point_in_building_footprint(&scene.city, p, 4.2) {
            continue;
        }
        // Terrain must be gentle enough for a 9 m courtyard pad.
        let h0 = h(p.x, p.y);
        let mut ok_slope = true;
        for (dx, dz) in [(-4.2f32, 0.0f32), (4.2, 0.0), (0.0, -4.2), (0.0, 4.2), (-3.0, -3.0), (3.0, 3.0), (-3.0, 3.0), (3.0, -3.0)] {
            if (h(p.x + dx, p.y + dz) - h0).abs() > 1.35 {
                ok_slope = false;
                break;
            }
        }
        if !ok_slope {
            continue;
        }
        if (p - plaza_c).length() < plaza_r + 7.0 {
            continue;
        }
        if near_protected(p, 8.5) {
            continue;
        }
        if centers.iter().any(|(c, size)| (*c - p).length() < 13.5 + *size) {
            continue;
        }
        if point_hits_collider(&scene.city.colliders, Vec3::new(p.x, h0 + 1.6, p.y), 5.4) {
            continue;
        }
        centers.push((p, 4.6));
    }

    let mut court_count = 0usize;
    for (ci, (c, _)) in centers.iter().enumerate() {
        let yaw0 = rng.range(0.0, std::f32::consts::TAU);
        let (sy, cy) = yaw0.sin_cos();
        let local = |lx: f32, lz: f32| -> Vec2 {
            // rotate local (x,z) by yaw
            Vec2::new(c.x + lx * cy + lz * sy, c.y - lx * sy + lz * cy)
        };
        // ---- 1) Flagstone pad conforming to terrain (6x6 m, slightly raised, 6x6 grid) ----
        let half = 3.4f32;
        let n = 6usize;
        let pad_lift = 0.055f32;
        for j in 0..n {
            for i in 0..n {
                let x0 = -half + 2.0 * half * i as f32 / n as f32;
                let x1 = -half + 2.0 * half * (i + 1) as f32 / n as f32;
                let z0 = -half + 2.0 * half * j as f32 / n as f32;
                let z1 = -half + 2.0 * half * (j + 1) as f32 / n as f32;
                let w = |lx: f32, lz: f32| -> Vec3 {
                    let q = local(lx, lz);
                    Vec3::new(q.x, h(q.x, q.y) + pad_lift, q.y)
                };
                let a = w(x0, z0);
                let b = w(x1, z0);
                let cc = w(x1, z1);
                let d = w(x0, z1);
                // Two triangles with planar meter UVs from local coords (flagstone material expects meter UVs).
                let push = |m: &mut MeshData, p: Vec3, uv: [f32; 2]| {
                    m.positions.push(p.to_array());
                    m.normals.push([0.0, 1.0, 0.0]);
                    m.tangents.push([1.0, 0.0, 0.0, 1.0]);
                    m.uvs.push(uv);
                    m.colors.push([1.0, 1.0, 1.0, 1.0]);
                };
                let base = pavers.positions.len() as u32;
                push(&mut pavers, a, [c.x + x0, c.y + z0]);
                push(&mut pavers, d, [c.x + x0, c.y + z1]);
                push(&mut pavers, cc, [c.x + x1, c.y + z1]);
                push(&mut pavers, b, [c.x + x1, c.y + z0]);
                let flip = (b - a).cross(cc - a).y < 0.0;
                if flip {
                    pavers.indices.extend_from_slice(&[base, base + 2, base + 1, base, base + 3, base + 2]);
                } else {
                    pavers.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
                }
            }
        }
        // ---- 2) Low ashlar garden wall around pad perimeter with an entrance gap on local -Z side ----
        let wall_h = 0.82f32;
        let wall_t = 0.24f32;
        let sides = [
            // (start local, end local, leave centre gap?)
            (Vec2::new(-half - 0.25, -half - 0.25), Vec2::new(half + 0.25, -half - 0.25), true),
            (Vec2::new(half + 0.25, -half - 0.25), Vec2::new(half + 0.25, half + 0.25), false),
            (Vec2::new(half + 0.25, half + 0.25), Vec2::new(-half - 0.25, half + 0.25), false),
            (Vec2::new(-half - 0.25, half + 0.25), Vec2::new(-half - 0.25, -half - 0.25), false),
        ];
        for (si, (sa, sb, gap)) in sides.iter().enumerate() {
            let segs = 4usize;
            for k in 0..segs {
                let t0 = k as f32 / segs as f32;
                let t1 = (k + 1) as f32 / segs as f32;
                if *gap && k >= 1 && k <= 2 {
                    continue; // entrance opening toward the avenue
                }
                let pa = local(sa.x + (sb.x - sa.x) * t0, sa.y + (sb.y - sa.y) * t0);
                let pb = local(sa.x + (sb.x - sa.x) * t1, sa.y + (sb.y - sa.y) * t1);
                let ya = h(pa.x, pa.y);
                let yb = h(pb.x, pb.y);
                let bottom = ya.min(yb) - 0.30;
                let top = ya.max(yb) + wall_h;
                let mid = (pa + pb) * 0.5;
                let seg_dir = pb - pa;
                let len = seg_dir.length();
                let yaw = (-seg_dir.y).atan2(seg_dir.x);
                // Wall body (grounded: extends 0.3 m below lowest terrain under the segment).
                stone.merge_xf(
                    &prims::box_(Vec3::new(len * 0.5 + 0.02, (top - bottom) * 0.5, wall_t * 0.5)),
                    &(Mat4::from_translation(Vec3::new(mid.x, (top + bottom) * 0.5, mid.y)) * Mat4::from_rotation_y(yaw)),
                );
                // Carved capstone.
                trim.merge_xf(
                    &prims::box_(Vec3::new(len * 0.5 + 0.05, 0.07, wall_t * 0.5 + 0.06)),
                    &(Mat4::from_translation(Vec3::new(mid.x, top + 0.07, mid.y)) * Mat4::from_rotation_y(yaw)),
                );
                // Square pier posts at each segment joint on corners.
                if k == 0 || *gap {
                    stone.merge_xf(
                        &prims::box_(Vec3::new(0.30, (top + 0.30 - bottom + 0.25) * 0.5, 0.30)),
                        &Mat4::from_translation(Vec3::new(pa.x, (top + 0.30 + bottom - 0.25) * 0.5, pa.y)),
                    );
                    trim.merge_xf(
                        &prims::box_(Vec3::new(0.36, 0.08, 0.36)),
                        &Mat4::from_translation(Vec3::new(pa.x, top + 0.38, pa.y)),
                    );
                    iron.merge_xf(
                        &prims::uv_sphere(0.13, 8, 5),
                        &Mat4::from_translation(Vec3::new(pa.x, top + 0.56, pa.y)),
                    );
                }
            }
            let _ = si;
        }
        // ---- 3) Striped market pavilion in the middle of the court ----
        let base_y = h(c.x, c.y) + pad_lift;
        let post_h = 2.7f32;
        let post_offsets = [Vec2::new(-1.9f32, -1.55f32), Vec2::new(1.9, -1.55), Vec2::new(1.9, 1.55), Vec2::new(-1.9, 1.55)];
        for lo in post_offsets {
            let q = local(lo.x, lo.y);
            let gy = h(q.x, q.y) + pad_lift;
            let top = base_y + post_h;
            let post_bottom = gy.min(base_y) - 0.25;
            let hh = (top - post_bottom).max(0.6);
            oak.merge_xf(
                &prims::box_(Vec3::new(0.085, hh * 0.5, 0.085)),
                &(Mat4::from_translation(Vec3::new(q.x, post_bottom + hh * 0.5, q.y)) * Mat4::from_rotation_y(yaw0)),
            );
            // Small foot stone embedded in the pad.
            stone.merge_xf(
                &prims::box_(Vec3::new(0.15, 0.10, 0.15)),
                &Mat4::from_translation(Vec3::new(q.x, gy + 0.06, q.y)),
            );
        }
        // Eaves beams (oak) around the roof perimeter.
        let eave = 2.15f32;
        let eave_z = 1.80f32;
        for s in [-1.0f32, 1.0] {
            let a = local(-eave, s * eave_z);
            let b = local(eave, s * eave_z);
            let mid = (a + b) * 0.5;
            oak.merge_xf(
                &prims::strut_box(Vec3::new(a.x, base_y + post_h, a.y), Vec3::new(b.x, base_y + post_h, b.y), 0.075),
                &Mat4::IDENTITY,
            );
            let _ = mid;
            let a = local(s * eave, -eave_z);
            let b = local(s * eave, eave_z);
            oak.merge_xf(
                &prims::strut_box(Vec3::new(a.x, base_y + post_h, a.y), Vec3::new(b.x, base_y + post_h, b.y), 0.075),
                &Mat4::IDENTITY,
            );
        }
        // Four roof slopes to a raised apex; alternate crimson & gold panels for the royal striped canopy.
        let apex = Vec3::new(c.x, base_y + post_h + 1.65, c.y);
        let c_pts: Vec<Vec3> = [local(-eave, -eave_z), local(eave, -eave_z), local(eave, eave_z), local(-eave, eave_z)]
            .iter()
            .map(|q| Vec3::new(q.x, base_y + post_h - 0.06, q.y))
            .collect();
        for s in 0..4usize {
            let p0 = c_pts[s];
            let p1 = c_pts[(s + 1) % 4];
            let mid = (p0 + p1) * 0.5;
            let sag = Vec3::new(mid.x, mid.y + 0.12, mid.z);
            let n = (p1 - p0).cross(apex - p0).normalize_or_zero();
            let n = if n.y < 0.0 { -n } else { n };
            let target = if s % 2 == 0 { &mut red } else { &mut gold };
            // Add a curved-ish two-triangle panel (eave edge -> sag -> apex) with meter UVs.
            let push_v = |m: &mut MeshData, p: Vec3| -> u32 {
                let idx = m.positions.len() as u32;
                m.positions.push(p.to_array());
                m.normals.push(n.to_array());
                m.tangents.push([1.0, 0.0, 0.0, 1.0]);
                m.uvs.push([p.x * 0.6, p.z * 0.6 + p.y * 0.35]);
                m.colors.push([1.0, 1.0, 1.0, 1.0]);
                idx
            };
            let i0 = push_v(target, p0);
            let i1 = push_v(target, p1);
            let i2 = push_v(target, apex);
            let i3 = push_v(target, sag);
            // wind order so face normal ~ n; add both windings (double-sided cloth look, cheap: 2 tris each side).
            target.indices.extend_from_slice(&[i0, i1, i2, i0, i2, i3, i0, i2, i1, i0, i3, i2]);
        }
        // Iron finial at the apex.
        iron.merge_xf(&prims::cone(0.11, 0.42, 8), &Mat4::from_translation(apex));
        iron.merge_xf(&prims::uv_sphere(0.09, 8, 5), &Mat4::from_translation(apex + Vec3::Y * 0.05));
        // ---- 4) Oak market table + benches + barrels under the canopy ----
        let table_y = base_y;
        let tq = local(0.25, -0.1);
        oak.merge_xf(
            &prims::box_(Vec3::new(0.95, 0.055, 0.52)),
            &(Mat4::from_translation(Vec3::new(tq.x, table_y + 0.82, tq.y)) * Mat4::from_rotation_y(yaw0)),
        );
        for lx in [-0.75f32, 0.75] {
            for lz in [-0.36f32, 0.36] {
                let q = local(lx, lz);
                oak.merge_xf(
                    &prims::box_(Vec3::new(0.055, 0.40, 0.055)),
                    &(Mat4::from_translation(Vec3::new(q.x, table_y + 0.40, q.y)) * Mat4::from_rotation_y(yaw0)),
                );
            }
        }
        // Market goods on the table: 2 crates + a gold cloth runner.
        for (lx, lz, w, h, d) in [(-0.35f32, -0.05f32, 0.28f32, 0.16f32, 0.34f32), (0.28, 0.08, 0.24, 0.12, 0.30), (0.0, -0.24, 0.42, 0.05, 0.12)] {
            let q = local(0.25 + lx, -0.1 + lz);
            let mesh = if lx == 0.0 { &mut gold } else { &mut oak };
            mesh.merge_xf(
                &prims::box_(Vec3::new(w, h * 0.5, d)),
                &(Mat4::from_translation(Vec3::new(q.x, table_y + 0.88 + h * 0.5, q.y)) * Mat4::from_rotation_y(yaw0)),
            );
        }
        // Oak barrels by a pavilion post (grounded on the pad).
        for (lx, lz, r) in [(1.55f32, 1.25f32, 0.30f32), (-1.55, 1.28, 0.26f32)] {
            let q = local(lx, lz);
            let gy = h(q.x, q.y) + pad_lift;
            let mesh = prims::cylinder(r, 0.86, 10, 0.03);
            oak.merge_xf(&mesh, &Mat4::from_translation(Vec3::new(q.x, gy + 0.43, q.y)));
            let hoop = prims::torus(r * 0.94, 0.018, 10, 4);
            iron.merge_xf(&hoop, &Mat4::from_translation(Vec3::new(q.x, gy + 0.64, q.y)));
            iron.merge_xf(&hoop, &Mat4::from_translation(Vec3::new(q.x, gy + 0.22, q.y)));
        }
        // A small warm lantern hanging under the canopy + point light for dusk richness.
        let lq = local(-1.25, 0.85);
        iron.merge_xf(
            &prims::strut_cyl(Vec3::new(lq.x, base_y + post_h - 0.05, lq.y), Vec3::new(lq.x, base_y + post_h - 0.55, lq.y), 0.018, 5),
            &Mat4::IDENTITY,
        );
        let li = scene.lights.len();
        scene.lights.push(Light::point(Vec3::new(lq.x, base_y + post_h - 0.72, lq.y), [1.0, 0.58, 0.24], 9.0, 8.5));
        scene.flickers.push(Flicker { light: li, base: 9.0, depth: 0.20, speed: 4.8, phase: ci as f32 * 1.7 });
        court_count += 1;
    }

    // ---- 4) Warm sunlit sandstone flagstone paving over the Market Plaza & Grand Avenue apron ----
    // Extends warm Leyndell sandstone cobblestones from the circular plaza out to surrounding walls.
    let mut add_paved_grid = |cx: f32, cz: f32, hx: f32, hz: f32, nx: usize, nz: usize, lift: f32, radial_cut: Option<f32>| {
        let push = |m: &mut MeshData, p: Vec3, uv: [f32; 2]| {
            m.positions.push(p.to_array());
            m.normals.push([0.0, 1.0, 0.0]);
            m.tangents.push([1.0, 0.0, 0.0, 1.0]);
            m.uvs.push(uv);
            m.colors.push([1.0, 1.0, 1.0, 1.0]);
        };
        for i in 0..nx {
            for j in 0..nz {
                let x0 = cx - hx + 2.0 * hx * i as f32 / nx as f32;
                let x1 = cx - hx + 2.0 * hx * (i + 1) as f32 / nx as f32;
                let z0 = cz - hz + 2.0 * hz * j as f32 / nz as f32;
                let z1 = cz - hz + 2.0 * hz * (j + 1) as f32 / nz as f32;
                if let Some(rc) = radial_cut {
                    let mx = 0.5 * (x0 + x1) - cx;
                    let mz = 0.5 * (z0 + z1) - cz;
                    if mx * mx + mz * mz > rc * rc {
                        continue;
                    }
                }
                let a = Vec3::new(x0, h(x0, z0) + lift, z0);
                let b = Vec3::new(x1, h(x1, z0) + lift, z0);
                let cc = Vec3::new(x1, h(x1, z1) + lift, z1);
                let d = Vec3::new(x0, h(x0, z1) + lift, z1);
                let base = pavers.positions.len() as u32;
                // Vertices (a, d, cc, b) are CCW seen from +Y: (d - a) x (cc - a) = (0, +dx*dz, 0).
                push(&mut pavers, a, [x0, z0]);
                push(&mut pavers, d, [x0, z1]);
                push(&mut pavers, cc, [x1, z1]);
                push(&mut pavers, b, [x1, z0]);
                if (d - a).cross(cc - a).y >= 0.0 {
                    pavers.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
                } else {
                    pavers.indices.extend_from_slice(&[base, base + 2, base + 1, base, base + 3, base + 2]);
                }
            }
        }
    };
    if let Some((pc, pr)) = find_secondary_plaza(&scene.city) {
        let r = pr.max(20.5);
        // Sit at +0.068 so the grammar's circular medallion plaza (+0.085) crowns the center
        // while warm sandstone cobblestones extend seamlessly past the stalls to the townhouse facades.
        add_paved_grid(pc.x, pc.y, r, r, 20, 20, 0.068, Some(r));
    }
    add_paved_grid(0.0, 188.0, 9.5, 28.0, 8, 22, 0.095, None);
    add_paved_grid(0.0, 126.0, 9.5, 31.0, 8, 24, 0.095, None);

    // Upload merged court meshes.
    let mut tris = 0usize;
    let mat_red = {
        let set = materials::woven_cloth(256, 0xFA17_C101, [0.58, 0.10, 0.08]);
        standard_material(renderer, &set, [1.15, 0.72, 0.62, 1.0], 0.55, 0.18, 0.0, 0.88, 0.0, [0.0; 3], false, true)
    };
    let mat_gold = {
        let set = materials::woven_cloth(256, 0xFA17_C102, [0.78, 0.56, 0.18]);
        standard_material(renderer, &set, [1.20, 1.05, 0.72, 1.0], 0.55, 0.18, 0.0, 0.86, 0.0, [0.0; 3], false, true)
    };
    let buckets: [(&mut MeshData, MaterialId, [f32; 4]); 7] = [
        (&mut pavers, scene.palette_mats[6], [1.14, 1.05, 0.88, 1.0]),
        (&mut stone, scene.palette_mats[0], [1.06, 1.0, 0.9, 1.0]),
        (&mut trim, scene.palette_mats[1], [1.06, 1.0, 0.9, 1.0]),
        (&mut oak, scene.palette_mats[7], [1.0, 0.94, 0.86, 1.0]),
        (&mut red, mat_red, [1.0, 1.0, 1.0, 1.0]),
        (&mut gold, mat_gold, [1.0, 1.0, 1.0, 1.0]),
        (&mut iron, scene.palette_mats[8], [1.0, 1.0, 1.0, 1.0]),
    ];
    let mut uploaded = 0usize;
    for (mesh, mat, tint) in buckets {
        if mesh.positions.is_empty() {
            continue;
        }
        mesh.recompute_tangents();
        let id = renderer.upload_mesh(mesh);
        let mut mi = MeshInstance::new(id, mat, Mat4::IDENTITY);
        mi.tint = tint;
        mi.emissive = 0.0;
        mi.flags = InstanceFlags::CAST_SHADOW;
        scene.instances.push(mi);
        tris += mesh.triangle_count();
        uploaded += 1;
    }
    scene.triangle_count += tris;
    scene.draw_batches += uploaded;
    eprintln!(
        "[fantasy] noble garden courts: {court_count} courtyard pads + low walls + striped pavilions built ({} tris, {} merged batches)",
        tris, uploaded
    );
}

fn run_perf_sweep(
    renderer: &mut Renderer,
    scene: &mut CityScene,
    shot: &ShotCam,
    env: Environment,
    label: &str,
    frames: usize,
) -> Result<(), String> {
    renderer.reset_history();
    // Warm up pipelines / TAA.
    for i in 0..8 {
        let _ = render_once(renderer, scene, shot.cam, env, 30.0 + i as f32 / 30.0);
    }
    let mut gpu = Vec::new();
    let mut cpu = Vec::new();
    let mut last = FrameStats::default();
    let fwd = (shot.target - shot.eye).normalize_or_zero();
    let right = fwd.cross(Vec3::Y).normalize_or_zero();
    for i in 0..frames {
        let wobble = ((i as f32 / frames as f32) * std::f32::consts::TAU).sin() * 0.55;
        let cam = Camera::look_at(shot.eye, shot.target + right * wobble, shot.fov_deg.to_radians());
        let (_, st) = render_once(renderer, scene, cam, env, 40.0 + i as f32 / 30.0);
        gpu.push(st.gpu_ms);
        cpu.push(st.cpu_ms);
        last = st;
    }
    let med_gpu = median_f32(gpu.clone());
    let avg_gpu = gpu.iter().sum::<f32>() / gpu.len().max(1) as f32;
    let max_gpu = gpu.iter().copied().fold(0.0f32, f32::max);
    let min_gpu = gpu.iter().copied().fold(f32::INFINITY, f32::min);
    let avg_cpu = cpu.iter().sum::<f32>() / cpu.len().max(1) as f32;
    let power = read_power_status();
    eprintln!(
        "[telemetry:{label}:sweep] {frames} frames @ {}x{} High (scale 0.80 temporal TAA) | median GPU {:.2} ms = {:.1} FPS | avg GPU {:.2} ms | min/max {:.2}/{:.2} ms | avg CPU {:.2} ms | draw_calls {} | triangles {} (main_view {}) | instances {} | lights {} | power {} | passes: {}",
        last.output_size.0,
        last.output_size.1,
        med_gpu,
        1000.0 / med_gpu.max(1e-4),
        avg_gpu,
        min_gpu,
        max_gpu,
        avg_cpu,
        last.draw_calls,
        last.triangles,
        last.triangles_main_view,
        last.instances_drawn,
        last.lights,
        power,
        fmt_passes(&last)
    );
    Ok(())
}

fn write_still(
    renderer: &mut Renderer,
    scene: &mut CityScene,
    shot: &ShotCam,
    env: Environment,
    weather: WeatherState,
    season_tint: [f32; 3],
    time: f32,
    filename: &str,
    label: &str,
) -> Result<(), String> {
    validate_cam(&scene.city, label, shot.eye, shot.target, 0.08, 0.08)?;
    renderer.set_weather(&weather);
    renderer.set_shelter_boxes(&scene.shelter_boxes.clone());
    renderer.set_season_tint(season_tint);
    let (px, stats) = render_still(renderer, scene, shot.cam, env, time, 24);
    let path = format!("{}/{filename}", out_dir());
    let (ow, oh) = renderer.output_size();
    save_png(&path, ow, oh, &px)?;
    let (lum, dark, bright) = image_stats(&px);
    if lum < 14.0 {
        return Err(format!("{label}: capture too dark (mean luma {lum:.1})"));
    }
    eprintln!("[capture:{label}] wrote {path} | luma mean {lum:.1} dark<12 {:.1}% blown>235 {:.1}%", dark * 100.0, bright * 100.0);
    eprintln!("[telemetry:{label}] {}", fmt_stats(&stats));
    Ok(())
}

// ------------------------------------------------------------------------------------------------
// Video renderers
// ------------------------------------------------------------------------------------------------

fn cyber_settings(render_scale: f32) -> RenderSettings {
    let mut s = RenderSettings::preset(QualityPreset::High);
    s.render_scale = render_scale;
    s.auto_exposure = false;
    s.taa = true;
    s.upscaler = Upscaler::Temporal;
    s.sharpen = 0.35;
    s.max_lights = 64;
    // The photogrammetry PBR packs already carry their own grunge/joints/micro-relief at 1024 px; skipping
    // the extra world-overlay (macro/dust/skirt) + fine detail texture fetches keeps the wet neon look crisp
    // and saves significant forward shading bandwidth on the integrated GPU.
    s.material.macro_variation = 0.0;
    s.material.dust = 0.0;
    s.material.skirt = 0.0;
    s.material.detail = false;
    s.ssr = true;
    s.ssr_quality = Level::High;
    s.volumetric_fog_quality = Level::High;
    s.clouds_quality = Level::High;
    s.fog_quality = Level::High;
    s.post.bloom_strength = 0.058;
    s.post.vignette = 0.18;
    s.post.contrast = 1.08;
    s.post.saturation = 1.08;
    s.post.color_grade = ColorGrade {
        lut_strength: 0.85,
        split_tone_shadow: [0.0, 0.004, 0.010],
        split_tone_highlight: [0.005, 0.002, -0.002],
        halation: 0.12,
    };
    s
}

fn downscale_rgba(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    let mut out = vec![0u8; (dw * dh * 4) as usize];
    for y in 0..dh {
        for x in 0..dw {
            let sx0 = (x as u64 * sw as u64 / dw as u64) as u32;
            let sx1 = (((x as u64 + 1) * sw as u64).div_ceil(dw as u64) as u32).max(sx0 + 1).min(sw);
            let sy0 = (y as u64 * sh as u64 / dh as u64) as u32;
            let sy1 = (((y as u64 + 1) * sh as u64).div_ceil(dh as u64) as u32).max(sy0 + 1).min(sh);
            let mut acc = [0u32; 4];
            let mut n = 0u32;
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    let i = ((sy * sw + sx) * 4) as usize;
                    for c in 0..4 {
                        acc[c] += src[i + c] as u32;
                    }
                    n += 1;
                }
            }
            let o = ((y * dw + x) * 4) as usize;
            for c in 0..4 {
                out[o + c] = (acc[c] / n.max(1)) as u8;
            }
        }
    }
    out
}

fn render_cyber_video(renderer: &mut Renderer, scene: &mut CityScene) -> Result<(), String> {
    let vs = cyber_settings(1.0);
    renderer.set_settings(vs);
    renderer.resize(VID_W, VID_H);
    renderer.reset_history();
    renderer.set_color_lut_preset(ColorLutPreset::CyberpunkNoir);
    renderer.set_weather(&cyber_weather(false));
    renderer.set_shelter_boxes(&scene.shelter_boxes);
    renderer.set_season_tint([1.0, 1.0, 1.0]);
    let env = cyber_env(false);
    let mp4_path = format!("{}/cyberpunk_walkthrough_8s.mp4", out_dir());
    let mut ffmpeg = ffmpeg_spawn(&mp4_path)?;
    let mut stdin = ffmpeg.stdin.take().ok_or_else(|| "ffmpeg stdin unavailable".to_string())?;
    let ui = UiDrawList::default();
    let z_start = 151.0f32;
    let z_end = 78.0f32;
    let mut clipped = 0usize;
    let mut stats_last = FrameStats::default();
    const SHEET_FRAMES: usize = 12;
    const SHEET_COLS: u32 = 4;
    const SHEET_ROWS: u32 = 3;
    const SHEET_TW: u32 = 480;
    const SHEET_TH: u32 = 300;
    let sheet_indices: Vec<usize> = (0..SHEET_FRAMES)
        .map(|i| if SHEET_FRAMES > 1 { i * (VID_FRAMES - 1) / (SHEET_FRAMES - 1) } else { 0 })
        .collect();
    let mut sheet = vec![0u8; (SHEET_COLS * SHEET_TW * SHEET_ROWS * SHEET_TH * 4) as usize];
    for frame in 0..VID_FRAMES {
        let t = frame as f32 / (VID_FRAMES - 1) as f32;
        let e = 0.5 - 0.5 * (t * std::f32::consts::PI).cos();
        let z = z_start + (z_end - z_start) * e;
        let x = 44.45 + 0.34 * (t * std::f32::consts::PI).sin();
        // True FPP street walk (1.80 m eye height) down the rain-slicked neon boulevard corridor:
        // wet asphalt puddle reflections under foot, parked spinner AVs & steaming ramen kiosks along
        // both curbs, 3D parallax-glass skyscrapers rising on both sides, and the sculpted monorail
        // gliding directly overhead along the elevated viaduct deck.
        let eye = Vec3::new(x, cyber_height(x, z) + 1.80 + 0.028 * (t * 14.0).sin(), z);
        let blend = smoothstep(0.25, 0.95, t);
        let target = Vec3::new(
            x + 2.4 - 0.6 * blend,
            eye.y + 2.0 + 2.6 * blend,
            z - 32.0,
        );
        if point_hits_collider(&scene.city.colliders, eye, 0.08) {
            clipped += 1;
        }
        let cam = Camera::look_at(eye, target, (66.0 + 4.0 * blend).to_radians());
        let vtime = 30.0 + frame as f32 / 30.0;
        prepare_frame(scene, renderer, vtime, eye);
        let mut rframe = RenderFrame::new(cam, env);
        rframe.time = vtime;
        rframe.dt = 1.0 / 30.0;
        rframe.instances = &scene.instances;
        rframe.lights = &scene.view_lights;
        rframe.particles = &scene.particles;
        rframe.ui = &ui;
        let (px, st) = renderer.render_to_rgba8_with_stats(&rframe);
        stats_last = st;
        stdin
            .write_all(&px[..(VID_W * VID_H * 4) as usize])
            .map_err(|e| format!("write cyber frame {frame}: {e}"))?;
        if let Some(cell) = sheet_indices.iter().position(|idx| *idx == frame) {
            let thumb = downscale_rgba(&px, VID_W, VID_H, SHEET_TW, SHEET_TH);
            let cx = (cell as u32 % SHEET_COLS) * SHEET_TW;
            let cy = (cell as u32 / SHEET_COLS) * SHEET_TH;
            let sheet_w = SHEET_COLS * SHEET_TW;
            for row in 0..SHEET_TH {
                let dst = (((cy + row) * sheet_w + cx) * 4) as usize;
                let src = (row * SHEET_TW * 4) as usize;
                sheet[dst..dst + (SHEET_TW * 4) as usize]
                    .copy_from_slice(&thumb[src..src + (SHEET_TW * 4) as usize]);
            }
        }
    }
    drop(stdin);
    let output = ffmpeg.wait_with_output().map_err(|e| format!("wait ffmpeg: {e}"))?;
    if !output.status.success() {
        return Err(format!("cyber ffmpeg failed: {}", String::from_utf8_lossy(&output.stderr)));
    }
    let sheet_path = format!("{}/cyber_walk_12frames.png", out_dir());
    save_png(&sheet_path, SHEET_COLS * SHEET_TW, SHEET_ROWS * SHEET_TH, &sheet)?;
    eprintln!(
        "[video:cyber] wrote {mp4_path} ({VID_FRAMES} frames, {VID_W}x{VID_H}, 30 fps, {:.1} s, H.264 yuv420p) | contact sheet {sheet_path} | camera collider clips {clipped} | last frame: {}",
        VID_FRAMES as f32 / VID_FPS as f32,
        fmt_stats(&stats_last)
    );
    Ok(())
}

fn render_fantasy_video(renderer: &mut Renderer, scene: &mut CityScene, _shots: &FantasyShots) -> Result<(), String> {
    let mut vs = RenderSettings::preset(QualityPreset::High);
    vs.render_scale = 1.0;
    vs.auto_exposure = false;
    vs.taa = true;
    vs.upscaler = Upscaler::Temporal;
    vs.sharpen = 0.34;
    vs.max_lights = 64;
    vs.post.bloom_strength = 0.055;
    vs.post.vignette = 0.15;
    vs.post.contrast = 1.10;
    vs.post.saturation = 1.14;
    renderer.set_settings(vs);
    renderer.resize(VID_W, VID_H);
    renderer.reset_history();
    renderer.set_weather(&fantasy_weather());
    renderer.set_shelter_boxes(&scene.shelter_boxes);
    renderer.set_season_tint([1.0, 1.0, 1.0]);
    let env = fantasy_env();
    let mp4_path = format!("{}/fantasy_walkthrough_8s.mp4", out_dir());
    let mut ffmpeg = ffmpeg_spawn(&mp4_path)?;
    let mut stdin = ffmpeg.stdin.take().ok_or_else(|| "ffmpeg stdin unavailable".to_string())?;
    let ui = UiDrawList::default();
    let z_start = 202.0f32;
    let z_end = 66.0f32;
    let mut clipped = 0usize;
    let mut stats_last = FrameStats::default();
    for frame in 0..VID_FRAMES {
        let t = frame as f32 / (VID_FRAMES - 1) as f32;
        let e = 0.5 - 0.5 * (t * std::f32::consts::PI).cos();
        let z = z_start + (z_end - z_start) * e;
        let x = 0.55 * (t * 2.4).sin();
        let y = fantasy_ground_y(x, z) + 1.76 + 0.025 * (t * 11.0).sin();
        let eye = Vec3::new(x, y, z);
        // Lift the gaze toward the Gothic cathedral's rose window and crossing spire as we climb.
        let lift = smoothstep(0.45, 1.0, t);
        let target = Vec3::new(0.0, 38.0 + 10.0 * lift, 12.0 - 2.0 * lift);
        if point_hits_collider(&scene.city.colliders, eye, 0.08) {
            clipped += 1;
        }
        let cam = Camera::look_at(eye, target, (62.0 + 10.0 * lift).to_radians());
        let vtime = 40.0 + frame as f32 / 30.0;
        prepare_frame(scene, renderer, vtime, eye);
        let mut rframe = RenderFrame::new(cam, env);
        rframe.time = vtime;
        rframe.dt = 1.0 / 30.0;
        rframe.instances = &scene.instances;
        rframe.lights = &scene.view_lights;
        rframe.particles = &scene.particles;
        rframe.ui = &ui;
        let (px, st) = renderer.render_to_rgba8_with_stats(&rframe);
        stats_last = st;
        stdin
            .write_all(&px[..(VID_W * VID_H * 4) as usize])
            .map_err(|e| format!("write fantasy frame {frame}: {e}"))?;
    }
    drop(stdin);
    let output = ffmpeg.wait_with_output().map_err(|e| format!("wait ffmpeg: {e}"))?;
    if !output.status.success() {
        return Err(format!("fantasy ffmpeg failed: {}", String::from_utf8_lossy(&output.stderr)));
    }
    eprintln!(
        "[video:fantasy] wrote {mp4_path} ({VID_FRAMES} frames, {VID_W}x{VID_H}, 30 fps, {:.1} s, H.264 yuv420p) | camera collider clips {clipped} | last frame: {}",
        VID_FRAMES as f32 / VID_FPS as f32,
        fmt_stats(&stats_last)
    );
    Ok(())
}

// ------------------------------------------------------------------------------------------------
// Main
// ------------------------------------------------------------------------------------------------

fn main() {
    if let Err(e) = run() {
        eprintln!("[cities_500m_showcase] error: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    // CLI: backwards compatible default (both cities); add --cyber-only and --out-dir <path>.
    let args: Vec<String> = std::env::args().collect();
    let mut cyber_only = false;
    let mut preview_flag = false;
    let mut out_override: Option<String> = None;
    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "--cyber-only" => cyber_only = true,
            "--preview" => preview_flag = true,
            "--out-dir" => {
                if i + 1 < args.len() {
                    out_override = Some(args[i + 1].clone());
                    i += 1;
                } else {
                    return Err("--out-dir requires a path argument".into());
                }
            }
            "--help" | "-h" => {
                eprintln!("usage: cities_500m_showcase [--cyber-only] [--out-dir <path>] [--preview]");
                return Ok(());
            }
            _ => {}
        }
        i += 1;
    }
    if let Some(dir) = &out_override {
        set_out_dir(dir);
    }
    fs::create_dir_all(out_dir()).map_err(|e| format!("create out dir '{}': {e}", out_dir()))?;
    let cyber_site = cyberpunk_metropolis_500m(CYBER_SEED);
    let fantasy_site = fantasy_kingdom_500m(FANTASY_SEED);
    if std::env::var_os("W7_CITIES_STATS_ONLY").is_some() {
        dump_city_stats("cyber", &cyber_site, &cyber_height);
        dump_city_stats("fantasy", &fantasy_site, &fantasy_height);
        return Ok(());
    }
    let preview = std::env::var_os("W7_CITIES_PREVIEW").is_some() || preview_flag;
    let skip_video = preview || std::env::var_os("W7_CITIES_SKIP_VIDEO").is_some();
    let gpu = create_device(None).map_err(|e| format!("GPU create: {e}"))?;
    let make_fantasy_settings = || {
        let mut s = RenderSettings::preset(QualityPreset::High);
        s.auto_exposure = false;
        s.max_lights = 64;
        s.sharpen = 0.35;
        s.post.bloom_strength = 0.06;
        s.post.vignette = 0.14;
        s.post.contrast = 1.10;
        s.post.saturation = 1.16;
        s
    };
    let cyber_still_settings = cyber_settings(0.80);
    let fantasy_settings = make_fantasy_settings();
    let settings = cyber_still_settings;
    let (out_w, out_h) = if preview { (960u32, 600u32) } else { (PNG_W, PNG_H) };
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, out_w, out_h, settings);
    renderer.set_sync_timings(true);
    renderer.reserve_hero_materials(4);
    renderer.set_color_lut_preset(ColorLutPreset::CyberpunkNoir);
    let power = read_power_status();
    eprintln!(
        "[cities_500m_showcase] GPU ready | power: {power} | output {out_w}x{out_h} High preset (scale 0.80, temporal TAA) | ssr=High vfog=High clouds=High LUT=CyberpunkNoir | out_dir {} | cyber_only {cyber_only}",
        out_dir()
    );

    // ============================== CITY A: CYBERPUNK METROPOLIS ==============================
    let mut cyber_scene = build_scene(&mut renderer, cyber_site.clone(), CityKind::Cyber)?;
    eprintln!(
        "[cyber] scene ready: {} instances, {} lights, {} shelter boxes, {} source triangles, {} nominal batches",
        cyber_scene.instances.len(),
        cyber_scene.lights.len(),
        cyber_scene.shelter_boxes.len(),
        cyber_scene.triangle_count,
        cyber_scene.draw_batches
    );
    add_cyber_hero_props(&mut renderer, &mut cyber_scene);
    let cyber_shots = cyber_shots(&cyber_scene)?;
    add_cyber_hero_signage(&mut cyber_scene, &cyber_shots);
    add_cyber_hero_lights(&mut cyber_scene, &cyber_shots);
    add_cyber_alley_dressing(&mut renderer, &mut cyber_scene, &cyber_shots);
    dress_cyber_lobby(&mut renderer, &mut cyber_scene);
    let cyber_legs = cyber_walk_legs(&cyber_scene)?;
    let cyber_walk = verify_walkability(&cyber_scene, &cyber_legs, "cyber")?;
    let cyber_env_aerial = cyber_env(true);
    let cyber_env_street = cyber_env(false);
    let cyber_env_sky = {
        let mut e = cyber_env(false);
        e.fog_density = 0.0011;
        e.exposure_bias = 0.02;
        e.moon_illuminance *= 1.45; // alley stays moody but readable
        e.sun_illuminance = Vec3::ZERO;
        e
    };
    write_still(
        &mut renderer,
        &mut cyber_scene,
        &cyber_shots.aerial,
        cyber_env_aerial,
        cyber_weather(true),
        [1.0, 1.0, 1.0],
        24.0,
        if preview { "preview_cyber_aerial.png" } else { "cyber_skyline_aerial.png" },
        "cyber_skyline_aerial",
    )?;
    if std::env::var_os("W7_CITIES_AERIAL_ONLY").is_some() {
        return Ok(());
    }
    write_still(
        &mut renderer,
        &mut cyber_scene,
        &cyber_shots.street,
        cyber_env_street,
        cyber_weather(false),
        [1.0, 1.0, 1.0],
        30.0,
        if preview { "preview_cyber_boulevard_street.png" } else { "cyber_boulevard_street.png" },
        "cyber_boulevard_street",
    )?;
    write_still(
        &mut renderer,
        &mut cyber_scene,
        &cyber_shots.skybridge,
        cyber_env_sky,
        cyber_weather(false),
        [1.0, 1.0, 1.0],
        33.0,
        if preview { "preview_cyber_skybridge_alley.png" } else { "cyber_skybridge_alley.png" },
        "cyber_skybridge_alley",
    )?;
    write_still(
        &mut renderer,
        &mut cyber_scene,
        &cyber_shots.viaduct,
        cyber_env_street,
        cyber_weather(false),
        [1.0, 1.0, 1.0],
        29.0,
        if preview { "preview_cyber_viaduct_overpass.png" } else { "cyber_viaduct_overpass.png" },
        "cyber_viaduct_overpass",
    )?;
    if !cyber_only {
        let cyber_env_in = cyber_env_interior();
        write_still(
            &mut renderer,
            &mut cyber_scene,
            &cyber_shots.interior,
            cyber_env_in,
            cyber_weather(false),
            [1.0, 1.0, 1.0],
            31.0,
            if preview { "preview_cyber_interior_lobby.png" } else { "cyber_interior_lobby.png" },
            "cyber_interior_lobby",
        )?;
    }
    run_perf_sweep(&mut renderer, &mut cyber_scene, &cyber_shots.street, cyber_env_street, "cyber", 24)?;
    if !skip_video {
        render_cyber_video(&mut renderer, &mut cyber_scene)?;
        // Restore the 1920x1200 High still configuration.
        renderer.set_settings(settings);
        renderer.resize(out_w, out_h);
        renderer.reset_history();
        renderer.set_color_lut_preset(ColorLutPreset::CyberpunkNoir);
    }
    let cyber_walk_summary = format!(
        "reached {} / {} legs, {} frames, elevation {:.2} -> {:.2} m, NaN {}, falls {}",
        cyber_walk.legs.iter().filter(|l| l.1).count(),
        cyber_walk.legs.len(),
        cyber_walk.frames,
        cyber_walk.start.y,
        cyber_walk.end.y,
        cyber_walk.nan_count,
        cyber_walk.fall_count
    );

    if cyber_only {
        let wgpu_errors = gpu.errors();
        eprintln!("[cities_500m_showcase] wgpu validation errors: {wgpu_errors}");
        if wgpu_errors != 0 {
            return Err(format!("{wgpu_errors} wgpu validation errors"));
        }
        eprintln!("[cities_500m_showcase] summary cyber: {cyber_walk_summary}");
        eprintln!("[cities_500m_showcase] power status: {}", read_power_status());
        return Ok(());
    }

    // ============================== CITY B: FANTASY KINGDOM ==============================
    renderer.set_settings(fantasy_settings);
    renderer.resize(out_w, out_h);
    renderer.reset_history();
    let mut fantasy_scene = build_scene(&mut renderer, fantasy_site.clone(), CityKind::Fantasy)?;
    eprintln!(
        "[fantasy] scene ready: {} instances, {} lights, {} shelter boxes, {} source triangles, {} nominal batches",
        fantasy_scene.instances.len(),
        fantasy_scene.lights.len(),
        fantasy_scene.shelter_boxes.len(),
        fantasy_scene.triangle_count,
        fantasy_scene.draw_batches
    );
    let terrace_mounts = add_fantasy_terraces(&mut renderer, &mut fantasy_scene);
    add_fantasy_hero_props(&mut renderer, &mut fantasy_scene, &terrace_mounts);
    let fantasy_shots = fantasy_shots(&fantasy_scene)?;
    let protected = [
        (fantasy_shots.aerial.eye, fantasy_shots.aerial.target),
        (fantasy_shots.avenue.eye, fantasy_shots.avenue.target),
        (fantasy_shots.plaza.eye, fantasy_shots.plaza.target),
        (fantasy_shots.interior.eye, fantasy_shots.interior.target),
    ];
    dress_fantasy_hall(&mut renderer, &mut fantasy_scene);
    add_fantasy_trees(&mut renderer, &mut fantasy_scene, &protected);
    add_fantasy_garden_courts(&mut renderer, &mut fantasy_scene, &protected);
    let fantasy_legs = fantasy_walk_legs(&fantasy_scene)?;
    let fantasy_walk = verify_walkability(&fantasy_scene, &fantasy_legs, "fantasy")?;
    let fantasy_env = fantasy_env();
    let autumn_tint = [1.0, 1.0, 1.0];
    write_still(
        &mut renderer,
        &mut fantasy_scene,
        &fantasy_shots.aerial,
        fantasy_env,
        fantasy_weather(),
        autumn_tint,
        40.0,
        if preview { "preview_fantasy_kingdom_aerial.png" } else { "fantasy_kingdom_aerial.png" },
        "fantasy_kingdom_aerial",
    )?;
    write_still(
        &mut renderer,
        &mut fantasy_scene,
        &fantasy_shots.avenue,
        fantasy_env,
        fantasy_weather(),
        autumn_tint,
        44.0,
        if preview { "preview_fantasy_grand_avenue.png" } else { "fantasy_grand_avenue.png" },
        "fantasy_grand_avenue",
    )?;
    write_still(
        &mut renderer,
        &mut fantasy_scene,
        &fantasy_shots.plaza,
        fantasy_env,
        fantasy_weather(),
        autumn_tint,
        46.0,
        if preview { "preview_fantasy_plaza_market.png" } else { "fantasy_plaza_market.png" },
        "fantasy_plaza_market",
    )?;
    let fantasy_env_in = fantasy_env_interior();
    write_still(
        &mut renderer,
        &mut fantasy_scene,
        &fantasy_shots.interior,
        fantasy_env_in,
        fantasy_weather(),
        autumn_tint,
        45.0,
        if preview { "preview_fantasy_interior_hall.png" } else { "fantasy_interior_hall.png" },
        "fantasy_interior_hall",
    )?;
    run_perf_sweep(&mut renderer, &mut fantasy_scene, &fantasy_shots.avenue, fantasy_env, "fantasy", 24)?;
    if !skip_video {
        render_fantasy_video(&mut renderer, &mut fantasy_scene, &fantasy_shots)?;
    }
    let fantasy_walk_summary = format!(
        "reached {} / {} legs, {} frames, elevation {:.2} -> {:.2} m, NaN {}, falls {}",
        fantasy_walk.legs.iter().filter(|l| l.1).count(),
        fantasy_walk.legs.len(),
        fantasy_walk.frames,
        fantasy_walk.start.y,
        fantasy_walk.end.y,
        fantasy_walk.nan_count,
        fantasy_walk.fall_count
    );

    let wgpu_errors = gpu.errors();
    eprintln!("[cities_500m_showcase] wgpu validation errors: {wgpu_errors}");
    if wgpu_errors != 0 {
        return Err(format!("{wgpu_errors} wgpu validation errors"));
    }
    eprintln!("[cities_500m_showcase] summary cyber: {cyber_walk_summary}");
    eprintln!("[cities_500m_showcase] summary fantasy: {fantasy_walk_summary}");
    eprintln!("[cities_500m_showcase] power status: {}", read_power_status());
    Ok(())
}
