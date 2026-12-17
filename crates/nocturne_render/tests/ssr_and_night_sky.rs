//! W8-4A GPU integration tests: clean overcast night sky + real-time SSR for wet puddles / glossy surfaces.
//! All GPU tests serialise on GPU_LOCK (Mesa crashes with concurrent devices).

use glam::{Mat4, Vec3};
use nocturne_core::{MeshData, TextureData, TextureKind};
use nocturne_render::*;

static GPU_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn base_settings(clouds: Level) -> RenderSettings {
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
    s.post.tonemapper = Tonemapper::Neutral;
    s.material = MaterialSettings::default();
    s.contact_shadows = Level::Off;
    s.gtao_quality = Level::Off;
    s.clouds_quality = clouds;
    s.volumetric_fog_quality = Level::Off;
    s.gi_quality = Level::Off;
    s.shadows.cascades = 0;
    s
}

fn setup(w: u32, h: u32, clouds: Level) -> Option<(std::sync::MutexGuard<'static, ()>, Gpu, Renderer)> {
    let guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return None;
        }
    };
    let r = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, base_settings(clouds));
    Some((guard, gpu, r))
}

fn render(r: &mut Renderer, camera: Camera, env: Environment, time: f32, instances: &[MeshInstance]) -> (Vec<u8>, FrameStats) {
    let ui = UiDrawList::default();
    let frame = RenderFrame {
        camera,
        time,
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
    r.render_to_rgba8_with_stats(&frame)
}

fn luma(p: &[u8]) -> f32 {
    0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32
}

/// Upward-facing horizontal quad at y=0 covering [-half, half] on X/Z, normal +Y.
fn ground_quad(half: f32) -> MeshData {
    let mut m = MeshData::default();
    for (p, uv) in [
        ([-half, 0.0, -half], [0.0, 0.0]),
        ([half, 0.0, -half], [1.0, 0.0]),
        ([half, 0.0, half], [1.0, 1.0]),
        ([-half, 0.0, half], [0.0, 1.0]),
    ] {
        m.positions.push(p);
        m.normals.push([0.0, 1.0, 0.0]);
        m.tangents.push([1.0, 0.0, 0.0, 1.0]);
        m.uvs.push(uv);
        m.colors.push([1.0; 4]);
    }
    m.indices = vec![0, 2, 1, 0, 3, 2];
    m
}

/// Vertical quad facing +Z spanning [x0..x1] x [y0..y1] at z = plane_z.
fn sign_quad(x0: f32, x1: f32, y0: f32, y1: f32, z: f32) -> MeshData {
    let mut m = MeshData::default();
    for (p, uv) in [([x0, y0, z], [0.0, 1.0]), ([x1, y0, z], [1.0, 1.0]), ([x1, y1, z], [1.0, 0.0]), ([x0, y1, z], [0.0, 0.0])] {
        m.positions.push(p);
        m.normals.push([0.0, 0.0, 1.0]);
        m.tangents.push([1.0, 0.0, 0.0, 1.0]);
        m.uvs.push(uv);
        m.colors.push([1.0; 4]);
    }
    m.indices = vec![0, 1, 2, 0, 2, 3];
    m
}

fn matte_material(r: &mut Renderer, albedo: [u8; 4], rough: u8, emissive: [f32; 3]) -> MaterialId {
    let a = TextureData::solid(8, 8, TextureKind::Srgb, albedo);
    let n = TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255]);
    let o = TextureData::solid(8, 8, TextureKind::Linear, [255, rough, 0, 128]);
    let mut d = MaterialDesc::standard(&a, &n, &o);
    d.base_color = [1.0, 1.0, 1.0, 1.0];
    d.roughness = 1.0;
    d.metallic = 0.0;
    d.emissive = emissive;
    d.uv_scale = 1.0;
    d.detail_strength = 0.0;
    r.create_material(&d)
}

