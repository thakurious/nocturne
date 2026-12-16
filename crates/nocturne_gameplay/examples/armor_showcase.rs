//! W6-7 AAA showcase: Physical Presence & Per-Part Armor Penetration.
//!
//! Renders an outdoor stone-and-brick proving range with a sculpted beveled armored knight, curved steel
//! test plate, wooden shield on a stand and a physical-presence demonstration bay (wall-pullback rifles,
//! tactical lean clearance and stair-step Foot IK), driven by `nocturne_gameplay`'s presence and armor systems.
//! Writes three 1280x800 PNGs and a 120-frame 960x600 30 fps H.264 demo into `/data/nocturne-scratch/w6-7/`.

use glam::{Mat4, Quat, Vec2, Vec3};
use nocturne_core::{MeshData, Obb, SurfaceKind, TextureData, TextureKind};
use nocturne_gameplay::{
    ArmorLayer, ArmorMaterial, FootIkSolver, HitZone, HitZoneShape, HitboxRig, ImpactOutcome, LeanController,
    ProjectileSpec, WeaponObstructionConfig, WeaponObstructionSolver,
};
use nocturne_physics::PhysicsWorld;
use nocturne_procgen::meshkit::{prims, Part, Xf};
use nocturne_procgen::texgen::materials;
use nocturne_procgen::texgen::TextureSet;
use nocturne_render::*;
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::process::{Command, Stdio};
use std::time::Instant;

const OUT_DIR: &str = "/data/nocturne-scratch/w6-7";
const W: u32 = 1280;
const H: u32 = 800;
const VIDEO_W: u32 = 960;
const VIDEO_H: u32 = 600;
const VIDEO_FRAMES: usize = 120;
const KNIGHT_ROOT: Vec3 = Vec3::new(-0.85, 0.04, 0.35);
const SHIELD_CENTER: Vec3 = Vec3::new(-1.92, 1.02, 0.52);
const SHIELD_YAW: f32 = 0.28;
const PLATE_FOCUS: Vec3 = Vec3::new(1.12, 0.0, -0.30);
const PLATE_YAW_STEP: f32 = 0.15;
const PLATE_YAW_BASE: f32 = 0.0;
const PLATE_RADIUS: f32 = 0.95;
const PLATE_Y: f32 = 1.03;
const PLATE_HALF: Vec3 = Vec3::new(0.105, 0.48, 0.022);

// ---------------------------------------------------------------------------------------------------
// PBR materials

struct Mats {
    cobble: MaterialId,
    brick: MaterialId,
    stone: MaterialId,
    steel: MaterialId,
    iron: MaterialId,
    gold: MaterialId,
    chain: MaterialId,
    leather: MaterialId,
    wood: MaterialId,
    cloth_red: MaterialId,
    ceramic: MaterialId,
    dark: MaterialId,
    crack: MaterialId,
    lantern: MaterialId,
}

fn make_mat(
    renderer: &mut Renderer,
    set: &TextureSet,
    base_color: [f32; 4],
    uv_scale: f32,
    roughness: f32,
    metallic: f32,
    detail: f32,
    emissive: [f32; 3],
) -> MaterialId {
    let mut d = MaterialDesc::standard(&set.albedo, &set.normal, &set.orm);
    d.base_color = base_color;
    d.uv_scale = uv_scale;
    d.triplanar = false;
    d.roughness = roughness;
    d.metallic = metallic;
    d.detail_scale = 6.0;
    d.detail_strength = detail;
    d.emissive = emissive;
    renderer.create_material(&d)
}

fn make_emissive(renderer: &mut Renderer, emissive: [f32; 3]) -> MaterialId {
    let albedo = TextureData::solid(4, 4, TextureKind::Srgb, [255, 255, 255, 255]);
    let normal = TextureData::solid(4, 4, TextureKind::Linear, [128, 128, 255, 255]);
    let orm = TextureData::solid(4, 4, TextureKind::Linear, [255, 128, 0, 255]);
    let mut d = MaterialDesc::standard(&albedo, &normal, &orm);
    d.base_color = [1.0, 1.0, 1.0, 1.0];
    d.roughness = 1.0;
    d.metallic = 1.0;
    d.detail_strength = 0.0;
    d.emissive = emissive;
    renderer.create_material(&d)
}

fn create_materials(renderer: &mut Renderer) -> Mats {
    let sz = 512usize;
    let cobble_set = materials::cobblestones(sz, 3071);
    let brick_set = materials::flemish_brick(sz, 3072);
    let stone_set = materials::dry_stone_wall(sz, 3073);
    let iron_set = materials::forged_iron(sz, 3074);
    let steel_set = materials::brushed_aluminum(sz, 3075);
    let chain_set = materials::chainmail(sz, 3076);
    let leather_set = materials::stitched_leather(sz, 3077, [0.42, 0.27, 0.16]);
    let timber_set = materials::timber_planks(sz, 3078);
    let cloth_set = materials::woven_cloth(sz, 3079, [0.60, 0.035, 0.055]);
    let ceramic_set = materials::glazed_ceramic_tiles(sz, 3080, [0.20, 0.24, 0.30]);

    renderer.reserve_materials(18);
    Mats {
        cobble: make_mat(renderer, &cobble_set, [0.94, 0.91, 0.86, 1.0], 0.55, 1.0, 1.0, 0.45, [0.0; 3]),
        brick: make_mat(renderer, &brick_set, [0.98, 0.92, 0.86, 1.0], 0.68, 1.0, 1.0, 0.45, [0.0; 3]),
        stone: make_mat(renderer, &stone_set, [1.04, 1.00, 0.94, 1.0], 0.78, 1.0, 1.0, 0.50, [0.0; 3]),
        steel: make_mat(renderer, &steel_set, [0.62, 0.66, 0.72, 1.0], 1.65, 1.0, 1.0, 0.50, [0.0; 3]),
        iron: make_mat(renderer, &iron_set, [1.95, 1.90, 1.82, 1.0], 1.80, 1.0, 1.0, 0.55, [0.0; 3]),
        gold: make_mat(renderer, &iron_set, [3.10, 2.10, 0.70, 1.0], 2.60, 0.82, 1.0, 0.45, [0.0; 3]),
        chain: make_mat(renderer, &chain_set, [0.86, 0.88, 0.93, 1.0], 3.1, 1.0, 1.0, 0.50, [0.0; 3]),
        leather: make_mat(renderer, &leather_set, [0.88, 0.68, 0.45, 1.0], 2.2, 1.0, 1.0, 0.40, [0.0; 3]),
        wood: make_mat(renderer, &timber_set, [0.98, 0.86, 0.70, 1.0], 1.10, 1.0, 1.0, 0.45, [0.0; 3]),
        cloth_red: make_mat(renderer, &cloth_set, [1.10, 0.95, 0.92, 1.0], 2.6, 1.0, 1.0, 0.35, [0.0; 3]),
        ceramic: make_mat(renderer, &ceramic_set, [1.00, 1.02, 1.06, 1.0], 2.2, 1.0, 1.0, 0.35, [0.0; 3]),
        dark: make_mat(renderer, &iron_set, [0.22, 0.22, 0.25, 1.0], 2.0, 1.0, 1.0, 0.35, [0.0; 3]),
        crack: make_emissive(renderer, [1.85, 0.54, 0.08]),
        lantern: make_emissive(renderer, [11.0, 5.2, 1.8]),
    }
}

// ---------------------------------------------------------------------------------------------------
// Mesh helpers

fn upload_part(renderer: &mut Renderer, part: &Part) -> MeshId {
    renderer.upload_mesh(&part.mesh)
}

fn add_sphere_scaled(part: &mut Part, center: Vec3, r: f32, scale: Vec3, segs: usize) {
    part.add(&prims::uv_sphere(r, segs, (segs / 2).max(4)), Xf::pos(center).scale(scale));
}

fn add_cyl(part: &mut Part, center: Vec3, r: f32, h: f32, bevel: f32, rot: Quat, segs: usize) {
    part.add(&prims::cylinder(r, h, segs, bevel), Xf::pos(center).quat(rot));
}

fn add_seg(part: &mut Part, a: Vec3, b: Vec3, r: f32) {
    if (b - a).length_squared() > 1e-8 {
        part.add(&prims::strut_cyl(a, b, r, 10), Xf::ID);
    }
}

fn add_torus(part: &mut Part, center: Vec3, big: f32, small: f32, rot: Quat, major: usize, minor: usize) {
    part.add(&prims::torus(big, small, major, minor), Xf::pos(center).quat(rot));
}

fn add_ring_xy(part: &mut Part, center: Vec3, big: f32, small: f32, rot: Quat, major: usize, minor: usize) {
    // Torus axis defaults to Y; rotate X 90 deg to face +Z, then apply `rot`.
    part.add(&prims::torus(big, small, major, minor), Xf::pos(center).quat(rot * Quat::from_rotation_x(FRAC_PI_2)));
}

// ---------------------------------------------------------------------------------------------------
// Hero armored knight (sculpted beveled plate over chainmail, leather, cloth and ceramic chest tiles)

struct KnightParts {
    steel: Part,
    iron: Part,
    gold: Part,
    chain: Part,
    leather: Part,
    cloth: Part,
    ceramic: Part,
    dark: Part,
}

