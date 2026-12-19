//! W9-B3 GPU calibration tests: data-driven horizon skyglow, billowing under-lit clouds, filmic 3D
//! colour-grading LUT presets + split tone / halation, and puddle-shoreline softening.
//! All GPU tests serialise on GPU_LOCK (Mesa crashes with concurrent devices).

use glam::{Mat4, Quat, Vec2, Vec3};
use nocturne_core::{MeshData, TextureData, TextureKind};
use nocturne_render::*;
use std::path::Path;

static GPU_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn out_dir() -> std::path::PathBuf {
    std::env::var_os("NOCTURNE_TEST_OUT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("nocturne-tests/atmosphere_and_lut"))
}

fn base_settings() -> RenderSettings {
    let mut s = RenderSettings::preset(QualityPreset::High);
    s.render_scale = 1.0;
    s.taa = false;
    s.auto_exposure = false;
    s.bloom = false;
    s.sharpen = 0.0;
    s.post.grain = 0.0;
    s.post.vignette = 0.0;
    s.post.bloom_strength = 0.0;
    s.post.contrast = 1.0;
    s.post.saturation = 1.0;
    s.post.tonemapper = Tonemapper::AgX;
    s.post.color_grade = ColorGrade::default();
    s.material = MaterialSettings::default();
    s.contact_shadows = Level::Off;
    s.gtao_quality = Level::Off;
    s.gi_quality = Level::Off;
    s.clouds_quality = Level::Off;
    s.volumetric_fog_quality = Level::Off;
    s.ssr_quality = Level::Off;
    s.fog_quality = Level::High;
    s.shadows = ShadowSettings { size: 1024, cascades: 2, distance: 45.0 };
    s.dynamic_resolution = false;
    s
}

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

fn make_frame<'a>(
    camera: Camera,
    env: Environment,
    time: f32,
    instances: &'a [MeshInstance],
    lights: &'a [Light],
    ui: &'a UiDrawList,
) -> RenderFrame<'a> {
    RenderFrame {
        camera,
        time,
        dt: 1.0 / 60.0,
        env,
        instances,
        lights,
        particles: &[],
        decals: &[],
        lines: &[],
        ui,
        water: &[],
        grass: None,
        impostors: &[],
    }
}

fn render(
    r: &mut Renderer,
    camera: Camera,
    env: Environment,
    time: f32,
    instances: &[MeshInstance],
    lights: &[Light],
) -> (Vec<u8>, FrameStats) {
    let ui = UiDrawList::default();
    let frame = make_frame(camera, env, time, instances, lights, &ui);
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

fn luma_px(px: &[u8]) -> f32 {
    0.2126 * px[0] as f32 + 0.7152 * px[1] as f32 + 0.0722 * px[2] as f32
}

fn mean_luma(px: &[u8], w: usize, x0: usize, x1: usize, y0: usize, y1: usize) -> f32 {
    let mut sum = 0.0;
    let mut n = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y * w + x) * 4;
            sum += luma_px(&px[i..i + 4]);
            n += 1;
        }
    }
    sum / n.max(1) as f32
}

fn push_quad(
    m: &mut MeshData,
    p0: [f32; 3],
    p1: [f32; 3],
    p2: [f32; 3],
    p3: [f32; 3],
    normal: [f32; 3],
    tangent: [f32; 4],
) {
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
    m.indices = vec![0, 1, 2, 0, 2, 3];
    m
}

/// Solid box spanning x/z in [-1, 1] and y in [0, 2] (base at y = 0), CCW outward faces.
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

fn neon_material(r: &mut Renderer, flat_n: &TextureData, emissive: [f32; 3]) -> MaterialId {
    make_material(r, [0, 0, 0, 255], flat_n, 255, 0, emissive, 1.0)
}

