//! Water lab scene (docs/wave4/W1-water.md): an open sea with a sloping sand shore, half-submerged boxes and
//! cylinders and a lamp post, plus a second layout holding a 40 x 25 m pond. Wired into `--scene water` for
//! capture and bench.

use crate::cli::Cli;
use crate::modes::bench::{Recorder, WARMUP_FRAMES};
use crate::testscene::{meshes, textures};
use crate::views::View;
use glam::{Mat4, Quat, Vec2, Vec3};
use nocturne_core::time::FixedStep;
use nocturne_core::{MeshData, TextureData, TextureKind};
use nocturne_render::*;

pub const VIEWS: &[View] = &[
    View { name: "sea_horizon", eye: Vec3::new(1.2, 1.9, 4.0), target: Vec3::new(0.0, 0.8, -35.0), fov_deg: 62.0, about: "eye 1.7 m above the shore looking out to sea" },
    View { name: "sea_low", eye: Vec3::new(-12.0, 0.45, -4.0), target: Vec3::new(-4.0, 0.18, -60.0), fov_deg: 62.0, about: "eye 0.4 m above the water, grazing angle" },
    View { name: "sea_down", eye: Vec3::new(2.0, 6.0, 1.0), target: Vec3::new(2.0, 0.0, -2.464), fov_deg: 60.0, about: "6 m above the shallows looking 60 degrees down" },
    View { name: "sea_shore", eye: Vec3::new(8.0, 1.2, 1.8), target: Vec3::new(-4.0, 0.05, -0.6), fov_deg: 55.0, about: "the waterline along the beach" },
    View { name: "sea_aerial", eye: Vec3::new(0.0, 120.0, 30.0), target: Vec3::new(0.0, 0.0, -141.42), fov_deg: 62.0, about: "120 m up looking 35 degrees down" },
    View { name: "pond_wide", eye: Vec3::new(0.0, 2.2, 17.0), target: Vec3::new(0.0, 0.0, -1.0), fov_deg: 60.0, about: "the whole pond from 1.7 m" },
    View { name: "pond_lamp", eye: Vec3::new(6.0, 1.5, -13.5), target: Vec3::new(6.0, 0.9, -0.5), fov_deg: 60.0, about: "the lamp's reflection on the pond" },
    View { name: "glitter", eye: Vec3::new(0.0, 3.0, 0.0), target: Vec3::new(-0.9, 2.0, -0.3), fov_deg: 58.0, about: "T5 sun glitter: 3 m above the sea toward the sun, horizon at 40 percent" },
    View { name: "foam", eye: Vec3::new(0.0, 8.0, 4.0), target: Vec3::new(0.0, 0.0, -0.8), fov_deg: 55.0, about: "T7 shore foam: 8 m above the waterline looking down" },
    View { name: "foam_close", eye: Vec3::new(0.0, 1.5, -2.6), target: Vec3::new(0.0, 0.02, -0.4), fov_deg: 55.0, about: "shore foam close-up from 1.5 m above" },
    View { name: "checker_water", eye: Vec3::new(0.0, 4.0, 0.0), target: Vec3::new(0.0, -4.660254, -5.0), fov_deg: 60.0, about: "U1 checker bed under 0.5 m of water, 4 m above, 60 degrees down" },
    View { name: "checker_dry", eye: Vec3::new(0.0, 4.0, 0.0), target: Vec3::new(0.0, -4.660254, -5.0), fov_deg: 60.0, about: "U1 checker bed without water" },
];

fn glitter_camera(hour: f32) -> Option<Camera> {
    let env = Environment::at_time(hour);
    let sun = env.sun_dir;
    let hdir = Vec3::new(sun.x, 0.0, sun.z).normalize_or_zero();
    if hdir.length_squared() < 1e-6 {
        return None;
    }
    let fov = 58f32.to_radians();
    let ndc_horizon = 1.0 - 2.0 * 0.40;
    let pitch = (ndc_horizon * (fov * 0.5).tan()).atan();
    let forward = Vec3::new(hdir.x * pitch.cos(), -pitch.sin(), hdir.z * pitch.cos());
    let eye = Vec3::new(0.0, 3.0, 0.0);
    Some(Camera::look_at(eye, eye + forward * 10.0, fov))
}

