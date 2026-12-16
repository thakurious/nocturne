//! Foliage material acceptance tests (docs/wave4/W8-foliage-materials.md, F2 to F8): headless GPU.
//! All tests in this file serialise on `GPU_LOCK` because the Mesa driver crashes when several devices are live.

use glam::{Mat4, Quat, Vec2, Vec3};
use nocturne_core::{MeshData, TextureData, TextureKind};
use nocturne_render::culling::{CullContext, CullView, MaterialVariant};
use nocturne_render::layouts::BindLayouts;
use nocturne_render::resources::{MaterialTable, MeshPool};
use nocturne_render::*;

static GPU_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn setup(w: u32, h: u32, settings: RenderSettings) -> Option<(std::sync::MutexGuard<'static, ()>, Gpu, Renderer)> {
    let guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return None;
        }
    };
    let r = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, settings);
    Some((guard, gpu, r))
}

fn test_settings(view: DebugView) -> RenderSettings {
    let mut s = RenderSettings::preset(QualityPreset::High);
    s.taa = false;
    s.auto_exposure = false;
    s.bloom = false;
    s.sharpen = 0.0;
    s.post.grain = 0.0;
    s.post.vignette = 0.0;
    s.post.bloom_strength = 0.0;
    s.post.contrast = 1.0;
    s.post.saturation = 1.0;
    s.post.tonemapper = Tonemapper::Neutral;
    s.material = MaterialSettings::default();
    s.contact_shadows = Level::Off;
    s.gtao_quality = Level::Off;
    s.debug_view = view;
    s
}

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

fn disc_texture(size: u32, radius: f32) -> TextureData {
    let mut t = TextureData::new(size, size, TextureKind::Srgb);
    for y in 0..size {
        for x in 0..size {
            let u = (x as f32 + 0.5) / size as f32 - 0.5;
            let v = (y as f32 + 0.5) / size as f32 - 0.5;
            let a = if (u * u + v * v).sqrt() <= radius { 255 } else { 0 };
            t.put(x, y, [255, 255, 255, a]);
        }
    }
    t
}

fn flat_normal() -> TextureData {
    TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255])
}

/// Imported (hero-array) material with an albedo texture, flat normal and factor roughness 1 / metallic 0.
fn imported_mat(r: &mut Renderer, albedo: &TextureData, alpha_cutoff: Option<f32>, double_sided: bool, base: [f32; 4]) -> MaterialId {
    let n = flat_normal();
    let mut d = ImportedMaterialDesc::factors(base, 1.0, 0.0);
    d.albedo = Some(albedo);
    d.normal = Some(&n);
    d.alpha_cutoff = alpha_cutoff;
    d.double_sided = double_sided;
    r.create_imported_material(&d)
}

fn tiling_mat(r: &mut Renderer, rgba: [u8; 4], alpha_cutoff: Option<f32>, double_sided: bool) -> MaterialId {
    let a = TextureData::solid(8, 8, TextureKind::Srgb, rgba);
    let n = flat_normal();
    let o = TextureData::solid(8, 8, TextureKind::Linear, [255, 255, 0, 128]);
    let mut d = MaterialDesc::standard(&a, &n, &o);
    d.metallic = 0.0;
    d.roughness = 1.0;
    d.alpha_cutoff = alpha_cutoff;
    d.double_sided = double_sided;
    r.create_material(&d)
}

fn inst(mesh: MeshId, material: MaterialId, transform: Mat4, flags: InstanceFlags) -> MeshInstance {
    let mut i = MeshInstance::new(mesh, material, transform);
    i.flags = flags;
    i
}