fn build_knight_parts() -> KnightParts {
    let mut k = KnightParts {
        steel: Part::new(),
        iron: Part::new(),
        gold: Part::new(),
        chain: Part::new(),
        leather: Part::new(),
        cloth: Part::new(),
        ceramic: Part::new(),
        dark: Part::new(),
    };

    // ---- torso: main cuirass, pectoral plates, plackart, back plate, fauld ----
    k.steel.bevel_box(Xf::pos(Vec3::new(0.0, 1.17, 0.0)), Vec3::new(0.222, 0.232, 0.140), 0.045);
    k.steel.bevel_box(
        Xf::pos(Vec3::new(-0.155, 1.300, 0.080)).rot_y(-0.34).rot_x(-0.06),
        Vec3::new(0.070, 0.135, 0.058),
        0.028,
    );
    k.steel.bevel_box(
        Xf::pos(Vec3::new(0.155, 1.300, 0.080)).rot_y(0.34).rot_x(-0.06),
        Vec3::new(0.070, 0.135, 0.058),
        0.028,
    );
    k.steel.bevel_box(
        Xf::pos(Vec3::new(0.0, 1.075, 0.090)).rot_x(0.16),
        Vec3::new(0.150, 0.070, 0.060),
        0.026,
    );
    k.steel.bevel_box(Xf::pos(Vec3::new(0.0, 1.16, -0.090)), Vec3::new(0.215, 0.225, 0.060), 0.030);
    k.steel.bevel_box(Xf::pos(Vec3::new(0.0, 0.900, 0.005)), Vec3::new(0.198, 0.108, 0.135), 0.030);
    // tassets
    for sx in [-1.0f32, 1.0] {
        k.steel.bevel_box(
            Xf::pos(Vec3::new(sx * 0.135, 0.735, 0.112)).rot_y(sx * 0.25).rot_x(0.08),
            Vec3::new(0.083, 0.108, 0.024),
            0.014,
        );
        k.steel.bevel_box(
            Xf::pos(Vec3::new(sx * 0.205, 0.760, -0.010)).rot_y(sx * 1.15).rot_x(0.05),
            Vec3::new(0.095, 0.105, 0.022),
            0.014,
        );
    }
    k.steel.bevel_box(Xf::pos(Vec3::new(0.0, 0.725, 0.142)), Vec3::new(0.090, 0.118, 0.024), 0.014);

    // gorget rings
    add_torus(&mut k.steel, Vec3::new(0.0, 1.455, 0.0), 0.118, 0.030, Quat::IDENTITY, 20, 8);
    add_torus(&mut k.gold, Vec3::new(0.0, 1.495, 0.0), 0.128, 0.011, Quat::IDENTITY, 24, 6);
    add_torus(&mut k.gold, Vec3::new(0.0, 1.405, 0.0), 0.140, 0.009, Quat::IDENTITY, 24, 6);

    // ---- pauldrons and arms ----
    for sx in [-1.0f32, 1.0] {
        let x = sx * 0.325;
        add_sphere_scaled(
            &mut k.steel,
            Vec3::new(x, 1.385, 0.0),
            0.132,
            Vec3::new(1.16, 0.80, 1.02),
            20,
        );
        k.steel.bevel_box(
            Xf::pos(Vec3::new(sx * 0.398, 1.312, 0.0)).rot_z(-sx * 0.30),
            Vec3::new(0.088, 0.040, 0.112),
            0.026,
        );
        k.steel.bevel_box(
            Xf::pos(Vec3::new(sx * 0.418, 1.242, 0.0)).rot_z(-sx * 0.24),
            Vec3::new(0.082, 0.036, 0.102),
            0.024,
        );
        k.steel.bevel_box(
            Xf::pos(Vec3::new(sx * 0.430, 1.178, 0.0)).rot_z(-sx * 0.18),
            Vec3::new(0.076, 0.033, 0.093),
            0.022,
        );
        add_torus(
            &mut k.gold,
            Vec3::new(sx * 0.366, 1.355, 0.0),
            0.132,
            0.009,
            Quat::from_rotation_z(sx * 0.65),
            20,
            5,
        );
        // rivets on shoulder lames
        for j in 0..3 {
            add_sphere_scaled(
                &mut k.gold,
                Vec3::new(sx * (0.472 + 0.006 * j as f32), 1.316 - 0.068 * j as f32, 0.060),
                0.010,
                Vec3::ONE,
                8,
            );
        }
        // elbow cop, vambrace and gauntlet
        add_sphere_scaled(&mut k.steel, Vec3::new(sx * 0.385, 1.015, 0.035), 0.076, Vec3::new(1.0, 0.92, 1.0), 16);
        add_cyl(
            &mut k.steel,
            Vec3::new(sx * 0.392, 0.885, 0.060),
            0.060,
            0.235,
            0.014,
            Quat::from_rotation_x(0.20) * Quat::from_rotation_z(sx * 0.05),
            16,
        );
        k.steel.bevel_box(
            Xf::pos(Vec3::new(sx * 0.404, 0.752, 0.116)).rot_x(0.25),
            Vec3::new(0.052, 0.062, 0.064),
            0.022,
        );
        for f in 0..3 {
            k.steel.bevel_box(
                Xf::pos(Vec3::new(sx * (0.398 + 0.018 * f as f32), 0.694, 0.148 + 0.020 * f as f32)).rot_x(0.35),
                Vec3::new(0.016, 0.030, 0.026),
                0.008,
            );
        }
        k.gold.bevel_box(
            Xf::pos(Vec3::new(sx * 0.394, 0.862, 0.070)).rot_x(0.20),
            Vec3::new(0.066, 0.010, 0.066),
            0.006,
        );

        // ---- legs: cuisse, poleyn, greave, sabaton lames ----
        k.steel.bevel_box(
            Xf::pos(Vec3::new(sx * 0.125, 0.645, 0.035)).rot_x(0.04),
            Vec3::new(0.070, 0.155, 0.036),
            0.022,
        );
        add_sphere_scaled(
            &mut k.steel,
            Vec3::new(sx * 0.125, 0.445, 0.060),
            0.080,
            Vec3::new(1.0, 0.92, 1.0),
            16,
        );
        k.steel.bevel_box(
            Xf::pos(Vec3::new(sx * 0.125, 0.245, 0.012)),
            Vec3::new(0.067, 0.185, 0.076),
            0.028,
        );
        k.steel.bevel_box(
            Xf::pos(Vec3::new(sx * 0.125, 0.245, 0.086)),
            Vec3::new(0.018, 0.150, 0.014),
            0.008,
        );
        k.steel.bevel_box(
            Xf::pos(Vec3::new(sx * 0.125, 0.072, 0.062)),
            Vec3::new(0.080, 0.060, 0.142),
            0.030,
        );
        k.steel.bevel_box(
            Xf::pos(Vec3::new(sx * 0.125, 0.050, 0.172)),
            Vec3::new(0.074, 0.040, 0.052),
            0.022,
        );
        k.steel.bevel_box(
            Xf::pos(Vec3::new(sx * 0.125, 0.044, 0.218)),
            Vec3::new(0.064, 0.028, 0.038),
            0.018,
        );
        add_sphere_scaled(
            &mut k.gold,
            Vec3::new(sx * 0.125, 0.445, 0.125),
            0.021,
            Vec3::ONE,
            10,
        );
    }

    // ---- helmet: dome, brow, visor face, cheek guards, crest ----
    add_sphere_scaled(&mut k.steel, Vec3::new(0.0, 1.675, -0.008), 0.156, Vec3::new(1.0, 1.11, 1.05), 24);
    k.steel.bevel_box(
        Xf::pos(Vec3::new(0.0, 1.720, 0.092)).rot_x(-0.10),
        Vec3::new(0.122, 0.030, 0.080),
        0.025,
    );
    k.steel.bevel_box(
        Xf::pos(Vec3::new(0.0, 1.640, 0.120)).rot_x(0.06),
        Vec3::new(0.088, 0.086, 0.055),
        0.036,
    );
    k.steel.bevel_box(
        Xf::pos(Vec3::new(0.0, 1.612, 0.168)),
        Vec3::new(0.056, 0.040, 0.043),
        0.028,
    );
    k.steel.bevel_box(
        Xf::pos(Vec3::new(0.0, 1.695, 0.158)),
        Vec3::new(0.022, 0.018, 0.036),
        0.012,
    );
    for sx in [-1.0f32, 1.0] {
        k.steel.bevel_box(
            Xf::pos(Vec3::new(sx * 0.112, 1.605, 0.020)).rot_y(sx * 0.22),
            Vec3::new(0.030, 0.088, 0.102),
            0.022,
        );
        add_sphere_scaled(&mut k.gold, Vec3::new(sx * 0.132, 1.682, 0.052), 0.013, Vec3::ONE, 10);
    }
    k.gold.bevel_box(
        Xf::pos(Vec3::new(0.0, 1.824, -0.010)).rot_x(-0.10),
        Vec3::new(0.020, 0.050, 0.120),
        0.022,
    );
    k.gold.bevel_box(Xf::pos(Vec3::new(0.0, 1.774, 0.120)), Vec3::new(0.090, 0.012, 0.028), 0.008);
    // dark visor slit and breathing holes
    k.dark.bevel_box(Xf::pos(Vec3::new(0.0, 1.676, 0.171)), Vec3::new(0.074, 0.012, 0.018), 0.006);
    for row in 0..2 {
        for col in 0..4 {
            let x = 0.032 + col as f32 * 0.014;
            let y = 1.648 - row as f32 * 0.017;
            add_sphere_scaled(&mut k.dark, Vec3::new(x, y, 0.164), 0.0050, Vec3::ONE, 8);
        }
    }

    // ---- chainmail underlayer, aventail, mail sleeves and thighs ----
    k.chain.bevel_box(Xf::pos(Vec3::new(0.0, 1.10, 0.0)), Vec3::new(0.198, 0.265, 0.112), 0.030);
    add_cyl(&mut k.chain, Vec3::new(0.0, 1.515, -0.012), 0.120, 0.105, 0.020, Quat::IDENTITY, 20);
    k.chain.add(&prims::frustum(0.126, 0.170, 0.160, 20, 0.020), Xf::pos(Vec3::new(0.0, 1.540, -0.030)).rot_x(0.18));
    add_cyl(&mut k.chain, Vec3::new(0.0, 0.805, 0.0), 0.186, 0.150, 0.022, Quat::IDENTITY, 20);
    for sx in [-1.0f32, 1.0] {
        add_cyl(
            &mut k.chain,
            Vec3::new(sx * 0.360, 1.135, 0.018),
            0.058,
            0.220,
            0.018,
            Quat::from_rotation_z(sx * 0.06),
            14,
        );
        add_cyl(
            &mut k.chain,
            Vec3::new(sx * 0.388, 0.885, 0.050),
            0.048,
            0.160,
            0.014,
            Quat::from_rotation_x(0.20),
            14,
        );
        add_cyl(
            &mut k.chain,
            Vec3::new(sx * 0.125, 0.660, 0.0),
            0.078,
            0.240,
            0.020,
            Quat::IDENTITY,
            14,
        );
        add_cyl(
            &mut k.chain,
            Vec3::new(sx * 0.125, 0.280, 0.0),
            0.064,
            0.240,
            0.016,
            Quat::IDENTITY,
            14,
        );
    }

    // ---- leather belt, straps, scabbard, sword grip ----
    k.leather.add(
        &prims::cylinder(0.208, 0.060, 24, 0.012),
        Xf::pos(Vec3::new(0.0, 0.957, 0.0)).scale(Vec3::new(1.0, 1.0, 0.82)),
    );
    k.leather.bevel_box(Xf::pos(Vec3::new(0.0, 0.955, 0.168)), Vec3::new(0.042, 0.034, 0.012), 0.008);
    k.gold.bevel_box(Xf::pos(Vec3::new(0.0, 0.955, 0.181)), Vec3::new(0.028, 0.024, 0.008), 0.006);
    k.leather.bevel_box(
        Xf::pos(Vec3::new(-0.262, 0.575, -0.030)).rot_z(0.22).rot_x(-0.10),
        Vec3::new(0.022, 0.290, 0.018),
        0.012,
    );
    k.gold.bevel_box(
        Xf::pos(Vec3::new(-0.326, 0.282, -0.060)).rot_z(0.22).rot_x(-0.10),
        Vec3::new(0.026, 0.042, 0.022),
        0.010,
    );
    add_torus(&mut k.leather, Vec3::new(-0.236, 0.792, 0.048), 0.040, 0.010, Quat::from_rotation_z(0.22), 14, 5);
    // sword grip, crossguard and blade (right hand)
    k.leather.add(
        &prims::cylinder(0.019, 0.142, 12, 0.006),
        Xf::pos(Vec3::new(0.415, 0.770, 0.140)),
    );
    k.gold.bevel_box(Xf::pos(Vec3::new(0.415, 0.695, 0.140)), Vec3::new(0.112, 0.017, 0.024), 0.007);
    add_sphere_scaled(&mut k.gold, Vec3::new(0.415, 0.858, 0.140), 0.034, Vec3::ONE, 12);
    k.steel.bevel_box(
        Xf::pos(Vec3::new(0.415, 0.355, 0.140)),
        Vec3::new(0.024, 0.320, 0.0065),
        0.006,
    );
    k.dark.bevel_box(Xf::pos(Vec3::new(0.415, 0.355, 0.147)), Vec3::new(0.007, 0.275, 0.0020), 0.001);

    // ---- crimson cloth tabard panels, gold border, and horsehair plume ----
    k.cloth.bevel_box(Xf::pos(Vec3::new(0.0, 0.665, 0.132)).rot_x(0.04), Vec3::new(0.104, 0.160, 0.012), 0.006);
    k.cloth.bevel_box(Xf::pos(Vec3::new(0.0, 0.660, -0.132)), Vec3::new(0.112, 0.175, 0.012), 0.006);
    for x in [-0.092f32, 0.092] {
        k.gold.bevel_box(Xf::pos(Vec3::new(x, 0.665, 0.145)), Vec3::new(0.007, 0.152, 0.004), 0.002);
    }
    k.gold.bevel_box(Xf::pos(Vec3::new(0.0, 0.512, 0.146)), Vec3::new(0.095, 0.008, 0.004), 0.002);
    k.gold.bevel_box(Xf::pos(Vec3::new(0.0, 0.700, 0.147)), Vec3::new(0.038, 0.038, 0.004), 0.002);
    // plume: tapered segmented arc from the helmet crown down the back
    let plume_pts = [
        Vec3::new(0.0, 1.842, -0.028),
        Vec3::new(0.0, 1.856, -0.090),
        Vec3::new(0.0, 1.824, -0.160),
        Vec3::new(0.0, 1.756, -0.212),
        Vec3::new(0.0, 1.672, -0.240),
        Vec3::new(0.0, 1.578, -0.246),
    ];
    for seg in 0..plume_pts.len() - 1 {
        let r = 0.042 - 0.0045 * seg as f32;
        k.cloth.add_c(&prims::strut_cyl(plume_pts[seg], plume_pts[seg + 1], r, 10), Xf::ID, [1.10, 0.88, 0.85]);
    }

    // ---- ceramic composite chest tiles (three plates across the breastplate) ----
    k.ceramic.bevel_box(
        Xf::pos(Vec3::new(0.0, 1.235, 0.166)),
        Vec3::new(0.048, 0.104, 0.014),
        0.009,
    );
    k.ceramic.bevel_box(
        Xf::pos(Vec3::new(-0.109, 1.235, 0.153)).rot_y(-0.26),
        Vec3::new(0.052, 0.100, 0.014),
        0.009,
    );
    k.ceramic.bevel_box(
        Xf::pos(Vec3::new(0.109, 1.235, 0.153)).rot_y(0.26),
        Vec3::new(0.052, 0.100, 0.014),
        0.009,
    );
    // ceramic frame trim
    k.gold.bevel_box(Xf::pos(Vec3::new(0.0, 1.350, 0.172)), Vec3::new(0.158, 0.009, 0.010), 0.003);
    k.gold.bevel_box(Xf::pos(Vec3::new(0.0, 1.120, 0.172)), Vec3::new(0.158, 0.009, 0.010), 0.003);
    for x in [-0.162f32, 0.162] {
        k.gold.bevel_box(Xf::pos(Vec3::new(x, 1.235, 0.160)), Vec3::new(0.008, 0.118, 0.009), 0.003);
    }
    // rivets along fauld and cuirass borders
    for i in 0..5 {
        let x = -0.16 + 0.08 * i as f32;
        add_sphere_scaled(&mut k.gold, Vec3::new(x, 0.985, 0.142), 0.010, Vec3::ONE, 8);
    }
    for i in 0..3 {
        let y = 0.70 + 0.09 * i as f32;
        add_sphere_scaled(&mut k.gold, Vec3::new(-0.188, y, 0.088), 0.010, Vec3::ONE, 8);
        add_sphere_scaled(&mut k.gold, Vec3::new(0.188, y, 0.088), 0.010, Vec3::ONE, 8);
    }
    k
}

// ---------------------------------------------------------------------------------------------------
// Curved steel test plate, wooden shield, rifles and mannequins

struct PlateParts {
    steel: Part,
    iron: Part,
    wood: Part,
    gold: Part,
}

fn plate_panel_poses() -> Vec<(Vec3, Quat)> {
    let angles = [-2.0f32, -1.0, 0.0, 1.0, 2.0];
    angles
        .iter()
        .map(|&n| {
            let a = PLATE_YAW_BASE + n * PLATE_YAW_STEP;
            let pos = PLATE_FOCUS + Vec3::new(a.sin() * PLATE_RADIUS, PLATE_Y, a.cos() * PLATE_RADIUS);
            (pos, Quat::from_rotation_y(a))
        })
        .collect()
}

fn build_plate_parts() -> PlateParts {
    let mut p = PlateParts { steel: Part::new(), iron: Part::new(), wood: Part::new(), gold: Part::new() };
    for (idx, (pos, rot)) in plate_panel_poses().into_iter().enumerate() {
        let tint = 0.94 + 0.025 * idx as f32;
        p.steel.add_c(
            &prims::bevel_box(PLATE_HALF, 0.012, 2),
            Xf::pos(pos).quat(rot),
            [tint, tint, tint * 1.02],
        );
        // raised horizontal reinforcement ribs
        for ry in [-0.32f32, 0.0, 0.32] {
            let local = Vec3::new(0.0, ry, PLATE_HALF.z + 0.004);
            let rpos = pos + rot * local;
            p.steel.add_c(
                &prims::bevel_box(Vec3::new(0.088, 0.016, 0.007), 0.004, 1),
                Xf::pos(rpos).quat(rot),
                [tint * 1.04, tint * 1.04, tint * 1.06],
            );
        }
        // bolts / corner rivets
        for sx in [-0.072f32, 0.072] {
            for sy in [-0.41f32, 0.41] {
                let local = Vec3::new(sx, sy, PLATE_HALF.z + 0.006);
                add_sphere_scaled(&mut p.iron, pos + rot * local, 0.014, Vec3::ONE, 10);
            }
        }
        let side_tint = 0.9;
        let _ = side_tint;
        // backing bracket to the timber stand
        let back = pos - rot * Vec3::new(0.0, 0.0, 0.045);
        p.wood.add(
            &prims::bevel_box(Vec3::new(0.045, 0.46, 0.040), 0.010, 1),
            Xf::pos(back + Vec3::new(0.0, 0.0, -0.10)).quat(rot),
        );
        add_sphere_scaled(&mut p.gold, back + rot * Vec3::new(0.0, 0.0, 0.0), 0.016, Vec3::ONE, 10);
    }
    // A-frame timber stand behind the curved plate
    let stand_z = PLATE_FOCUS.z - 0.18;
    for sx in [-0.45f32, 0.45] {
        p.wood.add(
            &prims::strut_box(
                Vec3::new(sx, 0.0, stand_z),
                Vec3::new(sx * 0.8, 1.72, stand_z - 0.10),
                0.085,
            ),
            Xf::ID,
        );
    }
    p.wood.add(
        &prims::bevel_box(Vec3::new(0.64, 0.050, 0.065), 0.016, 2),
        Xf::pos(Vec3::new(0.0, 0.50, stand_z - 0.02)),
    );
    p.wood.add(
        &prims::bevel_box(Vec3::new(0.84, 0.040, 0.075), 0.014, 2),
        Xf::pos(Vec3::new(0.0, 0.02, stand_z - 0.02)),
    );
    p.wood.add(
        &prims::bevel_box(Vec3::new(0.58, 0.032, 0.048), 0.012, 2),
        Xf::pos(Vec3::new(0.0, 1.71, stand_z - 0.08)),
    );
    p.gold.add(
        &prims::bevel_box(Vec3::new(0.30, 0.030, 0.008), 0.006, 1),
        Xf::pos(Vec3::new(0.0, 1.18, stand_z + 0.06)),
    );
    p
}

struct ShieldParts {
    wood: Part,
    iron: Part,
    gold: Part,
    cloth: Part,
}

fn build_shield_parts() -> ShieldParts {
    let mut s = ShieldParts { wood: Part::new(), iron: Part::new(), gold: Part::new(), cloth: Part::new() };
    let center = SHIELD_CENTER;
    let rot = Quat::from_rotation_y(SHIELD_YAW);
    // gently domed timber shield face, lathe axis rotated to +Z
    let profile = [(0.0f32, 0.082f32), (0.11, 0.072), (0.22, 0.054), (0.305, 0.028), (0.350, 0.0)];
    let dome = prims::lathe(&profile, 32, false, 45.0);
    let dome_xf = Xf::pos(center).quat(rot * Quat::from_rotation_x(FRAC_PI_2));
    s.wood.add(&dome, dome_xf);
    // back face flat disk
    let back = prims::cylinder(0.346, 0.028, 32, 0.010);
    s.wood.add(&back, Xf::pos(center - rot * Vec3::new(0.0, 0.0, 0.028)).quat(rot * Quat::from_rotation_x(FRAC_PI_2)));
    // radial iron rim, boss and rivets
    add_ring_xy(&mut s.iron, center, 0.352, 0.022, rot, 32, 8);
    add_torus(&mut s.iron, center, 0.352, 0.020, rot * Quat::from_rotation_x(FRAC_PI_2), 32, 8);
    add_sphere_scaled(
        &mut s.iron,
        center + rot * Vec3::new(0.0, 0.0, 0.098),
        0.072,
        Vec3::new(1.0, 1.0, 0.72),
        18,
    );
    add_torus(
        &mut s.gold,
        center + rot * Vec3::new(0.0, 0.0, 0.072),
        0.102,
        0.014,
        rot * Quat::from_rotation_x(FRAC_PI_2),
        24,
        6,
    );
    for i in 0..10 {
        let a = TAU * i as f32 / 10.0;
        let p = center + rot * Vec3::new(0.320 * a.cos(), 0.320 * a.sin(), 0.020);
        add_sphere_scaled(&mut s.iron, p, 0.015, Vec3::ONE, 8);
    }
    // painted crimson cloth stripe band across the wood face
    for i in 0..3 {
        let y = -0.09 + 0.09 * i as f32;
        s.cloth.add(
            &prims::bevel_box(Vec3::new(0.205, 0.033, 0.008), 0.006, 1),
            Xf::pos(center + rot * Vec3::new(0.0, y, 0.052 + 0.004 * (1.0 - y.abs() * 3.0))).quat(rot),
        );
    }
    // timber easel stand behind shield
    for sx in [-0.26f32, 0.26] {
        let top = center + rot * Vec3::new(sx * 0.7, 0.54, -0.10);
        let foot = Vec3::new(center.x + sx, 0.0, center.z - 0.22);
        s.wood.add(&prims::strut_cyl(foot, top, 0.032, 10), Xf::ID);
    }
    s.wood.add(
        &prims::bevel_box(Vec3::new(0.36, 0.042, 0.060), 0.014, 2),
        Xf::pos(Vec3::new(center.x, 0.04, center.z - 0.12)),
    );
    s.wood.add(
        &prims::bevel_box(Vec3::new(0.32, 0.032, 0.045), 0.012, 2),
        Xf::pos(Vec3::new(center.x, 0.86, center.z - 0.20)).quat(rot),
    );
    s.leather_straps(center, rot);
    s
}

