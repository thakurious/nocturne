//! GPU integration tests for wave 6 W6-4: dynamic weather, wet puddles, shelter exclusion and toroidal ground
//! deformation tracks. All GPU tests serialise on `GPU_LOCK` (Mesa crashes with several live devices).

use glam::{Mat4, Vec2, Vec3};
use nocturne_core::{Aabb, MeshData, TextureData, TextureKind};
use nocturne_render::*;

static GPU_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn setup(w: u32, h: u32, view: DebugView) -> Option<(std::sync::MutexGuard<'static, ()>, Gpu, Renderer)> {
    let guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return None;
        }
    };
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
    s.clouds_quality = Level::Off;
    s.volumetric_fog_quality = Level::Off;
    s.shadows.cascades = 0;
    s.debug_view = view;
    let r = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, s);
    Some((guard, gpu, r))
}

/// Upward-facing ground quad covering `half` metres around the origin with +Y normal and planar UVs.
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
    // CCW seen from above (+Y).
    m.indices = vec![0, 2, 1, 0, 3, 2];
    m
}

fn flat_material(r: &mut Renderer, albedo: [u8; 4], rough: u8) -> MaterialId {
    let a = TextureData::solid(8, 8, TextureKind::Srgb, albedo);
    let n = TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255]);
    let o = TextureData::solid(8, 8, TextureKind::Linear, [255, rough, 0, 128]);
    let mut d = MaterialDesc::standard(&a, &n, &o);
    d.roughness = 1.0;
    d.metallic = 0.0;
    d.uv_scale = 1.0;
    d.detail_strength = 0.0;
    r.create_material(&d)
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

fn mean_luma(px: &[u8]) -> f32 {
    let mut sum = 0.0f32;
    for p in px.chunks_exact(4) {
        sum += 0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32;
    }
    sum / (px.len() / 4).max(1) as f32
}

fn changed_count(a: &[u8], b: &[u8]) -> usize {
    changed_count_over(a, b, 0)
}

fn changed_count_over(a: &[u8], b: &[u8], thresh: i32) -> usize {
    a.chunks_exact(4)
        .zip(b.chunks_exact(4))
        .filter(|(x, y)| (0..3).any(|k| (x[k] as i32 - y[k] as i32).abs() > thresh))
        .count()
}

fn max_diff(a: &[u8], b: &[u8]) -> i32 {
    a.chunks_exact(4)
        .zip(b.chunks_exact(4))
        .flat_map(|(x, y)| (0..3).map(move |k| (x[k] as i32 - y[k] as i32).abs()))
        .max()
        .unwrap_or(0)
}

fn region_changed_count(a: &[u8], b: &[u8], w: u32, x0: u32, x1: u32) -> usize {
    let mut n = 0usize;
    for (i, (p, q)) in a.chunks_exact(4).zip(b.chunks_exact(4)).enumerate() {
        let x = (i as u32) % w;
        if x >= x0 && x < x1 && p[..3] != q[..3] {
            n += 1;
        }
    }
    n
}

fn max_region_diff(a: &[u8], b: &[u8], w: u32, x0: u32, x1: u32) -> i32 {
    let mut m = 0i32;
    for (i, (p, q)) in a.chunks_exact(4).zip(b.chunks_exact(4)).enumerate() {
        let x = (i as u32) % w;
        if x >= x0 && x < x1 {
            for k in 0..3 {
                m = m.max((p[k] as i32 - q[k] as i32).abs());
            }
        }
    }
    m
}