const BENCH_ROUTE: &[(Vec3, Vec3)] = &[
    (Vec3::new(-14.0, 2.2, 12.0), Vec3::new(-10.0, 0.5, -2.0)),
    (Vec3::new(-8.0, 2.2, 12.0), Vec3::new(-8.0, 0.45, -3.0)),
    (Vec3::new(-2.0, 2.2, 12.0), Vec3::new(-4.0, 0.45, -3.0)),
    (Vec3::new(-4.0, 3.2, 13.0), Vec3::new(-8.0, 0.4, -5.0)),
    (Vec3::new(-10.0, 3.2, 13.0), Vec3::new(-10.0, 0.4, -5.0)),
    (Vec3::new(-16.0, 3.0, 12.5), Vec3::new(-12.0, 0.4, -4.0)),
];

fn catmull(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, t: f32) -> Vec3 {
    let (t2, t3) = (t * t, t * t * t);
    0.5 * ((2.0 * p1) + (-p0 + p2) * t + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2 + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

fn bench_camera(u: f32) -> Camera {
    let n = BENCH_ROUTE.len();
    let x = u.rem_euclid(1.0) * n as f32;
    let i = x.floor() as usize % n;
    let t = x - x.floor();
    let at = |k: isize| BENCH_ROUTE[(i as isize + k).rem_euclid(n as isize) as usize];
    let eye = catmull(at(-1).0, at(0).0, at(1).0, at(2).0, t);
    let target = catmull(at(-1).1, at(0).1, at(1).1, at(2).1, t);
    Camera::look_at(eye, target, 62f32.to_radians())
}

/// The marker override pushed by `cli` when `--scene water` is passed.
pub const SCENE_MARKER: &str = "__scene_water";

pub fn is_water_scene(cli: &Cli) -> bool {
    cli.overrides.iter().any(|(k, _)| k == SCENE_MARKER)
}

/// Optional `--set wind=<m/s>`: sets the wind speed while keeping the default wind direction.
pub fn wind_override(cli: &Cli) -> Option<f32> {
    cli.overrides.iter().find(|(k, _)| k == "wind").map(|(_, v)| *v)
}

pub fn list_views() -> Result<(), String> {
    for v in VIEWS {
        println!("{}", v.name);
    }
    Ok(())
}

pub fn run_capture(cli: &Cli, view_names: &[String], out: &std::path::Path, warmup: u32) -> Result<(), String> {
    let (w, h) = cli.size.unwrap_or((1280, 800));
    let mut settings = RenderSettings::preset(cli.preset.unwrap_or(QualityPreset::High));
    if let Some(d) = cli.debug_view {
        settings.debug_view = d;
    }
    settings.auto_exposure = false;
    cli.apply_overrides(&mut settings);
    settings.dynamic_resolution = false;
    let gpu = create_device(None)?;
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, settings);
    let mut scene = WaterScene::new(&mut renderer, cli.time_of_day.unwrap_or(13.0), wind_override(cli));
    let mut step = FixedStep::manual(1);
    for name in view_names {
        let cam = scene.view(name).ok_or_else(|| format!("unknown view '{name}' (see --list-views)"))?;
        scene.select(name);
        for _ in 0..warmup {
            step.advance(0.0);
            scene.tick();
        }
        renderer.reset_history();
        scene.reset_history();
        let t = step.sim_time() as f32;
        let dt = step.dt();
        for _ in 0..cli.converge.max(1) {
            let f = scene.frame(cam, 1.0, t, dt);
            let _ = renderer.render_to_rgba8(&f);
        }
        let (px, st) = {
            let f = scene.frame(cam, 1.0, t, dt);
            renderer.render_to_rgba8_with_stats(&f)
        };
        println!(
            "  geometry {}: main view {:.3} M tris, all passes {:.2} M, {} draw calls, {} instances drawn / {} culled",
            name,
            st.triangles_main_view as f64 / 1e6,
            st.triangles as f64 / 1e6,
            st.draw_calls,
            st.instances_drawn,
            st.instances_culled
        );
        let path = out.join(format!("{name}.png"));
        crate::modes::capture::write_png(&path, w, h, &px)?;
        println!("captured {} ({}x{}) -> {}", name, w, h, path.display());
    }
    let errs = gpu.errors();
    if errs > 0 {
        return Err(format!("{errs} wgpu errors during capture"));
    }
    Ok(())
}

pub fn run_bench(cli: &Cli, seconds: f32) -> Result<(), String> {
    let (w, h) = cli.size.unwrap_or((1920, 1200));
    let mut settings = RenderSettings::preset(cli.preset.unwrap_or(QualityPreset::High));
    if let Some(d) = cli.debug_view {
        settings.debug_view = d;
    }
    cli.apply_overrides(&mut settings);
    let gpu = create_device(None)?;
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, settings);
    renderer.set_sync_timings(true);
    let mut scene = WaterScene::new(&mut renderer, cli.time_of_day.unwrap_or(13.0), wind_override(cli));
    scene.select("sea_horizon");
    let target = renderer.device().create_texture(&wgpu::TextureDescriptor {
        label: Some("water bench target"),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = target.create_view(&Default::default());
    let total = (seconds * 60.0) as usize + WARMUP_FRAMES;
    let mut step = FixedStep::manual(1);
    let mut rec = Recorder::default();
    let mut render_size = (0, 0);
    for _ in 0..total {
        let t0 = std::time::Instant::now();
        let r = step.advance(0.0);
        for _ in 0..r.ticks {
            scene.tick();
        }
        let sim_t = step.sim_time() as f32;
        let cam = bench_camera(sim_t / seconds);
        let frame = scene.frame(cam, 1.0, sim_t, step.dt());
        let stats = renderer.render(&frame, &view);
        renderer.wait_idle();
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        render_size = stats.render_size;
        rec.push(ms, &stats);
    }
    let errs = gpu.errors();
    println!("{}", rec.json(&gpu.info.name, &settings, (w, h), render_size, seconds, false));
    if errs > 0 {
        return Err(format!("{errs} wgpu errors during bench"));
    }
    Ok(())
}

struct Layout {
    instances: Vec<MeshInstance>,
    lights: Vec<Light>,
    water: Vec<WaterBody>,
}

#[derive(Clone, Copy, PartialEq)]
enum ActiveScene {
    Sea,
    Pond,
    CheckerWet,
    CheckerDry,
}

pub struct WaterScene {
    sea: Layout,
    pond: Layout,
    checker_wet: Layout,
    checker_dry: Layout,
    active: ActiveScene,
    checker_wind: bool,
    ui: UiDrawList,
    pub time_of_day: f32,
    wind: Option<f32>,
}

fn terrain_grid(size: f32, n: u32, height: impl Fn(f32, f32) -> f32) -> MeshData {
    meshes::grid(n, size, 0.25, height, |_, _| [1.0; 4])
}

fn cylinder(radius: f32, height: f32, segments: u32) -> MeshData {
    let mut m = MeshData::default();
    let push = |m: &mut MeshData, p: Vec3, n: Vec3, t: Vec3, uv: [f32; 2]| {
        m.positions.push(p.to_array());
        m.normals.push(n.to_array());
        m.tangents.push([t.x, t.y, t.z, 1.0]);
        m.uvs.push(uv);
        m.colors.push([1.0; 4]);
    };
    let hh = height * 0.5;
    for i in 0..=segments {
        let a = i as f32 / segments as f32 * std::f32::consts::TAU;
        let (s, c) = a.sin_cos();
        let n = Vec3::new(c, 0.0, s);
        let t = Vec3::new(-s, 0.0, c);
        let u = i as f32 / segments as f32;
        push(&mut m, Vec3::new(c * radius, -hh, s * radius), n, t, [u, 1.0]);
        push(&mut m, Vec3::new(c * radius, hh, s * radius), n, t, [u, 0.0]);
    }
    for i in 0..segments {
        let a = i * 2;
        let b = a + 1;
        let c = a + 2;
        let d = a + 3;
        m.indices.extend_from_slice(&[a, b, c, c, b, d]);
    }
    // Caps (top +Y, bottom -Y).
    let top_center = m.positions.len() as u32;
    push(&mut m, Vec3::new(0.0, hh, 0.0), Vec3::Y, Vec3::X, [0.5, 0.5]);
    let top_start = m.positions.len() as u32;
    for i in 0..=segments {
        let a = i as f32 / segments as f32 * std::f32::consts::TAU;
        let (s, c) = a.sin_cos();
        push(&mut m, Vec3::new(c * radius, hh, s * radius), Vec3::Y, Vec3::X, [c * 0.5 + 0.5, s * 0.5 + 0.5]);
    }
    for i in 0..segments {
        m.indices.extend_from_slice(&[top_center, top_start + i + 1, top_start + i]);
    }
    let bot_center = m.positions.len() as u32;
    push(&mut m, Vec3::new(0.0, -hh, 0.0), Vec3::NEG_Y, Vec3::X, [0.5, 0.5]);
    let bot_start = m.positions.len() as u32;
    for i in 0..=segments {
        let a = i as f32 / segments as f32 * std::f32::consts::TAU;
        let (s, c) = a.sin_cos();
        push(&mut m, Vec3::new(c * radius, -hh, s * radius), Vec3::NEG_Y, Vec3::X, [c * 0.5 + 0.5, s * 0.5 + 0.5]);
    }
    for i in 0..segments {
        m.indices.extend_from_slice(&[bot_center, bot_start + i, bot_start + i + 1]);
    }
    m
}

impl WaterScene {
    pub fn new(r: &mut Renderer, time_of_day: f32, wind: Option<f32>) -> Self {
        let sand = textures::make_set(256, textures::Pattern::Noise { scale: 8 }, [0.55, 0.45, 0.32], [0.72, 0.62, 0.45], 0.9, 0.0, 3.0, 21);
        let rock = textures::make_set(256, textures::Pattern::Noise { scale: 6 }, [0.25, 0.25, 0.26], [0.48, 0.47, 0.46], 0.85, 0.0, 8.0, 22);
        let wood = textures::make_set(256, textures::Pattern::Noise { scale: 10 }, [0.32, 0.20, 0.10], [0.50, 0.34, 0.18], 0.75, 0.0, 5.0, 23);
        let metal = textures::make_set(256, textures::Pattern::Brushed, [0.55, 0.57, 0.60], [0.78, 0.80, 0.83], 0.35, 1.0, 2.0, 24);
        let flat = textures::make_set(64, textures::Pattern::Flat, [1.0; 3], [1.0; 3], 1.0, 1.0, 0.0, 25);
        let std_mat = |r: &mut Renderer, set: &textures::PbrSet, uv_scale: f32, tri: bool, f: &dyn Fn(&mut MaterialDesc)| {
            let mut d = MaterialDesc::standard(&set.albedo, &set.normal, &set.orm);
            d.uv_scale = uv_scale;
            d.triplanar = tri;
            d.detail_strength = 0.4;
            d.detail_scale = if tri { 1.5 } else { 10.0 };
            f(&mut d);
            r.create_material(&d)
        };
        let m_sand = std_mat(r, &sand, 0.35, true, &|d| d.height_scale = 0.02);
        let m_rock = std_mat(r, &rock, 0.55, true, &|d| d.height_scale = 0.03);
        let m_wood = std_mat(r, &wood, 0.6, true, &|d| d.height_scale = 0.02);
        let m_metal = std_mat(r, &metal, 0.8, true, &|_| {});
        let m_post = std_mat(r, &metal, 0.8, true, &|d| d.base_color = [0.18, 0.18, 0.19, 1.0]);
        let m_lamp = std_mat(r, &flat, 1.0, false, &|d| {
            d.detail_strength = 0.0;
            d.base_color = [0.05, 0.04, 0.03, 1.0];
            d.roughness = 0.4;
            d.metallic = 0.0;
            d.emissive = [9.0, 6.0, 3.0];
        });

        let sea_bed = r.upload_mesh(&terrain_grid(312.0, 208, |_, z| {
            // Beach and sea bed share a gentle 1-in-12 slope from 0.5 m above the water down to 12 m below it.
            if z >= 0.0 { (z / 12.0).min(0.5) } else { (z / 12.0).max(-12.0) }
        }));
        let pond_bed = r.upload_mesh(&terrain_grid(60.0, 120, |x, z| {
            let edge = (20.0 - x.abs()).min(12.5 - z.abs());
            if edge >= 0.0 {
                -2.2 * smoothstep(0.0, 4.5, edge)
            } else {
                0.5 * smoothstep(0.0, 0.8, -edge)
            }
        }));
        let cube = r.upload_mesh(&meshes::cube(Vec3::splat(0.5)));
        let cyl = r.upload_mesh(&cylinder(0.45, 2.4, 32));

        let add = |v: &mut Vec<MeshInstance>, mesh: MeshId, mat: MaterialId, m: Mat4, flags: InstanceFlags| {
            let mut i = MeshInstance::new(mesh, mat, m);
            i.flags = flags;
            v.push(i);
        };
        let trs = |x: f32, y: f32, z: f32, sx: f32, sy: f32, sz: f32| Mat4::from_scale_rotation_translation(Vec3::new(sx, sy, sz), Quat::IDENTITY, Vec3::new(x, y, z));
        let shadow = InstanceFlags::CAST_SHADOW;

        // ---- sea layout
        let mut sea_inst = Vec::new();
        add(&mut sea_inst, sea_bed, m_sand, Mat4::IDENTITY, InstanceFlags::NONE);
        // Boxes and cylinders half submerged in the shallows (bed height = 0.5 z clamped).
        add(&mut sea_inst, cube, m_wood, trs(2.0, 0.0, -2.0, 1.3, 2.0, 1.3), shadow);
        add(&mut sea_inst, cube, m_rock, trs(3.4, -0.55, -3.8, 1.5, 2.6, 1.5), shadow);
        add(&mut sea_inst, cube, m_metal, trs(-2.6, -0.1, -1.3, 1.0, 1.0, 1.0), shadow);
        add(&mut sea_inst, cyl, m_rock, trs(1.5, -0.05, -2.6, 1.0, 1.0, 1.0), shadow);
        add(&mut sea_inst, cyl, m_metal, trs(-4.0, -0.45, -3.2, 0.8, 0.85, 0.8), shadow);
        // Lamp post on the shore.
        let (lamp_x, lamp_z) = (6.5f32, 2.2f32);
        add(&mut sea_inst, cyl, m_post, trs(lamp_x, 2.12, lamp_z, 0.16, 1.35, 0.16), shadow);
        add(&mut sea_inst, cube, m_lamp, trs(lamp_x, 3.78, lamp_z - 0.25, 0.5, 0.18, 0.8), shadow);
        let sea_lights = vec![Light::point(Vec3::new(lamp_x, 3.55, lamp_z - 0.3), [1.0, 0.78, 0.5], 22.0, 10.0)];
        let sea_water = vec![WaterBody::ocean(0.0)];

        // ---- pond layout (40 x 25 m)
        let mut pond_inst = Vec::new();
        add(&mut pond_inst, pond_bed, m_sand, Mat4::IDENTITY, InstanceFlags::NONE);
        add(&mut pond_inst, cube, m_wood, trs(-8.0, -0.25, 4.0, 1.0, 0.9, 1.0), shadow);
        add(&mut pond_inst, cyl, m_rock, trs(3.0, -0.2, -2.0, 0.9, 0.8, 0.9), shadow);
        let (plx, plz) = (6.0f32, 12.9f32);
        add(&mut pond_inst, cyl, m_post, trs(plx, 2.12, plz, 0.16, 1.35, 0.16), shadow);
        add(&mut pond_inst, cube, m_lamp, trs(plx, 3.78, plz - 0.25, 0.5, 0.18, 0.8), shadow);
        let pond_lights = vec![Light::point(Vec3::new(plx, 3.55, plz - 0.3), [1.0, 0.78, 0.5], 20.0, 16.0)];
        let pond_water = vec![WaterBody::pond(0.0, Vec2::ZERO, Vec2::new(20.0, 12.5), 2.2)];

        // ---- checker layout (U1): flat bed at -0.5 m with 10 cm checker squares under 0.5 m of water.
        let mut checker_tex = TextureData::new(256, 256, TextureKind::Srgb);
        for y in 0..256u32 {
            for x in 0..256u32 {
                let white = ((x / 128) + (y / 128)) % 2 == 0;
                checker_tex.put(x, y, if white { [255, 255, 255, 255] } else { [0, 0, 0, 255] });
            }
        }
        let flat_normal = TextureData::solid(16, 16, TextureKind::Linear, [128, 128, 255, 255]);
        let flat_orm = TextureData::solid(16, 16, TextureKind::Linear, [255, 230, 0, 128]);
        let mut cdesc = MaterialDesc::standard(&checker_tex, &flat_normal, &flat_orm);
        cdesc.roughness = 0.9;
        cdesc.metallic = 0.0;
        cdesc.detail_strength = 0.0;
        let m_checker = r.create_material(&cdesc);
        let mut bed_mesh = MeshData::default();
        for p in [Vec3::new(-200.0, 0.0, -200.0), Vec3::new(-200.0, 0.0, 200.0), Vec3::new(200.0, 0.0, -200.0), Vec3::new(200.0, 0.0, 200.0)] {
            bed_mesh.positions.push(p.to_array());
            bed_mesh.normals.push([0.0, 1.0, 0.0]);
            bed_mesh.tangents.push([1.0, 0.0, 0.0, 1.0]);
            bed_mesh.uvs.push([p.x * 5.0, p.z * 5.0]);
            bed_mesh.colors.push([1.0; 4]);
        }
        bed_mesh.indices = vec![0, 1, 2, 2, 1, 3];
        let checker_mesh = r.upload_mesh(&bed_mesh);
        let checker_inst = vec![MeshInstance::new(checker_mesh, m_checker, Mat4::from_translation(Vec3::new(0.0, -0.5, 0.0)))];
        let checker_wet = Layout { instances: checker_inst.clone(), lights: Vec::new(), water: vec![WaterBody::ocean(0.0)] };
        let checker_dry = Layout { instances: checker_inst, lights: Vec::new(), water: Vec::new() };

        Self {
            sea: Layout { instances: sea_inst, lights: sea_lights, water: sea_water },
            pond: Layout { instances: pond_inst, lights: pond_lights, water: pond_water },
            checker_wet,
            checker_dry,
            active: ActiveScene::Sea,
            checker_wind: false,
            ui: UiDrawList::default(),
            time_of_day,
            wind,
        }
    }

    pub fn select(&mut self, name: &str) {
        self.active = if name.starts_with("pond_") {
            ActiveScene::Pond
        } else if name == "checker_water" {
            ActiveScene::CheckerWet
        } else if name == "checker_dry" {
            ActiveScene::CheckerDry
        } else {
            ActiveScene::Sea
        };
        self.checker_wind = name.starts_with("checker_");
    }

    pub fn view(&self, name: &str) -> Option<Camera> {
        if name == "glitter" {
            return glitter_camera(self.time_of_day);
        }
        VIEWS.iter().find(|v| v.name == name).and_then(|v| v.camera())
    }

    pub fn tick(&mut self) {}

    pub fn reset_history(&mut self) {}

    pub fn frame(&mut self, camera: Camera, _alpha: f32, time: f32, dt: f32) -> RenderFrame<'_> {
        let mut env = Environment::at_time(self.time_of_day);
        if self.checker_wind {
            env.wind = Vec2::new(3.0, 0.0);
        } else if let Some(v) = self.wind {
            let dir = if env.wind.length() > 1e-4 { env.wind.normalize() } else { Vec2::new(1.0, 0.0) };
            env.wind = dir * v;
        }
        let layout = match self.active {
            ActiveScene::Sea => &self.sea,
            ActiveScene::Pond => &self.pond,
            ActiveScene::CheckerWet => &self.checker_wet,
            ActiveScene::CheckerDry => &self.checker_dry,
        };
        RenderFrame {
            camera,
            time,
            dt,
            env,
            instances: &layout.instances,
            lights: &layout.lights,
            particles: &[],
            decals: &[],
            lines: &[],
            ui: &self.ui,
            water: &layout.water,
            grass: None,
            impostors: &[],
        }
    }
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