impl ShieldParts {
    fn leather_straps(&mut self, center: Vec3, rot: Quat) {
        // back straps merged into wood group to avoid extra material (small dark wood boxes)
        for sx in [-0.16f32, 0.16] {
            self.wood.add(
                &prims::bevel_box(Vec3::new(0.035, 0.190, 0.010), 0.006, 1),
                Xf::pos(center + rot * Vec3::new(sx, 0.0, -0.050)).quat(rot),
            );
        }
    }
}

// ---- rifles ----

struct RifleParts {
    metal: Part,
    furniture: Part,
}

fn build_rifle_parts() -> RifleParts {
    let mut r = RifleParts { metal: Part::new(), furniture: Part::new() };
    // receiver and rail (origin at the grip/shoulder pivot, muzzle toward -Z)
    r.metal.bevel_box(Xf::pos(Vec3::new(0.0, 0.0, -0.095)), Vec3::new(0.026, 0.040, 0.132), 0.012);
    r.metal.bevel_box(Xf::pos(Vec3::new(0.0, 0.052, -0.10)), Vec3::new(0.014, 0.010, 0.165), 0.004);
    r.metal.bevel_box(Xf::pos(Vec3::new(0.0, 0.045, -0.11)), Vec3::new(0.020, 0.007, 0.15), 0.003);
    // barrel, gas block, muzzle brake
    add_cyl(&mut r.metal, Vec3::new(0.0, 0.012, -0.46), 0.0115, 0.38, 0.003, Quat::from_rotation_x(FRAC_PI_2), 14);
    r.metal.bevel_box(Xf::pos(Vec3::new(0.0, 0.012, -0.30)), Vec3::new(0.017, 0.022, 0.028), 0.006);
    add_cyl(&mut r.metal, Vec3::new(0.0, 0.012, -0.675), 0.017, 0.070, 0.004, Quat::from_rotation_x(FRAC_PI_2), 14);
    for z in [-0.66f32, -0.675, -0.69] {
        add_cyl(&mut r.metal, Vec3::new(0.0, 0.012, z), 0.019, 0.006, 0.001, Quat::from_rotation_x(FRAC_PI_2), 12);
    }
    // handguard with ventilation slots
    r.furniture.bevel_box(Xf::pos(Vec3::new(0.0, 0.008, -0.305)), Vec3::new(0.026, 0.031, 0.145), 0.014);
    for i in 0..4 {
        let z = -0.24 - 0.045 * i as f32;
        r.metal.bevel_box(Xf::pos(Vec3::new(0.0, 0.033, z)), Vec3::new(0.012, 0.003, 0.016), 0.001);
        r.metal.bevel_box(Xf::pos(Vec3::new(0.026, 0.008, z)), Vec3::new(0.003, 0.010, 0.016), 0.001);
        r.metal.bevel_box(Xf::pos(Vec3::new(-0.026, 0.008, z)), Vec3::new(0.003, 0.010, 0.016), 0.001);
    }
    // buttstock skeleton
    r.furniture.bevel_box(Xf::pos(Vec3::new(0.0, 0.002, 0.160)), Vec3::new(0.023, 0.046, 0.040), 0.010);
    r.furniture.bevel_box(Xf::pos(Vec3::new(0.0, -0.012, 0.245)), Vec3::new(0.018, 0.026, 0.100), 0.008);
    r.furniture.bevel_box(Xf::pos(Vec3::new(0.0, 0.030, 0.295)), Vec3::new(0.026, 0.065, 0.026), 0.010);
    r.furniture.bevel_box(Xf::pos(Vec3::new(0.0, -0.005, 0.330)), Vec3::new(0.028, 0.078, 0.014), 0.008);
    r.furniture.bevel_box(Xf::pos(Vec3::new(0.0, -0.060, 0.262)), Vec3::new(0.016, 0.014, 0.078), 0.006);
    // pistol grip, trigger guard, magazine
    r.furniture.bevel_box(Xf::pos(Vec3::new(0.0, -0.090, 0.020)).rot_x(-0.30), Vec3::new(0.020, 0.062, 0.027), 0.012);
    r.furniture.bevel_box(Xf::pos(Vec3::new(0.0, -0.125, 0.040)).rot_x(-0.30), Vec3::new(0.022, 0.014, 0.032), 0.006);
    add_torus(&mut r.metal, Vec3::new(0.0, -0.076, -0.026), 0.034, 0.005, Quat::from_rotation_x(FRAC_PI_2), 16, 5);
    r.metal.bevel_box(Xf::pos(Vec3::new(0.0, -0.118, -0.075)).rot_x(0.14), Vec3::new(0.018, 0.085, 0.036), 0.008);
    r.metal.bevel_box(Xf::pos(Vec3::new(0.0, -0.202, -0.087)).rot_x(0.14), Vec3::new(0.020, 0.014, 0.040), 0.005);
    // vertical foregrip
    r.furniture.bevel_box(Xf::pos(Vec3::new(0.0, -0.072, -0.355)).rot_x(0.08), Vec3::new(0.018, 0.060, 0.020), 0.010);
    // scope tube + rings + lenses
    add_cyl(&mut r.metal, Vec3::new(0.0, 0.082, -0.105), 0.024, 0.205, 0.005, Quat::from_rotation_x(FRAC_PI_2), 18);
    for z in [-0.185f32, -0.03] {
        add_cyl(&mut r.metal, Vec3::new(0.0, 0.082, z), 0.028, 0.026, 0.004, Quat::from_rotation_x(FRAC_PI_2), 18);
        r.metal.bevel_box(Xf::pos(Vec3::new(0.0, 0.055, z)), Vec3::new(0.014, 0.026, 0.016), 0.004);
    }
    let _ = &mut r.furniture;
    r
}

// ---------------------------------------------------------------------------------------------------
// Range architecture

struct RangeParts {
    brick: Part,
    stone: Part,
    wood: Part,
    iron: Part,
    cloth: Part,
    ground: MeshData,
}

fn build_range_parts() -> RangeParts {
    let mut brick = Part::new();
    let mut stone = Part::new();
    let mut wood = Part::new();
    let mut iron = Part::new();
    let mut cloth = Part::new();

    // cobblestone ground plane with metric UVs (extend behind the walls so the horizon is filled)
    let ground = prims::plane(30.0, 26.0, 1, 1);

    // back brick wall z = -4.0, front face around z = -3.72
    brick.bevel_box(Xf::pos(Vec3::new(-0.4, 2.15, -4.0)), Vec3::new(8.6, 2.15, 0.28), 0.03);
    // stone plinth course and top coping
    stone.bevel_box(Xf::pos(Vec3::new(-0.4, 0.16, -3.98)), Vec3::new(8.65, 0.16, 0.34), 0.04);
    stone.bevel_box(Xf::pos(Vec3::new(-0.4, 4.38, -4.0)), Vec3::new(8.72, 0.14, 0.36), 0.04);
    // crenellations / merlons along the wall top
    for i in 0..12 {
        let x = -8.2 + i as f32 * 1.45;
        brick.bevel_box(Xf::pos(Vec3::new(x, 4.83, -4.0)), Vec3::new(0.44, 0.39, 0.30), 0.025);
        stone.bevel_box(Xf::pos(Vec3::new(x, 5.24, -4.0)), Vec3::new(0.50, 0.075, 0.35), 0.022);
    }
    // brick pilasters with stone bases and capitals
    for x in [-5.6f32, -2.85, 2.65, 5.5] {
        brick.bevel_box(Xf::pos(Vec3::new(x, 2.16, -3.60)), Vec3::new(0.40, 2.02, 0.20), 0.035);
        stone.bevel_box(Xf::pos(Vec3::new(x, 0.32, -3.58)), Vec3::new(0.48, 0.32, 0.28), 0.04);
        stone.bevel_box(Xf::pos(Vec3::new(x, 4.18, -3.58)), Vec3::new(0.48, 0.16, 0.28), 0.04);
    }
    // central recessed arch bay behind the knight (dark interior + stone voussoirs)
    for i in 0..9 {
        let a = PI * (i as f32 + 0.5) / 9.0;
        let x = 0.35 + 0.95 * a.cos() * -1.0;
        let y = 2.55 + 0.95 * a.sin();
        stone.bevel_box(
            Xf::pos(Vec3::new(x, y, -3.66)).rot_z(a - FRAC_PI_2),
            Vec3::new(0.17, 0.19, 0.15),
            0.04,
        );
    }
    // door / dark alcove inside arch
    iron.bevel_box(Xf::pos(Vec3::new(0.35, 1.75, -3.70)), Vec3::new(0.86, 1.35, 0.05), 0.02);
    wood.bevel_box(Xf::pos(Vec3::new(0.35, 1.70, -3.63)), Vec3::new(0.74, 1.30, 0.045), 0.02);
    for i in 0..4 {
        let x = -0.25 + i as f32 * 0.22 + 0.35;
        iron.bevel_box(Xf::pos(Vec3::new(x, 1.70, -3.58)), Vec3::new(0.018, 1.28, 0.014), 0.005);
    }
    for i in 0..3 {
        let y = 0.78 + i as f32 * 0.92;
        iron.bevel_box(Xf::pos(Vec3::new(0.35, y, -3.575)), Vec3::new(0.74, 0.030, 0.022), 0.008);
    }
    // hanging crimson banners with gold borders
    for (bx, by) in [(-2.85f32, 3.05f32), (2.65, 3.05)] {
        cloth.bevel_box(Xf::pos(Vec3::new(bx, by, -3.56)), Vec3::new(0.34, 0.88, 0.015), 0.010);
        for sx in [-0.32f32, 0.32] {
            iron.bevel_box(Xf::pos(Vec3::new(bx + sx, by, -3.545)), Vec3::new(0.020, 0.86, 0.008), 0.003);
        }
        wood.add(&prims::cylinder(0.032, 0.82, 12, 0.006), Xf::pos(Vec3::new(bx, by + 0.90, -3.55)).rot_z(FRAC_PI_2));
        stone.bevel_box(Xf::pos(Vec3::new(bx, by + 0.02, -3.545)), Vec3::new(0.11, 0.11, 0.008), 0.004);
    }
    // knight's low stone plinth
    let plinth = Vec3::new(KNIGHT_ROOT.x, 0.02, KNIGHT_ROOT.z);
    stone.bevel_box(Xf::pos(plinth + Vec3::new(0.0, 0.02, -0.05)), Vec3::new(0.66, 0.045, 0.62), 0.025);
    stone.bevel_box(Xf::pos(plinth + Vec3::new(0.0, 0.085, -0.05)), Vec3::new(0.56, 0.025, 0.52), 0.02);

    // timber rack / scaffold beams against the right wall area
    wood.bevel_box(Xf::pos(Vec3::new(3.9, 2.65, -3.35)), Vec3::new(1.45, 0.09, 0.12), 0.02);
    for x in [2.55f32, 5.25] {
        wood.bevel_box(Xf::pos(Vec3::new(x, 1.32, -3.30)), Vec3::new(0.09, 1.32, 0.10), 0.02);
        stone.bevel_box(Xf::pos(Vec3::new(x, 0.12, -3.30)), Vec3::new(0.20, 0.12, 0.20), 0.025);
    }
    // leaning polearms on the rack
    for i in 0..4 {
        let x = 2.85 + i as f32 * 0.62;
        let base = Vec3::new(x, 0.03, -3.20);
        let top = Vec3::new(x + 0.12, 2.85, -3.36);
        wood.add(&prims::strut_cyl(base, top, 0.022, 8), Xf::ID);
        let tip_base = top;
        let tip_dir = (top - base).normalize();
        let blade_pos = tip_base + tip_dir * 0.20;
        iron.add(
            &prims::bevel_box(Vec3::new(0.055, 0.010, 0.025), 0.005, 1),
            Xf::pos(blade_pos).quat(Quat::from_rotation_arc(Vec3::Y, tip_dir)),
        );
    }
    // wall braziers with iron brackets and warm emissive bowls
    for x in [-4.25f32, 3.45] {
        let pos = Vec3::new(x, 2.35, -3.45);
        iron.add(&prims::strut_cyl(pos + Vec3::new(0.0, 0.0, 0.34), pos, 0.028, 8), Xf::ID);
        iron.bevel_box(Xf::pos(pos), Vec3::new(0.15, 0.045, 0.15), 0.02);
        iron.bevel_box(Xf::pos(pos + Vec3::new(0.0, 0.06, 0.0)), Vec3::new(0.12, 0.025, 0.12), 0.015);
    }
    // low stone benches / blocks around the range edges
    for (x, z, hx, hy, hz) in [
        (-3.35f32, -2.90f32, 0.42f32, 0.22f32, 0.50f32),
        (2.10, -3.05, 0.55, 0.28, 0.45),
        (-3.20, -1.75, 0.34, 0.17, 0.34),
    ] {
        stone.bevel_box(Xf::pos(Vec3::new(x, hy, z)), Vec3::new(hx, hy, hz), 0.03);
    }
    // timber bench / crate near left wall
    wood.bevel_box(Xf::pos(Vec3::new(-4.15, 0.42, -2.65)), Vec3::new(0.62, 0.06, 0.34), 0.02);
    wood.bevel_box(Xf::pos(Vec3::new(-4.15, 0.58, -2.65)).rot_y(0.10), Vec3::new(0.48, 0.12, 0.25), 0.018);
    for x in [-4.62f32, -3.68] {
        for z in [-2.88f32, -2.42] {
            wood.bevel_box(Xf::pos(Vec3::new(x, 0.20, z)), Vec3::new(0.055, 0.20, 0.055), 0.014);
        }
    }
    // lantern hanging from the timber beam
    for (lx, lz) in [(-0.05f32, -2.55f32), (2.15, -2.85)] {
        wood.add(&prims::strut_cyl(Vec3::new(lx, 3.45, lz), Vec3::new(lx, 2.92, lz), 0.014, 8), Xf::ID);
        iron.bevel_box(Xf::pos(Vec3::new(lx, 2.86, lz)), Vec3::new(0.085, 0.11, 0.085), 0.018);
        cloth.bevel_box(Xf::pos(Vec3::new(lx, 2.72, lz)), Vec3::new(0.060, 0.020, 0.060), 0.008);
    }
    // timber beam overhead spanning the range
    wood.bevel_box(Xf::pos(Vec3::new(0.6, 3.55, -2.70)), Vec3::new(3.6, 0.11, 0.13), 0.025);
    for x in [-2.85f32, 3.95] {
        wood.bevel_box(Xf::pos(Vec3::new(x, 1.78, -2.75)), Vec3::new(0.13, 1.78, 0.13), 0.025);
        stone.bevel_box(Xf::pos(Vec3::new(x, 0.14, -2.75)), Vec3::new(0.26, 0.14, 0.26), 0.03);
    }

    RangeParts { brick, stone, wood, iron, cloth, ground }
}

// ---------------------------------------------------------------------------------------------------
// Crossbow / bolts? not needed: shadow flag helper and particles

#[derive(Clone, Copy, Debug, PartialEq)]
enum EventKind {
    Penetrate,
    Partial,
    Stopped,
    Ricochet { deflected_dir: Vec3 },
}

#[derive(Clone, Copy, Debug)]
struct ImpactEvent {
    launch_t: f32,
    impact_t: f32,
    start: Vec3,
    impact_point: Vec3,
    hit_normal: Vec3,
    exit_point: Vec3,
    exit_dir: Vec3,
    kind: EventKind,
    residual: f32,
    spark: f32,
    seed: u32,
}

fn outcome_kind(outcome: ImpactOutcome) -> EventKind {
    match outcome {
        ImpactOutcome::Ricochet { deflected_dir, .. } => EventKind::Ricochet { deflected_dir },
        ImpactOutcome::Stopped => EventKind::Stopped,
        ImpactOutcome::PartialPenetration => EventKind::Partial,
        ImpactOutcome::FullPenetration => EventKind::Penetrate,
    }
}