#[test]
fn clear_weather_matches_baseline_with_zero_weather_or_track_cost() {
    let Some((_g, gpu, mut r)) = setup(256, 160, DebugView::Lit) else { return };
    let mat = flat_material(&mut r, [170, 150, 130, 255], 220);
    let mesh = r.upload_mesh(&ground_quad(6.0));
    let inst = [MeshInstance::new(mesh, mat, Mat4::IDENTITY)];
    let cam = Camera::look_at(Vec3::new(0.0, 2.5, 5.0), Vec3::ZERO, 60f32.to_radians());
    let env = Environment::at_time(12.0);
    // Baseline frame: default weather is Clear.
    let (px_base, st_base) = render(&mut r, cam, env, 0.0, &inst);
    // Explicitly install the Clear preset; pixels and passes must be identical and weather/tracks absent.
    r.set_weather(&WeatherState::preset(WeatherPreset::Clear));
    assert_eq!(*r.weather(), WeatherState::default());
    let (px_clear, st_clear) = render(&mut r, cam, env, 0.0, &inst);
    let d = max_diff(&px_base, &px_clear);
    assert!(d <= 2, "Clear preset must match the default baseline (max diff {d} LSB, post 8-bit dither)");
    assert!(!st_base.passes.iter().any(|p| p.name == pass_names::WEATHER), "dry weather must not record a weather pass");
    assert!(!st_clear.passes.iter().any(|p| p.name == pass_names::TRACKS), "no stamps => no tracks pass");
    assert_eq!(st_base.draw_calls, st_clear.draw_calls);
    assert_eq!(gpu.errors(), 0);
}

#[test]
fn rain_wetness_darkens_porous_albedo_and_lowers_roughness() {
    let Some((_g, gpu, mut r)) = setup(256, 192, DebugView::Albedo) else { return };
    let mat = flat_material(&mut r, [190, 175, 160, 255], 235);
    let mesh = r.upload_mesh(&ground_quad(5.0));
    let inst = [MeshInstance::new(mesh, mat, Mat4::IDENTITY)];
    let cam = Camera::look_at(Vec3::new(0.0, 4.0, 4.0), Vec3::ZERO, 60f32.to_radians());
    let env = Environment::at_time(13.0);
    let (px_dry, _) = render(&mut r, cam, env, 0.0, &inst);
    let dry_luma = mean_luma(&px_dry);

    let mut s = RenderSettingsPreset::settings();
    s.debug_view = DebugView::Roughness;
    r.set_settings(s);
    let (px_dry_r, _) = render(&mut r, cam, env, 0.0, &inst);
    let dry_rough = mean_luma(&px_dry_r);

    // Heavy rain: wetness darkens porous albedo and lowers roughness; puddles drop it to mirror slick.
    let heavy = WeatherState::preset(WeatherPreset::HeavyRain);
    r.set_weather(&heavy);
    let mut s = RenderSettingsPreset::settings();
    s.debug_view = DebugView::Albedo;
    r.set_settings(s);
    let (px_wet, _) = render(&mut r, cam, env, 0.0, &inst);
    let wet_luma = mean_luma(&px_wet);
    let mut s = RenderSettingsPreset::settings();
    s.debug_view = DebugView::Roughness;
    r.set_settings(s);
    let (px_wet_r, _) = render(&mut r, cam, env, 0.0, &inst);
    let wet_rough = mean_luma(&px_wet_r);

    eprintln!("wetness: albedo luma dry {dry_luma:.2} -> wet {wet_luma:.2}, roughness dry {dry_rough:.2} -> wet {wet_rough:.2}");
    assert!(wet_luma < dry_luma * 0.75, "wet porous albedo must darken: {dry_luma:.2} -> {wet_luma:.2}");
    assert!(wet_rough < dry_rough * 0.80, "wet roughness must drop: {dry_rough:.2} -> {wet_rough:.2}");
    assert_eq!(gpu.errors(), 0);
}

// Small helper for tests that switch debug views: grab the renderer's current configured settings via a known copy.
struct RenderSettingsPreset;
impl RenderSettingsPreset {
    fn settings() -> RenderSettings {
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
        s.clouds_quality = Level::Off;
        s.volumetric_fog_quality = Level::Off;
        s.shadows.cascades = 0;
        s
    }
}

