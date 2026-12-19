//! W9-B2 GPU integration tests: 16-tile local shadow atlas + 3D volumetric froxel fog.
//!
//! Builds a focused night rainy alley calibration scene (wet puddle road, concrete walls, three opaque
//! shadow-blocking pillars, six shadowed overhead spot streetlamps, one shadowed point brazier and rain mist)
//! and verifies crisp 3D light cones, dark shadow wedges, zero light leaking through solid walls, and pass GPU
//! budgets at 1920x1200 High. All GPU tests serialise on GPU_LOCK (Mesa crashes with concurrent devices).

use glam::{Mat4, Vec2, Vec3};
use nocturne_core::{MeshData, TextureData, TextureKind};
use nocturne_render::*;
use std::path::Path;

static GPU_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn out_dir() -> std::path::PathBuf {
    std::env::var_os("NOCTURNE_TEST_OUT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("nocturne-tests/volumetric_shadows"))
}

fn base_settings(preset: QualityPreset) -> RenderSettings {
    let mut s = RenderSettings::preset(preset);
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
    s.gi_quality = Level::Off;
    s.clouds_quality = Level::Off;
    s.fog_quality = Level::Off;
    s.dynamic_resolution = false;
    s.shadows = ShadowSettings { size: 1024, cascades: 2, distance: 45.0 };
    s.volumetric_fog_quality = Level::High;
    s.ssr_quality = Level::High;
    s
}

fn setup(w: u32, h: u32, preset: QualityPreset) -> Option<(std::sync::MutexGuard<'static, ()>, Gpu, Renderer)> {
    let guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return None;
        }
    };
    let settings = base_settings(preset);
    let r = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, settings);
    Some((guard, gpu, r))
}

