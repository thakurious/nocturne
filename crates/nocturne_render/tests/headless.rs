//! GPU integration tests (skip gracefully when no Vulkan adapter exists). They run every pass pipeline,
//! so bind-group / pipeline-layout mismatches surface here as wgpu validation panics (the uncaptured-error
//! handler panics by design).

use glam::{Mat4, Quat, Vec3};
use nocturne_core::{MeshData, TextureData, TextureKind};
use nocturne_render::*;

fn quad() -> MeshData {
    let mut m = MeshData::default();
    for (p, uv) in [([-0.5, -0.5, 0.0], [0.0, 1.0]), ([0.5, -0.5, 0.0], [1.0, 1.0]), ([0.5, 0.5, 0.0], [1.0, 0.0]), ([-0.5, 0.5, 0.0], [0.0, 0.0])] {
        m.positions.push(p);
        m.normals.push([0.0, 0.0, 1.0]);
        m.tangents.push([1.0, 0.0, 0.0, 1.0]);
        m.uvs.push(uv);
        m.colors.push([1.0; 4]);
    }
    m.indices = vec![0, 1, 2, 0, 2, 3];
    m
}

// Mesa's Vulkan driver crashes (SIGSEGV) when several devices are created/dropped concurrently in one process,
// so GPU tests serialise on this lock (held by the guard returned from `setup`).
static GPU_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn setup(w: u32, h: u32) -> Option<(std::sync::MutexGuard<'static, ()>, Gpu, Renderer)> {
    let guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return None;
        }
    };
    let r = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, RenderSettings::preset(QualityPreset::High));
    Some((guard, gpu, r))
}

fn light() -> [Light; 1] {
    [Light { pos: Vec3::new(1.0, 1.0, 2.0), radius: 6.0, color: [1.0, 0.8, 0.6], intensity: 10.0, kind: LightKind::Point, casts_shadow: false }]
}

fn frame<'a>(instances: &'a [MeshInstance], ui: &'a UiDrawList, lines: &'a [DebugLine], lights: &'a [Light]) -> RenderFrame<'a> {
    RenderFrame {
        camera: Camera::look_at(Vec3::new(0.0, 0.0, 3.0), Vec3::ZERO, 1.0),
        time: 0.0,
        dt: 1.0 / 60.0,
        env: Environment::default(),
        instances,
        lights,
        particles: &[],
        decals: &[],
        lines,
        ui,
        water: &[],
        grass: None,
        impostors: &[],
    }
}

#[test]
fn renders_a_lit_quad_without_validation_errors() {
    let Some((_g, gpu, mut r)) = setup(160, 120) else { return };
    let tex = |k, c| TextureData::solid(16, 16, k, c);
    let (a, n, o) = (tex(TextureKind::Srgb, [200, 200, 200, 255]), tex(TextureKind::Linear, [128, 128, 255, 255]), tex(TextureKind::Linear, [255, 128, 0, 128]));
    let mat = r.create_material(&MaterialDesc::standard(&a, &n, &o));
    let mesh = r.upload_mesh(&quad());
    let inst = [MeshInstance::new(mesh, mat, Mat4::from_scale_rotation_translation(Vec3::splat(2.0), Quat::IDENTITY, Vec3::ZERO))];
    let ui = UiDrawList::default();
    let lines = [DebugLine { a: Vec3::new(-1.0, 0.0, 0.1), b: Vec3::new(1.0, 0.0, 0.1), color: [1.0, 0.0, 0.0, 1.0] }];
    let (px, stats) = r.render_to_rgba8_with_stats(&frame(&inst, &ui, &lines, &light()));
    assert_eq!(px.len(), 160 * 120 * 4);
    let centre = &px[((60 * 160 + 80) * 4) as usize..][..3];
    assert!(centre.iter().any(|&c| c > 20), "centre pixel should be lit, got {centre:?}");
    assert!(stats.draw_calls >= 4, "{stats:?}");
    assert_eq!(stats.instances_drawn, 1);
    assert_eq!(gpu.errors(), 0);
}

#[test]
fn every_quality_preset_and_debug_view_runs() {
    let Some((_g, gpu, mut r)) = setup(96, 64) else { return };
    let t = TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255]);
    let mat = r.create_material(&MaterialDesc::standard(&t, &t, &t));
    let mesh = r.upload_mesh_lods(&[&quad(), &quad()]);
    let inst = [MeshInstance::new(mesh, mat, Mat4::IDENTITY)];
    let ui = UiDrawList::default();
    for p in QualityPreset::ALL {
        for v in DebugView::ALL {
            let mut s = RenderSettings::preset(p);
            s.debug_view = v;
            r.set_settings(s);
            let _ = r.render_to_rgba8(&frame(&inst, &ui, &[], &light()));
        }
    }
    assert_eq!(gpu.errors(), 0);
}