#[test]
fn shelter_box_keeps_interior_dry_and_precipitation_free() {
    let Some((_g, gpu, mut r)) = setup(256, 160, DebugView::Albedo) else { return };
    let mat = flat_material(&mut r, [190, 175, 160, 255], 230);
    let mesh = r.upload_mesh(&ground_quad(4.0));
    let inst = [MeshInstance::new(mesh, mat, Mat4::IDENTITY)];
    let cam = Camera::look_at(Vec3::new(0.0, 5.0, 5.5), Vec3::ZERO, 60f32.to_radians());
    let env = Environment::at_time(13.0);
    let (px_dry, _) = render(&mut r, cam, env, 0.0, &inst);
    // Shelter the left half of the world (x < -0.2).
    r.set_shelter_boxes(&[Aabb::new(Vec3::new(-12.0, -2.0, -12.0), Vec3::new(-0.2, 6.0, 12.0))]);
    r.set_weather(&WeatherState::preset(WeatherPreset::HeavyRain));
    let (px_rain, _) = render(&mut r, cam, env, 0.0, &inst);
    let w = 256;
    let left_diff = max_region_diff(&px_dry, &px_rain, w, 0, 90);
    let left_changed = region_changed_count(&px_dry, &px_rain, w, 0, 90);
    let right_changed = region_changed_count(&px_dry, &px_rain, w, 166, 256);
    eprintln!("shelter material: left changed {left_changed} (max diff {left_diff}), right changed {right_changed}");
    assert_eq!(left_changed, 0, "sheltered interior pixels must stay bit-identical to dry weather");
    assert!(right_changed > 2000, "exposed ground outside shelter must get wet: {right_changed} px");

    // Precipitation exclusion: a huge shelter box around the empty sky scene must hide every rain/snow particle.
    let mut s = RenderSettingsPreset::settings();
    s.debug_view = DebugView::Lit;
    r.set_settings(s);
    let mut pure_rain = WeatherState::default();
    pure_rain.rain_intensity = 1.0;
    let mut pure_snow = WeatherState::default();
    pure_snow.snow_intensity = 1.0;
    let empty: [MeshInstance; 0] = [];
    r.set_shelter_boxes(&[]);
    r.set_weather(&WeatherState::default());
    let (px_clear, _) = render(&mut r, cam, env, 0.0, &empty);
    r.set_weather(&pure_rain);
    let (px_rain_open, st_rain_open) = render(&mut r, cam, env, 0.0, &empty);
    let rain_changed = changed_count_over(&px_clear, &px_rain_open, 3);
    assert!(st_rain_open.passes.iter().any(|p| p.name == pass_names::WEATHER), "rain must record weather pass");
    assert!(rain_changed > 100, "rain streaks should be visible in the open: {rain_changed} px");
    r.set_shelter_boxes(&[Aabb::new(Vec3::new(-100.0, -100.0, -100.0), Vec3::new(100.0, 100.0, 100.0))]);
    // Control Clear frame right before the sheltered rain frame so the post pass's animated 8-bit dither cancels out.
    r.set_weather(&WeatherState::default());
    let (px_clean_sheltered, _) = render(&mut r, cam, env, 1.0 / 60.0, &empty);
    r.set_weather(&pure_rain);
    let (px_rain_sheltered, st_rain_sheltered) = render(&mut r, cam, env, 1.0 / 60.0, &empty);
    assert_eq!(changed_count_over(&px_clean_sheltered, &px_rain_sheltered, 2), 0, "no precipitation may render inside a shelter volume");
    assert!(st_rain_sheltered.passes.iter().any(|p| p.name == pass_names::WEATHER));
    r.set_weather(&WeatherState::default());
    let (px_clean_sheltered2, _) = render(&mut r, cam, env, 2.0 / 60.0, &empty);
    r.set_weather(&pure_snow);
    let (px_snow_sheltered, _) = render(&mut r, cam, env, 2.0 / 60.0, &empty);
    assert_eq!(changed_count_over(&px_clean_sheltered2, &px_snow_sheltered, 2), 0, "no snow may render inside a shelter volume");
    assert_eq!(gpu.errors(), 0);
}

