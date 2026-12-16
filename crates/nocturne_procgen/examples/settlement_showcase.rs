//! AAA visual showcase for W6-5: procedural terrain-conforming settlement, multi-story
//! timber-and-stone buildings, live Rapier-hinged doors, furnished hearth-lit interior and a
//! 3D WFC modular ruined keep.
//!
//! Run under the shared GPU lock:
//! `flock /data/nocturne/target/gpu.lock nice -n 10 cargo run --release -p nocturne_procgen --example settlement_showcase`
//!
//! Writes 4 PNGs (1280x800) and a 5 s 150-frame 30 fps H.264 MP4 (960x600, yuv420p) to
//! `/data/nocturne-scratch/w6-5/`.

use glam::{Mat4, Quat, Vec2, Vec3};
use nocturne_core::{MeshData, TextureData, TextureKind};
use nocturne_physics::{BodyDesc, JointDesc, PhysicsWorld, Shape};
use nocturne_procgen::arch;
use nocturne_procgen::building::{
    build_building, build_wfc_ruined_keep, BuildingArchetype, BuildingMeshes, BuildingSpec,
};
use nocturne_procgen::interior::MaterialRole;
use nocturne_procgen::meshkit::prims;
use nocturne_procgen::meshkit::MeshExt;
use nocturne_procgen::settlement::{generate_settlement, Settlement, SettlementSpec};
use nocturne_procgen::texgen::materials;
use nocturne_render::*;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::process::{Command, Stdio};
use std::time::Instant;

const OUT_DIR: &str = "/data/nocturne-scratch/w6-5";
const FLOOR_Y: f32 = 0.25;

// ------------------------------------------------------------------------------------------------
// Terrain

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    if (e1 - e0).abs() < 1e-6 {
        return if x >= e1 { 1.0 } else { 0.0 };
    }
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn hill_height(x: f32, z: f32) -> f32 {
    let rolling = 2.15 * (x * 0.026).sin() * (z * 0.024 + 0.35).cos()
        + 1.05 * (x * 0.055 + z * 0.043).sin()
        + 0.48 * (z * 0.091 - x * 0.032).cos();
    let r = (x * x + z * z).sqrt();
    let backdrop = smoothstep(52.0, 125.0, r)
        * (4.5 * (x * 0.018 + 0.4).sin() * (z * 0.016).cos()
            + 2.4 * (x * 0.041 - z * 0.037).sin()
            + 1.2);
    6.0 + rolling + backdrop
}

