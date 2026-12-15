//! The foundation test scene, generated entirely in code. The gameplay team replaces this module with the real
//! level; the renderer-facing surface (`TestScene::new`, `tick`, `frame`) is what the app/modes use.
//!
//! Contents: 200 m ground, a 6x6 sphere grid sweeping roughness (x) x metallic (z), box stacks, tall pillars,
//! a displaced terrain mound with a three-layer Terrain material, ~24 coloured point/spot lights, an orbiting
//! sphere (exercises velocity), a viewmodel-flag box in front of the camera, a UNLIT emissive cube, a patch of
//! WIND-flagged blades, and 5,000 small instanced cubes (exercises culling and batching).

pub(crate) mod meshes;
pub(crate) mod textures;

use glam::{Mat4, Quat, Vec3};
use nocturne_core::{Rng, SIM_DT};
use nocturne_render::*;
use textures::{make_set, Pattern};

const ORBIT_CENTER: Vec3 = Vec3::new(-8.0, 1.0, 4.0);
const ORBIT_RADIUS: f32 = 3.0;
const ORBIT_OMEGA: f32 = 1.2;

pub struct TestScene {
    instances: Vec<MeshInstance>,
    lights: Vec<Light>,
    ui: UiDrawList,
    orbit_index: usize,
    viewmodel_index: usize,
    orbit_angle: f32,
    orbit_angle_prev: f32,
    last_camera: Option<Camera>,
    pub time_of_day: f32,
    pub tick_count: u64,
}

fn mat(t: Vec3, r: Quat, s: Vec3) -> Mat4 {
    Mat4::from_scale_rotation_translation(s, r, t)
}

