//! W6-1d cloth showcase: Hybrid (NeDoHero GPU + XpbdFast CPU), all-XpbdFast
//! and all-NeDoHero batched modes, 3-second 1920x1200 High benchmarks, visual
//! captures and a 90-frame H.264 preview video.

use glam::{Mat4, Quat, Vec2, Vec3};
use nocturne_cloth::archetypes::{ArchetypeGarment, GarmentKind};
use nocturne_cloth::body::BodyCollider;
use nocturne_cloth::mesh::{pack_double_sided_mesh, update_double_sided_mesh};
use nocturne_cloth::world::{ClothBackend, ClothHandle, ClothWorld};
use nocturne_cloth::wind::WindField;
use nocturne_core::MeshData;
use nocturne_procgen::meshkit::{prims, MeshExt};
use nocturne_procgen::texgen::materials;
use nocturne_procgen::texgen::TextureSet;
use nocturne_render::wgpu::TextureFormat;
use nocturne_render::{
    create_device, Camera, Environment, InstanceFlags, Light, LightKind, MaterialDesc, MaterialId,
    MeshId, MeshInstance, QualityPreset, RenderFrame, RenderSettings, Renderer,
};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

const SIM_DT: f32 = 1.0 / 60.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SceneMode {
    Hybrid,
    AllXpbdFast,
    AllNeDoHero,
}

impl SceneMode {
    fn backend(self, kind: GarmentKind) -> ClothBackend {
        match self {
            SceneMode::Hybrid => match kind {
                GarmentKind::Cape | GarmentKind::Tunic => ClothBackend::NeDoHero,
                GarmentKind::Banner | GarmentKind::Flag => ClothBackend::XpbdFast,
            },
            SceneMode::AllXpbdFast => ClothBackend::XpbdFast,
            SceneMode::AllNeDoHero => ClothBackend::NeDoHero,
        }
    }
    fn label(self) -> &'static str {
        match self {
            SceneMode::Hybrid => "hybrid",
            SceneMode::AllXpbdFast => "xpbd_fast",
            SceneMode::AllNeDoHero => "nedo_hero_batched",
        }
    }
}

struct SceneMats {
    cape: MaterialId,
    banner: MaterialId,
    flag: MaterialId,
    tunic: MaterialId,
    ground: MaterialId,
    wall: MaterialId,
    timber: MaterialId,
    armor: MaterialId,
}

struct ActiveGarment {
    rig: ArchetypeGarment,
    handle: ClothHandle,
    mesh_id: MeshId,
    md: MeshData,
    material: MaterialId,
    last_control: Option<nocturne_cloth::model::Control>,
}

struct RigPart {
    garment_idx: usize,
    collider_idx: usize,
    mesh_id: MeshId,
    material: MaterialId,
    tint: [f32; 4],
}

struct StaticInstance {
    mesh_id: MeshId,
    material: MaterialId,
    transform: Mat4,
    tint: [f32; 4],
}

struct Scene {
    world: ClothWorld,
    actives: Vec<ActiveGarment>,
    statics: Vec<StaticInstance>,
    rig_parts: Vec<RigPart>,
}

struct BenchResult {
    frames: u32,
    elapsed_s: f64,
    fps: f64,
    sim_ms: f64,
    update_ms: f64,
    render_cpu_ms: f64,
    render_gpu_ms: f64,
    gpu_timed: bool,
    triangles_main: f64,
}

fn out_dir() -> PathBuf {
    std::env::var_os("NOCTURNE_CLOTH_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/data/nocturne-scratch/w6-1d"))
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

fn quad_mesh(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, normal: Vec3, uv: [Vec2; 4]) -> MeshData {
    let mut md = MeshData::default();
    for p in [p0, p1, p2, p3] {
        md.positions.push(p.to_array());
        md.normals.push(normal.to_array());
        md.tangents.push([1.0, 0.0, 0.0, 1.0]);
    }
    for u in uv {
        md.uvs.push(u.to_array());
    }
    for _ in 0..4 {
        md.colors.push([1.0, 1.0, 1.0, 1.0]);
    }
    md.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    md.recompute_tangents();
    md
}