fn resolve_event(
    rig: &mut HitboxRig,
    origin: Vec3,
    dir: Vec3,
    launch_t: f32,
    travel: f32,
    proj: &ProjectileSpec,
    seed: u32,
) -> ImpactEvent {
    let rep = rig
        .resolve_impact(origin, dir, 8.0, proj, seed as u64)
        .unwrap_or_else(|| panic!("showcase ray missed all zones: origin {origin:?} dir {dir:?} seed {seed}"));
    let dir_n = dir.normalize();
    let impact_point = match rep.outcome {
        ImpactOutcome::Ricochet { .. } => rep.hit_point,
        _ => rep.hit_point,
    };
    let kind = outcome_kind(rep.outcome);
    let deflected = match rep.outcome {
        ImpactOutcome::Ricochet { deflected_dir, .. } => deflected_dir,
        _ => Vec3::ZERO,
    };
    let _ = deflected;
    ImpactEvent {
        launch_t,
        impact_t: launch_t + travel,
        start: origin,
        impact_point,
        hit_normal: rep.hit_normal,
        exit_point: rep.exit_point,
        exit_dir: rep.exit_dir,
        kind,
        residual: rep.residual_velocity_mps,
        spark: rep.spark_intensity,
        seed,
    }
    .with_dir_used(dir_n)
}

impl ImpactEvent {
    fn with_dir_used(self, _d: Vec3) -> Self {
        self
    }
}

fn hash01(mut x: u64) -> f32 {
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
    x ^= x >> 33;
    x = x.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    x ^= x >> 33;
    ((x >> 40) as f32) / 16_777_216.0
}

fn add_beam(particles: &mut Vec<ParticleSprite>, a: Vec3, b: Vec3, width: f32, color: [f32; 4], seed: u32) {
    let delta = b - a;
    let len = delta.length();
    if len < 1e-4 || !color[3].is_finite() || color[3] <= 0.002 {
        return;
    }
    let mid = (a + b) * 0.5;
    let mut p = ParticleSprite::new(mid, width, color, ParticleKind::Stretched);
    p.axis = delta / len;
    p.length = len;
    p.shape = 0;
    p.seed = seed;
    p.age = 0.2;
    particles.push(p);
}

fn add_glow(particles: &mut Vec<ParticleSprite>, pos: Vec3, size: f32, color: [f32; 4], seed: u32) {
    if !color[3].is_finite() || color[3] <= 0.002 || size <= 0.0 {
        return;
    }
    let mut p = ParticleSprite::new(pos, size, color, ParticleKind::Additive);
    p.shape = 1;
    p.seed = seed;
    p.age = 0.2;
    particles.push(p);
}

fn add_ring(particles: &mut Vec<ParticleSprite>, pos: Vec3, size: f32, color: [f32; 4], seed: u32) {
    if !color[3].is_finite() || color[3] <= 0.002 || size <= 0.0 {
        return;
    }
    let mut p = ParticleSprite::new(pos, size, color, ParticleKind::Additive);
    p.shape = 4;
    p.seed = seed;
    p.age = 0.2;
    particles.push(p);
}

fn add_puff(
    particles: &mut Vec<ParticleSprite>,
    pos: Vec3,
    vel: Vec3,
    age: f32,
    life: f32,
    size: f32,
    color: [f32; 3],
    seed: u32,
) {
    if age >= life {
        return;
    }
    let f = (age / life).clamp(0.0, 1.0);
    let pos = pos + vel * age + Vec3::new(0.0, -0.6 * age * age, 0.0);
    let size = size * (0.55 + 1.1 * f);
    let alpha = (1.0 - f).powf(1.4) * 0.42;
    let mut p = ParticleSprite::new(pos, size, [color[0], color[1], color[2], alpha], ParticleKind::Smoke);
    p.shape = 0;
    p.rotation = hash01(seed as u64 * 73 + 11) * TAU;
    p.softness = 0.4;
    p.lit = true;
    p.age = f;
    p.seed = seed;
    p.density = 0.50;
    particles.push(p);
}

fn add_spark(
    particles: &mut Vec<ParticleSprite>,
    pos: Vec3,
    vel: Vec3,
    age: f32,
    life: f32,
    color: [f32; 3],
    seed: u32,
) {
    if age < 0.0 || age >= life {
        return;
    }
    let f = (age / life).clamp(0.0, 1.0);
    let fade = (1.0 - f).powf(1.2);
    let p0 = pos + vel * age + Vec3::new(0.0, -4.9 * age * age, 0.0);
    let dt = 0.030f32;
    let a0 = (age - dt).max(0.0);
    let p_prev = pos + vel * a0 + Vec3::new(0.0, -4.9 * a0 * a0, 0.0);
    let dirv = vel + Vec3::new(0.0, -9.81 * age, 0.0);
    let len = (p0 - p_prev).length().max(0.035);
    let mid = (p0 + p_prev) * 0.5;
    let axis = if dirv.length_squared() > 1e-6 { dirv.normalize() } else { Vec3::X };
    let mut s = ParticleSprite::new(
        mid,
        0.016 + 0.012 * hash01(seed as u64 * 31 + 7),
        [color[0], color[1], color[2], fade],
        ParticleKind::Stretched,
    );
    s.axis = axis;
    s.length = len;
    s.shape = 0;
    s.seed = seed;
    s.age = 0.2;
    particles.push(s);
    add_glow(
        particles,
        p0,
        0.035 + 0.02 * hash01(seed as u64 * 19 + 3),
        [color[0], color[1], color[2], fade * 0.9],
        seed + 5,
    );
}

fn build_effects(events: &[ImpactEvent], t: f32, particles: &mut Vec<ParticleSprite>, include_smoke: bool) {
    for (ei, ev) in events.iter().enumerate() {
        let seed = ev.seed;
        let base_seed = (seed as u64) * 131 + 17;
        // incoming projectile tracer
        if t >= ev.launch_t && t < ev.impact_t {
            let total = (ev.impact_t - ev.launch_t).max(1e-4);
            let f = ((t - ev.launch_t) / total).clamp(0.0, 1.0);
            let pos = ev.start.lerp(ev.impact_point, f);
            let prev_f = ((t - 0.052 - ev.launch_t) / total).clamp(0.0, 1.0);
            let prev = ev.start.lerp(ev.impact_point, prev_f);
            add_beam(particles, prev, pos, 0.075, [0.35, 1.6, 3.4, 0.55], seed + 9);
            add_beam(particles, prev, pos, 0.048, [1.9, 4.4, 7.6, 0.95], seed);
            add_beam(particles, prev.lerp(pos, 0.35), pos, 0.022, [5.5, 8.8, 12.0, 1.0], seed + 1);
            add_glow(particles, pos, 0.14, [2.8, 6.2, 10.0, 1.0], seed + 2);
            add_glow(particles, prev, 0.06, [1.8, 4.2, 7.2, 0.7], seed + 3);
        }
        if t < ev.impact_t {
            continue;
        }
        let age = t - ev.impact_t;
        if age < 0.0 {
            continue;
        }
        let flash_life = 0.15f32;
        if age < flash_life {
            let f = (1.0 - age / flash_life).powf(0.8);
            add_glow(particles, ev.impact_point + ev.hit_normal * 0.02, 0.44 * (0.45 + 0.55 * f), [6.5, 5.0, 3.0, f], seed + 3);
            add_ring(
                particles,
                ev.impact_point + ev.hit_normal * 0.015,
                0.22 + age * 3.0,
                [3.2, 2.5, 1.6, f * 0.8],
                seed + 4,
            );
        }
        match ev.kind {
            EventKind::Penetrate | EventKind::Partial => {
                let beam_life = if matches!(ev.kind, EventKind::Penetrate) { 1.15 } else { 0.62 };
                if age < beam_life {
                    let fade = (1.0 - age / beam_life).powf(1.05);
                    let out_len = if matches!(ev.kind, EventKind::Penetrate) {
                        1.05 + 1.15 * (ev.residual / 880.0).clamp(0.25, 1.0)
                    } else {
                        0.85
                    };
                    let far = ev.exit_point + ev.exit_dir * out_len;
                    // hot crimson entry flare + electric cyan exit tracer core
                    add_glow(
                        particles,
                        ev.impact_point + ev.hit_normal * 0.03,
                        0.24 * (0.4 + 0.6 * fade),
                        [5.6, 1.0, 0.35, 0.9 * fade],
                        seed + 10,
                    );
                    add_beam(particles, ev.exit_point, far, 0.17, [0.10, 1.1, 3.4, 0.40 * fade], seed + 15);
                    add_beam(particles, ev.exit_point, far, 0.105, [0.28, 2.4, 5.8, 0.62 * fade], seed + 11);
                    add_beam(particles, ev.exit_point, far, 0.044, [3.2, 7.6, 11.5, 0.98 * fade], seed + 12);
                    add_glow(
                        particles,
                        ev.exit_point,
                        0.24 * (0.4 + 0.6 * fade),
                        [1.8, 5.2, 9.8, fade],
                        seed + 13,
                    );
                    add_glow(particles, ev.exit_point + ev.exit_dir * 0.06, 0.12 * fade, [3.0, 6.4, 10.0, fade], seed + 16);
                    add_glow(particles, far, 0.12 * fade, [0.8, 3.8, 7.8, fade * 0.85], seed + 14);
                    // exit sparks streaming along the exit direction
                    for s in 0..9u32 {
                        let h1 = hash01(base_seed + s as u64 * 37 + 1);
                        let h2 = hash01(base_seed + s as u64 * 53 + 2);
                        let h3 = hash01(base_seed + s as u64 * 71 + 3);
                        let axis = ev.exit_dir;
                        let side = axis.cross(Vec3::Y).normalize_or_zero();
                        let up = side.cross(axis);
                        let ang = h1 * TAU;
                        let spread = (h2 - 0.25) * 0.75;
                        let dirv = (axis + side * ang.cos() * spread + up * ang.sin() * spread).normalize();
                        let vel = dirv * (1.0 + h3 * 2.2);
                        add_spark(
                            particles,
                            ev.exit_point,
                            vel,
                            age,
                            0.38 + 0.25 * h1,
                            [1.6, 4.8, 7.6],
                            seed + 100 + s,
                        );
                    }
                    // entry-side bright chips/sparks (electric cyan-white, contrasting with the warm ricochet arcs)
                    for s in 0..12u32 {
                        let h1 = hash01(base_seed + s as u64 * 91 + 7);
                        let h2 = hash01(base_seed + s as u64 * 97 + 8);
                        let h3 = hash01(base_seed + s as u64 * 101 + 9);
                        let side = ev.hit_normal.cross(if ev.hit_normal.x.abs() < 0.9 { Vec3::X } else { Vec3::Y }).normalize_or_zero();
                        let up = ev.hit_normal.cross(side);
                        let ang = h1 * TAU;
                        let tangent = side * ang.cos() + up * ang.sin();
                        let dirv = (ev.hit_normal * (0.45 + h2 * 0.8) + tangent * (0.5 + h3)).normalize();
                        let vel = dirv * (0.8 + h1 * 2.0);
                        add_spark(
                            particles,
                            ev.impact_point,
                            vel,
                            age,
                            0.32 + 0.30 * h2,
                            [1.8, 5.2, 8.8],
                            seed + 120 + s,
                        );
                    }
                    if include_smoke {
                        for s in 0..5u32 {
                            let h1 = hash01(base_seed + s as u64 * 23 + 11);
                            let h2 = hash01(base_seed + s as u64 * 29 + 12);
                            let off = Vec3::new((h1 - 0.5) * 0.14, (h2 - 0.5) * 0.14, (hash01(base_seed + s as u64 + 13) - 0.5) * 0.10);
                            let vel = ev.hit_normal * (0.35 + h1 * 0.5) + Vec3::new((h2 - 0.5) * 0.3, 0.35, 0.0);
                            add_puff(
                                particles,
                                ev.impact_point + off,
                                vel,
                                age,
                                0.72 + 0.35 * h2,
                                0.16 + 0.10 * h1,
                                [0.48, 0.47, 0.48],
                                seed + 160 + s,
                            );
                        }
                    }
                }
            }
            EventKind::Ricochet { deflected_dir } => {
                let arclife = 1.12f32;
                if age < arclife {
                    let fade = (1.0 - age / arclife).powf(1.0);
                    let speed = 3.7 + 2.1 * ev.spark.clamp(0.0, 1.0);
                    let arc_t = age.min(0.86);
                    let grav = Vec3::new(0.0, -4.4, 0.0);
                    let sample_n = 30usize;
                    let mut prev = ev.impact_point + ev.hit_normal * 0.015;
                    for k in 1..=sample_n {
                        let s = arc_t * k as f32 / sample_n as f32;
                        let pos = ev.impact_point
                            + deflected_dir * (speed * s)
                            + grav * (0.5 * s * s)
                            + ev.hit_normal * 0.02;
                        let seg_fade = fade * (0.50 + 0.50 * (1.0 - k as f32 / sample_n as f32 * 0.40));
                        add_beam(
                            particles,
                            prev,
                            pos,
                            0.085,
                            [2.4, 0.86, 0.09, 0.30 * seg_fade],
                            seed + 190 + k as u32,
                        );
                        add_beam(
                            particles,
                            prev,
                            pos,
                            0.050,
                            [6.2, 2.6, 0.38, 0.80 * seg_fade],
                            seed + 200 + k as u32,
                        );
                        add_beam(
                            particles,
                            prev,
                            pos,
                            0.020,
                            [9.2, 5.8, 1.9, 0.98 * seg_fade],
                            seed + 240 + k as u32,
                        );
                        prev = pos;
                        if k % 10 == 0 && k < sample_n {
                            add_glow(particles, pos, 0.055 * seg_fade, [6.8, 3.6, 0.9, seg_fade], seed + 300 + k as u32);
                        }
                    }
                    add_glow(particles, prev, 0.13, [7.2, 4.0, 1.0, fade], seed + 330);
                }
                // golden glancing spark fan
                let spark_life = 0.88f32;
                if age < spark_life {
                    for s in 0..26u32 {
                        let h1 = hash01(base_seed + s as u64 * 41 + 21);
                        let h2 = hash01(base_seed + s as u64 * 43 + 22);
                        let h3 = hash01(base_seed + s as u64 * 47 + 23);
                        let axis = deflected_dir;
                        let side = axis.cross(Vec3::Y).normalize_or_zero();
                        let up = side.cross(axis);
                        let ang = h1 * TAU;
                        let spread = 0.35 + 0.45 * h2;
                        let dirv = (axis + side * ang.cos() * spread + up * ang.sin() * spread + ev.hit_normal * 0.18).normalize();
                        let vel = dirv * (1.5 + h3 * 3.6);
                        add_spark(
                            particles,
                            ev.impact_point + ev.hit_normal * 0.025,
                            vel,
                            age,
                            spark_life * (0.55 + 0.45 * h2),
                            [6.8, 2.9, 0.50],
                            seed + 400 + s,
                        );
                    }
                    // a few brief white-hot chips
                    for s in 0..5u32 {
                        let h1 = hash01(base_seed + s as u64 * 61 + 31);
                        let h2 = hash01(base_seed + s as u64 * 67 + 32);
                        let dirv = (deflected_dir + Vec3::new((h1 - 0.5) * 0.9, 0.25 + h2 * 0.4, (h2 - 0.5) * 0.4)).normalize();
                        add_spark(
                            particles,
                            ev.impact_point,
                            dirv * (2.0 + 2.0 * h1),
                            age,
                            0.45 + 0.25 * h2,
                            [6.0, 4.8, 2.6],
                            seed + 450 + s,
                        );
                    }
                }
                if include_smoke {
                    for s in 0..2u32 {
                        let h1 = hash01(base_seed + s as u64 * 79 + 41);
                        add_puff(
                            particles,
                            ev.impact_point + ev.hit_normal * 0.04,
                            ev.hit_normal * 0.25 + Vec3::new((h1 - 0.5) * 0.3, 0.30, 0.0),
                            age,
                            0.65 + 0.25 * h1,
                            0.13 + 0.06 * h1,
                            [0.46, 0.44, 0.42],
                            seed + 480 + s,
                        );
                    }
                }
            }
            EventKind::Stopped => {
                if age < 0.55 {
                    let fade = (1.0 - age / 0.55).powf(1.2);
                    add_glow(particles, ev.impact_point + ev.hit_normal * 0.03, 0.14 * fade, [4.2, 1.8, 0.5, fade], seed + 500);
                    for s in 0..6u32 {
                        let h1 = hash01(base_seed + s as u64 * 89 + 51);
                        let h2 = hash01(base_seed + s as u64 * 97 + 52);
                        let side = ev.hit_normal.cross(Vec3::Y).normalize_or_zero();
                        let dirv = (ev.hit_normal * 0.6 + side * (h1 - 0.5) * 1.2 + Vec3::Y * h2 * 0.5).normalize();
                        add_spark(particles, ev.impact_point, dirv * (0.8 + h2 * 1.4), age, 0.32 + 0.15 * h1, [4.8, 2.2, 0.6], seed + 520 + s);
                    }
                }
            }
        }
        let _ = ei;
    }
}