/// Night city vista: wet puddle street, dark skyline silhouettes with emissive neon accents, and shadowed
/// overhead street spots that carve visible volumetric cones through the rain mist.
fn build_city(r: &mut Renderer) -> (Vec<MeshInstance>, Camera, Vec<Light>) {
    let flat_n = TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255]);
    let asphalt_n = bumpy_asphalt_normal(64);
    let asphalt = make_material(r, [38, 39, 43, 255], &asphalt_n, 238, 0, [0.0; 3], 6.5);
    let concrete = make_material(r, [30, 32, 38, 255], &flat_n, 214, 0, [0.0; 3], 2.0);
    let concrete_dark = make_material(r, [20, 22, 27, 255], &flat_n, 226, 0, [0.0; 3], 2.0);
    let cyan = neon_material(r, &flat_n, [0.030, 0.150, 0.220]);
    let magenta = neon_material(r, &flat_n, [0.230, 0.022, 0.170]);
    let amber = neon_material(r, &flat_n, [0.270, 0.115, 0.020]);

    let floor_mesh = r.upload_mesh(&ground_quad(42.0));
    let box_mesh = r.upload_mesh(&unit_box());
    let trs = |s: Vec3, t: Vec3| Mat4::from_scale_rotation_translation(s, Quat::IDENTITY, t);

    let mut instances = vec![MeshInstance::new(floor_mesh, asphalt, Mat4::IDENTITY)];

    // Skyline towers (dark silhouettes against the glowing horizon).
    let towers: &[(Vec3, Vec3, MaterialId)] = &[
        (Vec3::new(5.5, 10.5, 3.2), Vec3::new(-24.0, 0.0, -47.0), concrete_dark),
        (Vec3::new(3.2, 8.0, 2.4), Vec3::new(-13.5, 0.0, -39.0), concrete),
        (Vec3::new(2.8, 13.0, 2.6), Vec3::new(-4.0, 0.0, -57.0), concrete_dark),
        (Vec3::new(3.8, 9.6, 2.6), Vec3::new(7.0, 0.0, -43.0), concrete),
        (Vec3::new(4.2, 8.8, 3.0), Vec3::new(17.5, 0.0, -51.0), concrete_dark),
        (Vec3::new(4.8, 11.6, 3.2), Vec3::new(29.0, 0.0, -45.0), concrete_dark),
        (Vec3::new(7.5, 5.6, 3.6), Vec3::new(-36.0, 0.0, -38.0), concrete_dark),
        (Vec3::new(7.5, 5.0, 3.4), Vec3::new(40.0, 0.0, -38.0), concrete_dark),
    ];
    for (scale, pos, mat) in towers {
        instances.push(MeshInstance::new(box_mesh, *mat, trs(*scale, *pos)));
    }

    // Electric neon accents: vertical strips and horizontal bars on the tower faces.
    let accents: &[(Vec3, Vec3, MaterialId)] = &[
        (Vec3::new(0.16, 6.2, 0.10), Vec3::new(7.0, 8.2, -40.25), cyan),
        (Vec3::new(0.16, 4.4, 0.10), Vec3::new(4.9, 5.0, -40.25), amber),
        (Vec3::new(0.16, 7.0, 0.10), Vec3::new(-4.0, 11.0, -54.25), magenta),
        (Vec3::new(1.8, 0.18, 0.10), Vec3::new(-4.0, 6.0, -54.25), cyan),
        (Vec3::new(0.16, 5.0, 0.10), Vec3::new(-13.5, 6.0, -36.5), magenta),
        (Vec3::new(1.4, 0.16, 0.10), Vec3::new(17.5, 9.5, -47.85), amber),
        (Vec3::new(0.18, 6.5, 0.10), Vec3::new(29.0, 12.0, -41.65), cyan),
        (Vec3::new(2.0, 0.18, 0.10), Vec3::new(29.0, 6.5, -41.65), amber),
        (Vec3::new(1.8, 0.16, 0.10), Vec3::new(-24.0, 12.0, -43.65), magenta),
    ];
    for (scale, pos, mat) in accents {
        instances.push(MeshInstance::new(box_mesh, *mat, trs(*scale, *pos)));
    }

    // Overhead street-lamp housings (small glowing blocks) and shadow-casting spot lights.
    let lamp_defs: &[(Vec3, Vec3, [f32; 3], MaterialId, f32)] = &[
        (Vec3::new(-3.2, 5.1, 5.2), Vec3::new(0.0, -1.0, 0.0), [0.20, 0.82, 1.0], cyan, 3.8),
        (Vec3::new(3.2, 5.1, 5.2), Vec3::new(0.0, -1.0, 0.0), [1.0, 0.54, 0.18], amber, 2.6),
        (Vec3::new(-3.2, 5.1, 0.2), Vec3::new(0.0, -1.0, 0.0), [1.0, 0.18, 0.72], magenta, 2.8),
        (Vec3::new(3.2, 5.1, 0.2), Vec3::new(0.0, -1.0, 0.0), [0.20, 0.82, 1.0], amber, 2.3),
        (Vec3::new(-3.2, 5.1, -4.6), Vec3::new(0.0, -1.0, 0.0), [1.0, 0.54, 0.18], magenta, 2.5),
        (Vec3::new(3.2, 5.1, -4.6), Vec3::new(0.0, -1.0, 0.0), [1.0, 0.18, 0.72], cyan, 2.7),
    ];
    let mut lights = Vec::new();
    for (pos, dir, color, mat, intensity) in lamp_defs {
        let mut l = Light::spot(*pos, *dir, 0.24, 0.62, *color, *intensity, 11.0);
        l.casts_shadow = true;
        lights.push(l);
        instances.push(MeshInstance::new(
            box_mesh,
            *mat,
            trs(Vec3::new(0.28, 0.05, 0.28), *pos + Vec3::new(0.0, 0.22, 0.0)),
        ));
    }

    let cam = Camera::look_at(Vec3::new(0.0, 1.85, 10.5), Vec3::new(0.0, 7.4, -18.0), 60f32.to_radians());
    (instances, cam, lights)
}