impl TestScene {
    pub fn new(r: &mut Renderer) -> Self {
        let mut rng = Rng::new(0xC0FFEE);
        // ---- textures + materials (the first material fixes the shared array size: 256)
        let sand = make_set(256, Pattern::Noise { scale: 8 }, [0.52, 0.40, 0.26], [0.66, 0.52, 0.34], 0.92, 0.0, 3.0, 1);
        let brick = make_set(256, Pattern::Bricks { cols: 4, rows: 8 }, [0.45, 0.20, 0.14], [0.62, 0.30, 0.2], 0.85, 0.0, 6.0, 2);
        let metal = make_set(256, Pattern::Brushed, [0.75, 0.76, 0.78], [0.9, 0.9, 0.92], 0.35, 1.0, 1.5, 3);
        let checker = make_set(256, Pattern::Checker { cells: 8 }, [0.08, 0.08, 0.09], [0.85, 0.85, 0.82], 0.45, 0.0, 3.0, 4);
        let rock = make_set(256, Pattern::Noise { scale: 6 }, [0.30, 0.28, 0.27], [0.55, 0.52, 0.50], 0.8, 0.0, 8.0, 5);
        let grass = make_set(256, Pattern::Noise { scale: 12 }, [0.12, 0.25, 0.06], [0.25, 0.40, 0.10], 0.9, 0.0, 3.0, 6);
        let flat = make_set(64, Pattern::Flat, [1.0; 3], [1.0; 3], 1.0, 1.0, 0.0, 7);

        let std_mat = |r: &mut Renderer, s: &textures::PbrSet, uv_scale: f32, tri: bool, f: &dyn Fn(&mut MaterialDesc)| {
            let mut d = MaterialDesc::standard(&s.albedo, &s.normal, &s.orm);
            d.uv_scale = uv_scale;
            d.triplanar = tri;
            d.detail_strength = 0.6;
            d.detail_scale = if tri { 1.5 } else { 12.0 };
            f(&mut d);
            r.create_material(&d)
        };
        let m_ground = std_mat(r, &sand, 1.0, false, &|d| d.height_scale = 0.03);
        let m_brick = std_mat(r, &brick, 1.0, false, &|d| d.height_scale = 0.04);
        let m_metal = std_mat(r, &metal, 1.0, false, &|_| {});
        let m_checker = std_mat(r, &checker, 1.0, false, &|_| {});
        let m_rock = std_mat(r, &rock, 0.5, true, &|d| d.height_scale = 0.03);
        let t_sand = std_mat(r, &sand, 0.35, true, &|d| d.height_scale = 0.03);
        let t_rock = std_mat(r, &rock, 0.45, true, &|d| d.height_scale = 0.05);
        let t_grass = std_mat(r, &grass, 0.6, true, &|d| d.height_scale = 0.03);
        let m_terrain = {
            let mut d = MaterialDesc::standard(&sand.albedo, &sand.normal, &sand.orm);
            d.kind = MaterialKind::Terrain { layers: [t_sand, t_rock, t_grass] };
            d.detail_strength = 0.6;
            d.detail_scale = 1.5;
            r.create_material(&d)
        };
        let m_glow = std_mat(r, &flat, 1.0, false, &|d| {
            d.detail_strength = 0.0;
            d.base_color = [0.05, 0.05, 0.05, 1.0];
            d.roughness = 0.5;
            d.metallic = 0.0;
            d.emissive = [4.0, 0.5, 0.2];
        });
        let m_blade = std_mat(r, &grass, 2.0, false, &|d| d.base_color = [0.8, 1.0, 0.7, 1.0]);
        let m_weapon = std_mat(r, &metal, 2.0, false, &|d| d.base_color = [0.35, 0.38, 0.45, 1.0]);
        let mut sphere_mats = Vec::new();
        for row in 0..6 {
            for col in 0..6 {
                let (rough, metal_f) = (0.05 + col as f32 * 0.19, row as f32 / 5.0);
                sphere_mats.push(std_mat(r, &flat, 1.0, false, &|d| {
                    d.detail_strength = 0.0;
                    d.base_color = [0.95, 0.55, 0.25, 1.0];
                    d.roughness = rough;
                    d.metallic = metal_f;
                }));
            }
        }

        // ---- meshes
        let ground = r.upload_mesh(&meshes::plane(200.0, 8, 0.25));
        let cube1 = r.upload_mesh(&meshes::cube(Vec3::splat(0.5)));
        let lods = |radius: f32| [meshes::uv_sphere(radius, 64, 32), meshes::uv_sphere(radius, 32, 16), meshes::uv_sphere(radius, 16, 8), meshes::uv_sphere(radius, 8, 4)];
        let sph = lods(0.5);
        let sphere = r.upload_mesh_lods(&[&sph[0], &sph[1], &sph[2], &sph[3]]);
        let osph = lods(0.35);
        let orbit_sphere = r.upload_mesh_lods(&[&osph[0], &osph[1], &osph[2], &osph[3]]);
        let pillar = r.upload_mesh(&meshes::cube(Vec3::new(0.5, 4.0, 0.5)));
        let tile = r.upload_mesh(&meshes::plane(8.0, 1, 1.0));
        let small_cube = r.upload_mesh(&meshes::cube(Vec3::splat(0.15)));
        let weapon = r.upload_mesh(&meshes::cube(Vec3::new(0.05, 0.07, 0.3)));
        let blade = {
            let mut m = meshes::cube(Vec3::new(0.025, 0.5, 0.025));
            for (c, p) in m.colors.iter_mut().zip(&m.positions) {
                c[3] = (p[1] + 0.5).clamp(0.0, 1.0); // wind weight (and AO): 0 at the root, 1 at the tip
            }
            r.upload_mesh(&m)
        };
        let terrain_size = 30.0;
        let tfn = |x: f32, z: f32| -> f32 {
            let edge = (terrain_size * 0.5 - x.abs().max(z.abs())).max(0.0);
            let fall = (edge / 5.0).clamp(0.0, 1.0);
            let fall = fall * fall * (3.0 - 2.0 * fall);
            let h = 1.6 * (x * 0.35).sin() * (z * 0.28).cos() + 0.8 * (x * 0.9 + z * 0.7).sin() + 0.4 * (x * 2.1).sin() * (z * 1.7).cos();
            (h + 2.8) * 0.75 * fall
        };
        let terrain = r.upload_mesh(&meshes::grid(
            120,
            terrain_size,
            1.0,
            tfn,
            |x, z| {
                let e = 0.25;
                let (dx, dz) = (tfn(x + e, z) - tfn(x - e, z), tfn(x, z + e) - tfn(x, z - e));
                let slope = ((dx * dx + dz * dz).sqrt() / (2.0 * e)).clamp(0.0, 2.0);
                let rockw = ((slope - 0.35) / 0.5).clamp(0.0, 1.0);
                let h = tfn(x, z);
                let grassw = (1.0 - rockw) * ((h - 0.8) / 1.6).clamp(0.0, 1.0);
                let sandw = (1.0 - rockw - grassw).max(0.0);
                [sandw, rockw, grassw, 1.0]
            },
        ));

        // ---- instances
        let mut inst: Vec<MeshInstance> = Vec::new();
        let add = |inst: &mut Vec<MeshInstance>, mesh, material, m: Mat4, tint: [f32; 4], flags: InstanceFlags| {
            let mut i = MeshInstance::new(mesh, material, m);
            i.tint = tint;
            i.flags = flags;
            inst.push(i);
        };
        let white = [1.0; 4];
        let shadow = InstanceFlags::CAST_SHADOW;
        add(&mut inst, ground, m_ground, Mat4::IDENTITY, white, InstanceFlags::NONE);
        add(&mut inst, tile, m_checker, Mat4::from_translation(Vec3::new(-12.0, 0.01, 8.0)), white, InstanceFlags::NONE);
        // sphere grid
        for row in 0..6 {
            for col in 0..6 {
                let p = Vec3::new(-3.25 + col as f32 * 1.3, 0.5, -11.25 + row as f32 * 1.3);
                add(&mut inst, sphere, sphere_mats[row * 6 + col], Mat4::from_translation(p), white, shadow);
            }
        }
        // box stacks
        for (cx, cz, levels) in [(-9.0f32, -4.0f32, 3), (-6.5, -4.0, 2), (8.0, -3.0, 4), (10.0, 3.0, 3)] {
            for lvl in 0..levels {
                for k in 0..(levels - lvl) {
                    let x = cx + (k as f32 - (levels - lvl - 1) as f32 * 0.5) * 1.05;
                    let mat_id = if (lvl + k) % 2 == 0 { m_brick } else { m_metal };
                    let yaw = rng.range(-0.08, 0.08);
                    add(&mut inst, cube1, mat_id, mat(Vec3::new(x, 0.5 + lvl as f32 * 1.0, cz), Quat::from_rotation_y(yaw), Vec3::ONE), white, shadow);
                }
            }
        }
        // pillars
        for p in [Vec3::new(14.0, 4.0, -6.0), Vec3::new(-14.0, 4.0, -12.0), Vec3::new(3.0, 4.0, -18.0), Vec3::new(-4.0, 4.0, 12.0)] {
            add(&mut inst, pillar, m_rock, Mat4::from_translation(p), white, shadow);
        }
        // terrain mound
        add(&mut inst, terrain, m_terrain, Mat4::from_translation(Vec3::new(20.0, 0.0, -16.0)), white, shadow);
        // UNLIT emissive cube + a lit emissive one
        add(&mut inst, cube1, m_glow, Mat4::from_translation(Vec3::new(6.0, 1.0, 2.0)), [1.0, 0.3, 0.6, 1.0], shadow | InstanceFlags::UNLIT);
        add(&mut inst, cube1, m_glow, Mat4::from_translation(Vec3::new(7.5, 0.5, 2.0)), white, shadow);
        // wind blades
        for _ in 0..160 {
            let p = Vec3::new(rng.range(-6.0, -2.0), 0.5, rng.range(8.0, 12.0));
            let s = rng.range(0.7, 1.4);
            add(&mut inst, blade, m_blade, mat(p * Vec3::new(1.0, s, 1.0), Quat::from_rotation_y(rng.range(0.0, 6.28)), Vec3::new(1.0, s, 1.0)), white, InstanceFlags::WIND);
        }
        // cube field (5,000)
        for _ in 0..5000 {
            let p = Vec3::new(rng.range(-70.0, -25.0), 0.15, rng.range(-70.0, -20.0));
            let tint = [rng.range(0.6, 1.2), rng.range(0.6, 1.2), rng.range(0.6, 1.2), 1.0];
            let rot = Quat::from_euler(glam::EulerRot::YXZ, rng.range(0.0, 6.28), rng.range(-0.3, 0.3), 0.0);
            add(&mut inst, small_cube, m_rock, mat(p + Vec3::Y * rng.range(0.0, 0.2), rot, Vec3::splat(rng.range(0.7, 1.6))), tint, shadow);
        }
        // dynamic: orbit sphere, viewmodel
        let orbit_index = inst.len();
        add(&mut inst, orbit_sphere, m_metal, Mat4::IDENTITY, [1.0, 0.85, 0.3, 1.0], shadow);
        let viewmodel_index = inst.len();
        add(&mut inst, weapon, m_weapon, Mat4::IDENTITY, white, InstanceFlags::VIEWMODEL | shadow);

        // ---- lights: ring of 24 around the sphere grid
        let palette = [[1.0, 0.45, 0.2], [0.2, 0.6, 1.0], [0.3, 1.0, 0.4], [1.0, 0.2, 0.7], [1.0, 0.9, 0.3], [0.6, 0.4, 1.0]];
        let mut lights = Vec::new();
        for i in 0..24 {
            let a = i as f32 / 24.0 * std::f32::consts::TAU;
            let ring = if i % 2 == 0 { 7.5 } else { 10.5 };
            let pos = Vec3::new(a.cos() * ring, 2.0 + (i % 3) as f32 * 0.7, -8.0 + a.sin() * ring);
            let c = palette[i % palette.len()];
            if i % 4 == 3 {
                let target = Vec3::new(a.cos() * 3.0, 0.0, -8.0 + a.sin() * 3.0);
                lights.push(Light::spot(pos + Vec3::Y * 2.0, target - (pos + Vec3::Y * 2.0), 0.25, 0.5, c, 45.0, 16.0));
            } else {
                lights.push(Light::point(pos, c, 6.0, 8.0));
            }
        }

        Self {
            instances: inst,
            lights,
            ui: UiDrawList::default(),
            orbit_index,
            viewmodel_index,
            orbit_angle: 0.0,
            orbit_angle_prev: 0.0,
            last_camera: None,
            time_of_day: 16.8,
            tick_count: 0,
        }
    }