fn push_quad(m: &mut MeshData, p0: [f32; 3], p1: [f32; 3], p2: [f32; 3], p3: [f32; 3], normal: [f32; 3], tangent: [f32; 4]) {
    let base = m.positions.len() as u32;
    for p in [p0, p1, p2, p3] {
        m.positions.push(p);
        m.normals.push(normal);
        m.tangents.push(tangent);
        m.uvs.push([0.0, 0.0]);
        m.colors.push([1.0; 4]);
    }
    m.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

fn ground_quad(half: f32) -> MeshData {
    let mut m = MeshData::default();
    for (p, uv) in [
        ([-half, 0.0, half], [0.0, 0.0]),
        ([half, 0.0, half], [1.0, 0.0]),
        ([half, 0.0, -half], [1.0, 1.0]),
        ([-half, 0.0, -half], [0.0, 1.0]),
    ] {
        m.positions.push(p);
        m.normals.push([0.0, 1.0, 0.0]);
        m.tangents.push([1.0, 0.0, 0.0, 1.0]);
        m.uvs.push(uv);
        m.colors.push([1.0; 4]);
    }
    m.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    m
}

/// Solid box with CCW outward faces and base at y = 0, half extents 1 (scaled per instance).
fn unit_box() -> MeshData {
    let mut m = MeshData::default();
    push_quad(&mut m, [-1.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 2.0, 1.0], [-1.0, 2.0, 1.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0]);
    push_quad(&mut m, [1.0, 0.0, 1.0], [1.0, 0.0, -1.0], [1.0, 2.0, -1.0], [1.0, 2.0, 1.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0, 1.0]);
    push_quad(&mut m, [1.0, 0.0, -1.0], [-1.0, 0.0, -1.0], [-1.0, 2.0, -1.0], [1.0, 2.0, -1.0], [0.0, 0.0, -1.0], [-1.0, 0.0, 0.0, 1.0]);
    push_quad(&mut m, [-1.0, 0.0, -1.0], [-1.0, 0.0, 1.0], [-1.0, 2.0, 1.0], [-1.0, 2.0, -1.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 1.0]);
    push_quad(&mut m, [-1.0, 2.0, 1.0], [1.0, 2.0, 1.0], [1.0, 2.0, -1.0], [-1.0, 2.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0, 1.0]);
    m
}

fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

fn bumpy_asphalt_normal(size: u32) -> TextureData {
    let mut t = TextureData::new(size, size, TextureKind::Linear);
    let h = |x: i32, y: i32| -> f32 {
        let xi = x.rem_euclid(size as i32) as u32;
        let yi = y.rem_euclid(size as i32) as u32;
        let r = (hash_u32(xi.wrapping_mul(374_761_393) ^ yi.wrapping_mul(668_265_263)) & 0xffff) as f32 / 65535.0;
        let ripple = ((x as f32 * 0.9).sin() * (y as f32 * 1.3).cos()) * 0.25;
        r + ripple
    };
    for y in 0..size as i32 {
        for x in 0..size as i32 {
            let dx = h(x + 1, y) - h(x - 1, y);
            let dy = h(x, y + 1) - h(x, y - 1);
            let nx = -dx * 3.2;
            let ny = dy * 3.2;
            let inv = 1.0 / (nx * nx + ny * ny + 1.0).sqrt();
            let px = ((nx * inv * 0.5 + 0.5) * 255.0).clamp(0.0, 255.0) as u8;
            let py = ((ny * inv * 0.5 + 0.5) * 255.0).clamp(0.0, 255.0) as u8;
            t.put(x as u32, y as u32, [px, py, 255, 255]);
        }
    }
    t
}

fn make_material(r: &mut Renderer, albedo: [u8; 4], normal: &TextureData, rough: u8, metal: u8, emissive: [f32; 3], uv_scale: f32) -> MaterialId {
    let a = TextureData::solid(8, 8, TextureKind::Srgb, albedo);
    let o = TextureData::solid(8, 8, TextureKind::Linear, [255, rough, metal, 128]);
    let mut d = MaterialDesc::standard(&a, normal, &o);
    d.base_color = [1.0; 4];
    d.roughness = 1.0;
    d.metallic = 1.0;
    d.emissive = emissive;
    d.uv_scale = uv_scale;
    d.detail_strength = 0.0;
    r.create_material(&d)
}

fn alley_camera() -> Camera {
    Camera::look_at(Vec3::new(0.0, 2.0, 11.0), Vec3::new(0.0, 2.2, -2.5), 55f32.to_radians())
}

fn night_env() -> Environment {
    let mut env = Environment::at_time(0.0);
    let sky = Vec3::new(0.014, 0.015, 0.017);
    env.sky_zenith = sky;
    env.sky_horizon = sky * 1.35;
    env.ground_ambient = Vec3::new(0.0075, 0.0080, 0.0085);
    env.ambient_fill = Vec3::new(0.011, 0.0115, 0.012);
    env.ambient_cube = [Vec3::new(0.014, 0.015, 0.016); 6];
    env.fog_density = 0.0075;
    env
}

fn alley_lights() -> Vec<Light> {
    let cyan = [0.20, 0.82, 1.0];
    let amber = [1.0, 0.52, 0.16];
    let magenta = [1.0, 0.18, 0.72];
    let mut lights = Vec::new();
    let spots = [
        (Vec3::new(-2.0, 5.0, 5.5), cyan),
        (Vec3::new(2.0, 5.0, 5.5), amber),
        (Vec3::new(-2.0, 5.0, 1.5), magenta),
        (Vec3::new(2.0, 5.0, 1.5), cyan),
        (Vec3::new(-2.0, 5.0, -2.5), amber),
        (Vec3::new(2.0, 5.0, -2.5), magenta),
    ];
    for (i, (pos, color)) in spots.iter().enumerate() {
        let mut l = Light::spot(*pos, Vec3::new(0.0, -1.0, 0.0), 0.32, 0.84, *color, if i == 0 { 4.6 } else { 3.0 }, 14.0);
        l.casts_shadow = true;
        lights.push(l);
    }
    let mut brazier = Light::point(Vec3::new(0.2, 1.15, 2.2), [1.0, 0.40, 0.10], 3.0, 10.0);
    brazier.casts_shadow = true;
    lights.push(brazier);
    lights
}

fn build_alley(r: &mut Renderer) -> (Vec<MeshInstance>, Camera, Vec<Light>, Environment) {
    let flat_n = TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255]);
    let asphalt_n = bumpy_asphalt_normal(64);
    let asphalt = make_material(r, [58, 58, 62, 255], &asphalt_n, 238, 0, [0.0; 3], 7.0);
    let concrete = make_material(r, [72, 72, 76, 255], &flat_n, 214, 0, [0.0; 3], 2.0);
    let pillar = make_material(r, [82, 78, 74, 255], &flat_n, 200, 0, [0.0; 3], 2.0);
    let lamp_cyan = make_material(r, [0, 0, 0, 255], &flat_n, 255, 0, [0.035, 0.19, 0.25], 1.0);
    let lamp_amber = make_material(r, [0, 0, 0, 255], &flat_n, 255, 0, [0.24, 0.11, 0.02], 1.0);
    let lamp_magenta = make_material(r, [0, 0, 0, 255], &flat_n, 255, 0, [0.22, 0.025, 0.15], 1.0);
    let ember = make_material(r, [0, 0, 0, 255], &flat_n, 255, 0, [0.10, 0.032, 0.005], 1.0);

    let floor_mesh = r.upload_mesh(&ground_quad(32.0));
    let box_mesh = r.upload_mesh(&unit_box());
    let mut instances = vec![MeshInstance::new(floor_mesh, asphalt, Mat4::IDENTITY)];

    // Alley walls: concrete canyon left/right and a back wall closing the vista.
    let wall_xf = |s: Vec3, t: Vec3| Mat4::from_scale_rotation_translation(s, glam::Quat::IDENTITY, t);
    instances.push(MeshInstance::new(box_mesh, concrete, wall_xf(Vec3::new(0.55, 7.0, 24.0), Vec3::new(-5.4, 0.0, -1.0))));
    instances.push(MeshInstance::new(box_mesh, concrete, wall_xf(Vec3::new(0.55, 7.0, 24.0), Vec3::new(5.4, 0.0, -1.0))));
    instances.push(MeshInstance::new(box_mesh, concrete, wall_xf(Vec3::new(6.0, 7.0, 0.55), Vec3::new(0.0, 0.0, -13.5))));

    // Three opaque shadow-blocking pillars along the alley floor.
    let pillars = [
        (Vec3::new(0.9, 0.0, 3.4), Vec3::new(0.30, 2.4, 0.30)),
        (Vec3::new(-1.6, 0.0, -1.0), Vec3::new(0.34, 3.2, 0.34)),
        (Vec3::new(-0.5, 0.0, -5.8), Vec3::new(0.36, 3.4, 0.36)),
    ];
    for (pos, scale) in pillars {
        instances.push(MeshInstance::new(box_mesh, pillar, wall_xf(scale, pos)));
    }

    // Glowing lamp housings + a small ember stack for the point brazier.
    let lamps = [
        (Vec3::new(-2.0, 4.92, 5.5), lamp_cyan),
        (Vec3::new(2.0, 4.92, 5.5), lamp_amber),
        (Vec3::new(-2.0, 4.92, 1.5), lamp_magenta),
        (Vec3::new(2.0, 4.92, 1.5), lamp_cyan),
        (Vec3::new(-2.0, 4.92, -2.5), lamp_amber),
        (Vec3::new(2.0, 4.92, -2.5), lamp_magenta),
    ];
    for (pos, mat) in lamps {
        instances.push(MeshInstance::new(box_mesh, mat, wall_xf(Vec3::new(0.16, 0.08, 0.16), pos)));
    }
    instances.push(MeshInstance::new(box_mesh, ember, wall_xf(Vec3::new(0.16, 0.35, 0.16), Vec3::new(0.2, 0.35, 2.2))));

    (instances, alley_camera(), alley_lights(), night_env())
}