fn city_env(glow_color: Vec3, glow_intensity: f32, glow_falloff: f32, cloud_coverage: f32) -> Environment {
    let mut env = Environment::at_time(0.0);
    // Moody night ambient (true moonless night order of magnitude, lifted a touch so silhouettes keep form).
    let sky = Vec3::new(0.0040, 0.0044, 0.0052);
    env.sky_zenith = sky;
    env.sky_horizon = sky * 1.35;
    env.ground_ambient = Vec3::new(0.0024, 0.0026, 0.0030);
    env.ambient_fill = Vec3::new(0.0030, 0.0032, 0.0036);
    env.ambient_cube = [Vec3::new(0.0038, 0.0040, 0.0044); 6];
    env.fog_density = 0.0010;
    // Overcast storm deck blocks the moon: keep cloud/key radiance low so city glow owns the sky.
    env.sun_illuminance *= 0.35;
    env.moon_illuminance *= 0.35;
    env.cloud_coverage = cloud_coverage;
    env.horizon_glow_color = glow_color;
    env.horizon_glow_intensity = glow_intensity;
    env.horizon_glow_falloff = glow_falloff;
    env
}

fn storm_weather() -> WeatherState {
    WeatherState::from_params(0.46, 0.0, 0.96, 0.90, 0.0).with_storm(Vec2::new(1.7, 0.8), 0.0007, Some(0.87))
}

fn capture_settings(grade: ColorGrade) -> RenderSettings {
    let mut s = base_settings();
    s.render_scale = 1.0;
    s.clouds_quality = Level::High;
    s.volumetric_fog_quality = Level::High;
    s.ssr_quality = Level::High;
    s.fog_quality = Level::High;
    s.shadows = ShadowSettings { size: 1024, cascades: 2, distance: 45.0 };
    s.bloom = true;
    s.sharpen = 0.14;
    s.post.bloom_strength = 0.050;
    s.post.vignette = 0.16;
    s.post.grain = 0.0;
    s.post.contrast = 1.06;
    s.post.saturation = 1.04;
    s.post.tonemapper = Tonemapper::AgX;
    s.post.color_grade = grade;
    s
}