fn build_terrain_mesh(s: &Settlement) -> MeshData {
    let n = 181usize;
    let extent = 128.0f32;
    let cell = extent * 2.0 / (n - 1) as f32;
    let x0 = -extent;
    let z0 = -extent;
    let road_pts: Vec<[f32; 3]> = s
        .road_strips
        .iter()
        .flat_map(|r| r.centerline.iter().copied())
        .collect();
    let mut m = MeshData::default();
    let mut heights = vec![0.0f32; n * n];
    for iz in 0..n {
        for ix in 0..n {
            let x = x0 + ix as f32 * cell;
            let z = z0 + iz as f32 * cell;
            heights[iz * n + ix] = hill_height(x, z);
        }
    }
    let eps = 0.6f32;
    let seed = 17u32;
    for iz in 0..n {
        for ix in 0..n {
            let x = x0 + ix as f32 * cell;
            let z = z0 + iz as f32 * cell;
            let h = heights[iz * n + ix];
            let hx = (hill_height(x + eps, z) - hill_height(x - eps, z)) / (2.0 * eps);
            let hz = (hill_height(x, z + eps) - hill_height(x, z - eps)) / (2.0 * eps);
            let normal = Vec3::new(-hx, 1.0, -hz).normalize();
            let slope = 1.0 - normal.y;
            // Distance to nearest road sample / plaza.
            let mut road_d = f32::INFINITY;
            for p in &road_pts {
                let d = (x - p[0]).powi(2) + (z - p[2]).powi(2);
                road_d = road_d.min(d);
            }
            let road_d = road_d.sqrt();
            let plaza_d = ((x - s.plaza_center[0]).powi(2) + (z - s.plaza_center[1]).powi(2)).sqrt();
            let n1 = nocturne_procgen::noise::fbm2(x * 0.05, z * 0.05, seed, 3, 2.0, 0.5) * 0.5 + 0.5;
            let n2 = nocturne_procgen::noise::fbm2(x * 0.16 + 7.0, z * 0.16, seed ^ 3, 3, 2.0, 0.5) * 0.5 + 0.5;
            let near_road = 1.0 - smoothstep(1.5, 3.8, road_d);
            let near_plaza = 1.0 - smoothstep(s.plaza_radius_m * 0.85, s.plaza_radius_m * 1.18, plaza_d);
            let dirt = (near_road * 0.55 + near_plaza * 0.35 + smoothstep(0.70, 0.90, n1) * 0.24 + n2 * 0.07)
                .clamp(0.0, 1.0);
            let rock = (smoothstep(0.20, 0.48, slope) * 1.4 + smoothstep(0.82, 0.96, n2) * 0.2)
                .clamp(0.0, 1.0);
            let grass = (1.0 - dirt * 0.72 - rock * 0.88).clamp(0.08, 1.0);
            m.positions.push([x, h, z]);
            m.normals.push(normal.to_array());
            m.tangents.push([1.0, 0.0, 0.0, 1.0]);
            m.uvs.push([x * 0.25, z * 0.25]);
            m.colors.push([grass, dirt, rock, 1.0]);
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

// ------------------------------------------------------------------------------------------------
// Materials

struct MatSet {
    by_role: std::collections::BTreeMap<MaterialRole, MaterialId>,
    terrain: MaterialId,
    ember: MaterialId,
    timber_door: MaterialId,
    foliage: MaterialId,
}

fn standard_mat(
    renderer: &mut Renderer,
    set: &nocturne_procgen::texgen::TextureSet,
    base: [f32; 4],
    uv_scale: f32,
    detail: f32,
    height_scale: f32,
    emissive: [f32; 3],
) -> MaterialId {
    let mut d = MaterialDesc::standard(&set.albedo, &set.normal, &set.orm);
    d.base_color = base;
    d.uv_scale = uv_scale;
    d.triplanar = true;
    d.detail_scale = 6.0;
    d.detail_strength = detail;
    d.height_scale = height_scale;
    d.emissive = emissive;
    renderer.create_material(&d)
}

fn solid_set(albedo: [u8; 4], rough: u8, metal: u8) -> nocturne_procgen::texgen::TextureSet {
    nocturne_procgen::texgen::TextureSet {
        albedo: TextureData::solid(32, 32, TextureKind::Srgb, albedo),
        normal: TextureData::solid(32, 32, TextureKind::Linear, [128, 128, 255, 255]),
        orm: TextureData::solid(32, 32, TextureKind::Linear, [255, rough, metal, 255]),
    }
}

fn create_materials(renderer: &mut Renderer) -> MatSet {
    let sz = 512usize;
    let stone = materials::dry_stone_wall(sz, 701);
    let plaster = materials::aged_lime_plaster(sz, 702);
    let timber = materials::timber_planks(sz, 703);
    let roof = materials::slate_shingles(sz, 704);
    let cobble = materials::cobblestones(sz, 705);
    let iron = materials::forged_iron(sz, 706);
    let cloth = materials::woven_cloth(sz, 707, [0.52, 0.11, 0.08]);
    // Terrain layers.
    let grass_set = materials::woven_cloth(512, 710, [0.33, 0.46, 0.18]);
    let dirt_set = materials::cracked_mud(512, 711);
    let rock_set = materials::granite_rock(512, 712);

    let grass_layer = standard_mat(renderer, &grass_set, [1.0, 1.0, 1.0, 1.0], 2.2, 0.12, 0.0, [0.0; 3]);
    let dirt_layer = standard_mat(renderer, &dirt_set, [0.32, 0.235, 0.145, 1.0], 0.52, 0.2, 0.0, [0.0; 3]);
    let rock_layer = standard_mat(renderer, &rock_set, [0.54, 0.53, 0.50, 1.0], 0.30, 0.25, 0.0, [0.0; 3]);
    let mut td = MaterialDesc::standard(&grass_set.albedo, &grass_set.normal, &grass_set.orm);
    td.base_color = [1.0, 1.0, 1.0, 1.0];
    td.uv_scale = 2.2;
    td.triplanar = true;
    td.detail_scale = 4.0;
    td.detail_strength = 0.12;
    td.kind = MaterialKind::Terrain {
        layers: [grass_layer, dirt_layer, rock_layer],
    };
    let terrain = renderer.create_material(&td);

    let mut by_role = std::collections::BTreeMap::new();
    by_role.insert(
        MaterialRole::Stone,
        standard_mat(renderer, &stone, [0.86, 0.80, 0.72, 1.0], 0.48, 0.32, 0.035, [0.0; 3]),
    );
    by_role.insert(
        MaterialRole::Plaster,
        standard_mat(renderer, &plaster, [1.00, 0.93, 0.82, 1.0], 0.50, 0.22, 0.018, [0.0; 3]),
    );
    by_role.insert(
        MaterialRole::Timber,
        standard_mat(renderer, &timber, [0.78, 0.66, 0.52, 1.0], 0.66, 0.22, 0.018, [0.0; 3]),
    );
    by_role.insert(
        MaterialRole::Roof,
        standard_mat(renderer, &roof, [0.78, 0.82, 0.90, 1.0], 0.55, 0.25, 0.022, [0.0; 3]),
    );
    by_role.insert(
        MaterialRole::Cobble,
        standard_mat(renderer, &cobble, [0.92, 0.88, 0.80, 1.0], 0.52, 0.32, 0.035, [0.0; 3]),
    );
    by_role.insert(
        MaterialRole::Iron,
        standard_mat(renderer, &iron, [0.62, 0.64, 0.68, 1.0], 0.95, 0.30, 0.015, [0.0; 3]),
    );
    by_role.insert(
        MaterialRole::Fabric,
        standard_mat(renderer, &cloth, [0.95, 0.88, 0.82, 1.0], 1.55, 0.28, 0.012, [0.0; 3]),
    );
    let ember = standard_mat(renderer, &iron, [0.55, 0.16, 0.04, 1.0], 1.2, 0.0, 0.0, [6.5, 1.7, 0.35]);
    let lantern_set = solid_set([255, 214, 140, 255], 90, 0);
    let lantern = standard_mat(renderer, &lantern_set, [1.0, 0.78, 0.42, 1.0], 1.0, 0.0, 0.0, [7.5, 4.0, 1.5]);
    by_role.insert(MaterialRole::Ember, ember);
    by_role.insert(MaterialRole::LanternGlass, lantern);
    let timber_door = standard_mat(renderer, &timber, [0.62, 0.47, 0.34, 1.0], 0.9, 0.25, 0.02, [0.0; 3]);
    let foliage_set = materials::woven_cloth(512, 713, [0.20, 0.34, 0.12]);
    let foliage = standard_mat(renderer, &foliage_set, [1.0, 1.0, 1.0, 1.0], 0.9, 0.18, 0.0, [0.0; 3]);
    MatSet {
        by_role,
        terrain,
        ember,
        timber_door,
        foliage,
    }
}

// ------------------------------------------------------------------------------------------------
// Live Rapier hinged doors

struct DoorRuntime {
    mesh: MeshId,
    material: MaterialId,
    body: nocturne_physics::BodyHandle,
    leaf: Vec3,
}

struct DoorSystem {
    world: PhysicsWorld,
    doors: Vec<DoorRuntime>,
    featured: usize,
}

impl DoorSystem {
    fn new(settlement: &Settlement, renderer: &mut Renderer, mat: &MatSet, featured: usize) -> Self {
        let mut world = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
        let mut doors = Vec::with_capacity(settlement.doors.len());
        for d in &settlement.doors {
            let leaf = d.leaf_size;
            let closed_rot = Quat::from_rotation_y(d.closed_yaw);
            let hinge_world = d.hinge_pos_local;
            let mut hd = BodyDesc::new(Shape::Sphere { radius: 0.04 }, hinge_world);
            hd.fixed = true;
            hd.rot = closed_rot;
            let hinge = world.add_body(hd);
            let center_local = Vec3::new(leaf.x * 0.5, leaf.y * 0.5, 0.0);
            let mut dd = BodyDesc::new(
                Shape::Box {
                    half: Vec3::new(leaf.x * 0.5, leaf.y * 0.5, leaf.z * 0.5),
                },
                hinge_world + closed_rot * center_local,
            );
            dd.rot = closed_rot;
            dd.density = 430.0;
            dd.gravity_scale = 0.0;
            dd.angular_damping = 0.24;
            dd.linear_damping = 0.5;
            dd.can_sleep = false;
            let body = world.add_body(dd);
            world
                .add_joint(JointDesc::Revolute {
                    body_a: hinge,
                    body_b: body,
                    anchor_a: Vec3::ZERO,
                    anchor_b: Vec3::new(-leaf.x * 0.5, -leaf.y * 0.5, 0.0),
                    axis: d.hinge_axis,
                    limits: Some((d.open_angle_range[0], d.open_angle_range[1])),
                    motor: None,
                })
                .expect("revolute door joint");
            let mesh = renderer.upload_mesh(&d.mesh);
            doors.push(DoorRuntime {
                mesh,
                material: mat.timber_door,
                body,
                leaf,
            });
        }
        Self {
            world,
            doors,
            featured,
        }
    }

    fn push_featured(&mut self, impulse: f32) {
        let d = &self.doors[self.featured];
        let body = self.world.body(d.body).expect("door body");
        // Push tangentially at the outer edge so the leaf swings on its hinge.
        let local_edge = Vec3::new(d.leaf.x * 0.36, 0.0, 0.0);
        let world_point = body.pos + body.rot * local_edge;
        let dir = body.rot * Vec3::new(0.0, 0.0, -1.0);
        self.world
            .apply_impulse(d.body, dir * impulse, Some(world_point));
    }

    fn step(&mut self, dt: f32) {
        self.world.step(dt);
    }

    fn instances(&self) -> Vec<MeshInstance> {
        let mut out = Vec::with_capacity(self.doors.len());
        for d in &self.doors {
            let body = self.world.body(d.body).expect("door body");
            let center_local = Vec3::new(d.leaf.x * 0.5, d.leaf.y * 0.5, 0.0);
            let xf = Mat4::from_rotation_translation(body.rot, body.pos)
                * Mat4::from_translation(-center_local);
            out.push(MeshInstance::new(d.mesh, d.material, xf));
        }
        out
    }
}

// ------------------------------------------------------------------------------------------------
// Scene assembly

struct Scene {
    gpu: Gpu,
    renderer: Renderer,
    mats: MatSet,
    static_instances: Vec<MeshInstance>,
    keep_instances: Vec<MeshInstance>,
    settlement_lights: Vec<Light>,
    keep_lights: Vec<Light>,
    featured: usize,
    featured_body: FeaturedGeo,
    settlement: Settlement,
    seed: u64,
}

struct FeaturedGeo {
    xf: Mat4,
    building: BuildingSpec,
    floor_y_local: f32,
    stair_x0: f32,
    stair_x1: f32,
    stair_z_start: f32,
    stair_z_end: f32,
    ix0: f32,
    iz0: f32,
    iz1: f32,
    hz: f32,
}

fn aabb_contains(bmin: Vec3, bmax: Vec3, p: Vec3, pad: f32) -> bool {
    p.x > bmin.x - pad
        && p.x < bmax.x + pad
        && p.y > bmin.y - pad
        && p.y < bmax.y + pad
        && p.z > bmin.z - pad
        && p.z < bmax.z + pad
}

fn find_interior_camera(fxf: Mat4, fgeo: &FeaturedGeo, bm: &BuildingMeshes) -> Camera {
    let floor = fgeo.floor_y_local;
    let boxes: Vec<(Vec3, Vec3)> = bm
        .collider_boxes_local
        .iter()
        .map(|c| c.aabb())
        .filter(|(mn, mx)| mx.y > floor + 0.18 && mn.y < floor + 2.55)
        .collect();
    let eye_clear = |p: Vec3| -> bool {
        let eye_min = Vec3::new(p.x - 0.20, floor + 0.80, p.z - 0.20);
        let eye_max = Vec3::new(p.x + 0.20, floor + 2.10, p.z + 0.20);
        for &(mn, mx) in &boxes {
            if eye_min.x < mx.x
                && eye_max.x > mn.x
                && eye_min.y < mx.y
                && eye_max.y > mn.y
                && eye_min.z < mx.z
                && eye_max.z > mn.z
            {
                return false;
            }
        }
        // Keep clear of the stairwell footprint.
        if p.x > fgeo.stair_x0 - 0.30
            && p.x < fgeo.stair_x1 + 0.30
            && p.z > fgeo.stair_z_end - 0.30
            && p.z < fgeo.stair_z_start + 0.35
        {
            return false;
        }
        true
    };
    let los_clear = |a: Vec3, b: Vec3| -> bool {
        for k in 1..28 {
            let t = k as f32 / 28.0;
            let p = a.lerp(b, t);
            for &(mn, mx) in &boxes {
                if aabb_contains(mn, mx, p, 0.015) {
                    return false;
                }
            }
        }
        true
    };
    // Feature targets in building-local space.
    let door_t = Vec3::new(0.0, floor + 1.20, fgeo.iz1 - 0.25);
    let hearth_t = {
        let mut best = Vec3::new(0.0, floor + 0.95, fgeo.iz0 + 0.75);
        let mut best_i = -1.0f32;
        for la in &bm.light_anchors_local {
            if la.color[0] > la.color[1] + 0.15 && la.intensity > best_i && la.position.z < fgeo.iz0 + 1.4 {
                best_i = la.intensity;
                best = Vec3::new(la.position.x, floor + 0.92, la.position.z + 0.85);
            }
        }
        best
    };
    let stair_t = Vec3::new(
        (fgeo.stair_x0 + fgeo.stair_x1) * 0.5,
        floor + 1.44,
        (fgeo.stair_z_start + fgeo.stair_z_end) * 0.5,
    );
    // Keep the framing centred between the hearth (left/back) and the doorway (right/front),
    // with the staircase behind them.
    let fixed_target = Vec3::new(0.85, floor + 1.10, 0.55);
    let aspect = 1280.0f32 / 800.0;
    let mut best_cam: Option<(f32, Vec3, Vec3, f32)> = None;
    let mut x = fgeo.ix0 + 0.38;
    while x < fgeo.ix0 + 3.0 {
        let mut z = fgeo.iz0 + 0.42;
        while z < fgeo.iz1 - 0.55 {
            let eye = Vec3::new(x, floor + 1.58, z);
            if eye_clear(eye) {
                let to_t = (fixed_target - eye).normalize_or_zero();
                let right = to_t.cross(Vec3::Y).normalize_or_zero();
                let up = right.cross(to_t).normalize_or_zero();
                let mut tan_h = 0.0f32;
                let mut tan_v = 0.0f32;
                for tgt in [door_t, hearth_t, stair_t] {
                    let d = tgt - eye;
                    let zf = d.dot(to_t).max(0.2);
                    tan_h = tan_h.max((d.dot(right) / zf).abs());
                    tan_v = tan_v.max((d.dot(up) / zf).abs());
                }
                let req_y = (2.0 * tan_v.atan()).max(2.0 * (tan_h / aspect).atan()) * 1.12;
                if req_y < 1.46 {
                    let mut blocked = 0.0f32;
                    for tgt in [door_t, hearth_t, stair_t] {
                        let end = eye.lerp(tgt, 0.85);
                        if !los_clear(eye, end) {
                            blocked += 1.0;
                        }
                    }
                    let score = req_y * 2.2
                        + blocked * 5.0
                        + (x - (fgeo.ix0 + 0.55)).abs() * 0.85
                        + (z - fgeo.iz1 * 0.28).abs() * 0.32;
                    let better = match best_cam {
                        None => true,
                        Some((bs, ..)) => score < bs,
                    };
                    if better {
                        best_cam = Some((score, eye, fixed_target, req_y.clamp(1.08, 1.45)));
                    }
                }
            }
            z += 0.38;
        }
        x += 0.28;
    }
    let (_, eye_local, tgt_local, fov) = best_cam.unwrap_or((
        0.0,
        Vec3::new(fgeo.ix0 + 0.60, floor + 1.58, fgeo.iz1 * 0.12),
        fixed_target,
        1.34,
    ));
    eprintln!(
        "[showcase] interior camera local eye ({:.2},{:.2},{:.2}) target ({:.2},{:.2},{:.2}) fov {:.0} deg",
        eye_local.x,
        eye_local.y,
        eye_local.z,
        tgt_local.x,
        tgt_local.y,
        tgt_local.z,
        fov.to_degrees()
    );
    Camera::look_at(
        fxf.transform_point3(eye_local),
        fxf.transform_point3(tgt_local),
        fov,
    )
}

fn make_lights(anchors: &[nocturne_procgen::interior::LightAnchor], scale: f32) -> Vec<Light> {
    anchors
        .iter()
        .map(|a| Light::point(a.position, a.color, a.intensity * scale, a.radius))
        .collect()
}

fn setup_scene() -> Result<Scene, String> {
    let t0 = Instant::now();
    let seed = 0x5E77_0001u64;
    let spec = SettlementSpec::village([0.0, 0.0], 54.0, 9, seed);
    let settlement = generate_settlement(&spec, hill_height);
    eprintln!(
        "[showcase] settlement: {} buildings, {} doors, {} portals, {} lights, {} banners in {:.2?}",
        settlement.buildings.len(),
        settlement.doors.len(),
        settlement.acoustic_portals.len(),
        settlement.light_anchors.len(),
        settlement.banner_anchors.len(),
        t0.elapsed()
    );
    if settlement.buildings.is_empty() {
        return Err("settlement generated no buildings".into());
    }
    // Choose the featured building: a TavernHall / TwoStoryHouse whose front door faces a
    // cobbled street (or plaza) with a clear approach corridor for the walkthrough camera.
    let road_all: Vec<Vec3> = settlement
        .road_strips
        .iter()
        .flat_map(|r| r.centerline.iter().map(|p| Vec3::from_array(*p)))
        .collect();
    let plaza_xz = Vec2::new(settlement.plaza_center[0], settlement.plaza_center[1]);
    let mut featured = settlement
        .buildings
        .iter()
        .position(|b| b.archetype == BuildingArchetype::TavernHall)
        .unwrap_or(0);
    let mut best_score = f32::INFINITY;
    for (i, b) in settlement.buildings.iter().enumerate() {
        if !matches!(b.archetype, BuildingArchetype::TavernHall | BuildingArchetype::TwoStoryHouse) {
            continue;
        }
        let yaw = b.yaw;
        let front = Vec3::new(yaw.sin(), 0.0, yaw.cos());
        let hz = b.footprint_m[1] * 0.5;
        let door_front_xz = Vec2::new(b.center[0], b.center[1]) + Vec2::new(front.x, front.z) * (hz + 1.4);
        // Clear approach corridor in front of the doorway.
        let mut blocked = 0.0f32;
        for k in 2..=11 {
            let p = door_front_xz + Vec2::new(front.x, front.z) * (k as f32);
            for (bi, ob) in settlement.buildings.iter().enumerate() {
                if bi != i && point_in_building(p, ob, 0.45) {
                    blocked += 1.0;
                    break;
                }
            }
            if (p - plaza_xz).length() < 2.4 {
                blocked += 1.0;
            }
        }
        // Distance from the door front to the nearest main road sample in front of the house.
        let mut road_in_front = f32::INFINITY;
        for p in &road_all {
            let d = Vec3::new(p.x - b.center[0], 0.0, p.z - b.center[1]);
            if d.x * front.x + d.z * front.z > 0.0 {
                road_in_front = road_in_front.min(d.length());
            }
        }
        let kind_bonus = if b.archetype == BuildingArchetype::TavernHall { -1.5 } else { 0.0 };
        let score = blocked * 6.0 + road_in_front * 0.35 + kind_bonus;
        if score < best_score {
            best_score = score;
            featured = i;
        }
    }
    let fb = &settlement.buildings[featured];
    let fspec = BuildingSpec {
        archetype: fb.archetype,
        footprint_m: fb.footprint_m,
        stories: fb.stories,
        wall_thickness_m: if fb.archetype == BuildingArchetype::TavernHall { 0.48 } else { 0.42 },
        foundation_depth_m: fb.foundation_depth_m,
        seed: fb.seed,
    };
    let fxf = Mat4::from_translation(Vec3::new(fb.center[0], fb.base_y, fb.center[1]))
        * Mat4::from_rotation_y(fb.yaw);
    let wt = fspec.wall_thickness_m;
    let hx = fspec.footprint_m[0] * 0.5;
    let hz = fspec.footprint_m[1] * 0.5;
    let stair_x1 = hx - wt;
    let stair_x0 = stair_x1 - 0.98;
    let stair_z_start = hz - wt - 0.16;
    let stair_rise = 2.90f32;
    let risers = (stair_rise / 0.21).ceil() as usize;
    let stair_run = 0.27 * (risers - 1) as f32;
    let stair_z_end = stair_z_start - stair_run;
    let fgeo = FeaturedGeo {
        xf: fxf,
        building: fspec,
        floor_y_local: FLOOR_Y,
        stair_x0,
        stair_x1,
        stair_z_start,
        stair_z_end,
        ix0: -hx + wt,
        iz0: -hz + wt,
        iz1: hz - wt,
        hz,
    };

    let gpu = create_device(None)?;
    let mut renderer = Renderer::new(
        &gpu,
        nocturne_render::wgpu::TextureFormat::Rgba8UnormSrgb,
        1280,
        800,
        {
            let mut s = RenderSettings::preset(QualityPreset::High);
            s.render_scale = 1.0;
            s.taa = false;
            s.auto_exposure = false;
            s.sharpen = 0.15;
            s.parallax_quality = 2;
            s.post.bloom_strength = 0.035;
            s.post.vignette = 0.16;
            s.post.contrast = 1.11;
            s.post.saturation = 1.05;
            s
        },
    );
    let mats = create_materials(&mut renderer);

    // Terrain.
    let terrain_mesh = build_terrain_mesh(&settlement);
    let terrain_id = renderer.upload_mesh(&terrain_mesh);
    let mut static_instances = vec![MeshInstance::new(terrain_id, mats.terrain, Mat4::IDENTITY)];

    // Settlement role meshes (world-space already).
    for (role, mesh) in &settlement.meshes {
        let Some(&material) = mats.by_role.get(role) else {
            continue;
        };
        let id = renderer.upload_mesh(mesh);
        let mut inst = MeshInstance::new(id, material, Mat4::IDENTITY);
        if *role == MaterialRole::Ember || *role == MaterialRole::LanternGlass {
            inst.flags = InstanceFlags::NONE;
        }
        static_instances.push(inst);
    }

    // Meadow boulders.
    let boulder = prims::icosphere(1.0, 1);
    let boulder_id = renderer.upload_mesh(&boulder);
    let mut brng = nocturne_core::Rng::new(seed ^ 0xB0D1);
    let stone_mat = *mats.by_role.get(&MaterialRole::Stone).unwrap();
    for _ in 0..32 {
        let ang = brng.range(0.0, std::f32::consts::TAU);
        let rad = brng.range(60.0, 118.0);
        let x = ang.cos() * rad;
        let z = ang.sin() * rad;
        if (x * x + z * z).sqrt() < settlement.radius_m + 8.0 {
            continue;
        }
        let y = hill_height(x, z);
        let s = brng.range(0.55, 1.8);
        let rot = Quat::from_euler(
            glam::EulerRot::YXZ,
            brng.range(0.0, std::f32::consts::TAU),
            brng.range(-0.25, 0.25),
            brng.range(-0.25, 0.25),
        );
        let xf = Mat4::from_scale_rotation_translation(
            Vec3::new(s * brng.range(0.85, 1.35), s * brng.range(0.45, 0.75), s * brng.range(0.85, 1.35)),
            rot,
            Vec3::new(x, y + s * 0.12, z),
        );
        static_instances.push(MeshInstance::new(boulder_id, stone_mat, xf));
    }

    // Meadow trees & bushes: low-poly trunks + layered icosphere canopies with the foliage material.
    {
        let mut canopy_mesh = MeshData::default();
        for (off, scale) in [
            (Vec3::new(0.0, 5.1, 0.0), Vec3::new(1.55, 1.35, 1.55)),
            (Vec3::new(0.9, 4.5, 0.35), Vec3::new(1.05, 0.95, 1.05)),
            (Vec3::new(-0.8, 4.7, -0.4), Vec3::new(1.15, 1.05, 1.15)),
            (Vec3::new(0.15, 4.1, 0.9), Vec3::new(0.95, 0.85, 0.95)),
            (Vec3::new(-0.2, 5.9, -0.2), Vec3::new(0.95, 0.85, 0.95)),
        ] {
            let ball = prims::icosphere(1.0, 2);
            canopy_mesh.merge_xf(
                &ball,
                &(Mat4::from_translation(off) * Mat4::from_scale(scale)),
            );
        }
        let timber_tree_mat = *mats.by_role.get(&MaterialRole::Timber).unwrap();
        let mut trunk_mesh = MeshData::default();
        trunk_mesh.merge_xf(
            &prims::cylinder(0.20, 4.6, 8, 0.03),
            &Mat4::from_translation(Vec3::new(0.0, 2.2, 0.0)),
        );
        trunk_mesh.merge_xf(
            &prims::cylinder(0.11, 1.5, 6, 0.02),
            &(Mat4::from_translation(Vec3::new(0.45, 3.6, 0.15)) * Mat4::from_rotation_z(-0.55)),
        );
        trunk_mesh.merge_xf(
            &prims::cylinder(0.10, 1.4, 6, 0.02),
            &(Mat4::from_translation(Vec3::new(-0.40, 3.8, -0.20)) * Mat4::from_rotation_z(0.50)),
        );
        let canopy_id = renderer.upload_mesh(&canopy_mesh);
        let trunk_id = renderer.upload_mesh(&trunk_mesh);
        let road_polylines: Vec<(Vec<Vec2>, f32)> = settlement
            .road_strips
            .iter()
            .map(|r| {
                (
                    r.centerline.iter().map(|p| Vec2::new(p[0], p[2])).collect(),
                    r.half_width,
                )
            })
            .collect();
        let plaza_c = Vec2::new(settlement.plaza_center[0], settlement.plaza_center[1]);
        let keep_xz2 = Vec2::new(-70.0, 54.0);
        let mut trng = nocturne_core::Rng::new(seed ^ 0x7EE5);
        let mut placed = 0usize;
        let mut attempts = 0usize;
        while placed < 38 && attempts < 1200 {
            attempts += 1;
            let ang = trng.range(0.0, std::f32::consts::TAU);
            let rad = if placed % 3 == 0 {
                trng.range(20.0, 85.0)
            } else {
                trng.range(settlement.radius_m + 2.0, 92.0)
            };
            let p = Vec2::new(ang.cos() * rad, ang.sin() * rad);
            let mut clear = true;
            for (pts, half) in &road_polylines {
                for q in pts {
                    if (*q - p).length() < *half + 2.6 {
                        clear = false;
                        break;
                    }
                }
                if !clear {
                    break;
                }
            }
            if !clear {
                continue;
            }
            if (p - plaza_c).length() < settlement.plaza_radius_m + 3.5 {
                continue;
            }
            if (p - keep_xz2).length() < 16.0 {
                continue;
            }
            if settlement
                .buildings
                .iter()
                .any(|b| point_in_building(p, b, 3.2))
            {
                continue;
            }
            let wx = p.x;
            let wz = p.y;
            let gy = hill_height(wx, wz);
            if (gy - hill_height(settlement.center[0], settlement.center[1])).abs() > 11.0 {
                continue;
            }
            let s = trng.range(0.72, 1.38);
            let yaw = trng.range(0.0, std::f32::consts::TAU);
            let xf = Mat4::from_scale_rotation_translation(
                Vec3::splat(s),
                Quat::from_rotation_y(yaw),
                Vec3::new(wx, gy - 0.18, wz),
            );
            let tint = trng.range(0.82, 1.08);
            let mut trunk_inst = MeshInstance::new(trunk_id, timber_tree_mat, xf);
            trunk_inst.tint = [tint * 0.9, tint * 0.85, tint * 0.78, 1.0];
            let mut canopy_inst = MeshInstance::new(canopy_id, mats.foliage, xf);
            canopy_inst.tint = [tint, tint, tint * 0.94, 1.0];
            static_instances.push(trunk_inst);
            static_instances.push(canopy_inst);
            placed += 1;
        }
        // Low bushes near building edges / meadow.
        for _ in 0..26 {
            let ang = trng.range(0.0, std::f32::consts::TAU);
            let rad = trng.range(14.0, 45.0);
            let p = Vec2::new(ang.cos() * rad, ang.sin() * rad);
            if (p - plaza_c).length() < settlement.plaza_radius_m + 1.5 {
                continue;
            }
            if road_polylines
                .iter()
                .any(|(pts, half)| pts.iter().any(|q| (*q - p).length() < *half + 1.0))
            {
                continue;
            }
            if settlement
                .buildings
                .iter()
                .any(|b| point_in_building(p, b, 0.8))
            {
                continue;
            }
            let gy = hill_height(p.x, p.y);
            let s = trng.range(0.16, 0.32);
            let xf = Mat4::from_scale_rotation_translation(
                Vec3::new(s * 1.2, s, s * 1.2),
                Quat::from_rotation_y(trng.range(0.0, std::f32::consts::TAU)),
                Vec3::new(p.x, gy - 0.05, p.y),
            );
            let mut bush = MeshInstance::new(canopy_id, mats.foliage, xf);
            bush.tint = [0.9, 1.0, 0.85, 1.0];
            static_instances.push(bush);
        }
    }
    let settlement_lights = make_lights(&settlement.light_anchors, 1.55);

    // ---- WFC ruined keep scene at a far corner of the meadow ----
    let keep_xz = Vec2::new(-70.0, 54.0);
    let keep_y = hill_height(keep_xz.x, keep_xz.y) + 0.05;
    let keep_origin = Vec3::new(keep_xz.x, keep_y, keep_xz.y);
    let keep_xf = Mat4::from_translation(keep_origin);
    let keep = build_wfc_ruined_keep(0x5E77_C0DE);
    let mut keep_instances = vec![MeshInstance::new(terrain_id, mats.terrain, Mat4::IDENTITY)];
    for (role, mesh) in &keep.meshes {
        let Some(&material) = mats.by_role.get(role) else {
            continue;
        };
        let id = renderer.upload_mesh(mesh);
        keep_instances.push(MeshInstance::new(id, material, keep_xf));
    }
    // Deep foundation plinth so the WFC keep never floats on the sloped meadow.
    let half_x = keep.footprint_m[0] * 0.5 + 0.25;
    let half_z = keep.footprint_m[1] * 0.5 + 0.25;
    let plinth_mesh = prims::box_(Vec3::new(half_x, 1.10, half_z));
    let plinth_id = renderer.upload_mesh(&plinth_mesh);
    keep_instances.push(MeshInstance::new(
        plinth_id,
        stone_mat,
        Mat4::from_translation(keep_origin + Vec3::new(0.0, -1.02, 0.0)),
    ));
    // Lantern posts around the ruined keep, with warm braziers.
    let (lp_mesh, lg_mesh, lp_off) = arch::build_lantern_post(3.5);
    let lp_id = renderer.upload_mesh(&lp_mesh);
    let lg_id = renderer.upload_mesh(&lg_mesh);
    let iron_mat = *mats.by_role.get(&MaterialRole::Iron).unwrap();
    let lantern_mat = *mats.by_role.get(&MaterialRole::LanternGlass).unwrap();
    let mut keep_lights = Vec::new();
    let posts = [
        Vec2::new(7.2, 8.4),
        Vec2::new(-7.8, 7.2),
        Vec2::new(0.0, 9.2),
        Vec2::new(8.0, -2.5),
    ];
    for (k, p) in posts.iter().enumerate() {
        let wx = keep_origin.x + p.x;
        let wz = keep_origin.z + p.y;
        let wy = hill_height(wx, wz) - 0.04;
        let yaw = if k == 2 { 0.0 } else { (keep_origin.x - wx).atan2(keep_origin.z - wz) };
        let xf = Mat4::from_translation(Vec3::new(wx, wy, wz)) * Mat4::from_rotation_y(yaw);
        keep_instances.push(MeshInstance::new(lp_id, iron_mat, xf));
        let mut glass_inst = MeshInstance::new(lg_id, lantern_mat, xf);
        glass_inst.flags = InstanceFlags::NONE;
        keep_instances.push(glass_inst);
        let glow_pos = xf.transform_point3(lp_off);
        keep_lights.push(Light::point(glow_pos, [1.0, 0.66, 0.32], 16.0, 16.0));
    }
    // Two stone-and-iron braziers with glowing embers inside the ruined courtyard.
    let pedestal = prims::cylinder(0.30, 0.78, 12, 0.02);
    let bowl = prims::frustum(0.20, 0.40, 0.20, 14, 0.02);
    let ember_ball = prims::icosphere(0.24, 1);
    let pedestal_id = renderer.upload_mesh(&pedestal);
    let bowl_id = renderer.upload_mesh(&bowl);
    let ember_id = renderer.upload_mesh(&ember_ball);
    for (p, col, inten) in [
        (Vec2::new(-1.6, 0.6), [1.0, 0.46, 0.16], 22.0f32),
        (Vec2::new(1.9, -1.1), [1.0, 0.52, 0.20], 19.0),
    ] {
        let floor = keep_origin.y + 0.30;
        let base = Vec3::new(keep_origin.x + p.x, floor, keep_origin.z + p.y);
        keep_instances.push(MeshInstance::new(
            pedestal_id,
            stone_mat,
            Mat4::from_translation(base + Vec3::Y * 0.39),
        ));
        keep_instances.push(MeshInstance::new(
            bowl_id,
            iron_mat,
            Mat4::from_translation(base + Vec3::Y * 0.86),
        ));
        let glow_pos = base + Vec3::Y * 1.02;
        let mut inst = MeshInstance::new(ember_id, mats.ember, Mat4::from_translation(glow_pos));
        inst.flags = InstanceFlags::NONE;
        keep_instances.push(inst);
        keep_lights.push(Light::point(glow_pos + Vec3::Y * 0.30, col, inten, 13.0));
    }
    // A few decaying timber beams leaning across the keep courtyard for silhouette.
    let beam = prims::box_(Vec3::new(1.8, 0.08, 0.09));
    let beam_id = renderer.upload_mesh(&beam);
    let timber_mat = *mats.by_role.get(&MaterialRole::Timber).unwrap();
    for (i, (x, z, yaw, pitch)) in [
        (-2.5f32, 3.0f32, 0.4f32, 0.22f32),
        (1.8, 2.2, 1.2, 0.30),
        (3.1, -1.4, 2.1, 0.18),
    ]
    .iter()
    .enumerate()
    {
        let y = keep_origin.y + 0.30 + i as f32 * 0.05;
        let xf = Mat4::from_translation(Vec3::new(keep_origin.x + x, y + 0.1, keep_origin.z + z))
            * Mat4::from_rotation_y(*yaw)
            * Mat4::from_rotation_z(*pitch);
        keep_instances.push(MeshInstance::new(beam_id, timber_mat, xf));
    }

    Ok(Scene {
        gpu,
        renderer,
        mats,
        static_instances,
        keep_instances,
        settlement_lights,
        keep_lights,
        featured,
        featured_body: fgeo,
        settlement,
        seed,
    })
}

fn save_png(path: &str, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    if rgba.len() < (width * height * 4) as usize {
        return Err(format!("pixel buffer too short for {width}x{height}: {}", rgba.len()));
    }
    let file = File::create(path).map_err(|e| format!("create {path}: {e}"))?;
    let mut enc = png::Encoder::new(BufWriter::new(file), width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .map_err(|e| e.to_string())?
        .write_image_data(&rgba[..(width * height * 4) as usize])
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn render_one(
    renderer: &mut Renderer,
    instances: &[MeshInstance],
    lights: &[Light],
    camera: Camera,
    env: Environment,
    time: f32,
    warmup: usize,
) -> Vec<u8> {
    let ui = UiDrawList::default();
    let mut px = Vec::new();
    for _ in 0..warmup.max(1) {
        let mut frame = RenderFrame::new(camera, env);
        frame.time = time;
        frame.dt = 1.0 / 30.0;
        frame.instances = instances;
        frame.lights = lights;
        frame.ui = &ui;
        px = renderer.render_to_rgba8(&frame);
    }
    px
}

fn point_in_building(p: Vec2, b: &nocturne_procgen::settlement::PlacedBuilding, pad: f32) -> bool {
    let (s, c) = b.yaw.sin_cos();
    let ax = Vec2::new(c, -s);
    let az = Vec2::new(s, c);
    let d = p - Vec2::new(b.center[0], b.center[1]);
    let lx = d.dot(ax).abs();
    let lz = d.dot(az);
    let hx = b.footprint_m[0] * 0.5 + pad;
    let hz = b.footprint_m[1] * 0.5 + pad;
    lx < hx && lz < hz + 1.2 && lz > -hz - pad
}

fn main() {
    if let Err(e) = run() {
        eprintln!("[showcase] error: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    fs::create_dir_all(OUT_DIR).map_err(|e| format!("create out dir: {e}"))?;
    let mut sc = setup_scene()?;
    let seed = sc.seed;
    let featured = sc.featured;

    // ---- Featured door + interior metadata ----
    let fb = &sc.settlement.buildings[featured];
    let fgeo = &sc.featured_body;
    let fxf = fgeo.xf;
    let fbm = build_building(&fgeo.building);
    eprintln!(
        "[showcase] featured building #{featured}: {:?} center ({:.1},{:.1}) yaw {:.2} front ({:.2},{:.2}) {}x{}m, {} colliders, {} light anchors",
        fb.archetype,
        fb.center[0],
        fb.center[1],
        fb.yaw,
        fb.yaw.sin(),
        fb.yaw.cos(),
        fb.footprint_m[0],
        fb.footprint_m[1],
        fbm.collider_boxes_local.len(),
        fbm.light_anchors_local.len()
    );
    let door_world_center = {
        let d = &sc.settlement.doors[featured];
        let leaf = d.leaf_size;
        d.hinge_pos_local
            + Quat::from_rotation_y(d.closed_yaw) * Vec3::new(leaf.x * 0.5, 0.0, 0.0)
    };
    let main_pts: Vec<Vec3> = sc
        .settlement
        .road_strips
        .iter()
        .find(|r| r.is_main)
        .unwrap()
        .centerline
        .iter()
        .map(|p| Vec3::from_array(*p))
        .collect();
    let street_env_preview = Environment::at_time(17.55);
    let sun_h = Vec3::new(
        street_env_preview.sun_dir.x,
        0.0,
        street_env_preview.sun_dir.z,
    )
    .normalize_or_zero();
    let street_cam = {
        let door_ground = Vec3::new(
            door_world_center.x,
            fb.base_y + FLOOR_Y,
            door_world_center.z,
        );
        let door_xz = Vec2::new(door_world_center.x, door_world_center.z);
        let front_dir = Vec3::new(fb.yaw.sin(), 0.0, fb.yaw.cos());
        let front_2d = Vec2::new(front_dir.x, front_dir.z);
        let well_xz = Vec2::new(sc.settlement.well_pos.x, sc.settlement.well_pos.z);
        // Candidate camera XZ positions: all paved road strip samples plus a ring on the cobbled plaza.
        let mut candidates: Vec<Vec2> = Vec::new();
        for strip in &sc.settlement.road_strips {
            for p in &strip.centerline {
                candidates.push(Vec2::new(p[0], p[2]));
            }
        }
        let pc = Vec2::new(sc.settlement.plaza_center[0], sc.settlement.plaza_center[1]);
        for k in 0..48 {
            let a = k as f32 / 48.0 * std::f32::consts::TAU;
            candidates.push(pc + Vec2::new(a.cos(), a.sin()) * (sc.settlement.plaza_radius_m * 0.82));
        }
        let mut best_cam: Option<(f32, Camera)> = None;
        for &cxz in &candidates {
            let to_door2 = door_xz - cxz;
            let dist2 = to_door2.length();
            if !(7.0..=19.0).contains(&dist2) {
                continue;
            }
            // Camera must stand in front of the door (opposite the outward front normal).
            let frontal = (-to_door2).dot(front_2d) / dist2;
            if frontal < 0.42 {
                continue;
            }
            if sc
                .settlement
                .buildings
                .iter()
                .enumerate()
                .any(|(bi, b)| bi != featured && point_in_building(cxz, b, 1.2))
            {
                continue;
            }
            let eye = Vec3::new(cxz.x, hill_height(cxz.x, cxz.y) + 1.64, cxz.y);
            let target = door_ground + Vec3::new(0.0, 1.75, 0.0) + front_dir * 0.20;
            let to_door = target - eye;
            let mut blocked = false;
            for k in 1..18 {
                let sp = eye.lerp(target, k as f32 / 18.0);
                let sxz = Vec2::new(sp.x, sp.z);
                if (sxz - well_xz).length() < 2.0 {
                    blocked = true;
                    break;
                }
                for (bi, b) in sc.settlement.buildings.iter().enumerate() {
                    if bi == featured {
                        continue;
                    }
                    if point_in_building(sxz, b, 0.25) {
                        blocked = true;
                        break;
                    }
                }
                if blocked {
                    break;
                }
            }
            if blocked {
                continue;
            }
            let view_dir = to_door.normalize_or_zero();
            let facing_sun = view_dir.x * sun_h.x + view_dir.z * sun_h.z;
            // Slight 3/4 offset: aim a touch to the left of the door so the lane/facade extends past it.
            let side = Vec3::new(front_dir.z, 0.0, -front_dir.x);
            let aim = target + side * 1.35;
            let score = facing_sun * 1.5 + (1.0 - frontal) * 2.2 + (dist2 - 11.0).abs() * 0.22;
            let cam = Camera::look_at(eye, aim, 66f32.to_radians());
            let better = match &best_cam {
                None => true,
                Some((s, _)) => score < *s,
            };
            if better {
                best_cam = Some((score, cam));
            }
        }
        if let Some((_, cam)) = &best_cam {
            eprintln!(
                "[showcase] street camera eye ({:.1},{:.1},{:.1}) dist to door {:.1}",
                cam.pos.x,
                cam.pos.y,
                cam.pos.z,
                (door_ground - cam.pos).length()
            );
        }
        best_cam
            .map(|(_, c)| c)
            .unwrap_or_else(|| {
                let eye = door_ground + front_dir * 11.0 + Vec3::Y * 1.5;
                Camera::look_at(eye, door_ground + Vec3::Y * 1.6, 66f32.to_radians())
            })
    };

    eprintln!(
        "[showcase] door world ({:.1},{:.1},{:.1}); camera pos ({:.1},{:.1},{:.1}) front-dot {}",
        door_world_center.x,
        door_world_center.y,
        door_world_center.z,
        street_cam.pos.x,
        street_cam.pos.y,
        street_cam.pos.z,
        ((street_cam.pos.x - door_world_center.x) * fb.yaw.sin()
            + (street_cam.pos.z - door_world_center.z) * fb.yaw.cos())
    );
    // ---- Interior camera (inside the featured multi-story building) ----
    let interior_cam = find_interior_camera(fxf, fgeo, &fbm);

    // ---- Aerial camera ----
    let aerial_cam = {
        let plaza = Vec3::new(
            sc.settlement.plaza_center[0],
            hill_height(sc.settlement.plaza_center[0], sc.settlement.plaza_center[1]),
            sc.settlement.plaza_center[1],
        );
        let main_dir = {
            let a = main_pts[0];
            let b = *main_pts.last().unwrap();
            Vec3::new(b.x - a.x, 0.0, b.z - a.z).normalize_or_zero()
        };
        let side = Vec3::new(main_dir.z, 0.0, -main_dir.x);
        let centroid = if sc.settlement.buildings.is_empty() {
            plaza
        } else {
            let mut c = Vec3::ZERO;
            for b in &sc.settlement.buildings {
                c += Vec3::new(b.center[0], 0.0, b.center[1]);
            }
            c / sc.settlement.buildings.len() as f32
        };
        let target = Vec3::new(
            centroid.x,
            hill_height(centroid.x, centroid.z) + 2.2,
            centroid.z,
        );
        let eye_xz = Vec2::new(target.x, target.z) - Vec2::new(main_dir.x, main_dir.z) * 60.0
            + Vec2::new(side.x, side.z) * 68.0;
        let eye = Vec3::new(
            eye_xz.x,
            hill_height(eye_xz.x, eye_xz.y) + 49.0,
            eye_xz.y,
        );
        Camera::look_at(eye, target, 45f32.to_radians())
    };

    let _ = seed;

    // ---- Build a door simulation for the keyframes and swing the featured door open ----
    let mut kf_sys = DoorSystem::new(&sc.settlement, &mut sc.renderer, &sc.mats, featured);
    kf_sys.push_featured(58.0);
    for _ in 0..200 {
        kf_sys.step(1.0 / 60.0);
    }
    let kf_body = kf_sys.world.body(kf_sys.doors[featured].body).unwrap();
    let kf_closed = Quat::from_rotation_y(sc.settlement.doors[featured].closed_yaw);
    let kf_axis = kf_closed.conjugate() * (kf_body.rot * Vec3::X);
    let kf_angle = (-kf_axis.z).atan2(kf_axis.x);
    eprintln!("[showcase] keyframe Rapier featured door open angle: {kf_angle:.2} rad");
    let mut featured_extra_lights: Vec<Light> = Vec::new();
    for a in &fbm.light_anchors_local {
        let wp = fxf.transform_point3(a.position);
        let boost = if a.intensity >= 14.0 { 2.2 } else { 1.35 };
        featured_extra_lights.push(Light::point(wp, a.color, a.intensity * boost, a.radius));
    }
    let mut kf_lights = sc.settlement_lights.clone();
    kf_lights.extend(featured_extra_lights.iter().copied());
    let mut door_instances = kf_sys.instances();
    let mut all_instances = sc.static_instances.clone();
    all_instances.append(&mut door_instances);

    // ---- Keyframe 1: settlement_aerial.png (golden hour) ----
    let mut golden = Environment::at_time(17.25);
    golden.fog_density = 0.00035;
    golden.cloud_coverage = 0.36;
    golden.exposure_bias = -0.12;
    let px = render_one(
        &mut sc.renderer,
        &all_instances,
        &kf_lights,
        aerial_cam,
        golden,
        1.0,
        3,
    );
    save_png(&format!("{OUT_DIR}/settlement_aerial.png"), 1280, 800, &px)?;
    eprintln!("[showcase] wrote {OUT_DIR}/settlement_aerial.png");

    // ---- Keyframe 2: street_courtyard.png (golden hour) ----
    let mut golden_street = Environment::at_time(17.55);
    golden_street.fog_density = 0.0006;
    golden_street.cloud_coverage = 0.32;
    golden_street.exposure_bias = -0.08;
    let px = render_one(
        &mut sc.renderer,
        &all_instances,
        &kf_lights,
        street_cam,
        golden_street,
        2.0,
        3,
    );
    save_png(&format!("{OUT_DIR}/street_courtyard.png"), 1280, 800, &px)?;
    eprintln!("[showcase] wrote {OUT_DIR}/street_courtyard.png");

    // ---- Keyframe 3: enterable_interior.png (warm hearth-lit interior) ----
    let mut golden_interior = Environment::at_time(17.52);
    golden_interior.fog_density = 0.0005;
    golden_interior.exposure_bias = 0.20;
    let px = render_one(
        &mut sc.renderer,
        &all_instances,
        &kf_lights,
        interior_cam,
        golden_interior,
        3.0,
        3,
    );
    save_png(&format!("{OUT_DIR}/enterable_interior.png"), 1280, 800, &px)?;
    eprintln!("[showcase] wrote {OUT_DIR}/enterable_interior.png");

    // ---- Keyframe 4: wfc_ruined_keep.png (dusk) ----
    let keep_xz = Vec2::new(-70.0, 54.0);
    let keep_y = hill_height(keep_xz.x, keep_xz.y) + 0.05;
    let keep_origin = Vec3::new(keep_xz.x, keep_y, keep_xz.y);
    let keep_cam = {
        let eye = Vec3::new(
            keep_origin.x + 10.8,
            keep_origin.y + 12.6,
            keep_origin.z + 13.4,
        );
        Camera::look_at(eye, keep_origin + Vec3::new(0.0, 1.0, 0.0), 48f32.to_radians())
    };
    let mut dusk = Environment::at_time(19.02);
    dusk.fog_density = 0.0008;
    dusk.cloud_coverage = 0.40;
    dusk.exposure_bias = -0.20;
    let px = render_one(
        &mut sc.renderer,
        &sc.keep_instances,
        &sc.keep_lights,
        keep_cam,
        dusk,
        4.0,
        3,
    );
    save_png(&format!("{OUT_DIR}/wfc_ruined_keep.png"), 1280, 800, &px)?;
    eprintln!("[showcase] wrote {OUT_DIR}/wfc_ruined_keep.png");

    if std::env::var_os("SHOWCASE_KEYFRAMES_ONLY").is_some() {
        let wgpu_errors = sc.gpu.errors();
        eprintln!("[showcase] wgpu validation errors: {wgpu_errors}");
        if wgpu_errors != 0 {
            return Err(format!("{wgpu_errors} wgpu validation errors"));
        }
        return Ok(());
    }

    // ---- Video: 150 frames @ 30 fps, 960x600, camera glides down the street, through the
    // Rapier-hinged door as it swings open, into the warm hearth-lit interior. ----
    let mut vs = RenderSettings::preset(QualityPreset::High);
    vs.render_scale = 1.0;
    vs.taa = false;
    vs.auto_exposure = false;
    vs.sharpen = 0.16;
    vs.parallax_quality = 1;
    vs.max_lights = 64;
    sc.renderer.set_settings(vs);
    sc.renderer.resize(960, 600);
    sc.renderer.reset_history();

    let mp4_path = format!("{OUT_DIR}/settlement_demo.mp4");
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
    let mut vid_sys = DoorSystem::new(&sc.settlement, &mut sc.renderer, &sc.mats, featured);

    // Camera path in building-local coordinates: starts on the cobblestone street, glides to
    // the doorway, passes through the halved-open corridor and ends looking up the staircase.
    let floor = fgeo.floor_y_local;
    let wt = fgeo.building.wall_thickness_m;
    let stair_target = Vec3::new(
        fgeo.stair_x0 + 0.45,
        floor + 1.50,
        fgeo.stair_z_end + 0.85,
    );
    let start_local = {
        let p = fxf.inverse().transform_point3(street_cam.pos);
        Vec3::new(p.x, 0.0, p.z)
    };
    let door_front_local = Vec3::new(0.0, 0.0, fgeo.hz + 3.4);
    let approach_local = Vec3::new(
        start_local.x * 0.35,
        0.0,
        (start_local.z * 0.25 + door_front_local.z * 0.75).max(fgeo.hz + 2.4),
    );
    let path: [(Vec3, Vec3); 5] = [
        (
            start_local,
            Vec3::new(0.0, floor + 1.52, fgeo.hz + 0.3),
        ),
        (
            approach_local,
            Vec3::new(0.0, floor + 1.48, fgeo.hz - 0.4),
        ),
        (
            Vec3::new(-0.05, 0.0, fgeo.hz - wt - 0.55),
            Vec3::new(0.42, floor + 1.36, fgeo.iz0 * 0.2),
        ),
        (
            Vec3::new(-0.14, 0.0, fgeo.iz1 - 1.35),
            Vec3::new(fgeo.stair_x0 * 0.4 + 0.4, floor + 1.36, fgeo.stair_z_end + 0.8),
        ),
        (
            Vec3::new(-0.18, 0.0, fgeo.iz1 - 1.80),
            stair_target,
        ),
    ];
    let sample_path = |t: f32| -> (Vec3, Vec3) {
        let seg_f = t * (path.len() - 1) as f32;
        let idx = (seg_f.floor() as usize).min(path.len() - 2);
        let u = smoothstep(0.0, 1.0, seg_f - idx as f32);
        // Catmull-Rom-like blend using neighboring control points.
        let p0 = path[idx.saturating_sub(1)].0;
        let p1 = path[idx].0;
        let p2 = path[idx + 1].0;
        let p3 = path[(idx + 2).min(path.len() - 1)].0;
        let eye = if idx == 0 {
            p1.lerp(p2, u)
        } else if idx + 1 == path.len() - 1 {
            p1.lerp(p2, u)
        } else {
            0.5 * ((2.0 * p1)
                + (-p0 + p2) * u
                + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * u * u
                + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * u * u * u)
        };
        let tgt = path[idx].1.lerp(path[idx + 1].1, u);
        (eye, tgt)
    };
    let mut cam_points: Vec<(Vec3, Vec3)> = Vec::new();
    let frames = 150usize;
    let mut door_angle_log = 0.0f32;
    for frame in 0..frames {
        let t = frame as f32 / (frames - 1) as f32;
        let (eye_local, tgt_local) = sample_path(t);
        // Blend camera height between outdoor terrain-following and indoor floor height.
        let world_xz = fxf.transform_point3(Vec3::new(eye_local.x, 0.0, eye_local.z));
        let inside = smoothstep(0.30, 0.50, t);
        let outside_y = hill_height(world_xz.x, world_xz.z) + 1.68;
        let inside_y = fxf.transform_point3(Vec3::new(eye_local.x, floor + 1.60, eye_local.z)).y;
        let eye_y = outside_y + (inside_y - outside_y) * inside;
        let eye = Vec3::new(world_xz.x, eye_y, world_xz.z);
        let target = fxf.transform_point3(tgt_local);
        let cam = Camera::look_at(eye, target, 64f32.to_radians());

        // Push the featured door a few frames in, then simulate two 60 Hz substeps per frame.
        if frame == 4 {
            vid_sys.push_featured(58.0);
        }
        vid_sys.step(1.0 / 60.0);
        vid_sys.step(1.0 / 60.0);

        let mut instances = sc.static_instances.clone();
        instances.extend(vid_sys.instances());
        let mut env = Environment::at_time(17.36 + 0.24 * t);
        env.fog_density = 0.0006;
        env.cloud_coverage = 0.34;
        env.exposure_bias = -0.22 + 0.12 * t;
        let ui = UiDrawList::default();
        let mut rframe = RenderFrame::new(cam, env);
        rframe.time = frame as f32 / 30.0;
        rframe.dt = 1.0 / 30.0;
        rframe.instances = &instances;
        rframe.lights = &kf_lights;
        rframe.ui = &ui;
        let px = sc.renderer.render_to_rgba8(&rframe);
        stdin
            .write_all(&px[..(960 * 600 * 4) as usize])
            .map_err(|e| format!("write ffmpeg frame {frame}: {e}"))?;
        cam_points.push((eye, target));
        if frame == frames - 1 {
            let body = vid_sys.world.body(vid_sys.doors[featured].body).unwrap();
            let closed = Quat::from_rotation_y(sc.settlement.doors[featured].closed_yaw);
            let local_axis = closed.conjugate() * (body.rot * Vec3::X);
            door_angle_log = (-local_axis.z).atan2(local_axis.x);
        }
    }
    let _ = cam_points;
    drop(stdin);
    let output = ffmpeg.wait_with_output().map_err(|e| format!("wait ffmpeg: {e}"))?;
    if !output.status.success() {
        return Err(format!("ffmpeg failed: {}", String::from_utf8_lossy(&output.stderr)));
    }
    eprintln!(
        "[showcase] wrote {mp4_path} (150 frames, 960x600, 30 fps, 5.0 s, featured door open angle {:.2} rad)",
        door_angle_log
    );

    let wgpu_errors = sc.gpu.errors();
    eprintln!("[showcase] wgpu validation errors: {wgpu_errors}");
    if wgpu_errors != 0 {
        return Err(format!("{wgpu_errors} wgpu validation errors"));
    }
    eprintln!("[showcase] done. seed {seed:#x}, featured building {:?}", fb.archetype);
    Ok(())
}