// ---------------------------------------------------------------------------------------------------
// Hitbox rigs for the knights / plate / shield and the volley event list

fn build_combat_rigs() -> (HitboxRig, HitboxRig, HitboxRig) {
    let mut knight = HitboxRig::armored_knight();
    for z in &mut knight.zones {
        if z.name == "cuirass" {
            z.layers = vec![
                ArmorLayer::new(ArmorMaterial::CERAMIC_COMPOSITE, 14.0),
                ArmorLayer::new(ArmorMaterial::HARDENED_PLATE, 4.0),
                ArmorLayer::new(ArmorMaterial::CHAINMAIL, 3.0),
                ArmorLayer::new(ArmorMaterial::FLESH, 140.0),
            ];
        }
    }
    knight.update_from_root(KNIGHT_ROOT, Quat::IDENTITY);

    let mut plate = HitboxRig::new(
        plate_panel_poses()
            .into_iter()
            .enumerate()
            .map(|(i, (pos, rot))| HitZone {
                id: 100 + i as u32,
                name: "curved_steel_plate",
                part_tag: 20 + i as u16,
                damage_multiplier: 1.0,
                local_pos: pos,
                local_rot: rot,
                shape: HitZoneShape::Box { half_extents: PLATE_HALF },
                layers: vec![
                    ArmorLayer::new(ArmorMaterial::ROLLED_STEEL, 18.0),
                    ArmorLayer::new(ArmorMaterial::HARDENED_PLATE, 6.0),
                ],
            })
            .collect(),
    );
    plate.refresh_local_transforms();

    let shield = HitboxRig::new(vec![HitZone {
        id: 300,
        name: "round_shield",
        part_tag: 30,
        damage_multiplier: 0.8,
        local_pos: SHIELD_CENTER,
        local_rot: Quat::from_rotation_y(SHIELD_YAW),
        shape: HitZoneShape::Box { half_extents: Vec3::new(0.335, 0.35, 0.045) },
        layers: vec![
            ArmorLayer::new(ArmorMaterial::TIMBER, 18.0),
            ArmorLayer::new(ArmorMaterial::ROLLED_STEEL, 1.5),
        ],
    }]);
    (knight, plate, shield)
}

fn tile_local(which: usize) -> (Vec3, Quat) {
    match which {
        0 => (Vec3::new(-0.109, 1.235, 0.153), Quat::from_rotation_y(-0.26)),
        1 => (Vec3::new(0.0, 1.235, 0.166), Quat::IDENTITY),
        _ => (Vec3::new(0.109, 1.235, 0.153), Quat::from_rotation_y(0.26)),
    }
}

fn tile_front_world(which: usize) -> (Vec3, Vec3) {
    let (local, rot) = tile_local(which);
    let normal = rot * Vec3::Z;
    let world = KNIGHT_ROOT + local + normal * 0.014;
    (world, normal)
}

fn make_overview_events() -> Vec<ImpactEvent> {
    let (base_knight, base_plate, base_shield) = build_combat_rigs();
    let ap = ProjectileSpec::ap_rifle();
    let fmj = ProjectileSpec::fmj_rifle();
    let hp = ProjectileSpec::hollow_point_rifle();
    let mut events = Vec::new();
    let mut seed = 7000u32;

    // 1-2: AP straight into chest ceramic tile and helmet -> clean bright exit tracers
    let (chest_front, chest_n) = tile_front_world(1);
    let chest_origin = chest_front + Vec3::new(-1.10, 0.12, 2.15);
    let chest_dir = (chest_front - chest_origin).normalize();
    let mut r = base_knight.clone();
    let ev = resolve_event(&mut r, chest_origin, chest_dir, 0.00, 0.17, &ap, seed);
    println!("[showcase] event 01 chest AP {:?}", ev.kind);
    events.push(ev);
    seed += 1;

    let helm_target = KNIGHT_ROOT + Vec3::new(0.015, 1.675, 0.02);
    let helm_origin = helm_target + Vec3::new(-1.05, 0.12, 2.15);
    let helm_dir = (helm_target - helm_origin).normalize();
    let mut r = base_knight.clone();
    let ev = resolve_event(&mut r, helm_origin, helm_dir, 0.02, 0.18, &ap, seed);
    println!("[showcase] event 02 helmet AP {:?}", ev.kind);
    events.push(ev);
    seed += 1;

    // 3-4: AP through both pauldrons at slight angles (diagonal exits read clearly from the 3/4 camera)
    for (i, sx) in [-1.0f32, 1.0].into_iter().enumerate() {
        let target = KNIGHT_ROOT + Vec3::new(sx * 0.325, 1.365 + 0.02 * i as f32, 0.04);
        let origin = target + Vec3::new(-0.85 - 0.2 * i as f32, 0.16, 2.10 - 0.1 * i as f32);
        let dir = (target - origin).normalize();
        let mut r = base_knight.clone();
        let ev = resolve_event(&mut r, origin, dir, 0.04 + 0.02 * i as f32, 0.18, &ap, seed);
        println!("[showcase] event {} pauldron AP {:?}", 3 + i, ev.kind);
        events.push(ev);
        seed += 1;
    }

    // 5: AP through fauld / lower torso
    let fauld_target = KNIGHT_ROOT + Vec3::new(0.07, 0.90, 0.12);
    let fauld_origin = fauld_target + Vec3::new(-0.75, 0.18, 2.25);
    let fauld_dir = (fauld_target - fauld_origin).normalize();
    let mut r = base_knight.clone();
    let ev = resolve_event(&mut r, fauld_origin, fauld_dir, 0.08, 0.18, &ap, seed);
    println!("[showcase] event 05 fauld AP {:?}", ev.kind);
    events.push(ev);
    seed += 1;

    // 6: AP through the central curved steel panel -> exit tracer
    let (ppos, prot) = plate_panel_poses()[2];
    let ptarget = ppos + prot * Vec3::new(-0.02, 0.07, PLATE_HALF.z);
    let porigin = ptarget + Vec3::new(-1.35, 0.16, 2.05);
    let pdir = (ptarget - porigin).normalize();
    let mut r = base_plate.clone();
    let ev = resolve_event(&mut r, porigin, pdir, 0.10, 0.19, &ap, seed);
    println!("[showcase] event 06 plate AP {:?}", ev.kind);
    events.push(ev);
    seed += 1;

    // 7-8: shallow-angle glancing ricochets off the curved steel plate (orange-gold arcs)
    let glancing = |rig: &mut HitboxRig,
                        origin: Vec3,
                        target: Vec3,
                        proj: &ProjectileSpec,
                        launch_t: f32,
                        travel: f32,
                        seed: u32,
                        label: &str|
     -> ImpactEvent {
        let dir = (target - origin).normalize();
        let ev = resolve_event(rig, origin, dir, launch_t, travel, proj, seed);
        println!("[showcase] event {label} {:?}", ev.kind);
        ev
    };

    // plate left panel, steep glancing angle from open air left of the curve
    let (p1, r1) = plate_panel_poses()[0];
    let pt1 = p1 + r1 * Vec3::new(0.015, 0.14, PLATE_HALF.z);
    let n1 = r1 * Vec3::Z;
    let t1 = r1 * Vec3::new(0.88, 0.47, 0.0).normalize();
    let theta = 70.0f32.to_radians();
    let d1 = (-n1 * theta.cos() + t1 * theta.sin()).normalize();
    let o1 = pt1 - d1 * 1.0;
    let ev = glancing(&mut base_plate.clone(), o1, pt1, &fmj, 0.13, 0.16, seed, "07 plate glancing");
    events.push(ev);
    seed += 1;

    // plate right panel, hollow point glancing from the right side
    let (p2, r2) = plate_panel_poses()[4];
    let pt2 = p2 + r2 * Vec3::new(-0.015, -0.06, PLATE_HALF.z);
    let n2 = r2 * Vec3::Z;
    let t2 = r2 * Vec3::new(-0.88, 0.47, 0.0).normalize();
    let theta2 = 70.0f32.to_radians();
    let d2 = (-n2 * theta2.cos() + t2 * theta2.sin()).normalize();
    let o2 = pt2 - d2 * 1.0;
    let ev = glancing(&mut base_plate.clone(), o2, pt2, &hp, 0.15, 0.15, seed, "08 plate glancing HP");
    events.push(ev);
    seed += 1;

    // helmet glancing FMJ ricochet
    let ht = KNIGHT_ROOT + Vec3::new(0.075, 1.735, 0.075);
    let hn = (ht - (KNIGHT_ROOT + Vec3::new(0.0, 1.675, -0.008))).normalize();
    let htg = Vec3::new(0.55, 0.83, 0.1).normalize();
    let th3 = 73.0f32.to_radians();
    let d3 = (-hn * th3.cos() + (htg - hn * htg.dot(hn)).normalize() * th3.sin()).normalize();
    let o3 = ht - d3 * 1.2;
    let ev = glancing(&mut base_knight.clone(), o3, ht, &fmj, 0.17, 0.16, seed, "09 helmet glancing");
    events.push(ev);
    seed += 1;

    // pauldron glancing HP ricochet
    let p_target = KNIGHT_ROOT + Vec3::new(0.365, 1.425, 0.085);
    let p_n = (p_target - (KNIGHT_ROOT + Vec3::new(0.325, 1.385, 0.0))).normalize();
    let p_tg = Vec3::new(-0.2, 0.88, 0.42).normalize();
    let th4 = 71.0f32.to_radians();
    let d4 = (-p_n * th4.cos() + (p_tg - p_n * p_tg.dot(p_n)).normalize() * th4.sin()).normalize();
    let o4 = p_target - d4 * 1.15;
    let ev = glancing(&mut base_knight.clone(), o4, p_target, &hp, 0.19, 0.16, seed, "10 pauldron glancing");
    events.push(ev);
    seed += 1;

    // wooden shield glancing FMJ ricochet
    let s_rot = Quat::from_rotation_y(SHIELD_YAW);
    let s_pt = SHIELD_CENTER + s_rot * Vec3::new(-0.06, 0.15, 0.058);
    let s_n = s_rot * Vec3::Z;
    let s_tg = s_rot * Vec3::new(0.72, 0.69, 0.0).normalize();
    let th5 = 82.0f32.to_radians();
    let d5 = (-s_n * th5.cos() + s_tg * th5.sin()).normalize();
    let o5 = s_pt - d5 * 1.25;
    let ev = glancing(&mut base_shield.clone(), o5, s_pt, &fmj, 0.21, 0.17, seed, "11 shield glancing");
    events.push(ev);
    seed += 1;

    // glancing AP off the ceramic chest tile (very steep, bright ricochet)
    let c_pt = chest_front + Vec3::new(0.015, 0.025, 0.0);
    let c_n = chest_n;
    let c_tg = Vec3::new(-0.86, 0.51, 0.0).normalize();
    let th6 = 75.0f32.to_radians();
    let d6 = (-c_n * th6.cos() + (c_tg - c_n * c_tg.dot(c_n)).normalize() * th6.sin()).normalize();
    let o6 = c_pt - d6 * 1.0;
    let ev = glancing(&mut base_knight.clone(), o6, c_pt, &ap, 0.23, 0.15, seed, "12 chest glancing AP");
    events.push(ev);

    events
}

fn make_video_events() -> Vec<ImpactEvent> {
    let mut evs = make_overview_events();
    // sequential volley over 2.0 s of simulation time
    for (i, ev) in evs.iter_mut().enumerate() {
        ev.launch_t = 0.10 + i as f32 * 0.18;
        ev.impact_t = ev.launch_t + 0.19;
    }
    evs
}

// ---------------------------------------------------------------------------------------------------
// Close-up degradation state: repeated ceramic/steel tile impacts

struct CloseupState {
    events: Vec<ImpactEvent>,
    center_intensity: f32,
    right_intensity: f32,
    center_report: Option<ImpactOutcome>,
    right_reports: Vec<ImpactOutcome>,
    right_integrity: f32,
    center_integrity: f32,
}

fn build_cracks_part(which: usize, heavy: bool) -> Part {
    let (local, rot) = tile_local(which);
    let tile_half = 0.014f32;
    let mut part = Part::new();
    let mut seed = if heavy { 0x51C7_9A21u32 } else { 0x2E4B_7713u32 };
    let mut rnd = || -> f32 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        ((seed >> 8) as f32) / 16_777_216.0
    };
    let branches = if heavy { 12 } else { 7 };
    let max_len = if heavy { 0.105 } else { 0.075 };
    let mut ang_cursor = rnd() * TAU;
    for _ in 0..branches {
        let a = ang_cursor + (rnd() - 0.5) * 0.70;
        ang_cursor += TAU / branches as f32 + (rnd() - 0.5) * 0.55;
        let mut len = (0.025 + rnd() * max_len).min(if heavy { 0.115 } else { 0.080 });
        let mut ang = a;
        let segs = if heavy { 3 } else { 2 };
        let mut cursor = Vec2::new(0.0, 0.0);
        for s in 0..segs {
            let seg_len = len / segs as f32 * (0.85 + 0.3 * rnd());
            let next = cursor + Vec2::new(ang.cos(), ang.sin()) * seg_len;
            // clamp inside the tile rectangle
            let clamped = Vec2::new(next.x.clamp(-0.039, 0.039), next.y.clamp(-0.083, 0.083));
            let mid = (cursor + clamped) * 0.5;
            let d = clamped - cursor;
            let seg_l = d.length();
            if seg_l > 1e-4 {
                let seg_a = d.y.atan2(d.x);
                let local_mid = local + rot * Vec3::new(mid.x, mid.y, tile_half + 0.0035);
                let w = if heavy { 0.0028 } else { 0.0022 } * (1.0 - 0.14 * s as f32);
                part.bevel_box(
                    Xf::pos(local_mid).quat(rot).rot_z(seg_a),
                    Vec3::new(seg_l * 0.5 + 0.0012, w.max(0.0012), 0.0016),
                    0.0006,
                );
            }
            cursor = clamped;
            ang += (rnd() - 0.5) * 1.25;
            len *= 0.80;
            if cursor.length() > 0.10 {
                break;
            }
        }
    }
    // glowing rim around the penetration crater for the heavy tile
    if heavy {
        let hole_local = local + rot * Vec3::new(0.0, 0.0, tile_half + 0.022);
        add_ring_xy(&mut part, hole_local, 0.035, 0.0036, rot, 18, 6);
        add_ring_xy(&mut part, hole_local, 0.043, 0.0022, rot, 16, 5);
    }
    part
}

fn build_center_crater_part() -> Part {
    let (local, rot) = tile_local(1);
    let mut part = Part::new();
    let local_mid = local + rot * Vec3::new(0.0, 0.0, 0.0165);
    // dark chipped crater dish and hot fracture core
    part.bevel_box(Xf::pos(local_mid).quat(rot), Vec3::new(0.015, 0.017, 0.003), 0.0025);
    add_ring_xy(&mut part, local_mid + rot * Vec3::new(0.0, 0.0, 0.002), 0.016, 0.0030, rot, 16, 5);
    part
}

fn build_right_hole_part() -> Part {
    let (local, rot) = tile_local(2);
    let mut part = Part::new();
    let local_mid = local + rot * Vec3::new(0.0, 0.0, 0.036);
    part.bevel_box(Xf::pos(local_mid).quat(rot), Vec3::new(0.026, 0.030, 0.0050), 0.0035);
    part
}