fn make_material(
    renderer: &mut Renderer,
    set: &TextureSet,
    base: [f32; 4],
    uv_scale: f32,
    detail: f32,
) -> MaterialId {
    let mut desc = MaterialDesc::standard(&set.albedo, &set.normal, &set.orm);
    desc.base_color = base;
    desc.uv_scale = uv_scale;
    desc.detail_scale = detail;
    desc.detail_strength = 0.25;
    desc.roughness = 1.0;
    desc.metallic = 1.0;
    desc.double_sided = false;
    renderer.create_material(&desc)
}

fn gild_banner_border(set: &mut TextureSet) {
    let size = set.albedo.width;
    let base_gold = [212.0f32, 175.0, 55.0];
    for y in 0..size {
        for x in 0..size {
            let u = (x as f32 + 0.5) / size as f32;
            let v = (y as f32 + 0.5) / size as f32;
            let border = u < 0.085 || u > 0.915 || v < 0.045 || v > 0.955;
            let dx = (u - 0.5).abs();
            let dy = (v - 0.47).abs();
            let emblem = (dx * 0.82 + dy * 1.35) < 0.115 && (dx * 0.82 + dy * 1.35) > 0.070;
            let emblem_core = (dx * 0.82 + dy * 1.35) < 0.028;
            if border || emblem || emblem_core {
                let orig = set.albedo.get(x, y);
                let lum = (orig[0] as f32 + orig[1] as f32 + orig[2] as f32) / (3.0 * 95.0);
                let f = (0.62 + 0.55 * lum).clamp(0.45, 1.25);
                let px = [
                    (base_gold[0] * f).min(255.0) as u8,
                    (base_gold[1] * f).min(255.0) as u8,
                    (base_gold[2] * f).min(255.0) as u8,
                    255,
                ];
                set.albedo.put(x, y, px);
            }
        }
    }
}

fn showcase_wind() -> WindField {
    WindField::new(Vec3::new(-2.5, 0.12, -2.0), 0.45, 1.25, 1.0, 0.3)
}