fn render(r: &mut Renderer, camera: Camera, env: Environment, time: f32, instances: &[MeshInstance], lights: &[Light]) -> (Vec<u8>, FrameStats) {
    let ui = UiDrawList::default();
    let frame = RenderFrame {
        camera,
        time,
        dt: 1.0 / 60.0,
        env,
        instances,
        lights,
        particles: &[],
        decals: &[],
        lines: &[],
        ui: &ui,
        water: &[],
        grass: None,
        impostors: &[],
    };
    r.render_to_rgba8_with_stats(&frame)
}

fn save_png(path: &Path, w: u32, h: u32, rgba: &[u8]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create capture directory");
    }
    let file = std::fs::File::create(path).expect("create PNG file");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().and_then(|mut wr| wr.write_image_data(rgba)).expect("write PNG");
}

fn luma(px: &[u8]) -> f32 {
    0.2126 * px[0] as f32 + 0.7152 * px[1] as f32 + 0.0722 * px[2] as f32
}

fn sample_luma(img: &[u8], w: usize, h: usize, cx: i32, cy: i32, rad: i32) -> f32 {
    let mut sum = 0.0f32;
    let mut n = 0.0f32;
    for y in (cy - rad).max(0)..=(cy + rad).min(h as i32 - 1) {
        for x in (cx - rad).max(0)..=(cx + rad).min(w as i32 - 1) {
            let i = (y as usize * w + x as usize) * 4;
            sum += luma(&img[i..i + 4]);
            n += 1.0;
        }
    }
    sum / n.max(1.0)
}