    /// One fixed simulation tick (the "sim" is just the orbiting object).
    pub fn tick(&mut self) {
        self.orbit_angle_prev = self.orbit_angle;
        self.orbit_angle += ORBIT_OMEGA * SIM_DT;
        self.tick_count += 1;
    }

    fn orbit_matrix(angle: f32) -> Mat4 {
        Mat4::from_translation(ORBIT_CENTER + Vec3::new(angle.cos() * ORBIT_RADIUS, (angle * 2.0).sin() * 0.4, angle.sin() * ORBIT_RADIUS))
    }

    /// Build the frame description. `alpha` interpolates the last two sim ticks; `dt` is the frame delta used to
    /// derive previous-frame transforms for velocity (deterministic: no wall clock here).
    pub fn frame(&mut self, camera: Camera, alpha: f32, time: f32, dt: f32) -> RenderFrame<'_> {
        let angle = self.orbit_angle_prev + (self.orbit_angle - self.orbit_angle_prev) * alpha;
        let cur = Self::orbit_matrix(angle);
        let prv = Self::orbit_matrix(angle - ORBIT_OMEGA * dt);
        let i = &mut self.instances[self.orbit_index];
        i.transform = cur;
        i.prev_transform = prv;
        // Viewmodel: camera-relative offset, previous = previous camera * same offset.
        let local = Mat4::from_translation(Vec3::new(0.22, -0.2, -0.45)) * Mat4::from_rotation_y(-0.05);
        let cam_mat = |c: &Camera| Mat4::from_rotation_translation(c.rot, c.pos);
        let vm = &mut self.instances[self.viewmodel_index];
        vm.transform = cam_mat(&camera) * local;
        vm.prev_transform = cam_mat(&self.last_camera.unwrap_or(camera)) * local;
        self.last_camera = Some(camera);
        RenderFrame {
            camera,
            time,
            dt,
            env: Environment::at_time(self.time_of_day),
            instances: &self.instances,
            lights: &self.lights,
            particles: &[],
            decals: &[],
            lines: &[],
            ui: &self.ui,
            water: &[],
            grass: None,
            impostors: &[],
        }
    }

    /// Forget camera history (after a camera cut).
    pub fn reset_history(&mut self) {
        self.last_camera = None;
    }

}