fn simulate_closeup() -> CloseupState {
    let (base_knight, _, _) = build_combat_rigs();
    let mut center_rig = base_knight.clone();
    let mut right_rig = base_knight.clone();
    let mut proj = ProjectileSpec::ap_rifle();
    proj.penetration_rha_mm = 27.0;
    let (center_front, _) = tile_front_world(1);
    let (right_front, _) = tile_front_world(2);

    // Center tile: one solid stop, cracking the ceramic deeply.
    let origin_c = center_front + Vec3::new(0.012, 0.006, 1.8);
    let dir_c = (center_front - origin_c).normalize();
    let rep_c = center_rig.resolve_impact(origin_c, dir_c, 6.0, &proj, 9101).expect("center shot");
    let center_intensity = (1.0 - center_rig.zones.iter().find(|z| z.name == "cuirass").map_or(1.0, |z| z.layers[0].integrity))
        .clamp(0.0, 1.0);
    let center_integrity = center_rig.zones.iter().find(|z| z.name == "cuirass").map_or(0.0, |z| z.layers[0].integrity);
    let mut events = vec![ImpactEvent {
        launch_t: 0.40,
        impact_t: 0.55,
        start: origin_c,
        impact_point: center_front,
        hit_normal: Vec3::Z,
        exit_point: rep_c.exit_point,
        exit_dir: rep_c.exit_dir,
        kind: outcome_kind(rep_c.outcome),
        residual: rep_c.residual_velocity_mps,
        spark: rep_c.spark_intensity,
        seed: 9101,
    }];

    // Right tile: repeated identical shots until the ceramic/steel breastplate is fully penetrated.
    let mut right_reports = Vec::new();
    let mut last_rep = None;
    let mut last_point = right_front;
    for shot in 0..7u64 {
        let jitter = Vec3::new(-0.008 + 0.004 * shot as f32, 0.004 - 0.002 * shot as f32, 0.0);
        let target = right_front + jitter;
        let origin = target + Vec3::new(0.015, 0.008, 1.8);
        let dir = (target - origin).normalize();
        if let Some(rep) = right_rig.resolve_impact(origin, dir, 6.0, &proj, 9200 + shot) {
            right_reports.push(rep.outcome);
            last_point = target;
            last_rep = Some(rep.clone());
            if matches!(rep.outcome, ImpactOutcome::FullPenetration) {
                break;
            }
        }
    }
    let right_integrity = right_rig.zones.iter().find(|z| z.name == "cuirass").map_or(0.0, |z| z.layers[0].integrity);
    if let Some(rep) = last_rep {
        events.push(ImpactEvent {
            launch_t: 0.92,
            impact_t: 1.06,
            start: last_point + Vec3::new(0.015, 0.008, 1.8),
            impact_point: last_point,
            hit_normal: Vec3::Z,
            exit_point: rep.exit_point,
            exit_dir: rep.exit_dir,
            kind: outcome_kind(rep.outcome),
            residual: rep.residual_velocity_mps,
            spark: rep.spark_intensity,
            seed: 9250,
        });
    }
    println!(
        "[showcase] closeup center {:?} ceramic integrity {:.3}; right outcomes {:?} ceramic integrity {:.3}",
        rep_c.outcome, center_integrity, right_reports, right_integrity
    );
    CloseupState {
        events,
        center_intensity,
        right_intensity: (1.0 - right_integrity).clamp(0.0, 1.0),
        center_report: Some(rep_c.outcome),
        right_reports,
        right_integrity,
        center_integrity,
    }
}

// ---------------------------------------------------------------------------------------------------
// Presence bay (brick corner + two rifles + lean pillar + stair steps) rendered from actual solvers

struct PresenceAssets {
    instances: Vec<MeshInstance>,
    lights: Vec<Light>,
}

fn bay_brick_walls_part() -> Part {
    let mut p = Part::new();
    p.bevel_box(Xf::pos(Vec3::new(4.175, 1.35, -1.45)), Vec3::new(2.275, 1.35, 0.12), 0.025);
    p.bevel_box(Xf::pos(Vec3::new(6.45, 1.35, -0.45)), Vec3::new(0.12, 1.35, 1.0), 0.025);
    // corner pier
    p.bevel_box(Xf::pos(Vec3::new(6.45, 1.35, -1.45)), Vec3::new(0.20, 1.38, 0.20), 0.03);
    p
}

fn bay_stone_part() -> Part {
    let mut p = Part::new();
    // wall cap stones
    p.bevel_box(Xf::pos(Vec3::new(4.175, 2.76, -1.45)), Vec3::new(2.33, 0.09, 0.19), 0.03);
    p.bevel_box(Xf::pos(Vec3::new(6.45, 2.76, -0.45)), Vec3::new(0.19, 0.09, 1.07), 0.03);
    p.bevel_box(Xf::pos(Vec3::new(6.45, 2.82, -1.45)), Vec3::new(0.26, 0.07, 0.26), 0.03);
    // wall base plinth
    p.bevel_box(Xf::pos(Vec3::new(4.175, 0.08, -1.45)), Vec3::new(2.32, 0.08, 0.18), 0.025);
    p.bevel_box(Xf::pos(Vec3::new(6.45, 0.08, -0.45)), Vec3::new(0.18, 0.08, 1.05), 0.025);
    // leaning pillar
    p.bevel_box(Xf::pos(Vec3::new(2.62, 1.34, -0.55)), Vec3::new(0.22, 1.34, 0.22), 0.045);
    p.bevel_box(Xf::pos(Vec3::new(2.62, 0.17, -0.55)), Vec3::new(0.32, 0.17, 0.32), 0.04);
    p.bevel_box(Xf::pos(Vec3::new(2.62, 2.77, -0.55)), Vec3::new(0.31, 0.11, 0.31), 0.04);
    p.bevel_box(Xf::pos(Vec3::new(2.62, 2.94, -0.55)), Vec3::new(0.20, 0.07, 0.20), 0.03);
    // stone stair steps (rising along +X, z 0.63..1.47)
    p.bevel_box(Xf::pos(Vec3::new(2.90, 0.075, 1.05)), Vec3::new(0.20, 0.075, 0.42), 0.020);
    p.bevel_box(Xf::pos(Vec3::new(3.30, 0.150, 1.05)), Vec3::new(0.20, 0.150, 0.42), 0.020);
    p.bevel_box(Xf::pos(Vec3::new(3.70, 0.225, 1.05)), Vec3::new(0.20, 0.225, 0.42), 0.020);
    // side cheek blocks for the stairs
    p.bevel_box(Xf::pos(Vec3::new(3.30, 0.11, 1.50)), Vec3::new(0.60, 0.11, 0.07), 0.02);
    p.bevel_box(Xf::pos(Vec3::new(3.30, 0.11, 0.60)), Vec3::new(0.60, 0.11, 0.07), 0.02);
    p
}

fn bay_wood_stand_part() -> Part {
    let mut p = Part::new();
    // display plinths / pedals for the two armed mannequins
    for (x, z) in [(4.08f32, -0.42f32), (5.66, -0.95)] {
        p.bevel_box(Xf::pos(Vec3::new(x - 0.10, 0.05, z)), Vec3::new(0.30, 0.05, 0.30), 0.020);
    }
    p
}

fn add_dummy_helmet(steel: &mut Part, dark: &mut Part, center: Vec3, yaw: f32, scale: f32) {
    let rot = Quat::from_rotation_y(yaw);
    add_sphere_scaled(
        steel,
        center,
        0.14 * scale,
        Vec3::new(1.0, 1.12, 1.05),
        18,
    );
    steel.bevel_box(
        Xf::pos(center + rot * Vec3::new(0.0, -0.025 * scale, 0.10 * scale)).quat(rot),
        Vec3::new(0.095, 0.078, 0.055) * scale,
        0.024 * scale,
    );
    dark.bevel_box(
        Xf::pos(center + rot * Vec3::new(0.0, 0.005 * scale, 0.152 * scale)).quat(rot),
        Vec3::new(0.078, 0.011, 0.018) * scale,
        0.005,
    );
}

fn add_dummy_torso(
    steel: &mut Part,
    dark: &mut Part,
    cloth: &mut Part,
    leather: &mut Part,
    chest: Vec3,
    rot: Quat,
    scale: f32,
) {
    // back / under-suit
    dark.bevel_box(
        Xf::pos(chest).quat(rot).uscale(scale),
        Vec3::new(0.195, 0.245, 0.112),
        0.030,
    );
    // sculpted breastplate
    steel.bevel_box(
        Xf::pos(chest + rot * Vec3::new(0.0, 0.02 * scale, 0.045 * scale)).quat(rot).uscale(scale),
        Vec3::new(0.205, 0.205, 0.105),
        0.035,
    );
    steel.bevel_box(
        Xf::pos(chest + rot * Vec3::new(0.0, 0.135 * scale, 0.085 * scale)).quat(rot).uscale(scale),
        Vec3::new(0.165, 0.095, 0.065),
        0.028,
    );
    steel.bevel_box(
        Xf::pos(chest + rot * Vec3::new(0.0, -0.155 * scale, 0.035 * scale)).quat(rot).uscale(scale),
        Vec3::new(0.175, 0.090, 0.105),
        0.026,
    );
    // leather belt + small tabard panel
    leather.add(
        &prims::cylinder(0.20 * scale, 0.055 * scale, 20, 0.010),
        Xf::pos(chest + rot * Vec3::new(0.0, -0.235 * scale, 0.0)).quat(rot).scale(Vec3::new(1.0, 1.0, 0.82)),
    );
    let _ = cloth;
}

fn add_dummy_arm(steel: &mut Part, dark: &mut Part, shoulder: Vec3, hand: Vec3, side: f32) {
    let elbow = (shoulder + hand) * 0.5 + Vec3::new(side * 0.07, -0.08, 0.02);
    add_seg(dark, shoulder, elbow, 0.050);
    add_seg(steel, elbow, hand, 0.046);
    add_sphere_scaled(steel, elbow, 0.058, Vec3::ONE, 12);
    add_sphere_scaled(steel, hand, 0.052, Vec3::ONE, 12);
}

fn add_dummy_leg(
    steel: &mut Part,
    dark: &mut Part,
    hip: Vec3,
    foot: Vec3,
    knee_forward: Vec3,
    yaw: f32,
    foot_pitch: f32,
    foot_roll: f32,
) {
    let l1 = 0.43f32;
    let l2 = 0.43f32;
    let d = foot - hip;
    let dist = d.length().clamp(0.12, l1 + l2 - 1e-3);
    let dir = d.normalize_or_zero();
    let a = (l1 * l1 - l2 * l2 + dist * dist) / (2.0 * dist);
    let h = (l1 * l1 - a * a).max(0.0).sqrt();
    let fwd = knee_forward - dir * knee_forward.dot(dir);
    let fwd_n = if fwd.length_squared() > 1e-6 { fwd.normalize() } else { Vec3::NEG_Z };
    let knee = hip + dir * a + fwd_n * h;
    add_seg(dark, hip, knee, 0.070);
    add_seg(steel, knee, foot + Vec3::new(0.0, 0.08, 0.0), 0.060);
    add_sphere_scaled(steel, knee, 0.074, Vec3::ONE, 14);
    let foot_rot = Quat::from_rotation_y(yaw) * Quat::from_rotation_x(foot_pitch) * Quat::from_rotation_z(foot_roll);
    steel.bevel_box(
        Xf::pos(foot + Vec3::new(0.0, 0.055, 0.0)).quat(foot_rot),
        Vec3::new(0.070, 0.055, 0.125),
        0.022,
    );
    steel.bevel_box(
        Xf::pos(foot + foot_rot * Vec3::new(0.0, 0.040, 0.135)),
        Vec3::new(0.060, 0.034, 0.048),
        0.018,
    );
    let _ = FRAC_PI_2;
}