fn project_px(cam: &Camera, w: u32, h: u32, world: Vec3) -> Option<(i32, i32)> {
    let aspect = w as f32 / h as f32;
    let vp = cam.projection(aspect) * cam.view_matrix();
    let c = vp * world.extend(1.0);
    if c.w <= 1e-4 {
        return None;
    }
    let ndc = c.truncate() / c.w;
    let x = (ndc.x * 0.5 + 0.5) * w as f32;
    let y = (0.5 - ndc.y * 0.5) * h as f32;
    if x < 0.0 || x >= w as f32 || y < 0.0 || y >= h as f32 {
        return None;
    }
    Some((x as i32, y as i32))
}

#[test]
fn volumetric_cones_and_pillar_shadows_night_alley() {
    let (w, h) = (1280u32, 720u32);
    let Some((_guard, gpu, mut r)) = setup(w, h, QualityPreset::High) else { return };
    let (instances, cam, lights, env) = build_alley(&mut r);
    let weather = WeatherState::from_params(0.86, 0.0, 0.94, 0.86, 0.0).with_storm(Vec2::new(1.6, 0.8), 0.0028, Some(0.90));
    r.set_weather(&weather);
    let gpu_ok = gpu.errors();

    // Volumetric fog ON calibration frame.
    for f in 0..8 {
        let _ = render(&mut r, cam, env, 0.2 + f as f32 / 60.0, &instances, &lights);
    }
    let (on_img, st_on) = render(&mut r, cam, env, 0.4, &instances, &lights);
    assert_eq!(gpu.errors(), gpu_ok, "volumetric alley render must have zero wgpu validation errors");
    let cone_path = out_dir().join("volumetric_cones_and_shadows.png");
    save_png(&cone_path, w, h, &on_img);

    // Volumetric fog OFF comparison frame (same camera/weather/history reset).
    let mut settings_off = base_settings(QualityPreset::High);
    settings_off.volumetric_fog_quality = Level::Off;
    r.set_settings(settings_off);
    r.reset_history();
    for f in 0..4 {
        let _ = render(&mut r, cam, env, 0.6 + f as f32 / 60.0, &instances, &lights);
    }
    let (off_img, _) = render(&mut r, cam, env, 0.7, &instances, &lights);
    assert_eq!(gpu.errors(), gpu_ok, "volumetric fog Off comparison must have zero wgpu validation errors");

    // Cone brightness under a lamp's cone axis vs dark ambient air outside all cones.
    let cone_world = Vec3::new(-2.0, 2.6, 5.5);
    let dark_world = Vec3::new(-4.85, 4.5, 2.5);
    let cone_px = project_px(&cam, w, h, cone_world).expect("cone point projects into view");
    let dark_px = project_px(&cam, w, h, dark_world).expect("dark point projects into view");
    let cone_on = sample_luma(&on_img, w as usize, h as usize, cone_px.0, cone_px.1, 5);
    let cone_off = sample_luma(&off_img, w as usize, h as usize, cone_px.0, cone_px.1, 5);
    let dark_on = sample_luma(&on_img, w as usize, h as usize, dark_px.0, dark_px.1, 5);
    let dark_off = sample_luma(&off_img, w as usize, h as usize, dark_px.0, dark_px.1, 5);
    let cone_delta = (cone_on - cone_off).max(0.0);
    let dark_delta = (dark_on - dark_off).max(0.0);
    let mut brightened = 0usize;
    let mut max_delta = 0.0f32;
    for i in 0..(w * h) as usize {
        let d = luma(&on_img[i * 4..i * 4 + 4]) - luma(&off_img[i * 4..i * 4 + 4]);
        if d > 2.0 {
            brightened += 1;
        }
        max_delta = max_delta.max(d);
    }
    eprintln!(
        "volumetric fog cones: cone_on {:.2} cone_off {:.2} delta {:.2} | dark_on {:.2} dark_off {:.2} delta {:.2} | brightened {} max_delta {:.2}",
        cone_on, cone_off, cone_delta, dark_on, dark_off, dark_delta, brightened, max_delta
    );
    assert!(cone_delta > 6.0, "volumetric light cone under lamp must be measurably brighter than Off (delta {:.2})", cone_delta);
    assert!(cone_delta > dark_delta + 4.0, "cone must be brighter than dark ambient air outside cones ({:.2} vs {:.2})", cone_delta, dark_delta);
    assert!(brightened > (w * h) as usize / 80, "volumetric fog must visibly brighten cones ({})", brightened);

    // Pillar shadow attenuation: render the LocalOnly debug view with one streetlamp and compare the lit
    // ground beside the pillar with the shadowed ground behind it (point analytically derived from the lamp).
    let mut settings_shadow = base_settings(QualityPreset::High);
    settings_shadow.debug_view = DebugView::LocalOnly;
    settings_shadow.volumetric_fog_quality = Level::Off;
    settings_shadow.ssr_quality = Level::Off;
    r.set_settings(settings_shadow);
    r.reset_history();
    let only_spot = &lights[..1];
    for f in 0..4 {
        let _ = render(&mut r, cam, env, 0.8 + f as f32 / 60.0, &instances, only_spot);
    }
    let (shadow_img, _) = render(&mut r, cam, env, 0.9, &instances, only_spot);
    assert_eq!(gpu.errors(), gpu_ok, "local-shadow LocalOnly frame must have zero wgpu validation errors");
    // Lamp (-2, 5.0, 5.5) + pillar (0.9, 0..2.4, 3.4): shadow falls around ground (1.8, 0, 2.7).
    let lit_world = Vec3::new(-2.2, 0.02, 4.5);
    let shadow_world = Vec3::new(1.8, 0.02, 2.7);
    let lit_px = project_px(&cam, w, h, lit_world).expect("lit point in view");
    let sh_px = project_px(&cam, w, h, shadow_world).expect("shadow point in view");
    let lit_l = sample_luma(&shadow_img, w as usize, h as usize, lit_px.0, lit_px.1, 3);
    let sh_l = sample_luma(&shadow_img, w as usize, h as usize, sh_px.0, sh_px.1, 3);
    let ratio = sh_l / lit_l.max(0.5);
    eprintln!("local shadow pillar: lit_luma {:.2} shadow_luma {:.2} ratio {:.3}", lit_l, sh_l, ratio);
    assert!(lit_l > 15.0, "lit side of pillar must be clearly lit by the streetlamp ({:.2})", lit_l);
    assert!(ratio < 0.15, "local shadow behind pillar must attenuate below 0.15 of lit side: ratio {:.3}", ratio);

    // Pass scoping: the volumetric_fog scope must be timed when On.
    assert!(st_on.passes.iter().any(|p| p.name == pass_names::VOLUMETRIC_FOG), "volumetric_fog pass timing scope must be recorded");
    assert!(st_on.passes.iter().any(|p| p.name == pass_names::SHADOWS), "shadows pass timing scope must be recorded");
    // Spot-count sanity: all six spots + point brazier have shadow flags and fit in 16 tiles (6 + 6 = 12).
    assert_eq!(lights.iter().filter(|l| l.casts_shadow).count(), 7);
}