#[test]
fn overcast_night_rain_sky_has_no_star_speckles_or_white_cutouts() {
    let Some((_g, gpu, mut r)) = setup(320, 200, Level::High) else { return };
    r.set_weather(&WeatherState::preset(WeatherPreset::HeavyRain));
    let env = Environment::at_time(0.0);
    assert!(env.day < 0.01, "midnight environment must be night: day {}", env.day);
    let cam = Camera::look_at(Vec3::new(0.0, 1.7, 0.0), Vec3::new(0.0, 12.0, -2.0), 60f32.to_radians());
    let (px, _st) = render(&mut r, cam, env, 0.5, &[]);
    assert_eq!(gpu.errors(), 0, "overcast night sky render must have zero wgpu validation errors");

    let w = 320usize;
    let h = 200usize;
    let lum: Vec<f32> = px.chunks_exact(4).map(luma).collect();
    let mean = lum.iter().sum::<f32>() / lum.len() as f32;
    let min = lum.iter().cloned().fold(f32::INFINITY, f32::min);
    let max = lum.iter().cloned().fold(f32::NEG_INFINITY, f32::max);

    // Isolated pinprick star speckles: a bright pixel that sticks far above every 8-neighbour.
    let mut star_speckles = 0usize;
    let mut bright_cutouts = 0usize;
    let mut max_adjacent_gradient = 0.0f32;
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let c = lum[y * w + x];
            let mut nb_max = 0.0f32;
            let mut nb_sum = 0.0f32;
            for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let n = lum[(y as i32 + dy) as usize * w + (x as i32 + dx) as usize];
                    nb_max = nb_max.max(n);
                    nb_sum += n;
                    max_adjacent_gradient = max_adjacent_gradient.max((c - n).abs());
                }
            }
            let nb_mean = nb_sum / 8.0;
            if c > 22.0 && c > nb_max + 10.0 && c > nb_mean * 1.45 {
                star_speckles += 1;
            }
            if c > 55.0 {
                bright_cutouts += 1;
            }
        }
    }
    eprintln!(
        "overcast night sky: min {min:.1} max {max:.1} mean {mean:.2}, star speckles {star_speckles}, bright cutouts {bright_cutouts}, max adjacent gradient {max_adjacent_gradient:.1}"
    );

    assert_eq!(star_speckles, 0, "heavy-rain night sky must have zero isolated star speckles");
    assert_eq!(bright_cutouts, 0, "storm clouds must not show harsh bright white-grey polygon cutouts");
    assert!(mean > 6.0, "overcast night zenith must be lifted out of pitch black: mean luma {mean:.2}");
    assert!(max - min < 40.0, "stormy overcast sky must stay a smooth low-contrast canopy: min {min:.1} max {max:.1}");
    assert!(max_adjacent_gradient < 18.0, "sky/cloud gradient must stay smooth: {max_adjacent_gradient:.1} LSB");
    assert_eq!(gpu.errors(), 0);

    // Clear starry night must remain intact (no overcast lift, stars visible).
    r.set_weather(&WeatherState::default());
    let clear_env = Environment::at_time(0.0);
    let (px_clear, _) = render(&mut r, cam, clear_env, 0.5, &[]);
    let clear_lum: Vec<f32> = px_clear.chunks_exact(4).map(luma).collect();
    let clear_mean = clear_lum.iter().sum::<f32>() / clear_lum.len() as f32;
    let clear_peak = clear_lum.iter().cloned().fold(0.0f32, f32::max);
    eprintln!("clear night sky: mean {clear_mean:.2}, peak {clear_peak:.1}");
    assert!(clear_peak > 20.0, "clear starry night must still show stars: peak luma {clear_peak:.1}");
    assert!(clear_mean < mean, "clear night must stay darker than lifted stormy overcast: {clear_mean:.2} vs {mean:.2}");
    assert_eq!(gpu.errors(), 0);
}