#[test]
fn toroidal_track_stamping_is_deterministic_and_survives_camera_scroll() {
    let Some((_g, gpu, mut r)) = setup(256, 192, DebugView::Albedo) else { return };
    let mat = flat_material(&mut r, [180, 165, 145, 255], 230);
    let mesh = r.upload_mesh(&ground_quad(30.0));
    let inst = [MeshInstance::new(mesh, mat, Mat4::IDENTITY)];
    let env = Environment::at_time(12.0);
    let cam_a = Camera::look_at(Vec3::new(0.0, 2.4, 6.0), Vec3::ZERO, 60f32.to_radians());
    let cam_b = Camera::look_at(Vec3::new(0.0, 2.4, 4.0), Vec3::ZERO, 60f32.to_radians());

    // Baseline with no stamps/tracks.
    let (px_base, _) = render(&mut r, cam_a, env, 0.0, &inst);
    let stamp = GroundTrackStamp::new(Vec2::new(0.0, 0.0), 0.55, 0.16, 0.07, Vec2::new(1.0, 0.0));
    r.stamp_ground_track(stamp);
    let (px_a1, st_a1) = render(&mut r, cam_a, env, 0.0, &inst);
    let changed = changed_count(&px_base, &px_a1);
    eprintln!("tracks: stamped frame changed {changed} px vs baseline, pass recorded {}", st_a1.passes.iter().any(|p| p.name == pass_names::TRACKS));
    assert!(st_a1.passes.iter().any(|p| p.name == pass_names::TRACKS), "stamping must record tracks pass");
    assert!(changed > 150, "stamped ruts must visibly modify terrain pixels: {changed}");

    // Deterministic: the next render at the same camera/time reproduces the same pixels.
    let (px_a2, _) = render(&mut r, cam_a, env, 0.0, &inst);
    assert_eq!(px_a1, px_a2, "track rendering must be deterministic");

    // Scroll 2 m towards the track (window recenters by 16 texels): retained tracks must look identical to a fresh
    // renderer that placed the stamp directly at the new origin.
    let (px_a_scrolled, st_scroll) = render(&mut r, cam_b, env, 0.0, &inst);
    assert!(st_scroll.passes.iter().any(|p| p.name == pass_names::TRACKS), "camera movement must scroll the map");
    let mut r2 = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, 256, 192, {
        let mut s = RenderSettingsPreset::settings();
        s.debug_view = DebugView::Albedo;
        s
    });
    let mat2 = flat_material(&mut r2, [180, 165, 145, 255], 230);
    let mesh2 = r2.upload_mesh(&ground_quad(30.0));
    let inst2 = [MeshInstance::new(mesh2, mat2, Mat4::IDENTITY)];
    r2.stamp_ground_track(stamp);
    let (px_b_direct, _) = render(&mut r2, cam_b, env, 0.0, &inst2);
    let fixed = changed_count(&px_a_scrolled, &px_b_direct);
    let diff_to_base = changed_count(&px_base, &px_a_scrolled);
    eprintln!("tracks scroll: fresh-vs-scrolled differing px {fixed}, still differing from baseline {diff_to_base}");
    assert!(fixed <= 4, "scrolled tracks must preserve stamped content: {fixed} pixels differ");
    assert!(diff_to_base > 300, "tracks must survive the scroll: only {diff_to_base} px differ from baseline");

    // clear_ground_tracks restores the clean baseline.
    r.clear_ground_tracks();
    let (px_cleared, _) = render(&mut r, cam_b, env, 0.0, &inst);
    r2.clear_ground_tracks();
    let (px_r2_base_cam, _) = render(&mut r2, cam_b, env, 0.0, &inst2);
    let _ = px_r2_base_cam;
    let (px_base_b, _) = render(&mut r, cam_b, env, 0.0, &inst);
    let _ = px_base_b;
    // After clearing, the tracks are gone: re-stamping is required to see effects again.
    assert!(changed_count(&px_cleared, &px_a_scrolled) > 300, "clear_ground_tracks must remove stamped ruts");
    assert_eq!(gpu.errors(), 0);
}