#[test]
fn shadow_atlas_has_zero_light_leak_through_solid_wall() {
    let (w, h) = (768u32, 432u32);
    let Some((_guard, gpu, mut r)) = setup(w, h, QualityPreset::High) else { return };
    let mut settings = base_settings(QualityPreset::High);
    settings.volumetric_fog_quality = Level::Off;
    settings.ssr_quality = Level::Off;
    r.set_settings(settings);

    let flat_n = TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255]);
    let wall_mat = make_material(&mut r, [80, 80, 84, 255], &flat_n, 214, 0, [0.0; 3], 1.0);
    let floor_mesh = r.upload_mesh(&ground_quad(20.0));
    let box_mesh = r.upload_mesh(&unit_box());
    let wall_xf = Mat4::from_scale_rotation_translation(Vec3::new(4.0, 5.0, 0.30), glam::Quat::IDENTITY, Vec3::new(0.0, 0.0, -2.0));
    let instances = vec![
        MeshInstance::new(floor_mesh, wall_mat, Mat4::IDENTITY),
        MeshInstance::new(box_mesh, wall_mat, wall_xf),
    ];
    let cam = Camera::look_at(Vec3::new(0.0, 1.9, 3.0), Vec3::new(0.0, 2.0, -2.0), 55f32.to_radians());
    // Dark room environment: moon/key off so the only potential light in the room is the bright lamp behind the wall.
    let mut env = night_env();
    env.sun_illuminance = Vec3::ZERO;
    env.moon_illuminance = Vec3::ZERO;
    env.sky_zenith = Vec3::splat(0.004);
    env.sky_horizon = Vec3::splat(0.005);
    env.ground_ambient = Vec3::splat(0.003);
    env.ambient_fill = Vec3::splat(0.004);
    env.ambient_cube = [Vec3::splat(0.004); 6];
    env.fog_density = 0.002;

    let mut bright_point = Light::point(Vec3::new(0.0, 2.5, -4.5), [1.0, 0.72, 0.42], 300.0, 16.0);
    bright_point.casts_shadow = true;
    let mut bright_spot = Light::spot(Vec3::new(0.0, 4.8, -5.0), Vec3::new(0.0, -0.6, 0.8), 0.25, 0.75, [0.35, 0.8, 1.0], 220.0, 18.0);
    bright_spot.casts_shadow = true;
    let lights = vec![bright_point, bright_spot];
    // Keep the leak check rain-free: the precipitation pass is a separate transparent effect.
    r.set_weather(&WeatherState::preset(WeatherPreset::Clear));

    for f in 0..5 {
        let _ = render(&mut r, cam, env, 0.2 + f as f32 / 60.0, &instances, &lights);
    }
    let (on_img, _) = render(&mut r, cam, env, 0.4, &instances, &lights);
    // Same frame with the bright lights removed (ambient-only reference, identical time).
    r.reset_history();
    for f in 0..3 {
        let _ = render(&mut r, cam, env, 0.2 + f as f32 / 60.0, &instances, &[]);
    }
    let (off_img, _) = render(&mut r, cam, env, 0.4, &instances, &[]);
    assert_eq!(gpu.errors(), 0, "shadow leak check frames must have zero wgpu validation errors");
    let path = out_dir().join("shadow_leak_check.png");
    save_png(&path, w, h, &on_img);

    // The wall back face fills the centre; the only bright lights are on the other side. The post pass's
    // per-frame triangular dither adds ±1-2 LSB noise, so integrate over the wall region: a real light bleed
    // would shift the signed mean by many 8-bit levels.
    let mut sum_on = [0.0f64; 3];
    let mut sum_off = [0.0f64; 3];
    let mut sum_abs = 0.0f64;
    let mut max_channel_diff = 0i32;
    let mut n = 0usize;
    for y in (h as usize * 18 / 100)..(h as usize * 80 / 100) {
        for x in (w as usize * 25 / 100)..(w as usize * 75 / 100) {
            let i = (y * w as usize + x) * 4;
            for c in 0..3 {
                let a = on_img[i + c] as i32;
                let b = off_img[i + c] as i32;
                sum_on[c] += a as f64;
                sum_off[c] += b as f64;
                let d = (a - b).abs();
                sum_abs += d as f64;
                max_channel_diff = max_channel_diff.max(d);
            }
            n += 1;
        }
    }
    let mean_delta = [0, 1, 2].map(|c| (sum_on[c] - sum_off[c]) / n.max(1) as f64);
    let mean_abs = sum_abs / (n.max(1) * 3) as f64;
    let on_mean = sample_luma(&on_img, w as usize, h as usize, (w / 2) as i32, (h * 45 / 100) as i32, 12);
    eprintln!(
        "shadow wall leak check: on_mean_luma {:.2} signed_mean_delta ({:.4}, {:.4}, {:.4}) mean_abs_channel_diff {:.4} max_channel_diff {}",
        on_mean, mean_delta[0], mean_delta[1], mean_delta[2], mean_abs, max_channel_diff
    );
    for c in 0..3 {
        assert!(mean_delta[c].abs() < 0.08, "light must not bleed through the solid wall: signed channel delta {:?}", mean_delta);
    }
    assert!(mean_abs < 2.0, "light must not bleed through the solid wall: mean abs channel diff {:.4}", mean_abs);
    assert!(max_channel_diff <= 8, "light must not bleed through the solid wall: max channel diff {}", max_channel_diff);
}