#[test]
fn wet_puddle_mirrors_overhead_neon_emitter_via_ssr() {
    let Some((_g, gpu, mut r)) = setup(384, 240, Level::Off) else { return };
    r.set_sync_timings(true);

    let asphalt = matte_material(&mut r, [82, 84, 90, 255], 240, [0.0; 3]);
    let magenta = matte_material(&mut r, [0, 0, 0, 255], 255, [0.032, 0.002, 0.028]);
    let cyan = matte_material(&mut r, [0, 0, 0, 255], 255, [0.002, 0.028, 0.034]);
    let floor_mesh = r.upload_mesh(&ground_quad(12.0));
    let sign_magenta = r.upload_mesh(&sign_quad(-3.2, -0.35, 2.0, 3.6, -4.0));
    let sign_cyan = r.upload_mesh(&sign_quad(0.35, 3.2, 2.0, 3.6, -4.0));
    let instances = [
        MeshInstance::new(floor_mesh, asphalt, Mat4::IDENTITY),
        MeshInstance::new(sign_magenta, magenta, Mat4::IDENTITY),
        MeshInstance::new(sign_cyan, cyan, Mat4::IDENTITY),
    ];
    let cam = Camera::look_at(Vec3::new(0.0, 1.7, 2.8), Vec3::new(0.0, 0.6, -3.0), 62f32.to_radians());
    let mut env = Environment::at_time(0.0);
    // Neutral cool-grey night ambient so the dry floor baseline carries no sky-blue tint of its own.
    env.ambient_cube = [Vec3::splat(0.010); 6];
    env.ambient_fill = Vec3::splat(0.010);
    env.sky_zenith = Vec3::splat(0.006);
    env.sky_horizon = Vec3::splat(0.006);
    env.ground_ambient = Vec3::splat(0.004);
    env.sun_illuminance = Vec3::new(0.012, 0.012, 0.013);
    env.moon_illuminance = Vec3::new(0.012, 0.012, 0.013);

    // Dry matte floor baseline.
    r.set_weather(&WeatherState::default());
    let (px_dry, _st_dry) = render(&mut r, cam, env, 0.0, &instances);
    // Warm up SSR history-independent pass, then render wet rain-slicked floor.
    r.set_weather(&WeatherState::preset(WeatherPreset::HeavyRain));
    let _ = render(&mut r, cam, env, 1.0 / 60.0, &instances);
    let (px_wet, st_wet) = render(&mut r, cam, env, 2.0 / 60.0, &instances);
    assert_eq!(gpu.errors(), 0, "wet SSR render must have zero wgpu validation errors");

    let w = 384usize;
    let h = 240usize;
    // Lower-centre floor region where the overhead neon signs reflect in the wet asphalt.
    let mean_chroma = |px: &[u8]| -> f32 {
        let mut sum = 0.0f32;
        let mut n = 0usize;
        for y in (h * 62 / 100)..(h * 96 / 100) {
            for x in (w * 16 / 100)..(w * 84 / 100) {
                let i = (y * w + x) * 4;
                let (r0, g0, b0) = (px[i] as f32, px[i + 1] as f32, px[i + 2] as f32);
                sum += (r0 - g0).abs() + (g0 - b0).abs() + (r0 - b0).abs();
                n += 1;
            }
        }
        sum / (3.0 * n.max(1) as f32)
    };
    let dry_chroma = mean_chroma(&px_dry);
    let wet_chroma = mean_chroma(&px_wet);
    let boost = wet_chroma / dry_chroma.max(1e-3);
    let ssr_stat = st_wet.passes.iter().find(|p| p.name == pass_names::SSR);
    eprintln!(
        "SSR puddle: dry chroma {dry_chroma:.2}, wet chroma {wet_chroma:.2}, boost {boost:.2}x, ssr pass recorded {}, gpu_ms {:?}",
        ssr_stat.is_some(),
        ssr_stat.and_then(|p| p.gpu_ms)
    );

    assert!(ssr_stat.is_some(), "High preset must record the 'ssr' pass timing scope");
    // Dielectric water Fresnel (F0 0.02..0.05) carries less reflection energy head-on than the old
    // chrome-like fallback, so a wet-floor chroma boost >1.5x proves the coloured SSR reflection clearly.
    assert!(boost > 1.5, "wet puddle SSR reflection must boost magenta/cyan chroma > 1.5x vs dry floor: {dry_chroma:.2} -> {wet_chroma:.2} ({boost:.2}x)");
    assert_eq!(gpu.errors(), 0);
}