#[test]
fn ui_draw_list_renders() {
    let Some((_g, gpu, mut r)) = setup(64, 64) else { return };
    let mut ui = UiDrawList::default();
    for (x, y) in [(8.0, 8.0), (40.0, 8.0), (40.0, 40.0), (8.0, 40.0)] {
        ui.vertices.push(UiVertex { pos: [x, y], uv: [0.0, 0.0], color: [255, 0, 0, 255] });
    }
    ui.indices = vec![0, 1, 2, 0, 2, 3];
    ui.commands.push(UiCmd { index_start: 0, index_count: 6, clip: [0, 0, 64, 64], texture: UiTexture::Solid });
    let px = r.render_to_rgba8(&frame(&[], &ui, &[], &[]));
    let p = &px[((20 * 64 + 20) * 4) as usize..][..3];
    assert!(p[0] > 200 && p[1] < 40, "UI quad should be red, got {p:?}");
    assert_eq!(gpu.errors(), 0);
}

#[test]
fn cull_sort_upload_20k_instances_cpu_time() {
    let Some((_g, _gpu, mut r)) = setup(64, 64) else { return };
    let t = TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255]);
    let mat = r.create_material(&MaterialDesc::standard(&t, &t, &t));
    let meshes: Vec<MeshId> = (0..16).map(|_| r.upload_mesh(&quad())).collect();
    let mut inst = Vec::new();
    for i in 0..20_000u32 {
        let (x, z) = ((i % 200) as f32 - 100.0, (i / 200) as f32 * -1.0 - 3.0);
        inst.push(MeshInstance::new(meshes[(i % 16) as usize], mat, Mat4::from_translation(Vec3::new(x, 0.0, z))));
    }
    let ui = UiDrawList::default();
    let lt = light();
    let f = frame(&inst, &ui, &[], &lt);
    let _ = r.render_to_rgba8(&f); // warm
    let stats = r.render_to_rgba8_with_stats(&f).1;
    let cull = stats.passes.iter().find(|p| p.name == pass_names::CULL).unwrap().cpu_ms;
    eprintln!("20k instances: cull+sort+upload = {cull:.3} ms, drawn {} culled {} batches {}", stats.instances_drawn, stats.instances_culled, stats.batches);
    assert!(stats.instances_culled > 0 && stats.instances_drawn > 0);
    assert!(cull < 25.0, "cull+sort+upload too slow: {cull} ms");
}

/// Imported materials (game shell, wave 3): a hero material with textures of an odd, non-square size and a factor-only material
/// both render without validation errors, and each shows its own colour (red albedo vs green base colour factor).
#[test]
fn imported_hero_and_factor_only_materials_render() {
    let Some((_g, gpu, mut r)) = setup(160, 120) else { return };
    let mesh = r.upload_mesh(&quad());
    let red = TextureData::solid(100, 60, TextureKind::Srgb, [200, 20, 20, 255]);
    let flat_n = TextureData::solid(100, 60, TextureKind::Linear, [128, 128, 255, 255]);
    let orm = TextureData::solid(100, 60, TextureKind::Linear, [255, 200, 0, 128]);
    r.reserve_hero_materials(1);
    let mut hero = ImportedMaterialDesc::factors([1.0; 4], 1.0, 1.0);
    hero.albedo = Some(&red);
    hero.normal = Some(&flat_n);
    hero.orm = Some(&orm);
    let hero_id = r.create_imported_material(&hero);
    let green_id = r.create_imported_material(&ImportedMaterialDesc::factors([0.05, 0.6, 0.05, 1.0], 0.6, 0.0));
    assert_ne!(hero_id, green_id);
    let st = r.texture_stats();
    assert_eq!((st.hero_layers, st.hero_size), (1, 128), "100x60 rounds up to a 128 px hero array");
    let t = |x: f32| Mat4::from_rotation_translation(Quat::IDENTITY, Vec3::new(x, 0.0, 0.0));
    let instances = [MeshInstance::new(mesh, hero_id, t(-0.7)), MeshInstance::new(mesh, green_id, t(0.7))];
    let ui = UiDrawList::default();
    let lights = light();
    let mut px = Vec::new();
    for _ in 0..3 {
        px = r.render_to_rgba8(&frame(&instances, &ui, &[], &lights));
    }
    let at = |x: usize, y: usize| &px[(y * 160 + x) * 4..(y * 160 + x) * 4 + 3];
    let (left, right) = (at(40, 60), at(120, 60));
    assert!(left[0] as i32 > left[1] as i32 + 20, "hero quad is red: {left:?}");
    assert!(right[1] as i32 > right[0] as i32 + 20, "factor-only quad is green: {right:?}");
    assert_eq!(gpu.errors(), 0);
}