#[test]
fn volumetric_shadows_gpu_pass_timings_1920x1200_high() {
    let (w, h) = (1920u32, 1200u32);
    let Some((_guard, gpu, mut r)) = setup(w, h, QualityPreset::High) else { return };
    let (instances, cam, lights, env) = build_alley(&mut r);
    r.set_weather(&WeatherState::from_params(0.86, 0.0, 0.94, 0.86, 0.0).with_storm(Vec2::new(1.6, 0.8), 0.0028, Some(0.90)));
    r.set_sync_timings(true);
    for f in 0..10 {
        let _ = render(&mut r, cam, env, 0.2 + f as f32 / 60.0, &instances, &lights);
    }
    let names = [pass_names::SHADOWS, pass_names::VOLUMETRIC_FOG, pass_names::HIZ, pass_names::SSR];
    let mut samples: Vec<Vec<f32>> = vec![Vec::new(); names.len()];
    let mut last = FrameStats::default();
    for f in 0..6 {
        let (_, st) = render(&mut r, cam, env, 0.3 + f as f32 / 60.0, &instances, &lights);
        for (k, name) in names.iter().enumerate() {
            if let Some(p) = st.passes.iter().find(|p| p.name == *name) {
                if let Some(ms) = p.gpu_ms {
                    samples[k].push(ms);
                }
            }
        }
        last = st;
    }
    let median = |s: &mut Vec<f32>| -> Option<f32> {
        if s.is_empty() {
            return None;
        }
        s.sort_by(|a, b| a.total_cmp(b));
        Some(s[s.len() / 2])
    };
    let mut vals = [0.0f32; 4];
    for k in 0..names.len() {
        vals[k] = median(&mut samples[k]).unwrap_or(0.0);
    }
    assert_eq!(gpu.errors(), 0, "1920x1200 High volumetric/shadow timing frames must have zero wgpu validation errors");
    assert_eq!(last.render_size, (1536, 960), "High preset should render at 0.80 scale for the 1920x1200 benchmark");
    eprintln!(
        "Volumetric fog + local shadow atlas GPU cost @1920x1200 High (render {}x{}): shadows {:.3} ms, volumetric_fog {:.3} ms, hiz {:.3} ms, ssr {:.3} ms",
        last.render_size.0, last.render_size.1, vals[0], vals[1], vals[2], vals[3]
    );
    for (k, name) in names.iter().enumerate() {
        assert!(last.passes.iter().any(|p| p.name == *name), "renderer must record the '{}' pass timing scope", name);
        assert!(!samples[k].is_empty(), "pass '{}' must provide GPU ms timings", name);
    }
    assert!(vals[1] <= 1.4, "volumetric fog GPU pass budget exceeded: {:.3} ms > 1.4 ms", vals[1]);
    assert!(vals[0] <= 0.6, "shadow pass (cascades + 16-tile local atlas) GPU budget exceeded: {:.3} ms > 0.6 ms", vals[0]);
}