fn build_identity_scene(r: &mut Renderer) -> (Vec<MeshInstance>, Camera, Environment) {
    // Colourful twilight scene with sky and a few lit surfaces so the LUT domain is exercised.
    let flat_n = TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255]);
    let warm = make_material(r, [196, 140, 84, 255], &flat_n, 210, 0, [0.0; 3], 1.0);
    let cyan = neon_material(r, &flat_n, [0.04, 0.20, 0.26]);
    let mesh = r.upload_mesh(&unit_box());
    let floor_mesh = r.upload_mesh(&ground_quad(30.0));
    let instances = vec![
        MeshInstance::new(floor_mesh, warm, Mat4::IDENTITY),
        MeshInstance::new(mesh, warm, Mat4::from_scale_rotation_translation(Vec3::new(2.0, 3.0, 2.0), Quat::IDENTITY, Vec3::new(-4.0, 0.0, -8.0))),
        MeshInstance::new(mesh, cyan, Mat4::from_scale_rotation_translation(Vec3::new(1.0, 2.5, 1.0), Quat::IDENTITY, Vec3::new(4.0, 0.0, -7.0))),
    ];
    let mut env = Environment::at_time(17.2);
    env.horizon_glow_color = Vec3::new(0.55, 0.30, 0.14);
    env.horizon_glow_intensity = 0.25;
    env.horizon_glow_falloff = 4.0;
    let cam = Camera::look_at(Vec3::new(0.0, 1.8, 8.0), Vec3::new(0.0, 3.2, -8.0), 58f32.to_radians());
    (instances, cam, env)
}

#[test]
fn neutral_lut_is_identity_within_half_lsb_mae() {
    // Two renderers on the same GPU, stepped through identical call sequences so TPDF dither and temporal
    // state are frame-for-frame identical; only the Neutral LUT vs disabled grade differs.
    let Some((_guard, gpu, mut r_off)) = setup(480, 270, base_settings()) else { return };
    let mut s_off = base_settings();
    s_off.post.color_grade.lut_strength = 0.0;
    let mut s_on = base_settings();
    s_on.post.color_grade.lut_strength = 1.0;
    r_off.set_settings(s_off);
    let mut r_on = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, 480, 270, s_on);
    r_on.set_color_lut_preset(ColorLutPreset::Neutral);
    let (instances_off, cam, env) = build_identity_scene(&mut r_off);
    let (instances_on, _, _) = build_identity_scene(&mut r_on);

    let _ = render(&mut r_off, cam, env, 0.1, &instances_off, &[]);
    let _ = render(&mut r_on, cam, env, 0.1, &instances_on, &[]);
    let (px_off, st_off) = render(&mut r_off, cam, env, 0.2, &instances_off, &[]);
    let (px_on, _) = render(&mut r_on, cam, env, 0.2, &instances_on, &[]);
    assert!(st_off.passes.iter().any(|p| p.name == pass_names::POST));
    assert_eq!(gpu.errors(), 0, "Neutral LUT render must have zero wgpu validation errors");

    let n = (px_off.len() / 4).min(px_on.len() / 4);
    let mut sum_abs = 0.0f64;
    let mut max_diff = 0i32;
    let mut over_one = 0usize;
    for i in 0..n {
        for c in 0..3 {
            let d = (px_off[i * 4 + c] as i32 - px_on[i * 4 + c] as i32).abs();
            sum_abs += d as f64;
            max_diff = max_diff.max(d);
            if d > 1 {
                over_one += 1;
            }
        }
    }
    let mae_lsb = (sum_abs / (n * 3) as f64) as f32;
    let mae_norm = mae_lsb / 255.0;
    eprintln!("Neutral LUT identity: MAE {mae_lsb:.4} LSB ({mae_norm:.6} normalized), max diff {max_diff} LSB, channels >1 LSB: {over_one}");
    assert!(mae_norm < 0.5 / 255.0, "Neutral LUT must match ungraded output: MAE {mae_norm:.6} >= 0.5/255");
    assert!(mae_lsb < 0.5, "Neutral LUT MAE {mae_lsb:.4} LSB must be < 0.5 LSB");
    assert!(max_diff <= 1, "Neutral LUT identity should stay within <= 1 LSB (max {max_diff}, channels >1 LSB {over_one})");
    assert_eq!(gpu.errors(), 0);
}