fn render(r: &mut Renderer, camera: Camera, env: Environment, time: f32, instances: &[MeshInstance], frames: u32) -> Vec<u8> {
    let ui = UiDrawList::default();
    let mut px = Vec::new();
    for i in 0..frames {
        let f = RenderFrame {
            camera,
            time: time + i as f32 / 60.0,
            dt: 1.0 / 60.0,
            env,
            instances,
            lights: &[],
            particles: &[],
            decals: &[],
            lines: &[],
            ui: &ui,
            water: &[],
            grass: None,
            impostors: &[],
        };
        px = r.render_to_rgba8(&f);
    }
    px
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Display luma decoded back to linear light.
fn lin_luma(px: &[u8], w: u32, x: u32, y: u32) -> f32 {
    let i = ((y * w + x) * 4) as usize;
    let r = srgb_to_linear(px[i] as f32 / 255.0);
    let g = srgb_to_linear(px[i + 1] as f32 / 255.0);
    let b = srgb_to_linear(px[i + 2] as f32 / 255.0);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn mean_lin_region(px: &[u8], w: u32, _h: u32, x0: u32, y0: u32, x1: u32, y1: u32) -> f32 {
    let mut sum = 0.0f32;
    let mut n = 0u32;
    for y in y0..y1 {
        for x in x0..x1 {
            sum += lin_luma(px, w, x, y);
            n += 1;
        }
    }
    sum / n as f32
}

fn bright_pixels(px: &[u8], channel_threshold: u8) -> u32 {
    px.chunks_exact(4).filter(|p| p[0] > channel_threshold || p[1] > channel_threshold || p[2] > channel_threshold).count() as u32
}

#[test]
fn f2_cutout_coverage_near_and_far() {
    let Some((_guard, gpu, mut r)) = setup(512, 512, test_settings(DebugView::Albedo)) else { return };
    r.reserve_hero_materials(2);
    let disc = disc_texture(256, 0.4);
    let full = TextureData::solid(256, 256, TextureKind::Srgb, [255, 255, 255, 255]);
    let cut = imported_mat(&mut r, &disc, Some(0.5), false, [1.0; 4]);
    let opaque = imported_mat(&mut r, &full, None, false, [1.0; 4]);
    let mesh = r.upload_mesh(&quad());
    let env = Environment::at_time(12.0);
    for (dist, (lo, hi)) in [(2.0f32, (47.0f32, 54.0f32)), (40.0, (40.0, 60.0))] {
        let camera = Camera::look_at(Vec3::new(0.0, 0.0, dist), Vec3::ZERO, 0.6);
        let cut_inst = [inst(mesh, cut, Mat4::IDENTITY, InstanceFlags::NONE)];
        let full_inst = [inst(mesh, opaque, Mat4::IDENTITY, InstanceFlags::NONE)];
        let px_cut = render(&mut r, camera, env, 0.0, &cut_inst, 1);
        let px_full = render(&mut r, camera, env, 0.0, &full_inst, 1);
        let n_cut = bright_pixels(&px_cut, 100);
        let n_full = bright_pixels(&px_full, 100);
        let share = 100.0 * n_cut as f32 / n_full.max(1) as f32;
        eprintln!("F2 {dist} m: cutout {n_cut} / opaque {n_full} = {share:.2}%");
        assert!(n_full > 100, "opaque reference square too small: {n_full} px");
        assert!(share >= lo && share <= hi, "F2 at {dist} m: coverage {share:.2}% outside {lo}..{hi}%");
    }
    assert_eq!(gpu.errors(), 0);
}

#[test]
fn f3_cutout_shadow_is_disc_shaped() {
    let Some((_guard, gpu, mut r)) = setup(512, 512, test_settings(DebugView::SunShadow)) else { return };
    r.reserve_materials(4);
    r.reserve_hero_materials(2);
    let ground = tiling_mat(&mut r, [180, 170, 150, 255], None, false);
    let disc = disc_texture(256, 0.4);
    let full = TextureData::solid(256, 256, TextureKind::Srgb, [255, 255, 255, 255]);
    let cut = imported_mat(&mut r, &disc, Some(0.5), false, [1.0; 4]);
    let opaque = imported_mat(&mut r, &full, None, false, [1.0; 4]);
    let mesh = r.upload_mesh(&quad());
    let env = {
        let mut e = Environment::at_time(12.0);
        e.sun_dir = Vec3::new(0.4, 0.75, 0.5).normalize();
        e.sun_illuminance = Vec3::splat(3.0);
        e.cloud_coverage = 0.0;
        e
    };
    let camera = Camera::look_at(Vec3::new(0.0, 7.0, 1.4), Vec3::new(-0.25, 0.0, -0.3), 0.6);
    let ground_xf = Mat4::from_scale_rotation_translation(Vec3::new(30.0, 30.0, 1.0), Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2), Vec3::ZERO);
    let square_xf = Mat4::from_translation(Vec3::new(0.0, 0.5, 0.0));
    let base = [inst(mesh, ground, ground_xf, InstanceFlags::CAST_SHADOW)];
    let mut with_cut = base.to_vec();
    with_cut.push(inst(mesh, cut, square_xf, InstanceFlags::CAST_SHADOW));
    let mut with_full = base.to_vec();
    with_full.push(inst(mesh, opaque, square_xf, InstanceFlags::CAST_SHADOW));
    let px_cut = render(&mut r, camera, env, 0.0, &with_cut, 3);
    let px_full = render(&mut r, camera, env, 0.0, &with_full, 3);
    // Full quad silhouette mask so ground visible through the cut-out holes (behind the leaf) does not count.
    let mut albedo = test_settings(DebugView::Albedo);
    albedo.shadows.cascades = 0;
    r.set_settings(albedo);
    let square_only = [inst(mesh, opaque, square_xf, InstanceFlags::NONE)];
    let px_mask = render(&mut r, camera, env, 0.0, &square_only, 1);
    let dark = |px: &[u8]| -> u32 {
        let mut n = 0;
        for y in 0..512u32 {
            for x in 0..512u32 {
                let i = ((y * 512 + x) * 4) as usize;
                let in_square = px_mask[i] > 100 || px_mask[i + 1] > 100 || px_mask[i + 2] > 100;
                if !in_square && lin_luma(px, 512, x, y) < 0.25 {
                    n += 1;
                }
            }
        }
        n
    };
    let (d_cut, d_full) = (dark(&px_cut), dark(&px_full));
    let ratio = 100.0 * d_cut as f32 / d_full.max(1) as f32;
    eprintln!("F3 shadowed pixels outside square: cutout {d_cut} / opaque {d_full} = {ratio:.2}%");
    assert!(d_full > 200, "opaque shadow too small: {d_full} px");
    assert!(ratio >= 42.0 && ratio <= 58.0, "F3 shadow area ratio {ratio:.2}% outside 42..58%");
    assert_eq!(gpu.errors(), 0);
}

#[test]
fn f4_cutout_holes_show_ground_and_ground_depth() {
    let Some((_guard, gpu, mut r)) = setup(256, 256, test_settings(DebugView::Albedo)) else { return };
    r.reserve_materials(4);
    r.reserve_hero_materials(1);
    let ground = tiling_mat(&mut r, [220, 20, 20, 255], None, false);
    let disc = disc_texture(256, 0.4);
    let cut = imported_mat(&mut r, &disc, Some(0.5), false, [0.05, 0.8, 0.05, 1.0]);
    let mesh = r.upload_mesh(&quad());
    let camera = Camera::look_at(Vec3::new(0.0, 0.0, 2.0), Vec3::ZERO, 0.6);
    let env = Environment::at_time(12.0);
    let ground_xf = Mat4::from_scale_rotation_translation(Vec3::new(4.0, 4.0, 1.0), Quat::IDENTITY, Vec3::new(0.0, 0.0, -1.0));
    let ground_inst = [inst(mesh, ground, ground_xf, InstanceFlags::NONE)];
    let both = [inst(mesh, ground, ground_xf, InstanceFlags::NONE), inst(mesh, cut, Mat4::IDENTITY, InstanceFlags::NONE)];
    let px = render(&mut r, camera, env, 0.0, &both, 1);
    // NDC (0.65, 0.65) is inside the square but outside the 0.4-radius disc.
    let hx = ((0.65 * 0.5 + 0.5) * 256.0) as u32;
    let hy = ((0.65 * 0.5 + 0.5) * 256.0) as u32;
    let hole = &px[((hy * 256 + hx) * 4) as usize..][..3];
    let centre = &px[((128 * 256 + 128) * 4) as usize..][..3];
    eprintln!("F4 hole pixel {hole:?}, centre pixel {centre:?}");
    assert!(hole[0] > hole[1] * 2 && hole[0] > hole[2] * 2, "hole should show the red ground: {hole:?}");
    assert!(centre[1] > centre[0] * 2, "disc centre should show the green square: {centre:?}");
    // Same pixels under DebugView::Depth must have the ground's depth.
    let mut depth_settings = test_settings(DebugView::Depth);
    depth_settings.shadows.cascades = 0;
    r.set_settings(depth_settings);
    let px_with = render(&mut r, camera, env, 0.0, &both, 1);
    let px_ground = render(&mut r, camera, env, 0.0, &ground_inst, 1);
    let at = |p: &[u8]| -> [u8; 3] {
        let i = ((hy * 256 + hx) * 4) as usize;
        [p[i], p[i + 1], p[i + 2]]
    };
    eprintln!("F4 depth at hole: with square {:?}, ground only {:?}", at(&px_with), at(&px_ground));
    assert_eq!(at(&px_with), at(&px_ground), "hole pixel must carry the ground's depth");
    assert_eq!(gpu.errors(), 0);
}

#[test]
fn f5_two_sided_seen_from_behind_matches_front_and_one_sided_back_is_culled() {
    let Some((_guard, gpu, mut r)) = setup(256, 256, test_settings(DebugView::DirectOnly)) else { return };
    let mut s = test_settings(DebugView::DirectOnly);
    s.shadows.cascades = 0;
    r.set_settings(s);
    r.reserve_hero_materials(2);
    let tex = TextureData::solid(64, 64, TextureKind::Srgb, [255, 255, 255, 255]);
    let one = imported_mat(&mut r, &tex, None, false, [1.0; 4]);
    let two = imported_mat(&mut r, &tex, None, true, [1.0; 4]);
    let mesh = r.upload_mesh(&quad());
    let mut env = Environment::at_time(12.0);
    env.sun_dir = Vec3::new(0.25, 0.35, 0.9).normalize();
    env.sun_illuminance = Vec3::splat(3.0);
    env.cloud_coverage = 0.0;
    let camera = Camera::look_at(Vec3::new(0.0, 0.0, 2.0), Vec3::ZERO, 0.6);
    let front = [inst(mesh, one, Mat4::IDENTITY, InstanceFlags::NONE)];
    let back_two = [inst(mesh, two, Mat4::from_rotation_y(std::f32::consts::PI), InstanceFlags::NONE)];
    let back_one = [inst(mesh, one, Mat4::from_rotation_y(std::f32::consts::PI), InstanceFlags::NONE)];
    let px_front = render(&mut r, camera, env, 0.0, &front, 1);
    let px_back_two = render(&mut r, camera, env, 0.0, &back_two, 1);
    let px_back_one = render(&mut r, camera, env, 0.0, &back_one, 1);
    let m_front = mean_lin_region(&px_front, 256, 256, 64, 64, 192, 192);
    let m_back_two = mean_lin_region(&px_back_two, 256, 256, 64, 64, 192, 192);
    let m_back_one = mean_lin_region(&px_back_one, 256, 256, 64, 64, 192, 192);
    let ratio = m_back_two / m_front.max(1e-6);
    eprintln!("F5 brightness: front one-sided {m_front:.5}, back two-sided {m_back_two:.5} (ratio {ratio:.4}), back one-sided {m_back_one:.6}");
    assert!(m_front > 1e-3, "front square not lit: {m_front}");
    assert!((ratio - 1.0).abs() <= 0.05, "F5 two-sided back brightness ratio {ratio:.4} not within 5% of 1");
    assert!(m_back_one < 1e-4, "F5 one-sided square seen from behind should not be drawn: {m_back_one}");
    assert_eq!(gpu.errors(), 0);
}

#[test]
fn f6_two_sided_cutout_transmits_sunlight() {
    let Some((_guard, gpu, mut r)) = setup(256, 256, test_settings(DebugView::Lit)) else { return };
    let mut s = test_settings(DebugView::Lit);
    s.shadows.cascades = 0;
    r.set_settings(s);
    r.reserve_hero_materials(1);
    let tex = TextureData::solid(64, 64, TextureKind::Srgb, [255, 255, 255, 255]);
    let mat = imported_mat(&mut r, &tex, Some(0.5), true, [1.0; 4]);
    let mesh = r.upload_mesh(&quad());
    let mut env = Environment::at_time(12.0);
    env.sun_illuminance = Vec3::splat(10.0);
    env.cloud_coverage = 0.0;
    env.sky_zenith = Vec3::splat(0.002);
    env.sky_horizon = Vec3::splat(0.002);
    env.ground_ambient = Vec3::splat(0.002);
    env.ambient_fill = Vec3::splat(0.002);
    env.ambient_cube = [Vec3::splat(0.002); 6];
    let camera = Camera::look_at(Vec3::new(0.0, 0.0, 2.0), Vec3::ZERO, 0.6);
    let insts = [inst(mesh, mat, Mat4::IDENTITY, InstanceFlags::NONE)];
    let measure = |r: &mut Renderer, env: Environment, time: f32| -> f32 {
        let px = render(r, camera, env, time, &insts, 1);
        mean_lin_region(&px, 256, 256, 80, 80, 176, 176)
    };
    let env_back = {
        let mut e = env;
        e.sun_dir = Vec3::new(0.0, 0.2, -0.98).normalize();
        e
    };
    let env_front = {
        let mut e = env;
        e.sun_dir = Vec3::new(0.0, 0.2, 0.98).normalize();
        e
    };
    let l_trans = measure(&mut r, env_back, 0.0);
    nocturne_render::types::set_foliage_transmission_scale(0.0);
    let l_zero = measure(&mut r, env_back, 0.0);
    nocturne_render::types::set_foliage_transmission_scale(0.35);
    let l_front = measure(&mut r, env_front, 0.0);
    eprintln!("F6 luma: transmitted 0.35 {l_trans:.6}, factor 0 {l_zero:.6} (ratio {:.2}), sun-facing {l_front:.6} (fraction {:.3})", l_trans / l_zero.max(1e-9), l_trans / l_front.max(1e-9));
    assert!(l_zero > 0.0, "ambient baseline is black");
    assert!(l_trans >= 3.0 * l_zero, "F6 transmission only {:.2}x brighter than factor 0", l_trans / l_zero);
    assert!(l_trans < 0.5 * l_front, "F6 transmitted side {:.3} of sun-facing side should be under half", l_trans / l_front);
    assert_eq!(gpu.errors(), 0);
}

/// A small procedural pine-like tree: leaf cards with per-vertex wind weights rising from root (0) to tips (1).
fn pine_like_mesh() -> MeshData {
    let mut m = MeshData::default();
    let mut rng = nocturne_core::Rng::new(0x51A7);
    for layer in 0..8 {
        let y = 0.35 + layer as f32 * 0.22;
        let radius = 0.75 - layer as f32 * 0.07;
        let count = 10;
        for k in 0..count {
            let a = std::f32::consts::TAU * k as f32 / count as f32 + layer as f32 * 0.31;
            let dir = Vec3::new(a.cos(), 0.0, a.sin());
            let side = Vec3::new(-a.sin(), 0.0, a.cos());
            let centre = dir * radius + Vec3::new(0.0, y, 0.0);
            let half_w = 0.20;
            let tips = centre + dir * (0.28 + rng.range(0.0, 0.08));
            let positions = [centre - side * half_w, centre + side * half_w, tips, centre - dir * 0.05];
            let weights = [0.35 + layer as f32 * 0.07, 0.35 + layer as f32 * 0.07, 0.65 + layer as f32 * 0.045, 0.08];
            let base = m.positions.len() as u32;
            let n = (dir + Vec3::Y * 0.4).normalize();
            for (p, wgt) in positions.iter().zip(weights) {
                m.positions.push(p.to_array());
                m.normals.push(n.to_array());
                m.tangents.push([side.x, side.y, side.z, 1.0]);
                m.uvs.push([0.5, 0.5]);
                m.colors.push([1.0, 1.0, 1.0, wgt.clamp(0.0, 1.0)]);
            }
            for tri in [[0, 1, 2], [0, 2, 3], [1, 0, 3], [1, 3, 2]] {
                m.indices.extend(tri.iter().map(|&i| base + i));
            }
        }
    }
    m
}

#[test]
fn f7_wind_moves_tree_and_zero_wind_is_still() {
    let Some((_guard, gpu, mut r)) = setup(256, 256, test_settings(DebugView::Albedo)) else { return };
    let mut s = test_settings(DebugView::Albedo);
    s.shadows.cascades = 0;
    r.set_settings(s);
    r.reserve_hero_materials(1);
    let tex = TextureData::solid(32, 32, TextureKind::Srgb, [255, 255, 255, 255]);
    let mat = imported_mat(&mut r, &tex, Some(0.5), true, [1.0; 4]);
    let mesh = r.upload_mesh(&pine_like_mesh());
    let camera = Camera::look_at(Vec3::new(0.0, 1.2, 4.2), Vec3::new(0.0, 1.2, 0.0), 0.6);
    let mut env = Environment::at_time(12.0);
    env.cloud_coverage = 0.0;
    env.sun_illuminance = Vec3::splat(3.0);
    let flags = InstanceFlags::CAST_SHADOW | InstanceFlags::WIND;
    let insts = [inst(mesh, mat, Mat4::IDENTITY, flags)];
    env.wind = Vec2::new(8.0, 0.0);
    let a = render(&mut r, camera, env, 0.0, &insts, 1);
    let b = render(&mut r, camera, env, 0.5, &insts, 1);
    let covered: Vec<(usize, bool)> = a
        .chunks_exact(4)
        .zip(b.chunks_exact(4))
        .enumerate()
        .filter_map(|(i, (pa, pb))| {
            let on = pa[0] > 100 || pa[1] > 100 || pa[2] > 100 || pb[0] > 100 || pb[1] > 100 || pb[2] > 100;
            if !on {
                return None;
            }
            let diff = (0..3).map(|k| (pa[k] as i32 - pb[k] as i32).abs()).max().unwrap_or(0);
            Some((i, diff > 16))
        })
        .collect();
    let differing = covered.iter().filter(|(_, d)| *d).count();
    let share = 100.0 * differing as f32 / covered.len().max(1) as f32;
    eprintln!("F7 wind 8 m/s: {differing} / {} tree pixels differ = {share:.2}%", covered.len());
    assert!(covered.len() > 500, "synthetic tree covers too few pixels: {}", covered.len());
    assert!(share > 2.0, "F7 only {share:.2}% of tree pixels changed with wind 8 m/s");
    env.wind = Vec2::ZERO;
    let c = render(&mut r, camera, env, 0.0, &insts, 1);
    let d = render(&mut r, camera, env, 0.5, &insts, 1);
    let changed = c.chunks_exact(4).zip(d.chunks_exact(4)).filter(|(x, y)| x != y).count();
    eprintln!("F7 wind 0 m/s: {changed} pixels differ between times");
    assert_eq!(changed, 0, "F7 wind 0 renders should be identical");
    assert_eq!(gpu.errors(), 0);
}

#[test]
fn f8_variant_batching_switches_pipelines_once_per_variant() {
    let Some((_guard, gpu, _)) = setup(64, 64, test_settings(DebugView::Lit)) else { return };
    let device = &gpu.device;
    let queue = &gpu.queue;
    let layouts = BindLayouts::new(device);
    // 8 plants x (bark opaque two-sided + leaf cutout two-sided), plus an opaque ground and scale box.
    let make_scene = |forced_opaque: bool| -> (MeshPool, Vec<MeshInstance>, CullContext) {
        let mut pool = MeshPool::new(device);
        let mut table = MaterialTable::new(device, queue, &layouts.material, false);
        let mut mats = Vec::new();
        for _ in 0..8 {
            let leaf = {
                let mut d = ImportedMaterialDesc::factors([1.0; 4], 0.8, 0.0);
                d.alpha_cutoff = if forced_opaque { None } else { Some(0.43) };
                d.double_sided = !forced_opaque;
                table.create_imported(device, queue, &layouts.material, &d)
            };
            let bark = {
                let mut d = ImportedMaterialDesc::factors([0.4, 0.3, 0.2, 1.0], 0.9, 0.0);
                d.double_sided = !forced_opaque;
                table.create_imported(device, queue, &layouts.material, &d)
            };
            mats.push((bark, leaf));
        }
        let ground = table.create_imported(device, queue, &layouts.material, &ImportedMaterialDesc::factors([0.8, 0.7, 0.6, 1.0], 1.0, 0.0));
        let scale_box = table.create_imported(device, queue, &layouts.material, &ImportedMaterialDesc::factors([0.7, 0.7, 0.7, 1.0], 0.9, 0.0));
        let mesh = pool.upload(device, queue, &quad());
        let mut instances = Vec::new();
        for (i, (bark, leaf)) in mats.iter().enumerate() {
            let x = i as f32 * 2.0 - 7.0;
            instances.push(inst(mesh, *bark, Mat4::from_translation(Vec3::new(x, 1.0, 0.0)), InstanceFlags::CAST_SHADOW));
            instances.push(inst(mesh, *leaf, Mat4::from_translation(Vec3::new(x, 2.0, -0.5)), InstanceFlags::CAST_SHADOW));
        }
        instances.push(inst(mesh, ground, Mat4::from_scale_rotation_translation(Vec3::new(30.0, 30.0, 1.0), Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2), Vec3::new(0.0, 0.0, 0.0)), InstanceFlags::CAST_SHADOW));
        instances.push(inst(mesh, scale_box, Mat4::from_translation(Vec3::new(-10.0, 0.9, 0.0)), InstanceFlags::CAST_SHADOW));
        (pool, instances, CullContext::default())
    };
    let count_variants = |batches: &[nocturne_render::culling::DrawBatch]| -> Vec<MaterialVariant> {
        MaterialVariant::ALL.iter().copied().filter(|v| nocturne_render::culling::batches_for_variant(batches, *v).iter().next().is_some()).collect()
    };
    let view = CullView { frustum: None, eye: Vec3::new(0.0, 2.0, 20.0), forward: Vec3::NEG_Z, require: InstanceFlags::NONE, exclude: InstanceFlags::VIEWMODEL, lod_bias: 0.0, tan_half_fov: 0.0 };
    let (pool_f, inst_f, mut cull_f) = make_scene(false);
    let mut batches_f = Vec::new();
    cull_f.cull_sort_batch(&inst_f, &pool_f, &view, &mut batches_f);
    let variants_f = count_variants(&batches_f);
    let (mut _pool_o, inst_o, mut cull_o) = make_scene(true);
    let mut batches_o = Vec::new();
    cull_o.cull_sort_batch(&inst_o, &_pool_o, &view, &mut batches_o);
    let variants_o = count_variants(&batches_o);
    let switches_f = variants_f.len();
    let switches_o = variants_o.len();
    eprintln!(
        "F8 pipeline switches per pass: foliage scene {switches_f} ({variants_f:?}, {} batches), forced opaque {switches_o} ({variants_o:?}, {} batches)",
        batches_f.len(),
        batches_o.len()
    );
    assert_eq!(switches_o, 1, "opaque scene should bind only the opaque pipeline");
    assert!(switches_f <= switches_o + 3, "F8 foliage scene uses {switches_f} switches, over opaque + 3");
    // Batch lists are contiguous by variant, so each pass can bind every variant exactly once.
    for pair in batches_f.windows(2) {
        assert!(pair[0].variant <= pair[1].variant, "batches are not grouped by variant");
    }
    // Opaque batches stay first and unchanged in order compared with the forced-opaque scene.
    let opaque_f: Vec<_> = batches_f.iter().filter(|b| b.variant == MaterialVariant::Opaque).map(|b| (b.mesh, b.lod)).collect();
    let opaque_o: Vec<_> = batches_o.iter().map(|b| (b.mesh, b.lod)).collect();
    assert_eq!(opaque_f, opaque_o, "opaque batch order changed");
    assert_eq!(gpu.errors(), 0);
}