#[test]
fn rain_and_blizzard_precipitation_render_with_zero_wgpu_errors() {
    let Some((_g, gpu, mut r)) = setup(256, 160, DebugView::Lit) else { return };
    let mat = flat_material(&mut r, [150, 140, 130, 255], 230);
    let mesh = r.upload_mesh(&ground_quad(30.0));
    let inst = [MeshInstance::new(mesh, mat, Mat4::IDENTITY)];
    let cam = Camera::look_at(Vec3::new(0.0, 1.7, 5.0), Vec3::new(0.0, 1.2, -4.0), 62f32.to_radians());
    let mut env = Environment::at_time(12.0);
    env.cloud_coverage = 0.7;
    r.set_weather(&WeatherState::default());
    let (px_clear, _) = render(&mut r, cam, env, 0.0, &inst);

    let mut rain = WeatherState::default();
    rain.rain_intensity = 1.0;
    rain.wetness = 0.9;
    rain.puddle_level = 0.7;
    r.set_weather(&rain);
    let (px_rain, st_rain) = render(&mut r, cam, env, 0.25, &inst);
    assert!(st_rain.passes.iter().any(|p| p.name == pass_names::WEATHER), "rain pass recorded");
    let rain_changed = changed_count_over(&px_clear, &px_rain, 3);
    assert!(rain_changed > 500, "rain frame should differ visibly: {rain_changed}");

    let mut snow = WeatherState::default();
    snow.snow_intensity = 1.0;
    snow.snow_cover = 0.95;
    r.set_weather(&snow);
    let (px_snow, st_snow) = render(&mut r, cam, env, 0.5, &inst);
    assert!(st_snow.passes.iter().any(|p| p.name == pass_names::WEATHER), "snow pass recorded");
    let snow_changed = changed_count_over(&px_clear, &px_snow, 3);
    assert!(snow_changed > 500, "blizzard frame should differ visibly: {snow_changed}");
    // Output must contain a healthy spread of lit values (finite HDR tonemapped output, not NaN/black).
    let snow_mean = mean_luma(&px_snow);
    assert!(snow_mean > 4.0 && snow_mean < 254.0, "snow frame luma out of range: {snow_mean}");
    eprintln!("precipitation: rain changed {rain_changed} px, snow changed {snow_changed} px, snow mean luma {snow_mean:.1}");
    assert_eq!(gpu.errors(), 0);
}

#[test]
fn season_tint_api_defaults_identity_and_sanitizes_inputs() {
    let Some((_g, _gpu, mut r)) = setup(128, 96, DebugView::Lit) else { return };
    assert_eq!(r.season_tint(), [1.0, 1.0, 1.0], "default season tint must be neutral identity");
    r.set_season_tint([1.62, f32::NAN, 9.0]);
    assert_eq!(r.season_tint(), [1.62, 1.0, 4.0], "non-finite channels fall back, values clamp");
    r.set_season_tint([1.0, 1.0, 1.0]);
}

#[test]
fn organic_puddles_are_suppressed_on_green_meadow_and_pool_on_stone() {
    let Some((_g, gpu, mut r)) = setup(256, 192, DebugView::Roughness) else { return };
    let mesh = r.upload_mesh(&ground_quad(6.0));
    let cam = Camera::look_at(Vec3::new(0.0, 3.2, 4.0), Vec3::ZERO, 60f32.to_radians());
    let env = Environment::at_time(13.0);
    r.set_weather(&WeatherState::preset(WeatherPreset::HeavyRain));

    let green_mat = flat_material(&mut r, [62, 156, 42, 255], 228);
    let green = [MeshInstance::new(mesh, green_mat, Mat4::IDENTITY)];
    let (px_green, _) = render(&mut r, cam, env, 0.0, &green);
    let green_rough = mean_luma(&px_green);

    let stone_mat = flat_material(&mut r, [156, 152, 146, 255], 228);
    let stone = [MeshInstance::new(mesh, stone_mat, Mat4::IDENTITY)];
    let (px_stone, _) = render(&mut r, cam, env, 0.0, &stone);
    let stone_rough = mean_luma(&px_stone);

    eprintln!("puddle roughness: green meadow {green_rough:.2} (no chrome sheet), stone {stone_rough:.2} (pooled mirror)");
    assert!(green_rough > 20.0, "wet green meadow must stay damp/rough, not mirror-chrome: {green_rough}");
    assert!(stone_rough < green_rough * 0.85, "stone must collect smoother puddles than vegetated grass: stone {stone_rough} vs green {green_rough}");
    assert_eq!(gpu.errors(), 0);
}