fn build_presence_bay(
    renderer: &mut Renderer,
    mats: &Mats,
    rifle_meshes: &(MeshId, MeshId),
) -> Result<PresenceAssets, String> {
    // ---- physics world for the bay (same dimensions as the rendered brick/stone geometry) ----
    let mut world = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    world.add_static(
        Obb::axis_aligned(Vec3::new(0.0, -0.2, 0.0), Vec3::new(12.0, 0.2, 12.0)),
        SurfaceKind::Concrete,
        1,
    );
    // brick back wall (front face z = -1.33) and right return wall (inner face x = 6.33)
    world.add_static(
        Obb::axis_aligned(Vec3::new(4.175, 1.35, -1.45), Vec3::new(2.275, 1.35, 0.12)),
        SurfaceKind::Concrete,
        2,
    );
    world.add_static(
        Obb::axis_aligned(Vec3::new(6.45, 1.35, -0.45), Vec3::new(0.12, 1.35, 1.0)),
        SurfaceKind::Concrete,
        3,
    );
    // leaning pillar
    world.add_static(
        Obb::axis_aligned(Vec3::new(2.62, 1.34, -0.55), Vec3::new(0.22, 1.34, 0.22)),
        SurfaceKind::Concrete,
        4,
    );
    // stairs
    world.add_static(
        Obb::axis_aligned(Vec3::new(2.90, 0.075, 1.05), Vec3::new(0.20, 0.075, 0.42)),
        SurfaceKind::Concrete,
        5,
    );
    world.add_static(
        Obb::axis_aligned(Vec3::new(3.30, 0.150, 1.05), Vec3::new(0.20, 0.150, 0.42)),
        SurfaceKind::Concrete,
        6,
    );
    world.add_static(
        Obb::axis_aligned(Vec3::new(3.70, 0.225, 1.05), Vec3::new(0.20, 0.225, 0.42)),
        SurfaceKind::Concrete,
        7,
    );

    let mut instances = Vec::new();
    let mut add_part_inst = |renderer: &mut Renderer, part: &Part, mat: MaterialId, tint: [f32; 4]| -> MeshId {
        let id = upload_part(renderer, part);
        let mut inst = MeshInstance::new(id, mat, Mat4::IDENTITY);
        inst.tint = tint;
        instances.push(inst);
        id
    };

    let brick_part = bay_brick_walls_part();
    let stone_part = bay_stone_part();
    let wood_part = bay_wood_stand_part();
    let brick_id = add_part_inst(renderer, &brick_part, mats.brick, [1.0, 0.95, 0.9, 1.0]);
    let stone_id = add_part_inst(renderer, &stone_part, mats.stone, [1.02, 1.0, 0.95, 1.0]);
    let wood_id = add_part_inst(renderer, &wood_part, mats.wood, [0.92, 0.84, 0.72, 1.0]);

    // ---- two rifle mannequins side by side: open aim vs wall-clearance pullback + cant ----
    let rifle_metal_id = rifle_meshes.0;
    let rifle_furniture_id = rifle_meshes.1;
    let open_pivot = Vec3::new(4.25, 1.37, -0.42);
    let open_dir = Vec3::new(1.0, 0.0, 0.0);
    let mut open_solver = WeaponObstructionSolver::new(WeaponObstructionConfig::default());
    for _ in 0..8 {
        open_solver.update(&world, open_pivot, open_dir, Vec3::Y, 1.0 / 60.0);
    }

    let wall_pivot = Vec3::new(5.82, 1.37, -0.95);
    let wall_dir = Vec3::new(1.0, 0.0, 0.0);
    let mut wall_solver = WeaponObstructionSolver::new(WeaponObstructionConfig::default());
    for _ in 0..120 {
        wall_solver.update(&world, wall_pivot, wall_dir, Vec3::Y, 1.0 / 60.0);
    }
    println!(
        "[showcase] presence wall-pullback: open pullback {:.3} m obstructed {}; wall pullback {:.3} m pitch {:.2} rad yaw {:.2} rad obstructed {}",
        open_solver.pullback_m,
        open_solver.obstructed,
        wall_solver.pullback_m,
        wall_solver.cant_pitch_rad,
        wall_solver.cant_yaw_rad,
        wall_solver.obstructed
    );

    let place_rifle_and_gunner = |renderer: &mut Renderer,
                                  pivot: Vec3,
                                  dir: Vec3,
                                  pullback: f32,
                                  cant_pitch: f32,
                                  cant_yaw: f32,
                                  instances: &mut Vec<MeshInstance>|
     -> Result<(), String> {
        let dir_n = Vec3::new(dir.x, 0.0, dir.z).normalize_or_zero();
        let gun_yaw = (-dir_n.x).atan2(-dir_n.z);
        let model_yaw = dir_n.x.atan2(dir_n.z);
        let gun_rot = Quat::from_rotation_y(gun_yaw + cant_yaw) * Quat::from_rotation_x(cant_pitch);
        let gun_pos = pivot - gun_rot * Vec3::new(0.0, 0.0, pullback);
        let gun_xf = Mat4::from_rotation_translation(gun_rot, gun_pos);
        let mut m1 = MeshInstance::new(rifle_metal_id, mats.steel, gun_xf);
        m1.emissive = 1.0;
        m1.tint = [1.0, 1.0, 1.0, 1.0];
        instances.push(m1);
        let mut m2 = MeshInstance::new(rifle_furniture_id, mats.dark, gun_xf);
        m2.tint = [1.0, 1.0, 1.0, 1.0];
        instances.push(m2);

        // gunner mannequin built from parts in world space, body behind the rifle
        let root = Vec3::new(pivot.x, 0.0, pivot.z) - dir_n * 0.17;
        let mut steel = Part::new();
        let mut dark = Part::new();
        let mut cloth = Part::new();
        let mut leather = Part::new();
        let hips = Vec3::new(root.x, 0.97, root.z);
        let chest = Vec3::new(root.x, 1.18, root.z);
        let torso_rot = Quat::from_rotation_y(model_yaw);
        add_dummy_torso(&mut steel, &mut dark, &mut cloth, &mut leather, chest, torso_rot, 0.96);
        let head = chest + torso_rot * Vec3::new(0.0, 0.39, 0.0);
        add_dummy_helmet(&mut steel, &mut dark, head, model_yaw, 0.96);
        // legs to the ground
        for sx in [-1.0f32, 1.0] {
            let hip = hips + torso_rot * Vec3::new(sx * 0.115, 0.0, 0.0);
            let foot = root + torso_rot * Vec3::new(sx * 0.15, 0.0, 0.03 * sx);
            add_dummy_leg(
                &mut steel,
                &mut dark,
                hip,
                foot + Vec3::new(0.0, 0.005, 0.0),
                torso_rot * Vec3::Z,
                model_yaw,
                0.0,
                0.0,
            );
        }
        // arms from shoulders to the rifle grip / foregrip
        let grip_world = gun_xf.transform_point3(Vec3::new(0.0, -0.055, 0.015));
        let fore_world = gun_xf.transform_point3(Vec3::new(0.0, -0.025, -0.34));
        let sh_r = chest + torso_rot * Vec3::new(0.23, 0.17, -0.02);
        let sh_l = chest + torso_rot * Vec3::new(-0.23, 0.17, -0.02);
        add_dummy_arm(&mut steel, &mut dark, sh_r, grip_world, 1.0);
        add_dummy_arm(&mut steel, &mut dark, sh_l, fore_world, -1.0);
        let ids = [
            (upload_part(renderer, &steel), mats.steel, [0.78, 0.80, 0.85, 1.0]),
            (upload_part(renderer, &dark), mats.dark, [1.0; 4]),
            (upload_part(renderer, &cloth), mats.cloth_red, [1.0; 4]),
            (upload_part(renderer, &leather), mats.leather, [1.0; 4]),
        ];
        for (id, mat, tint) in ids {
            let mut inst = MeshInstance::new(id, mat, Mat4::IDENTITY);
            inst.tint = tint;
            instances.push(inst);
        }
        let _ = cloth;
        Ok(())
    };

    place_rifle_and_gunner(
        renderer,
        open_pivot,
        open_dir,
        open_solver.pullback_m,
        open_solver.cant_pitch_rad,
        open_solver.cant_yaw_rad,
        &mut instances,
    )?;
    place_rifle_and_gunner(
        renderer,
        wall_pivot,
        wall_dir,
        wall_solver.pullback_m,
        wall_solver.cant_pitch_rad,
        wall_solver.cant_yaw_rad,
        &mut instances,
    )?;

    // ---- lean clearance mannequin against the pillar ----
    let mut lean = LeanController::default();
    lean.set_target(1.0);
    let lean_base = Vec3::new(2.02, 0.0, -0.38);
    for _ in 0..120 {
        lean.update(&world, lean_base, Vec3::X, Vec3::Y, 1.0 / 60.0);
    }
    println!(
        "[showcase] presence lean clamp: target 1.0 -> effective {:.3}, offset.x {:.3} m, roll {:.3} rad",
        lean.effective_lean, lean.offset.x, lean.roll_rad
    );
    {
        let mut steel = Part::new();
        let mut dark = Part::new();
        let mut cloth = Part::new();
        let mut leather = Part::new();
        let yaw = 0.0f32;
        let base = lean_base;
        let hips = base + Vec3::new(0.0, 0.97, 0.0) + Vec3::new(lean.offset.x * 0.35, 0.0, 0.0);
        let chest = base + Vec3::new(0.0, 1.145, 0.0) + lean.offset;
        let torso_rot = Quat::from_rotation_y(yaw) * Quat::from_rotation_z(lean.roll_rad);
        add_dummy_torso(&mut steel, &mut dark, &mut cloth, &mut leather, chest, torso_rot, 0.96);
        let head = chest + torso_rot * Vec3::new(0.0, 0.39, 0.0);
        add_dummy_helmet(&mut steel, &mut dark, head, yaw, 0.96);
        for sx in [-1.0f32, 1.0] {
            let hip = hips + Vec3::new(sx * 0.115, 0.0, 0.0);
            let foot = Vec3::new(base.x + sx * 0.15, 0.0, base.z + 0.02 * sx);
            add_dummy_leg(&mut steel, &mut dark, hip, foot, Vec3::NEG_Z, yaw, 0.0, 0.0);
        }
        // arms folded forward, holding balance
        let sh_r = chest + torso_rot * Vec3::new(0.24, 0.16, 0.0);
        let sh_l = chest + torso_rot * Vec3::new(-0.24, 0.16, 0.0);
        let hand_r = chest + torso_rot * Vec3::new(0.10, -0.06, 0.30);
        let hand_l = chest + torso_rot * Vec3::new(-0.10, -0.06, 0.30);
        add_dummy_arm(&mut steel, &mut dark, sh_r, hand_r, 1.0);
        add_dummy_arm(&mut steel, &mut dark, sh_l, hand_l, -1.0);
        let _ = (&mut cloth, &mut leather);
        for (part, mat, tint) in [
            (&steel, mats.steel, [0.66, 0.68, 0.74, 1.0]),
            (&dark, mats.leather, [1.0; 4]),
        ] {
            let id = upload_part(renderer, part);
            let mut inst = MeshInstance::new(id, mat, Mat4::IDENTITY);
            inst.tint = tint;
            instances.push(inst);
        }
    }

    // ---- stair-step Foot IK mannequin ----
    let mut ik = FootIkSolver::default();
    ik.config.stance_half_width_m = 0.15;
    ik.config.leg_length_m = 0.92;
    let pelvis_input = Vec3::new(3.45, 1.30, 1.05);
    let ik_pose = ik.update(&world, pelvis_input, Vec3::X, Vec3::Z, 1.0 / 60.0);
    println!(
        "[showcase] presence foot IK: left foot y {:.3}, right foot y {:.3}, pelvis drop {:.3} m, grounded {} / {}",
        ik_pose.left_foot_y,
        ik_pose.right_foot_y,
        ik_pose.pelvis_drop_y,
        ik_pose.left_grounded,
        ik_pose.right_grounded
    );
    {
        let mut steel = Part::new();
        let mut dark = Part::new();
        let mut cloth = Part::new();
        let mut leather = Part::new();
        let yaw = 0.0f32;
        let pelvis = Vec3::new(pelvis_input.x, pelvis_input.y + ik_pose.pelvis_drop_y, pelvis_input.z);
        let hips = pelvis;
        let chest = pelvis + Vec3::new(0.0, 0.21, 0.0);
        let torso_rot = Quat::from_rotation_y(yaw);
        add_dummy_torso(&mut steel, &mut dark, &mut cloth, &mut leather, chest, torso_rot, 0.94);
        dark.bevel_box(Xf::pos(pelvis + Vec3::new(0.0, 0.02, 0.0)), Vec3::new(0.18, 0.085, 0.11), 0.025);
        let head = chest + torso_rot * Vec3::new(0.0, 0.40 * 0.94, 0.0);
        add_dummy_helmet(&mut steel, &mut dark, head, yaw, 0.94);
        for (sx, foot, pitch, roll) in [
            (-0.15f32, ik_pose.left_foot_pos, ik_pose.left_ankle_pitch_rad, ik_pose.left_ankle_roll_rad),
            (0.15, ik_pose.right_foot_pos, ik_pose.right_ankle_pitch_rad, ik_pose.right_ankle_roll_rad),
        ] {
            let hip = hips + Vec3::new(sx, 0.0, 0.0);
            add_dummy_leg(&mut steel, &mut dark, hip, foot, Vec3::Z, yaw, pitch, roll);
        }
        // arms relaxed slightly out
        let sh_r = chest + torso_rot * Vec3::new(0.22, 0.16, 0.0);
        let sh_l = chest + torso_rot * Vec3::new(-0.22, 0.16, 0.0);
        add_dummy_arm(&mut steel, &mut dark, sh_r, chest + torso_rot * Vec3::new(0.30, -0.16, -0.04), 1.0);
        add_dummy_arm(&mut steel, &mut dark, sh_l, chest + torso_rot * Vec3::new(-0.30, -0.16, -0.04), -1.0);
        for (part, mat, tint) in [
            (&steel, mats.steel, [0.74, 0.76, 0.82, 1.0]),
            (&dark, mats.leather, [1.0; 4]),
            (&cloth, mats.leather, [0.78, 0.74, 0.68, 1.0]),
            (&leather, mats.leather, [0.85, 0.72, 0.58, 1.0]),
        ] {
            if part.mesh.positions.is_empty() {
                continue;
            }
            let id = upload_part(renderer, part);
            let mut inst = MeshInstance::new(id, mat, Mat4::IDENTITY);
            inst.tint = tint;
            instances.push(inst);
        }
    }

    // add bay geometry instances after the pose meshes (all static)
    let mut brick_inst = MeshInstance::new(brick_id, mats.brick, Mat4::IDENTITY);
    brick_inst.tint = [1.0, 0.95, 0.9, 1.0];
    let mut stone_inst = MeshInstance::new(stone_id, mats.stone, Mat4::IDENTITY);
    stone_inst.tint = [1.02, 1.0, 0.95, 1.0];
    let mut wood_inst = MeshInstance::new(wood_id, mats.wood, Mat4::IDENTITY);
    wood_inst.tint = [0.92, 0.84, 0.72, 1.0];
    // insert bay architecture first so it draws before the pose meshes
    instances.insert(0, wood_inst);
    instances.insert(0, stone_inst);
    instances.insert(0, brick_inst);

    // warm lantern by the wall corner plus soft studio-style fill for the demonstration bay
    let lights = vec![
        Light::point(Vec3::new(5.25, 2.35, -1.15), [1.0, 0.66, 0.32], 3.2, 6.5),
        Light::point(Vec3::new(3.3, 2.6, 3.2), [1.0, 0.88, 0.74], 4.6, 11.0),
        Light::point(Vec3::new(6.2, 2.5, 1.6), [0.55, 0.72, 1.0], 2.2, 9.0),
    ];

    Ok(PresenceAssets { instances, lights })
}

// ---------------------------------------------------------------------------------------------------
// Static scene assembly (range + knight + plate + shield + lanterns)

struct SceneAssets {
    statics: Vec<MeshInstance>,
    lights: Vec<Light>,
    env: Environment,
    crack_center: MeshId,
    crack_right: MeshId,
    center_crater: MeshId,
    right_hole: MeshId,
    rifle_meshes: (MeshId, MeshId),
}

fn build_scene(renderer: &mut Renderer, mats: &Mats) -> Result<SceneAssets, String> {
    let mut statics: Vec<MeshInstance> = Vec::new();

    let range = build_range_parts();
    let ground_id = renderer.upload_mesh(&range.ground);
    let brick_id = upload_part(renderer, &range.brick);
    let stone_id = upload_part(renderer, &range.stone);
    let wood_id = upload_part(renderer, &range.wood);
    let iron_id = upload_part(renderer, &range.iron);
    let cloth_id = upload_part(renderer, &range.cloth);

    let mut add_static = |mesh: MeshId, mat: MaterialId, xf: Mat4, tint: [f32; 4]| {
        let mut inst = MeshInstance::new(mesh, mat, xf);
        inst.tint = tint;
        statics.push(inst);
    };

    add_static(ground_id, mats.cobble, Mat4::from_translation(Vec3::new(0.0, 0.0, -0.5)), [1.0; 4]);
    add_static(brick_id, mats.brick, Mat4::IDENTITY, [1.0, 0.94, 0.88, 1.0]);
    add_static(stone_id, mats.stone, Mat4::IDENTITY, [1.02, 1.0, 0.94, 1.0]);
    add_static(wood_id, mats.wood, Mat4::IDENTITY, [0.92, 0.84, 0.70, 1.0]);
    add_static(iron_id, mats.iron, Mat4::IDENTITY, [1.0; 4]);
    add_static(cloth_id, mats.cloth_red, Mat4::IDENTITY, [1.0; 4]);

    // hanging lanterns with warm emissive cores and local point lights
    let mut lantern_mesh = Part::new();
    for (lx, ly, lz, s) in [
        (-0.05f32, 2.86f32, -2.55f32, 0.060f32),
        (2.15, 2.86, -2.85, 0.060),
        (-4.25, 2.47, -3.45, 0.095),
        (3.45, 2.47, -3.45, 0.095),
    ] {
        lantern_mesh.bevel_box(Xf::pos(Vec3::new(lx, ly, lz)), Vec3::splat(s), 0.018);
    }
    let lantern_id = upload_part(renderer, &lantern_mesh);
    let mut lantern_inst = MeshInstance::new(lantern_id, mats.lantern, Mat4::IDENTITY);
    lantern_inst.tint = [1.0; 4];
    lantern_inst.emissive = 1.0;
    statics.push(lantern_inst);

    let lights = vec![
        Light::point(Vec3::new(-0.05, 2.80, -2.50), [1.0, 0.66, 0.30], 2.4, 6.5),
        Light::point(Vec3::new(2.15, 2.80, -2.80), [1.0, 0.64, 0.30], 2.0, 6.0),
        Light::point(Vec3::new(-4.25, 2.42, -3.35), [1.0, 0.58, 0.25], 2.8, 6.5),
        Light::point(Vec3::new(3.45, 2.42, -3.35), [1.0, 0.60, 0.26], 2.6, 6.5),
        // cool rim accent from front-left so steel edges separate from the warm range
        Light::point(Vec3::new(-3.2, 2.8, 2.8), [0.55, 0.72, 1.0], 1.3, 8.0),
    ];

    // ---- hero knight ----
    let kp = build_knight_parts();
    let k_steel = upload_part(renderer, &kp.steel);
    let k_iron = upload_part(renderer, &kp.iron);
    let k_gold = upload_part(renderer, &kp.gold);
    let k_chain = upload_part(renderer, &kp.chain);
    let k_leather = upload_part(renderer, &kp.leather);
    let k_cloth = upload_part(renderer, &kp.cloth);
    let k_ceramic = upload_part(renderer, &kp.ceramic);
    let k_dark = upload_part(renderer, &kp.dark);
    let knight_xf = Mat4::from_translation(KNIGHT_ROOT);
    for (id, mat, tint) in [
        (k_steel, mats.steel, [1.0; 4]),
        (k_iron, mats.iron, [1.0; 4]),
        (k_gold, mats.gold, [1.0; 4]),
        (k_chain, mats.chain, [1.0; 4]),
        (k_leather, mats.leather, [1.0; 4]),
        (k_cloth, mats.cloth_red, [1.0; 4]),
        (k_ceramic, mats.ceramic, [1.0; 4]),
        (k_dark, mats.dark, [1.0; 4]),
    ] {
        let mut inst = MeshInstance::new(id, mat, knight_xf);
        inst.tint = tint;
        statics.push(inst);
    }

    // ---- curved steel plate on its stand ----
    let pp = build_plate_parts();
    let plate_steel = upload_part(renderer, &pp.steel);
    let plate_iron = upload_part(renderer, &pp.iron);
    let plate_wood = upload_part(renderer, &pp.wood);
    let plate_gold = upload_part(renderer, &pp.gold);
    for (id, mat, tint) in [
        (plate_steel, mats.steel, [1.0; 4]),
        (plate_iron, mats.iron, [1.0; 4]),
        (plate_wood, mats.wood, [0.90, 0.82, 0.70, 1.0]),
        (plate_gold, mats.gold, [1.0; 4]),
    ] {
        let mut inst = MeshInstance::new(id, mat, Mat4::IDENTITY);
        inst.tint = tint;
        statics.push(inst);
    }

    // ---- wooden shield on stand ----
    let sp = build_shield_parts();
    let shield_wood = upload_part(renderer, &sp.wood);
    let shield_iron = upload_part(renderer, &sp.iron);
    let shield_gold = upload_part(renderer, &sp.gold);
    let shield_cloth = upload_part(renderer, &sp.cloth);
    for (id, mat, tint) in [
        (shield_wood, mats.wood, [0.88, 0.78, 0.64, 1.0]),
        (shield_iron, mats.iron, [1.0; 4]),
        (shield_gold, mats.gold, [1.0; 4]),
        (shield_cloth, mats.cloth_red, [1.0; 4]),
    ] {
        let mut inst = MeshInstance::new(id, mat, Mat4::IDENTITY);
        inst.tint = tint;
        statics.push(inst);
    }

    // ---- close-up crack / crater overlay meshes (hidden until damage) ----
    let crack_center_part = build_cracks_part(1, false);
    let crack_right_part = build_cracks_part(2, true);
    let center_crater_part = build_center_crater_part();    let right_hole_part = build_right_hole_part();
    let crack_center = upload_part(renderer, &crack_center_part);
    let crack_right = upload_part(renderer, &crack_right_part);
    let center_crater = upload_part(renderer, &center_crater_part);
    let right_hole = upload_part(renderer, &right_hole_part);

    // ---- presence bay meshes are built in their own pass but share the rifle mesh ----
    let rp = build_rifle_parts();
    let rifle_metal = upload_part(renderer, &rp.metal);
    let rifle_furniture = upload_part(renderer, &rp.furniture);

    let mut env = Environment::at_time(17.15);
    env.cloud_coverage = 0.22;
    env.fog_density = 0.0007;
    // Warm key light from the front-left so plate armour, ceramic tiles and steel catch highlights and cast
    // readable shadows onto the brick wall while the sky keeps its golden-hour gradient.
    env.sun_dir = Vec3::new(-0.42, 0.56, 0.72).normalize();
    env.sun_illuminance = Vec3::new(3.6, 2.75, 1.75);
    env.exposure_bias = 0.08;

    Ok(SceneAssets {
        statics,
        lights,
        env,
        crack_center,
        crack_right,
        center_crater,
        right_hole,
        rifle_meshes: (rifle_metal, rifle_furniture),
    })
}

