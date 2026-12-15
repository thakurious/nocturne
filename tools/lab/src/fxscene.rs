//! A small, purpose-built scene for `--fx` (docs/WAVE3.md "VERIFY BY LOOKING"): a concrete floor, a metal box, a
//! wood crate and a sand patch, so every impact/decal surface kind in `kestrel_present::fx` has somewhere real to
//! land. Not the generated level (that belongs to the shell / procgen); just enough geometry to judge particles,
//! decals and lighting at day and night. Surface points below are the NEAR face centres (the side that actually
//! faces each scenario's camera) plus their outward normal, computed by hand from the box centre/half-extents
//! once here so scenario scripts in `modes/fx.rs` never have to re-derive them (a first pass placed impacts at
//! box CENTRES, which is inside the solid mesh — the particles pass's depth test correctly discarded them as
//! occluded by the nearer face, so nothing showed up; this is the fix).

use crate::testscene::{meshes, textures};
use glam::{Mat4, Vec3};
use nocturne_render::*;

/// Metal box: centre (0, 0.6, -3), half-extents (0.6, 0.6, 0.6).
pub const METAL_CENTER: Vec3 = Vec3::new(0.0, 0.6, -3.0);
pub const METAL_HALF: Vec3 = Vec3::new(0.6, 0.6, 0.6);
/// Its +Z face (the one every camera below looks at).
pub const METAL_FACE: Vec3 = Vec3::new(0.0, 0.6, -2.4);
pub const METAL_NORMAL: Vec3 = Vec3::new(0.0, 0.0, 1.0);

/// Wood crate: centre (-1.6, 0.3, -2.1), half 0.3.
pub const WOOD_CENTER: Vec3 = Vec3::new(-1.6, 0.3, -2.1);
pub const WOOD_FACE: Vec3 = Vec3::new(-1.6, 0.3, -1.8);
pub const WOOD_NORMAL: Vec3 = Vec3::new(0.0, 0.0, 1.0);

/// Sand patch centre (10, 0, 0), 8x8 m (half 4): x in [6,14], z in [-4,4].
pub const SAND_CENTER: Vec3 = Vec3::new(10.0, 0.0, 0.0);

pub struct FxScene {
    instances: Vec<MeshInstance>,
    lights: Vec<Light>,
    pub time_of_day: f32,
}

impl FxScene {
    pub fn new(r: &mut Renderer) -> Self {
        let concrete = textures::make_set(512, textures::Pattern::Noise { scale: 10 }, [0.42, 0.41, 0.39], [0.58, 0.57, 0.55], 0.82, 0.0, 4.0, 1);
        let metal = textures::make_set(512, textures::Pattern::Brushed, [0.55, 0.56, 0.58], [0.78, 0.79, 0.82], 0.3, 1.0, 1.5, 2);
        let wood = textures::make_set(512, textures::Pattern::Noise { scale: 14 }, [0.33, 0.22, 0.13], [0.5, 0.36, 0.22], 0.7, 0.0, 3.0, 3);
        let sand = textures::make_set(512, textures::Pattern::Noise { scale: 8 }, [0.52, 0.4, 0.26], [0.66, 0.52, 0.34], 0.92, 0.0, 3.0, 4);

        let std_mat = |r: &mut Renderer, s: &textures::PbrSet, uv_scale: f32, tri: bool, f: &dyn Fn(&mut MaterialDesc)| {
            let mut d = MaterialDesc::standard(&s.albedo, &s.normal, &s.orm);
            d.uv_scale = uv_scale;
            d.triplanar = tri;
            d.detail_strength = 0.5;
            d.detail_scale = if tri { 1.5 } else { 10.0 };
            f(&mut d);
            r.create_material(&d)
        };
        let m_concrete = std_mat(r, &concrete, 1.0, false, &|d| d.height_scale = 0.03);
        let m_metal = std_mat(r, &metal, 1.0, false, &|_| {});
        let m_wood = std_mat(r, &wood, 1.0, false, &|_| {});
        let m_sand = std_mat(r, &sand, 0.5, true, &|d| d.height_scale = 0.03);

        let ground = r.upload_mesh(&meshes::plane(40.0, 8, 0.3));
        let sand_tile = r.upload_mesh(&meshes::plane(8.0, 4, 0.3));
        let metal_box = r.upload_mesh(&meshes::cube(METAL_HALF));
        let crate_mesh = r.upload_mesh(&meshes::cube(Vec3::splat(0.3)));

        let white = [1.0f32; 4];
        let shadow = InstanceFlags::CAST_SHADOW;
        let mut inst = Vec::new();
        let add = |inst: &mut Vec<MeshInstance>, mesh, material, m: Mat4, flags: InstanceFlags| {
            let mut i = MeshInstance::new(mesh, material, m);
            i.tint = white;
            i.flags = flags;
            inst.push(i);
        };
        add(&mut inst, ground, m_concrete, Mat4::IDENTITY, InstanceFlags::NONE);
        add(&mut inst, sand_tile, m_sand, Mat4::from_translation(SAND_CENTER + Vec3::Y * 0.01), InstanceFlags::NONE);
        add(&mut inst, metal_box, m_metal, Mat4::from_translation(METAL_CENTER), shadow);
        add(&mut inst, crate_mesh, m_wood, Mat4::from_translation(WOOD_CENTER), shadow);

        Self { instances: inst, lights: Vec::new(), time_of_day: 17.5 }
    }

    pub fn frame<'a>(&'a self, camera: Camera, time: f32, dt: f32, particles: &'a [ParticleSprite], decals: &'a [Decal], extra_lights: &'a [Light], ui: &'a UiDrawList) -> RenderFrame<'a> {
        let mut env = Environment::at_time(self.time_of_day);
        env.wind = glam::Vec2::new(3.0, 1.0);
        RenderFrame { camera, time, dt, env, instances: &self.instances, lights: if extra_lights.is_empty() { &self.lights } else { extra_lights }, particles, decals, lines: &[], ui, water: &[], grass: None, impostors: &[] }
    }

    /// Fixed camera views, one per scenario (metres, radians via `Camera::look_at`). Distances are chosen so the
    /// target box/crate reads as a 3D object with open space around it, not an edge-on wall filling the frame.
    pub fn view(name: &str) -> Camera {
        match name {
            "firefight" => Camera::look_at(Vec3::new(1.7, 1.1, 1.1), METAL_CENTER, 50f32.to_radians()),
            "explosion" => Camera::look_at(Vec3::new(1.2, 1.6, 2.2), Vec3::new(-1.0, 0.2, -1.0), 55f32.to_radians()),
            "sparks" => Camera::look_at(Vec3::new(1.3, 0.9, 0.4), METAL_FACE, 42f32.to_radians()),
            "sand" => Camera::look_at(SAND_CENTER + Vec3::new(-3.0, 1.6, 3.0), SAND_CENTER, 55f32.to_radians()),
            _ => Camera::look_at(Vec3::new(0.0, 1.6, 4.0), Vec3::new(0.0, 1.0, -4.0), 60f32.to_radians()),
        }
    }
}