fn setup_scene(
    gpu: &nocturne_render::Gpu,
    renderer: &mut Renderer,
    mode: SceneMode,
) -> Result<Scene, String> {
    // ---- Materials ----
    let mut cape_tex = materials::woven_cloth(512, 11, [0.62, 0.055, 0.075]);
    let mut banner_tex = materials::woven_cloth(512, 22, [0.075, 0.16, 0.54]);
    gild_banner_border(&mut banner_tex);
    let flag_tex = materials::woven_cloth(512, 33, [0.05, 0.34, 0.10]);
    let tunic_tex = materials::woven_cloth(512, 44, [0.62, 0.50, 0.35]);
    let ground_tex = materials::cobblestones(512, 55);
    let wall_tex = materials::dry_stone_wall(512, 66);
    let timber_tex = materials::timber_planks(512, 77);
    let armor_tex = materials::forged_iron(512, 88);
    renderer.reserve_materials(10);
    let mats = SceneMats {
        cape: make_material(renderer, &cape_tex, [1.0, 1.0, 1.0, 1.0], 2.6, 14.0),
        banner: make_material(renderer, &banner_tex, [1.0, 1.0, 1.0, 1.0], 2.4, 12.0),
        flag: make_material(renderer, &flag_tex, [1.0, 1.0, 1.0, 1.0], 2.4, 12.0),
        tunic: make_material(renderer, &tunic_tex, [1.0, 1.0, 1.0, 1.0], 2.6, 14.0),
        ground: make_material(renderer, &ground_tex, [1.0, 1.0, 1.0, 1.0], 0.34, 3.0),
        wall: make_material(renderer, &wall_tex, [1.0, 1.0, 1.0, 1.0], 0.36, 3.0),
        timber: make_material(renderer, &timber_tex, [0.85, 0.78, 0.68, 1.0], 1.0, 3.0),
        armor: make_material(renderer, &armor_tex, [0.48, 0.46, 0.43, 1.0], 1.3, 4.0),
    };
    let _ = (&mut cape_tex, &mut banner_tex);

    // ---- World + cloth garments ----
    let wind = showcase_wind();
    let mut world = if matches!(mode, SceneMode::Hybrid | SceneMode::AllNeDoHero) {
        ClothWorld::with_gpu(wind, &gpu.device, &gpu.queue)
    } else {
        ClothWorld::new(wind)
    };
    let mut actives = Vec::new();
    for kind in [
        GarmentKind::Cape,
        GarmentKind::Banner,
        GarmentKind::Flag,
        GarmentKind::Tunic,
    ] {
        let rig = ArchetypeGarment::build(kind)?;
        let backend = mode.backend(kind);
        let handle = rig.add_to_world(&mut world, backend)?;
        let material = match kind {
            GarmentKind::Cape => mats.cape,
            GarmentKind::Banner => mats.banner,
            GarmentKind::Flag => mats.flag,
            GarmentKind::Tunic => mats.tunic,
        };
        let rest = world.positions(handle).expect("positions").to_vec();
        let (md, _tan) = pack_double_sided_mesh(
            &rest,
            &rig.mesh.faces,
            &rig.mesh.uvs,
            &rig.mesh.colors,
            None,
        );
        let mesh_id = renderer.upload_mesh(&md);
        actives.push(ActiveGarment {
            rig,
            handle,
            mesh_id,
            md,
            material,
            last_control: None,
        });
    }

    // ---- Static props ----
    let mut statics = Vec::new();
    let ground_mesh = prims::plane(18.0, 14.0, 1, 1);
    let ground_id = renderer.upload_mesh(&ground_mesh);
    statics.push(StaticInstance {
        mesh_id: ground_id,
        material: mats.ground,
        transform: Mat4::from_translation(Vec3::new(0.0, 0.0, 1.0)),
        tint: [1.0; 4],
    });
    let wall_mesh = quad_mesh(
        Vec3::new(-7.0, 0.0, 3.35),
        Vec3::new(-7.0, 5.2, 3.35),
        Vec3::new(7.0, 5.2, 3.35),
        Vec3::new(7.0, 0.0, 3.35),
        Vec3::new(0.0, 0.0, -1.0),
        [
            Vec2::new(-7.0, 0.0),
            Vec2::new(-7.0, 5.2),
            Vec2::new(7.0, 5.2),
            Vec2::new(7.0, 0.0),
        ],
    );
    let wall_id = renderer.upload_mesh(&wall_mesh);
    statics.push(StaticInstance {
        mesh_id: wall_id,
        material: mats.wall,
        transform: Mat4::IDENTITY,
        tint: [1.0; 4],
    });
    let column_mesh = prims::cylinder(0.115, 2.98, 16, 0.02);
    let column_id = renderer.upload_mesh(&column_mesh);
    for x in [-0.68f32, 0.68] {
        statics.push(StaticInstance {
            mesh_id: column_id,
            material: mats.wall,
            transform: Mat4::from_translation(Vec3::new(x, 1.49, 1.62)),
            tint: [0.92, 0.90, 0.86, 1.0],
        });
    }
    let plinth_mesh = prims::box_(Vec3::new(0.18, 0.18, 0.18));
    let plinth_id = renderer.upload_mesh(&plinth_mesh);
    for x in [-0.68f32, 0.68] {
        statics.push(StaticInstance {
            mesh_id: plinth_id,
            material: mats.wall,
            transform: Mat4::from_translation(Vec3::new(x, 0.18, 1.62)),
            tint: [0.9, 0.88, 0.82, 1.0],
        });
    }
    let crossbar_mesh = prims::cylinder(0.055, 1.62, 16, 0.015);
    let crossbar_id = renderer.upload_mesh(&crossbar_mesh);
    statics.push(StaticInstance {
        mesh_id: crossbar_id,
        material: mats.timber,
        transform: Mat4::from_translation(Vec3::new(0.0, 2.84, 1.60))
            * Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2),
        tint: [1.0; 4],
    });
    let pole_mesh = prims::cylinder(0.055, 4.0, 16, 0.012);
    let pole_id = renderer.upload_mesh(&pole_mesh);
    statics.push(StaticInstance {
        mesh_id: pole_id,
        material: mats.timber,
        transform: Mat4::from_translation(Vec3::new(3.0, 2.0, 0.25)),
        tint: [0.95, 0.90, 0.80, 1.0],
    });
    let finial_mesh = prims::uv_sphere(0.085, 16, 8);
    let finial_id = renderer.upload_mesh(&finial_mesh);
    statics.push(StaticInstance {
        mesh_id: finial_id,
        material: mats.armor,
        transform: Mat4::from_translation(Vec3::new(3.0, 4.06, 0.25)),
        tint: [1.1, 0.95, 0.55, 1.0],
    });
    statics.push(StaticInstance {
        mesh_id: plinth_id,
        material: mats.wall,
        transform: Mat4::from_translation(Vec3::new(3.0, 0.14, 0.25))
            * Mat4::from_scale(Vec3::new(1.1, 0.8, 1.1)),
        tint: [0.9, 0.88, 0.82, 1.0],
    });

    // ---- Mannequin capsule visuals for Cape + Tunic rigs ----
    let mut rig_parts = Vec::new();
    for (gi, a) in actives.iter().enumerate() {
        if !matches!(a.rig.kind, GarmentKind::Cape | GarmentKind::Tunic) {
            continue;
        }
        let tint = if matches!(a.rig.kind, GarmentKind::Cape) {
            [2.2, 2.1, 2.0, 1.0]
        } else {
            [2.0, 1.65, 1.25, 1.0]
        };
        let ctrl = a.rig.control_at(0.0);
        for (ci, shape) in ctrl.colliders.iter().enumerate() {
            let mesh = match shape {
                BodyCollider::Capsule { a: pa, b: pb, r } => {
                    let len = (*pb - *pa).length();
                    if len < 1e-4 {
                        prims::uv_sphere(*r, 16, 8)
                    } else {
                        prims::capsule(*r, len, 14, 4)
                    }
                }
                BodyCollider::Sphere { r, .. } => prims::uv_sphere(*r, 16, 8),
                BodyCollider::GroundPlane { .. } => continue,
            };
            let mesh_id = renderer.upload_mesh(&mesh);
            rig_parts.push(RigPart {
                garment_idx: gi,
                collider_idx: ci,
                mesh_id,
                material: mats.armor,
                tint,
            });
        }
    }

    Ok(Scene {
        world,
        actives,
        statics,
        rig_parts,
    })
}