// ---------------------------------------------------------------------------------------------------
// Rendering helpers

fn save_png(path: &str, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    if rgba.len() < (width * height * 4) as usize {
        return Err(format!("pixel buffer too short for {width}x{height}: {}", rgba.len()));
    }
    let file = File::create(path).map_err(|e| format!("create {path}: {e}"))?;
    let w = BufWriter::new(file);
    let mut enc = png::Encoder::new(w, width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    writer
        .write_image_data(&rgba[..(width * height * 4) as usize])
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn render_frame(
    renderer: &mut Renderer,
    camera: Camera,
    env: Environment,
    time: f32,
    instances: Vec<MeshInstance>,
    lights: Vec<Light>,
    particles: Vec<ParticleSprite>,
    lines: Vec<DebugLine>,
) -> Vec<u8> {
    let ui = UiDrawList::default();
    let mut frame = RenderFrame::new(camera, env);
    frame.time = time;
    frame.dt = 1.0 / 60.0;
    frame.instances = &instances;
    frame.lights = &lights;
    frame.particles = &particles;
    frame.lines = &lines;
    frame.ui = &ui;
    renderer.render_to_rgba8(&frame)
}

fn build_closeup_lines() -> Vec<DebugLine> {
    let mut lines = Vec::new();
    let cyan = [0.10, 0.55, 0.72, 1.0];
    let amber = [0.85, 0.55, 0.14, 1.0];
    let root = KNIGHT_ROOT;
    // cuirass box outline
    let c = root + Vec3::new(0.0, 1.16, 0.0);
    let h = Vec3::new(0.235, 0.25, 0.155);
    let corners = [
        Vec3::new(-h.x, -h.y, -h.z),
        Vec3::new(h.x, -h.y, -h.z),
        Vec3::new(h.x, -h.y, h.z),
        Vec3::new(-h.x, -h.y, h.z),
        Vec3::new(-h.x, h.y, -h.z),
        Vec3::new(h.x, h.y, -h.z),
        Vec3::new(h.x, h.y, h.z),
        Vec3::new(-h.x, h.y, h.z),
    ];
    for (a, b) in [
        (0, 1), (1, 2), (2, 3), (3, 0),
        (4, 5), (5, 6), (6, 7), (7, 4),
        (0, 4), (1, 5), (2, 6), (3, 7),
    ] {
        lines.push(DebugLine { a: c + corners[a], b: c + corners[b], color: cyan });
    }
    // helmet sphere rings (3 great circles)
    let hc = root + Vec3::new(0.0, 1.64, 0.0);
    let r = 0.148;
    for plane in 0..3 {
        let segs = 28;
        for i in 0..segs {
            let a0 = TAU * i as f32 / segs as f32;
            let a1 = TAU * (i + 1) as f32 / segs as f32;
            let p = |a: f32| -> Vec3 {
                match plane {
                    0 => Vec3::new(r * a.cos(), r * a.sin(), 0.0),
                    1 => Vec3::new(r * a.cos(), 0.0, r * a.sin()),
                    _ => Vec3::new(0.0, r * a.cos(), r * a.sin()),
                }
            };
            lines.push(DebugLine { a: hc + p(a0), b: hc + p(a1), color: amber });
        }
    }
    // pauldron spheres (2 rings each) and gorget capsule rings
    for sx in [-1.0f32, 1.0] {
        let pc = root + Vec3::new(sx * 0.32, 1.38, 0.0);
        let pr = 0.122;
        for plane in 0..2 {
            let segs = 22;
            for i in 0..segs {
                let a0 = TAU * i as f32 / segs as f32;
                let a1 = TAU * (i + 1) as f32 / segs as f32;
                let p = |a: f32| -> Vec3 {
                    if plane == 0 {
                        Vec3::new(pr * a.cos(), pr * a.sin(), 0.0)
                    } else {
                        Vec3::new(pr * a.cos(), 0.0, pr * a.sin())
                    }
                };
                lines.push(DebugLine { a: pc + p(a0), b: pc + p(a1), color: amber });
            }
        }
    }
    let gc = root + Vec3::new(0.0, 1.44, 0.0);
    for yy in [-0.045f32, 0.045] {
        let gy = gc + Vec3::new(0.0, yy, 0.0);
        let gr = 0.095;
        let segs = 20;
        for i in 0..segs {
            let a0 = TAU * i as f32 / segs as f32;
            let a1 = TAU * (i + 1) as f32 / segs as f32;
            lines.push(DebugLine {
                a: gy + Vec3::new(gr * a0.cos(), 0.0, gr * a0.sin()),
                b: gy + Vec3::new(gr * a1.cos(), 0.0, gr * a1.sin()),
                color: cyan,
            });
        }
    }
    lines
}

// ---------------------------------------------------------------------------------------------------
// Main

fn main() {
    if let Err(e) = run() {
        eprintln!("[armor_showcase] error: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    fs::create_dir_all(OUT_DIR).map_err(|e| format!("create out dir: {e}"))?;
    println!("[armor_showcase] building W6-7 showcase");

    let overview_events = make_overview_events();
    let video_events = make_video_events();
    let closeup = simulate_closeup();

    let gpu = create_device(None)?;
    let mut renderer = Renderer::new(
        &gpu,
        nocturne_render::wgpu::TextureFormat::Rgba8UnormSrgb,
        W,
        H,
        RenderSettings::preset(QualityPreset::High),
    );
    let mut settings = RenderSettings::preset(QualityPreset::High);
    settings.taa = false;
    settings.render_scale = 1.0;
    settings.upscaler = Upscaler::Spatial;
    settings.auto_exposure = false;
    settings.sharpen = 0.16;
    settings.post.bloom_strength = 0.13;
    settings.post.saturation = 1.14;
    renderer.set_settings(settings);
    renderer.reset_history();

    let t_mat = Instant::now();
    let mats = create_materials(&mut renderer);
    let assets = build_scene(&mut renderer, &mats)?;
    let presence = build_presence_bay(&mut renderer, &mats, &assets.rifle_meshes)?;
    println!("[armor_showcase] materials + meshes uploaded in {:.3} s", t_mat.elapsed().as_secs_f64());

    // ---- 1) overview PNG (1280x800) ----
    renderer.resize(W, H);
    let overview_instances = assets.statics.clone();
    let mut particles = Vec::new();
    let lines = Vec::new();
    build_effects(&overview_events, 0.62, &mut particles, true);
    let overview_cam = Camera::look_at(
        Vec3::new(1.18, 1.72, 4.12),
        Vec3::new(-0.12, 1.02, 0.16),
        42.5f32.to_radians(),
    );
    let pixels = render_frame(
        &mut renderer,
        overview_cam,
        assets.env,
        0.62,
        overview_instances.clone(),
        assets.lights.clone(),
        particles,
        lines,
    );
    let path = format!("{OUT_DIR}/armor_penetration_overview.png");
    save_png(&path, W, H, &pixels)?;
    eprintln!("[armor_showcase] wrote {path}");

    // ---- 2) degradation close-up PNG (1280x800) ----
    renderer.reset_history();
    let mut closeup_instances = assets.statics.clone();
    let knight_xf = Mat4::from_translation(KNIGHT_ROOT);
    // add visible damage overlays reflecting the simulated armor state
    let add_overlay = |instances: &mut Vec<MeshInstance>, mesh: MeshId, mat: MaterialId, xf: Mat4, emissive: f32, tint: [f32; 4]| {
        let mut inst = MeshInstance::new(mesh, mat, xf);
        inst.tint = tint;
        inst.emissive = emissive;
        instances.push(inst);
    };
    if closeup.center_intensity > 0.03 || !matches!(closeup.center_report, Some(ImpactOutcome::FullPenetration)) {
        add_overlay(
            &mut closeup_instances,
            assets.crack_center,
            mats.crack,
            knight_xf,
            0.75 + 0.25 * closeup.center_intensity,
            [1.0, 0.9, 0.8, 1.0],
        );
        add_overlay(
            &mut closeup_instances,
            assets.center_crater,
            mats.dark,
            knight_xf,
            1.0,
            [0.22, 0.22, 0.24, 1.0],
        );
    }
    add_overlay(
        &mut closeup_instances,
        assets.crack_right,
        mats.crack,
        knight_xf,
        0.90 + 0.25 * closeup.right_intensity,
        [1.0, 0.95, 0.85, 1.0],
    );
    add_overlay(
        &mut closeup_instances,
        assets.right_hole,
        mats.dark,
        knight_xf,
        1.0,
        [0.025, 0.025, 0.03, 1.0],
    );

    let mut closeup_particles = Vec::new();
    build_effects(&closeup.events, 1.16, &mut closeup_particles, true);
    // freeze a few ceramic chips and smoke puffs around the freshly punched hole
    let (rf, _rn) = tile_front_world(2);
    for i in 0..14u32 {
        let h1 = hash01(9200 + i as u64 * 17);
        let h2 = hash01(9300 + i as u64 * 23);
        let h3 = hash01(9400 + i as u64 * 29);
        let ang = h1 * TAU;
        let vel = Vec3::new(ang.cos() * (0.35 + h2 * 0.9), 0.30 + h3 * 0.85, 0.55 + h2 * 0.8);
        let pos = rf + Vec3::new((h2 - 0.5) * 0.16, (h3 - 0.5) * 0.16, 0.10 + 0.18 * h1);
        let mut chip = ParticleSprite::new(pos, 0.018 + 0.016 * h1, [0.16, 0.18, 0.22, 0.95], ParticleKind::Smoke);
        chip.shape = 2;
        chip.lit = true;
        chip.rotation = h1 * TAU;
        chip.seed = 9500 + i;
        chip.age = 0.35;
        closeup_particles.push(chip);
        let _ = vel;
    }
    let closeup_lines = build_closeup_lines();
    let closeup_cam = Camera::look_at(
        Vec3::new(KNIGHT_ROOT.x + 0.26, 1.52, KNIGHT_ROOT.z + 2.04),
        Vec3::new(KNIGHT_ROOT.x, 1.37, KNIGHT_ROOT.z + 0.12),
        38.0f32.to_radians(),
    );
    let pixels = render_frame(
        &mut renderer,
        closeup_cam,
        assets.env,
        1.16,
        closeup_instances,
        assets.lights.clone(),
        closeup_particles,
        closeup_lines,
    );
    let path = format!("{OUT_DIR}/armor_degradation_closeup.png");
    save_png(&path, W, H, &pixels)?;
    eprintln!("[armor_showcase] wrote {path}");

    // ---- 3) physical presence wall-pullback PNG (1280x800) ----
    renderer.reset_history();
    let mut presence_instances = Vec::with_capacity(presence.instances.len() + 1);
    if let Some(ground) = assets.statics.first() {
        presence_instances.push(ground.clone());
    }
    presence_instances.extend(presence.instances.clone());
    let presence_lights = presence.lights.clone();
    let presence_cam = Camera::look_at(
        Vec3::new(4.35, 1.96, 4.80),
        Vec3::new(4.25, 1.03, -0.35),
        44.0f32.to_radians(),
    );
    let pixels = render_frame(
        &mut renderer,
        presence_cam,
        assets.env,
        0.3,
        presence_instances,
        presence_lights,
        Vec::new(),
        Vec::new(),
    );
    let path = format!("{OUT_DIR}/physical_presence_wall_pullback.png");
    save_png(&path, W, H, &pixels)?;
    eprintln!("[armor_showcase] wrote {path}");

    // ---- 4) 120-frame 960x600 30 fps H.264 demo ----
    renderer.resize(VIDEO_W, VIDEO_H);
    renderer.reset_history();
    let mp4_path = format!("{OUT_DIR}/armor_demo.mp4");
    let mut ffmpeg = Command::new("nice")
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
            "960x600",
            "-framerate",
            "30",
            "-i",
            "-",
            "-c:v",
            "libx264",
            "-preset",
            "medium",
            "-crf",
            "18",
            "-pix_fmt",
            "yuv420p",
            "-r",
            "30",
            "-movflags",
            "+faststart",
            &mp4_path,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("spawn ffmpeg: {e}"))?;
    let mut stdin = ffmpeg.stdin.take().ok_or_else(|| "ffmpeg stdin unavailable".to_string())?;

    let video_instances = assets.statics.clone();
    for frame_i in 0..VIDEO_FRAMES {
        let video_t = frame_i as f32 / 30.0;
        let sim_t = 0.08 + video_t * 0.70;
        let a = -0.46 + (frame_i as f32 / (VIDEO_FRAMES - 1) as f32) * 0.72;
        let radius = 4.95 + 0.18 * (a * 1.6).sin();
        let center = Vec3::new(-0.08, 1.04, 0.14);
        let eye = center + Vec3::new(a.sin() * radius, 0.86 + 0.10 * (a * 2.1).sin(), a.cos() * radius);
        let camera = Camera::look_at(eye, center + Vec3::new(0.0, 0.04, 0.0), 42.0f32.to_radians());
        let mut particles = Vec::new();
        build_effects(&video_events, sim_t, &mut particles, true);
        let pixels = render_frame(
            &mut renderer,
            camera,
            assets.env,
            sim_t,
            video_instances.clone(),
            assets.lights.clone(),
            particles,
            Vec::new(),
        );
        stdin
            .write_all(&pixels[..(VIDEO_W * VIDEO_H * 4) as usize])
            .map_err(|e| format!("write ffmpeg frame {frame_i}: {e}"))?;
    }
    drop(stdin);
    let output = ffmpeg.wait_with_output().map_err(|e| format!("wait ffmpeg: {e}"))?;
    if !output.status.success() {
        return Err(format!("ffmpeg failed: {}", String::from_utf8_lossy(&output.stderr)));
    }
    eprintln!("[armor_showcase] wrote {mp4_path} ({VIDEO_FRAMES} frames, {VIDEO_W}x{VIDEO_H}, 30 fps)");

    let wgpu_errors = gpu.errors();
    println!("[armor_showcase] wgpu validation errors: {wgpu_errors}");
    if wgpu_errors != 0 {
        return Err(format!("{wgpu_errors} wgpu validation errors"));
    }
    println!(
        "[armor_showcase] closeup summary: right penetrated {} of {} shots; ceramic integrity center {:.3}, right {:.3}",
        closeup.right_reports.len(),
        closeup.right_reports.len(),
        closeup.center_integrity,
        closeup.right_integrity
    );
    Ok(())
}