fn sky_metrics_frame(px: &[u8], w: usize, h: usize) -> (f32, [f32; 4], f32) {
    // Four horizontal bands from the horizon (bottom) upward to the zenith (top).
    let band = |idx: usize| -> f32 {
        let y1 = h - (h * idx / 4);
        let y0 = h - (h * (idx + 1) / 4);
        mean_luma(px, w, 0, w, y0, y1)
    };
    let bands = [band(0), band(1), band(2), band(3)];
    // Largest row-to-row step of row-mean luma (verifies the glow decays smoothly, no hard cliff edge).
    let mut row_means = Vec::with_capacity(h);
    for y in 0..h {
        row_means.push(mean_luma(px, w, 0, w, y, y + 1));
    }
    let mut max_step = 0.0f32;
    for y in 1..h {
        max_step = max_step.max((row_means[y] - row_means[y - 1]).abs());
    }
    (bands[0], bands, max_step)
}

#[test]
fn night_skyglow_horizon_lifts_smoothly_and_lut_presets_grade() {
    // ---- Skyglow metric: night overcast sky dome looking from horizon up toward zenith ----
    {
        let (w, h) = (480u32, 270u32);
        let Some((_guard, gpu, mut r)) = setup(w, h, base_settings()) else { return };
        // Storm/overcast night sky, clouds off for clean sky-dome measurement (clouds tested in capture below).
        r.set_weather(&WeatherState::from_params(0.55, 0.0, 0.85, 0.7, 0.0).with_storm(Vec2::new(1.4, 0.6), 0.0, Some(0.88)));
        let cam = Camera::look_at(Vec3::new(0.0, 1.7, 0.0), Vec3::new(0.0, 6.0, -6.0), 68f32.to_radians());
        let glow_col = Vec3::new(0.19, 0.46, 0.62);
        let env_off = city_env(Vec3::ZERO, 0.0, 4.2, 0.88);
        let env_on = city_env(glow_col, 0.24, 4.2, 0.88);
        let _ = render(&mut r, cam, env_off, 0.1, &[], &[]);
        let (px_off, _) = render(&mut r, cam, env_off, 0.2, &[], &[]);
        let (px_on, _) = render(&mut r, cam, env_on, 0.3, &[], &[]);
        assert_eq!(gpu.errors(), 0, "skyglow sky render must have zero wgpu validation errors");
        let (hor_off, bands_off, _) = sky_metrics_frame(&px_off, w as usize, h as usize);
        let (hor_on, bands_on, max_step) = sky_metrics_frame(&px_on, w as usize, h as usize);
        eprintln!(
            "Skyglow night sky: horizon luma off {hor_off:.2} -> on {hor_on:.2}; bands (horizon->zenith) {:?}; max row step {max_step:.2}",
            bands_on
        );
        eprintln!("  glow-off bands {:?}", bands_off);
        assert!(hor_on > hor_off + 4.0, "horizon glow must measurably lift the night horizon: {hor_off:.2} -> {hor_on:.2}");
        assert!(hor_on > 12.0 && hor_on < 150.0, "horizon glow must sit in a realistic moody range: {hor_on:.2}");
        assert!(bands_on[0] > bands_on[1] && bands_on[1] > bands_on[2] && bands_on[2] > bands_on[3], "glow must decay smoothly from horizon to zenith: {:?}", bands_on);
        assert!(bands_on[0] > bands_on[3] * 1.5, "zenith should be clearly darker than the glowing horizon: {:?}", bands_on);
        assert!(max_step < 6.0, "horizon glow must have no hard cliff edge against the sky: max row step {max_step:.2}");
        assert_eq!(gpu.errors(), 0);
    }

    // ---- Night skyglow + clouds + wet city + neon LUT calibration capture ----
    {
        let (w, h) = (1280u32, 720u32);
        let grade = ColorGrade {
            lut_strength: 1.0,
            split_tone_shadow: [0.0, 0.003, 0.009],
            split_tone_highlight: [0.006, 0.002, -0.003],
            halation: 0.080,
        };
        let Some((_guard, gpu, mut r)) = setup(w, h, capture_settings(grade)) else { return };
        let (instances, cam, lights) = build_city(&mut r);
        r.set_weather(&storm_weather());
        r.set_color_lut_preset(ColorLutPreset::CyberpunkNoir);
        let env = city_env(Vec3::new(0.14, 0.45, 0.66), 0.175, 4.2, 0.87);
        for f in 0..6 {
            let _ = render(&mut r, cam, env, 0.20 + f as f32 / 60.0, &instances, &lights);
        }
        let (night, st) = render(&mut r, cam, env, 0.42, &instances, &lights);
        assert_eq!(gpu.errors(), 0, "night skyglow/clouds capture must have zero wgpu validation errors");
        let night_path = out_dir().join("night_skyglow_and_clouds.png");
        save_png(&night_path, w, h, &night);
        let ww = w as usize;
        let hh = h as usize;
        // Sky region above the skyline: upper 32% of frame.
        let sky_luma = mean_luma(&night, ww, 0, ww, 0, hh * 32 / 100);
        let overall_luma = mean_luma(&night, ww, 0, ww, 0, hh);
        let bright_share = night.chunks_exact(4).filter(|p| luma_px(p) > 120.0).count() as f32 / (ww * hh) as f32;
        let sky_middle = mean_luma(&night, ww, ww * 10 / 100, ww * 90 / 100, hh * 10 / 100, hh * 30 / 100);
        let horizon_sky = mean_luma(&night, ww, ww * 10 / 100, ww * 90 / 100, hh * 26 / 100, hh * 36 / 100);
        eprintln!(
            "Night capture: sky luma {sky_luma:.2}, horizon sky luma {horizon_sky:.2}, upper-middle {sky_middle:.2}, overall {overall_luma:.2}, bright>120 {:.2}%, clouds {:?} ms, post {:?} ms",
            bright_share * 100.0,
            st.passes.iter().find(|p| p.name == pass_names::CLOUDS).and_then(|p| p.gpu_ms),
            st.passes.iter().find(|p| p.name == pass_names::POST).and_then(|p| p.gpu_ms)
        );
        assert!(sky_luma > 9.0, "night sky must not be a black void: sky luma {sky_luma:.2}");
        assert!(overall_luma > 10.0, "night city capture must remain readable: overall luma {overall_luma:.2}");
        assert!(bright_share > 0.002 && bright_share < 0.35, "neon highlights should be present but not blown out: bright share {bright_share:.4}");
        assert_eq!(gpu.errors(), 0);

        // ---- 4-panel LUT preset strip on the same scene ----
        let (sw, sh) = (640u32, 360u32);
        let mut strip_settings = capture_settings(ColorGrade { lut_strength: 1.0, split_tone_shadow: [0.0; 3], split_tone_highlight: [0.0; 3], halation: 0.0 });
        strip_settings.bloom = true;
        strip_settings.post.bloom_strength = 0.050;
        strip_settings.post.vignette = 0.10;
        strip_settings.post.contrast = 1.0;
        strip_settings.post.saturation = 1.0;
        strip_settings.post.vignette = 0.10;
        strip_settings.volumetric_fog_quality = Level::Off;
        strip_settings.ssr_quality = Level::Off;
        r.resize(sw, sh);
        r.set_weather(&storm_weather());
        r.reset_history();
        let mut strip = vec![0u8; (sw as usize * 4) * sh as usize * 4];
        let presets = ColorLutPreset::ALL;
        let mut panels: Vec<Vec<u8>> = Vec::new();
        let mut panel_stats = Vec::new();
        for (idx, preset) in presets.iter().enumerate() {
            r.set_color_lut_preset(*preset);
            r.set_settings(strip_settings);
            for f in 0..3 {
                let _ = render(&mut r, cam, env, 0.60 + f as f32 / 60.0, &instances, &lights);
            }
            let (panel, _) = render(&mut r, cam, env, 0.70 + idx as f32, &instances, &lights);
            // Per-panel stats: overall mean RGB, mean chroma, and shadow/highlight colour balance.
            let mut rgb = [0.0f64; 3];
            let mut chroma = 0.0f64;
            let mut shadow_br = 0.0f64;
            let mut shadow_n = 0usize;
            let mut high_rb = 0.0f64;
            let mut high_n = 0usize;
            for px in panel.chunks_exact(4) {
                let l = luma_px(px);
                rgb[0] += px[0] as f64;
                rgb[1] += px[1] as f64;
                rgb[2] += px[2] as f64;
                chroma += ((px[0] as f32 - px[1] as f32).abs() + (px[1] as f32 - px[2] as f32).abs() + (px[0] as f32 - px[2] as f32).abs()) as f64 / 3.0;
                if l > 1.0 && l < 42.0 {
                    shadow_br += (px[2] as f64 - px[0] as f64) / 255.0;
                    shadow_n += 1;
                }
                if l > 150.0 {
                    high_rb += (px[0] as f64 - px[2] as f64) / 255.0;
                    high_n += 1;
                }
            }
            let np = (panel.len() / 4).max(1) as f64;
            let stats = (rgb.map(|v| v / np), chroma / np, shadow_br / shadow_n.max(1) as f64, high_rb / high_n.max(1) as f64);
            panel_stats.push(stats);
            eprintln!(
                "LUT panel {:<14}: mean RGB ({:.1},{:.1},{:.1}) chroma {:.2} shadow B-R {:.3} highlight R-B {:.3}",
                preset.name(), stats.0[0], stats.0[1], stats.0[2], stats.1, stats.2, stats.3
            );
            if idx == 0 {
                eprintln!("  panel 0 is Neutral reference");
            }
            panels.push(panel);
        }
        assert_eq!(gpu.errors(), 0, "LUT preset strip renders must have zero wgpu validation errors");
        for y in 0..sh as usize {
            for idx in 0..4usize {
                let dst_row = (y * sw as usize * 4 + idx * sw as usize) * 4;
                let src_row = y * sw as usize * 4;
                strip[dst_row..dst_row + sw as usize * 4].copy_from_slice(&panels[idx][src_row..src_row + sw as usize * 4]);
            }
        }
        let strip_path = out_dir().join("lut_presets_strip.png");
        save_png(&strip_path, sw * 4, sh, &strip);

        // Every preset must visibly grade relative to Neutral and carry its intended signature.
        let diff_mae = |a: &[u8], b: &[u8]| -> f32 {
            let n = (a.len() / 4).min(b.len() / 4);
            let mut s = 0.0f64;
            for i in 0..n {
                for c in 0..3 {
                    s += (a[i * 4 + c] as i32 - b[i * 4 + c] as i32).abs() as f64;
                }
            }
            (s / (n * 3) as f64) as f32
        };
        for idx in 1..4 {
            let d = diff_mae(&panels[0], &panels[idx]);
            eprintln!("LUT {} vs Neutral: MAE {:.2} LSB", presets[idx].name(), d);
            assert!(d > 1.5, "LUT preset {} must visibly grade vs Neutral: MAE {:.2} LSB", presets[idx].name(), d);
        }
        // CyberpunkNoir shadows are cooler (more blue than red) than Neutral's.
        assert!(panel_stats[1].2 > panel_stats[0].2 + 0.004, "CyberpunkNoir shadows must lean teal/indigo vs Neutral: {} vs {}", panel_stats[1].2, panel_stats[0].2);
        // GoldenKingdom highlights are warmer (more red than blue) than Neutral's.
        assert!(panel_stats[2].3 > panel_stats[0].3 + 0.006, "GoldenKingdom highlights must lean warm vs Neutral: {} vs {}", panel_stats[2].3, panel_stats[0].3);
        // SoulsAshen is desaturated (less mean chroma) relative to Neutral while keeping some warm highlight bias.
        assert!(panel_stats[3].1 < panel_stats[0].1 * 0.94, "SoulsAshen must be desaturated slate-silver vs Neutral: {} vs {}", panel_stats[3].1, panel_stats[0].1);
        assert!(panel_stats[3].3 > panel_stats[0].3, "SoulsAshen highlights must carry warm ember gold vs Neutral: {} vs {}", panel_stats[3].3, panel_stats[0].3);
        assert!(night_path.exists() && strip_path.exists());
        assert_eq!(gpu.errors(), 0);
    }
}