fn collider_transform(shape: &BodyCollider) -> Option<Mat4> {
    match *shape {
        BodyCollider::Capsule { a, b, .. } => {
            let mid = (a + b) * 0.5;
            let d = b - a;
            if d.length() > 1e-5 {
                let rot = Quat::from_rotation_arc(Vec3::Y, d.normalize());
                Some(Mat4::from_rotation_translation(rot, mid))
            } else {
                Some(Mat4::from_translation(mid))
            }
        }
        BodyCollider::Sphere { c, .. } => Some(Mat4::from_translation(c)),
        BodyCollider::GroundPlane { .. } => None,
    }
}

fn overview_camera() -> Camera {
    Camera::look_at(
        Vec3::new(0.15, 2.10, -6.25),
        Vec3::new(0.15, 1.80, 0.95),
        49.0f32.to_radians(),
    )
}

fn build_instances(scene: &Scene) -> Vec<MeshInstance> {
    let mut out = Vec::with_capacity(
        scene.statics.len() + scene.actives.len() + scene.rig_parts.len(),
    );
    for s in &scene.statics {
        let mut inst = MeshInstance::new(s.mesh_id, s.material, s.transform);
        inst.tint = s.tint;
        inst.flags = InstanceFlags::CAST_SHADOW;
        out.push(inst);
    }
    for a in &scene.actives {
        let mut inst = MeshInstance::new(a.mesh_id, a.material, Mat4::IDENTITY);
        inst.tint = [1.0, 1.0, 1.0, 1.0];
        inst.flags = InstanceFlags::CAST_SHADOW;
        out.push(inst);
    }
    for p in &scene.rig_parts {
        if let Some(ctrl) = scene.actives[p.garment_idx].last_control.as_ref() {
            if let Some(shape) = ctrl.colliders.get(p.collider_idx) {
                if let Some(xf) = collider_transform(shape) {
                    let mut inst = MeshInstance::new(p.mesh_id, p.material, xf);
                    inst.tint = p.tint;
                    inst.flags = InstanceFlags::CAST_SHADOW;
                    out.push(inst);
                }
            }
        }
    }
    out
}

fn advance_scene(scene: &mut Scene, dt: f32) -> Result<(), String> {
    let t = scene.world.time + dt;
    for a in scene.actives.iter() {
        let ctrl = a.rig.control_at(t);
        scene.world.set_pin_targets(a.handle, &ctrl.pin_targets)?;
        scene.world.set_garment_colliders(a.handle, Some(ctrl.colliders.clone()))?;
    }
    for a in scene.actives.iter_mut() {
        a.last_control = Some(a.rig.control_at(t));
    }
    scene.world.step(dt)
}

fn sync_render_meshes(scene: &mut Scene, renderer: &mut Renderer) -> Result<(), String> {
    for a in scene.actives.iter_mut() {
        let pos = scene
            .world
            .positions(a.handle)
            .ok_or_else(|| "missing cloth positions".to_string())?;
        update_double_sided_mesh(&mut a.md, pos, &a.rig.mesh.faces);
        renderer.update_mesh(a.mesh_id, &a.md)?;
    }
    Ok(())
}

fn environment() -> Environment {
    let mut env = Environment::at_time(17.75);
    env.wind = Vec2::new(2.0, 0.4);
    env.exposure_bias = 0.35;
    env
}

fn lights() -> Vec<Light> {
    vec![Light {
        pos: Vec3::new(-1.5, 3.6, -1.8),
        radius: 12.0,
        color: [1.0, 0.82, 0.62],
        intensity: 18.0,
        kind: LightKind::Point,
        casts_shadow: false,
    }]
}

fn high_settings() -> RenderSettings {
    let mut s = RenderSettings::preset(QualityPreset::High);
    s.dynamic_resolution = false;
    s.auto_exposure = false;
    s.taa = true;
    s.vsync = false;
    s
}