#[test]
fn lut_and_skyglow_gpu_cost_under_budget_1920x1200_high() {
    let (w, h) = (1920u32, 1200u32);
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
    s.post.tonemapper = Tonemapper::AgX;
    s.material = MaterialSettings::default();
    s.contact_shadows = Level::Off;
    s.gtao_quality = Level::Off;
    s.gi_quality = Level::Off;
    s.clouds_quality = Level::Off;
    s.volumetric_fog_quality = Level::Off;
    s.ssr_quality = Level::Off;
    s.fog_quality = Level::High;
    s.shadows = ShadowSettings { size: 1024, cascades: 2, distance: 45.0 };
    s.dynamic_resolution = false;
    s.render_scale = 0.80;
    let Some((_guard, gpu, mut r)) = setup(w, h, s) else { return };
    let (instances, cam, _lights) = build_city(&mut r);
    // No cloud/volumetric workload here so the timed delta isolates skyglow in sky/fog plus the 3D LUT
    // sample in post at 1920x1200 High.
    let env_off = city_env(Vec3::new(0.18, 0.42, 0.58), 0.0, 4.0, 0.0);
    let env_on = city_env(Vec3::new(0.18, 0.42, 0.58), 0.24, 4.0, 0.0);
    let ui = UiDrawList::default();
    // Offscreen render target at output resolution (no readback needed for timing).
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("cost output"),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let target_view = target.create_view(&Default::default());

    r.set_color_lut_preset(ColorLutPreset::CyberpunkNoir);
    r.set_sync_timings(true);
    let mut s_off = s;
    s_off.post.color_grade.lut_strength = 0.0;
    let mut s_on = s;
    s_on.post.color_grade.lut_strength = 1.0;
    s_on.post.color_grade.halation = 0.0;

    struct Sample {
        post: Option<f32>,
        sky: Option<f32>,
    }
    let mut off_samples: Vec<Sample> = Vec::new();
    let mut on_samples: Vec<Sample> = Vec::new();
    let mut pair_deltas: Vec<f32> = Vec::new();
    for iter in 0..18 {
        let mut pair: [Option<Sample>; 2] = [None, None];
        for (on, slot) in [(false, 0usize), (true, 1usize)] {
            r.set_settings(if on { s_on } else { s_off });
            let env = if on { env_on } else { env_off };
            let frame = make_frame(cam, env, 0.3 + iter as f32 / 60.0, &instances, &[], &ui);
            // Render uses target Rgba8UnormSrgb matching the renderer.
            let st = r.render(&frame, &target_view);
            assert_eq!(gpu.errors(), 0, "1920x1200 High cost frame must have zero wgpu validation errors");
            let get = |name: &str| st.passes.iter().find(|p| p.name == name).and_then(|p| p.gpu_ms);
            pair[slot] = Some(Sample { post: get(pass_names::POST), sky: get(pass_names::SKY) });
            let _ = st.render_size;
        }
        if iter >= 4 {
            let (a, b) = (pair[0].as_ref().unwrap(), pair[1].as_ref().unwrap());
            off_samples.push(Sample { post: a.post, sky: a.sky });
            on_samples.push(Sample { post: b.post, sky: b.sky });
            if let (Some(ap), Some(bp), Some(asky), Some(bsky)) = (a.post, b.post, a.sky, b.sky) {
                pair_deltas.push((bp - ap) + (bsky - asky));
            }
        }
    }
    let median = |mut v: Vec<f32>| -> f32 {
        assert!(!v.is_empty());
        v.sort_by(|a, b| a.total_cmp(b));
        v[v.len() / 2]
    };
    let off_post = median(off_samples.iter().filter_map(|s| s.post).collect());
    let on_post = median(on_samples.iter().filter_map(|s| s.post).collect());
    let off_sky = median(off_samples.iter().filter_map(|s| s.sky).collect());
    let on_sky = median(on_samples.iter().filter_map(|s| s.sky).collect());
    let total_delta = if pair_deltas.len() >= 5 { median(pair_deltas) } else { (on_post - off_post) + (on_sky - off_sky) };
    eprintln!(
        "GPU cost @1920x1200 High (render {}x{}): post {off_post:.3} -> {on_post:.3} ms ({:+.3}), sky_fog {off_sky:.3} -> {on_sky:.3} ms ({:+.3}), paired median added {total_delta:+.3} ms (budget < 0.15 ms)",
        r.render_size().0,
        r.render_size().1,
        on_post - off_post,
        on_sky - off_sky
    );
    assert_eq!(r.render_size(), (1536, 960), "High preset should render at 0.80 scale for the 1920x1200 benchmark");
    assert!(total_delta < 0.15, "3D LUT + skyglow GPU cost added {total_delta:+.3} ms must stay under 0.15 ms");
    assert_eq!(gpu.errors(), 0);
}