fn render_keyframe(renderer: &mut Renderer, frame: &RenderFrame) -> Result<Vec<u8>, String> {
    renderer.reset_history();
    let t0 = Instant::now();
    while renderer.gi_pending() && t0.elapsed().as_secs_f32() < 10.0 {
        let _ = renderer.render_to_rgba8(frame);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    for _ in 0..3 {
        let _ = renderer.render_to_rgba8(frame);
    }
    let (px, _st) = renderer.render_to_rgba8_with_stats(frame);
    Ok(px)
}

fn render_capture(
    scene: &mut Scene,
    renderer: &mut Renderer,
    cam: Camera,
    env: Environment,
    ls: &[Light],
    t: f32,
    path: &Path,
    w: u32,
    h: u32,
) -> Result<(), String> {
    sync_render_meshes(scene, renderer)?;
    let instances = build_instances(scene);
    let mut frame = RenderFrame::new(cam, env);
    frame.time = t;
    frame.dt = SIM_DT;
    frame.instances = &instances;
    frame.lights = ls;
    let px = render_keyframe(renderer, &frame)?;
    write_png(path, w, h, &px)?;
    println!("captured {} -> {}", path.display(), path.display());
    Ok(())
}

fn bench_mode(
    gpu: &nocturne_render::Gpu,
    mode: SceneMode,
    out: &Path,
) -> Result<BenchResult, String> {
    let (w, h) = (1920u32, 1200u32);
    let settings = high_settings();
    let mut renderer = Renderer::new(&gpu, TextureFormat::Rgba8UnormSrgb, w, h, settings);
    renderer.set_sync_timings(true);
    let mut scene = setup_scene(gpu, &mut renderer, mode)?;
    let cam = overview_camera();
    let env = environment();
    let ls = lights();
    let target_tex = renderer.device().create_texture(&wgpu::TextureDescriptor {
        label: Some("cloth bench target"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let target_view = target_tex.create_view(&wgpu::TextureViewDescriptor::default());
    let cold_t = Instant::now();
    // Warm up the GPU pipelines/materials once before the timed 3 s window.
    advance_scene(&mut scene, SIM_DT)?;
    sync_render_meshes(&mut scene, &mut renderer)?;
    let instances = build_instances(&scene);
    let mut warm = RenderFrame::new(cam, env);
    warm.time = SIM_DT;
    warm.dt = SIM_DT;
    warm.instances = &instances;
    warm.lights = &ls;
    let _ = renderer.render(&warm, &target_view);
    renderer.wait_idle();
    println!("[{:?}] warm-up {:.2} s", mode, cold_t.elapsed().as_secs_f64());

    let bench_secs = 3.0f64;
    let t_start = Instant::now();
    let mut frames = 0u32;
    let mut sim_ms_sum = 0.0f64;
    let mut upd_ms_sum = 0.0f64;
    let mut render_cpu_sum = 0.0f64;
    let mut render_gpu_sum = 0.0f64;
    let mut gpu_timed = 0u32;
    let mut main_tris = 0u64;
    while t_start.elapsed().as_secs_f64() < bench_secs {
        frames += 1;
        let t = frames as f32 * SIM_DT;
        let s0 = Instant::now();
        advance_scene(&mut scene, SIM_DT)?;
        sim_ms_sum += s0.elapsed().as_secs_f64() * 1000.0;
        let u0 = Instant::now();
        sync_render_meshes(&mut scene, &mut renderer)?;
        upd_ms_sum += u0.elapsed().as_secs_f64() * 1000.0;
        let instances = build_instances(&scene);
        let mut frame = RenderFrame::new(cam, env);
        frame.time = t;
        frame.dt = SIM_DT;
        frame.instances = &instances;
        frame.lights = &ls;
        let st = renderer.render(&frame, &target_view);
        render_cpu_sum += st.cpu_ms as f64;
        if st.gpu_ms > 0.0 {
            render_gpu_sum += st.gpu_ms as f64;
            gpu_timed += 1;
        }
        main_tris = st.triangles_main_view;
    }
    renderer.wait_idle();
    let elapsed = t_start.elapsed().as_secs_f64();
    let res = BenchResult {
        frames,
        elapsed_s: elapsed,
        fps: frames as f64 / elapsed,
        sim_ms: sim_ms_sum / frames.max(1) as f64,
        update_ms: upd_ms_sum / frames.max(1) as f64,
        render_cpu_ms: render_cpu_sum / frames.max(1) as f64,
        render_gpu_ms: if gpu_timed > 0 {
            render_gpu_sum / gpu_timed as f64
        } else {
            0.0
        },
        gpu_timed: gpu_timed > 0,
        triangles_main: main_tris as f64,
    };
    let mode_stats = scene.world.batch_stats();
    println!(
        "BENCH [{:?}] frames={} elapsed={:.3}s fps={:.2} sim_ms={:.2} update_ms={:.2} render_cpu_ms={:.2} render_gpu_ms={:.2} gpu_timed={} tris={:.0} stats={:?}",
        mode,
        res.frames,
        res.elapsed_s,
        res.fps,
        res.sim_ms,
        res.update_ms,
        res.render_cpu_ms,
        res.render_gpu_ms,
        res.gpu_timed,
        res.triangles_main,
        mode_stats
    );
    let json = format!(
        "{{\"mode\":\"{}\",\"frames\":{},\"elapsed_s\":{:.3},\"fps\":{:.3},\"cloth_sim_ms\":{:.3},\"update_mesh_ms\":{:.3},\"render_cpu_ms\":{:.3},\"render_gpu_ms\":{:.3},\"gpu_timed\":{},\"triangles_main\":{:.0}}}\n",
        mode.label(),
        res.frames,
        res.elapsed_s,
        res.fps,
        res.sim_ms,
        res.update_ms,
        res.render_cpu_ms,
        res.render_gpu_ms,
        res.gpu_timed,
        res.triangles_main
    );
    std::fs::create_dir_all(out).map_err(|e| format!("mkdir {}: {e}", out.display()))?;
    std::fs::write(out.join(format!("results_bench_{}.json", mode.label())), json)
        .map_err(|e| format!("write results: {e}"))?;
    if mode == SceneMode::AllNeDoHero {
        let speedup = 66.123 / res.sim_ms.max(1e-6);
        println!(
            "SPEEDUP all-NeDoHero batched vs W6-1a 66.1 ms/frame: {:.2}x ({:.2} ms/frame)",
            speedup, res.sim_ms
        );
        let _ = std::fs::write(
            out.join("results_bench_speedup.txt"),
            format!(
                "W6-1a spike live cloth_sim_cpu_ms=66.123\nW6-1d all-NeDoHero batched sim_ms={:.3}\nspeedup={:.2}x\nHybrid/all-XpbdFast FPS saved in results_bench_*.json\n",
                res.sim_ms, speedup
            ),
        );
    }
    Ok(res)
}

fn run_captures(gpu: &nocturne_render::Gpu, out: &Path) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| format!("mkdir {}: {e}", out.display()))?;
    let env = environment();
    let ls = lights();

    // ---- Hybrid overview + cape/tunic close-up (1280x800 High) ----
    {
        let (w, h) = (1280u32, 800u32);
        let mut renderer =
            Renderer::new(gpu, TextureFormat::Rgba8UnormSrgb, w, h, high_settings());
        renderer.set_sync_timings(false);
        renderer.reset_history();
        let mut scene = setup_scene(gpu, &mut renderer, SceneMode::Hybrid)?;
        for _ in 0..150 {
            advance_scene(&mut scene, SIM_DT)?;
        }
        let t = 150.0 * SIM_DT;
        render_capture(
            &mut scene,
            &mut renderer,
            overview_camera(),
            env,
            &ls,
            t,
            &out.join("hybrid_overview.png"),
            w,
            h,
        )?;
        // Cape + Tunic close-up: camera framing the two hero cloth garments.
        let cape_pos = scene.world.positions(scene.actives[0].handle).unwrap();
        let tunic_pos = scene.world.positions(scene.actives[3].handle).unwrap();
        let cape_c = cape_pos.iter().copied().sum::<Vec3>() / cape_pos.len() as f32;
        let tunic_c = tunic_pos.iter().copied().sum::<Vec3>() / tunic_pos.len() as f32;
        let mid = (cape_c + tunic_c) * 0.5;
        let cam = Camera::look_at(
            mid + Vec3::new(0.55, 0.55, -3.25),
            mid + Vec3::new(0.0, 0.02, 0.0),
            45.0f32.to_radians(),
        );
        render_capture(
            &mut scene,
            &mut renderer,
            cam,
            env,
            &ls,
            t,
            &out.join("hybrid_cape_tunic.png"),
            w,
            h,
        )?;
    }

    // ---- All-XpbdFast overview (1280x800 High) ----
    {
        let (w, h) = (1280u32, 800u32);
        let mut renderer =
            Renderer::new(gpu, TextureFormat::Rgba8UnormSrgb, w, h, high_settings());
        renderer.set_sync_timings(false);
        renderer.reset_history();
        let mut scene = setup_scene(gpu, &mut renderer, SceneMode::AllXpbdFast)?;
        for _ in 0..150 {
            advance_scene(&mut scene, SIM_DT)?;
        }
        render_capture(
            &mut scene,
            &mut renderer,
            overview_camera(),
            env,
            &ls,
            150.0 * SIM_DT,
            &out.join("xpbd_fast_overview.png"),
            w,
            h,
        )?;
    }

    // ---- 90-frame (3.0 s @ 30 fps) live Hybrid MP4 preview at 960x600 ----
    {
        let (w, h) = (960u32, 600u32);
        let mut settings = high_settings();
        settings.taa = false;
        let mut renderer = Renderer::new(gpu, TextureFormat::Rgba8UnormSrgb, w, h, settings);
        renderer.set_sync_timings(false);
        renderer.reset_history();
        let mut scene = setup_scene(gpu, &mut renderer, SceneMode::Hybrid)?;
        let mp4 = out.join("cloth_hybrid_demo.mp4");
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
                "-pix_fmt",
                "rgba",
                "-s",
                "960x600",
                "-r",
                "30",
                "-i",
                "-",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-movflags",
                "+faststart",
            ])
            .arg(&mp4)
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|e| format!("spawn ffmpeg: {e}"))?;
        {
            let stdin = ffmpeg.stdin.as_mut().ok_or("ffmpeg stdin")?;
            for _k in 0..90usize {
                // Two 60 Hz simulation steps per 30 fps video frame (live Hybrid).
                advance_scene(&mut scene, SIM_DT)?;
                advance_scene(&mut scene, SIM_DT)?;
                sync_render_meshes(&mut scene, &mut renderer)?;
                let t = scene.world.time;
                let instances = build_instances(&scene);
                let mut frame = RenderFrame::new(overview_camera(), env);
                frame.time = t;
                frame.dt = 1.0 / 30.0;
                frame.instances = &instances;
                frame.lights = &ls;
                let px = renderer.render_to_rgba8(&frame);
                stdin.write_all(&px).map_err(|e| format!("ffmpeg write: {e}"))?;
            }
        }
        drop(ffmpeg.stdin.take());
        let status = ffmpeg.wait().map_err(|e| format!("ffmpeg wait: {e}"))?;
        if !status.success() {
            return Err(format!("ffmpeg exited with {status}"));
        }
        println!("wrote video -> {}", mp4.display());
    }
    Ok(())
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let mode = args.get(1).map(|s| s.as_str()).unwrap_or("all");
    let out = out_dir();
    std::fs::create_dir_all(&out).map_err(|e| format!("mkdir {}: {e}", out.display()))?;
    let gpu = create_device(None)?;
    println!("Nocturne cloth showcase on {} ({:?})", gpu.info.name, gpu.info.backend);

    if mode == "bench-hybrid" || mode == "bench" || mode == "all" {
        let _ = bench_mode(&gpu, SceneMode::Hybrid, &out)?;
    }
    if mode == "bench-xpbd" || mode == "bench" || mode == "all" {
        let _ = bench_mode(&gpu, SceneMode::AllXpbdFast, &out)?;
    }
    if mode == "bench-hero" || mode == "bench" || mode == "all" {
        let _ = bench_mode(&gpu, SceneMode::AllNeDoHero, &out)?;
    }
    if mode == "captures" || mode == "video" || mode == "all" {
        run_captures(&gpu, &out)?;
    }
    if gpu.errors() > 0 {
        return Err(format!("{} wgpu validation errors", gpu.errors()));
    }
    println!("done -> {}", out.display());
    Ok(())
}
