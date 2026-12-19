//! GPU integration tests & visual proof capture for W8-1A:
//! Real Reflective Architectural Glass + 3D Ray-Box Interior Parallax Mapping (`MaterialKind::InteriorGlass`).
//! All GPU tests serialise on `GPU_LOCK` (Mesa crashes with concurrent Vulkan devices).

use glam::{Mat4, Vec3, Vec4};
use nocturne_core::{MeshData, TextureData, TextureKind};
use nocturne_render::*;
use std::path::Path;

static GPU_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn out_dir() -> std::path::PathBuf {
    std::env::var_os("NOCTURNE_TEST_OUT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("nocturne-tests/interior_parallax"))
}

fn setup(w: u32, h: u32, view: DebugView, cinematic: bool) -> Option<(std::sync::MutexGuard<'static, ()>, Gpu, Renderer)> {
    let guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return None;
        }
    };
    let mut s = RenderSettings::preset(QualityPreset::High);
    s.render_scale = 1.0;
    s.taa = false;
    s.auto_exposure = false;
    s.sharpen = 0.0;
    s.post.grain = 0.0;
    s.post.vignette = if cinematic { 0.14 } else { 0.0 };
    s.bloom = cinematic;
    s.post.bloom_strength = if cinematic { 0.08 } else { 0.0 };
    s.post.contrast = 1.0;
    s.post.saturation = if cinematic { 1.05 } else { 1.0 };
    s.post.tonemapper = if cinematic { Tonemapper::Aces } else { Tonemapper::Neutral };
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

fn push_quad(
    m: &mut MeshData,
    p0: [f32; 3],
    p1: [f32; 3],
    p2: [f32; 3],
    p3: [f32; 3],
    normal: [f32; 3],
    tangent: [f32; 4],
    uv_max: [f32; 2],
) {
    let base = m.positions.len() as u32;
    for (p, uv) in [
        (p0, [0.0, 0.0]),
        (p1, [uv_max[0], 0.0]),
        (p2, [uv_max[0], uv_max[1]]),
        (p3, [0.0, uv_max[1]]),
    ] {
        m.positions.push(p);
        m.normals.push(normal);
        m.tangents.push(tangent);
        m.uvs.push(uv);
        m.colors.push([1.0; 4]);
    }
    // CCW winding when viewed from +normal: (p0, p1, p2) and (p0, p2, p3).
    m.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

/// Vertical glass facade quad on z = 0 facing +Z, spanning [-half_w, +half_w] x [0, height].
fn facade_quad(half_w: f32, height: f32, bays_x: f32, bays_y: f32) -> MeshData {
    let mut m = MeshData::default();
    push_quad(
        &mut m,
        [-half_w, 0.0, 0.0],
        [half_w, 0.0, 0.0],
        [half_w, height, 0.0],
        [-half_w, height, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 1.0],
        [bays_x, bays_y],
    );
    m
}

/// 4-sided skyscraper curtain-wall shell with clean per-face architectural UVs (bottom-up) and tangents.
fn glass_tower_box(half_w: f32, height: f32, half_d: f32, bays_x: f32, bays_y: f32, bays_z: f32) -> MeshData {
    let mut m = MeshData::default();
    // +Z front face
    push_quad(
        &mut m,
        [-half_w, 0.0, half_d],
        [half_w, 0.0, half_d],
        [half_w, height, half_d],
        [-half_w, height, half_d],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 1.0],
        [bays_x, bays_y],
    );
    // +X right face
    push_quad(
        &mut m,
        [half_w, 0.0, half_d],
        [half_w, 0.0, -half_d],
        [half_w, height, -half_d],
        [half_w, height, half_d],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, -1.0, 1.0],
        [bays_z, bays_y],
    );
    // -Z back face
    push_quad(
        &mut m,
        [half_w, 0.0, -half_d],
        [-half_w, 0.0, -half_d],
        [-half_w, height, -half_d],
        [half_w, height, -half_d],
        [0.0, 0.0, -1.0],
        [-1.0, 0.0, 0.0, 1.0],
        [bays_x, bays_y],
    );
    // -X left face
    push_quad(
        &mut m,
        [-half_w, 0.0, -half_d],
        [-half_w, 0.0, half_d],
        [-half_w, height, half_d],
        [-half_w, height, -half_d],
        [-1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 1.0],
        [bays_z, bays_y],
    );
    m
}

/// Solid architectural box (6 faces, for piers, roof parapets, cornices).
fn solid_box(half_w: f32, height: f32, half_d: f32) -> MeshData {
    let mut m = glass_tower_box(half_w, height, half_d, 1.0, 1.0, 1.0);
    // +Y roof cap
    push_quad(
        &mut m,
        [-half_w, height, half_d],
        [half_w, height, half_d],
        [half_w, height, -half_d],
        [-half_w, height, -half_d],
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0, 1.0],
        [1.0, 1.0],
    );
    m
}

fn ground_quad(half: f32) -> MeshData {
    let mut m = MeshData::default();
    push_quad(
        &mut m,
        [-half, 0.0, half],
        [half, 0.0, half],
        [half, 0.0, -half],
        [-half, 0.0, -half],
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0, 1.0],
        [half * 0.25, half * 0.25],
    );
    m
}

fn make_glass_material(
    r: &mut Renderer,
    room_depth: f32,
    lit_ratio: f32,
    mullion_width: f32,
    base_color: [f32; 4],
) -> MaterialId {
    let a = TextureData::solid(8, 8, TextureKind::Srgb, [255, 255, 255, 255]);
    let n = TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255]);
    let o = TextureData::solid(8, 8, TextureKind::Linear, [255, 18, 0, 128]);
    let mut d = MaterialDesc::standard(&a, &n, &o);
    d.base_color = base_color;
    d.roughness = 0.08;
    d.metallic = 0.0;
    d.uv_scale = 1.0;
    d.kind = MaterialKind::InteriorGlass { room_depth, lit_ratio, mullion_width };
    r.create_material(&d)
}

fn make_solid_material(r: &mut Renderer, albedo: [u8; 4], rough: u8, metal: u8) -> MaterialId {
    let a = TextureData::solid(8, 8, TextureKind::Srgb, albedo);
    let n = TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255]);
    let o = TextureData::solid(8, 8, TextureKind::Linear, [255, rough, metal, 128]);
    let mut d = MaterialDesc::standard(&a, &n, &o);
    d.roughness = 1.0;
    d.metallic = 1.0;
    d.uv_scale = 1.0;
    r.create_material(&d)
}

fn render_frame(
    r: &mut Renderer,
    camera: Camera,
    env: Environment,
    instances: &[MeshInstance],
    lights: &[Light],
) -> Vec<u8> {
    let ui = UiDrawList::default();
    let frame = RenderFrame {
        camera,
        time: 1.5,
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
    r.render_to_rgba8(&frame)
}

/// Project a world position to pixel coordinates `(px, py)` in an output buffer of size `(w, h)`.
fn project_to_pixel(cam: &Camera, w: u32, h: u32, world: Vec3) -> (u32, u32) {
    let vp = cam.projection(w as f32 / h as f32) * cam.view_matrix();
    let clip = vp * Vec4::new(world.x, world.y, world.z, 1.0);
    let ndc = clip.truncate() / clip.w;
    let px = ((ndc.x * 0.5 + 0.5) * w as f32).clamp(0.0, (w - 1) as f32) as u32;
    let py = ((0.5 - ndc.y * 0.5) * h as f32).clamp(0.0, (h - 1) as f32) as u32;
    (px, py)
}

fn sample_rgb(img: &[u8], w: u32, x: u32, y: u32) -> [f32; 3] {
    let i = ((y * w + x) * 4) as usize;
    [img[i] as f32, img[i + 1] as f32, img[i + 2] as f32]
}

fn luma(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

fn region_mean_luma(img: &[u8], w: u32, cx: u32, cy: u32, rad: u32) -> f32 {
    let mut sum = 0.0;
    let mut count = 0u32;
    for y in cy.saturating_sub(rad)..=(cy + rad) {
        for x in cx.saturating_sub(rad)..=(cx + rad) {
            sum += luma(sample_rgb(img, w, x, y));
            count += 1;
        }
    }
    sum / count.max(1) as f32
}

fn save_png(path: &Path, w: u32, h: u32, rgba: &[u8]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create proof output directory");
    }
    let file = std::fs::File::create(path).expect("create proof PNG file");
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("write PNG header");
    writer.write_image_data(rgba).expect("write PNG data");
}

#[test]
fn interior_glass_parallax_shifts_with_camera_angle() {
    let (w, h) = (512, 512);
    let Some((_guard, gpu, mut r)) = setup(w, h, DebugView::Lit, false) else {
        return;
    };

    // 3x3 bays spanning x in [-3, 3], y in [0, 6]: center bay is x in [-1, 1], y in [2, 4] (UV [1..2, 1..2]).
    let mesh = r.upload_mesh(&facade_quad(3.0, 6.0, 3.0, 3.0));
    let mat = make_glass_material(&mut r, 1.0, 1.0, 0.08, [1.0; 4]);
    let inst = [MeshInstance::new(mesh, mat, Mat4::IDENTITY)];

    let env = Environment::at_time(23.0);
    let cam_left = Camera::look_at(Vec3::new(-2.5, 3.0, 5.0), Vec3::new(0.0, 3.0, 0.0), 50f32.to_radians());
    let cam_right = Camera::look_at(Vec3::new(2.5, 3.0, 5.0), Vec3::new(0.0, 3.0, 0.0), 50f32.to_radians());

    let img_left = render_frame(&mut r, cam_left, env, &inst, &[]);
    let img_right = render_frame(&mut r, cam_right, env, &inst, &[]);

    // 1. Mullion pixels at exact facade surface coordinates stay locked and dark across both camera angles.
    let mullion_world_pts = [
        Vec3::new(-1.0, 3.0, 0.0), // left vertical mullion of center bay
        Vec3::new(1.0, 3.0, 0.0),  // right vertical mullion of center bay
        Vec3::new(0.0, 2.0, 0.0),  // bottom spandrel of center bay
        Vec3::new(0.0, 4.0, 0.0),  // top spandrel of center bay
    ];
    let mut mullion_diff_sum = 0.0f32;
    let mut mullion_luma_max = 0.0f32;
    for pt in mullion_world_pts {
        let (lx, ly) = project_to_pixel(&cam_left, w, h, pt);
        let (rx, ry) = project_to_pixel(&cam_right, w, h, pt);
        let cl = sample_rgb(&img_left, w, lx, ly);
        let cr = sample_rgb(&img_right, w, rx, ry);
        mullion_luma_max = mullion_luma_max.max(luma(cl)).max(luma(cr));
        mullion_diff_sum += (cl[0] - cr[0]).abs() + (cl[1] - cr[1]).abs() + (cl[2] - cr[2]).abs();
    }
    let mullion_mean_diff = mullion_diff_sum / (mullion_world_pts.len() as f32 * 3.0);

    // 2. Interior pixels inside the center glass pane shift measurably in 3D parallax between left and right cameras.
    let mut interior_diff_sum = 0.0f32;
    let mut interior_max_diff = 0.0f32;
    let mut interior_samples = 0u32;
    let mut interior_luma_sum = 0.0f32;
    for iy in 0..7 {
        let wy = 2.35 + (iy as f32 / 6.0) * 1.15;
        for ix in 0..9 {
            let wx = -0.72 + (ix as f32 / 8.0) * 1.44;
            let pt = Vec3::new(wx, wy, 0.0);
            let (lx, ly) = project_to_pixel(&cam_left, w, h, pt);
            let (rx, ry) = project_to_pixel(&cam_right, w, h, pt);
            let cl = sample_rgb(&img_left, w, lx, ly);
            let cr = sample_rgb(&img_right, w, rx, ry);
            let d = ((cl[0] - cr[0]).abs() + (cl[1] - cr[1]).abs() + (cl[2] - cr[2]).abs()) / 3.0;
            interior_diff_sum += d;
            interior_max_diff = interior_max_diff.max(d);
            interior_luma_sum += 0.5 * (luma(cl) + luma(cr));
            interior_samples += 1;
        }
    }
    let interior_mean_diff = interior_diff_sum / interior_samples as f32;
    let interior_mean_luma = interior_luma_sum / interior_samples as f32;

    eprintln!(
        "parallax test: mullion_max_luma={mullion_luma_max:.1}, mullion_diff={mullion_mean_diff:.2}, \
         interior_luma={interior_mean_luma:.1}, interior_mean_diff={interior_mean_diff:.2}, interior_max_diff={interior_max_diff:.2}"
    );

    assert!(
        mullion_luma_max < interior_mean_luma * 0.45,
        "mullions should read dark compared to lit interior panes ({mullion_luma_max:.1} vs {interior_mean_luma:.1})"
    );
    assert!(
        mullion_mean_diff < 10.0,
        "mullion pixels must stay locked on the facade plane (mean diff {mullion_mean_diff:.2})"
    );
    assert!(
        interior_mean_diff > 12.0 && interior_max_diff > 35.0,
        "interior 3D parallax must shift measurably between x=-2.5 and x=+2.5 (mean={interior_mean_diff:.2}, max={interior_max_diff:.2})"
    );
    assert!(
        interior_mean_diff > mullion_mean_diff * 3.0,
        "interior parallax shift ({interior_mean_diff:.2}) must greatly exceed mullion shift ({mullion_mean_diff:.2})"
    );
    assert_eq!(gpu.errors(), 0, "zero wgpu validation errors expected");
}

#[test]
fn interior_glass_fresnel_increases_at_grazing_angle() {
    let (w, h) = (384, 384);
    let Some((_guard, gpu, mut r)) = setup(w, h, DebugView::Lit, false) else {
        return;
    };

    // Large dark-room glass facade (lit_ratio = 0.0, mullion_width = 0.0) under clear afternoon sky.
    let mesh = r.upload_mesh(&facade_quad(8.0, 12.0, 2.0, 2.0));
    let mat = make_glass_material(&mut r, 0.9, 0.0, 0.0, [1.0; 4]);
    let inst = [MeshInstance::new(mesh, mat, Mat4::IDENTITY)];

    let env = Environment::at_time(14.5);
    let target = Vec3::new(0.0, 5.0, 0.0);

    // Head-on (NdotV ~ 1.0, F ~ 0.05) vs grazing ~78 deg off normal (NdotV ~ 0.20, F ~ 0.36).
    let cam_head_on = Camera::look_at(Vec3::new(0.0, 4.2, 6.0), target, 45f32.to_radians());
    let cam_grazing = Camera::look_at(Vec3::new(5.8, 4.2, 1.2), target, 45f32.to_radians());

    let img_head = render_frame(&mut r, cam_head_on, env, &inst, &[]);
    let img_graz = render_frame(&mut r, cam_grazing, env, &inst, &[]);

    let (hx, hy) = project_to_pixel(&cam_head_on, w, h, target);
    let (gx, gy) = project_to_pixel(&cam_grazing, w, h, target);
    let head_luma = region_mean_luma(&img_head, w, hx, hy, 8);
    let graz_luma = region_mean_luma(&img_graz, w, gx, gy, 8);

    eprintln!("fresnel test: head_on_luma={head_luma:.2}, grazing_luma={graz_luma:.2}");
    assert!(
        graz_luma > head_luma * 1.6 + 10.0,
        "grazing angle reflection ({graz_luma:.2}) must be significantly brighter than head-on ({head_luma:.2})"
    );
    assert_eq!(gpu.errors(), 0, "zero wgpu validation errors expected");
}

#[test]
fn interior_glass_night_rain_tower_proof_capture() {
    let (half_w, h) = (640u32, 720u32);
    let Some((_guard, gpu, mut r)) = setup(half_w, h, DebugView::Lit, true) else {
        return;
    };

    // Wet night-rain atmosphere so the glass reflects subtle rain/sky/neon glints and wet plaza puddles.
    let weather = WeatherState::from_params(0.32, 0.0, 0.90, 0.62, 0.0);
    r.set_weather(&weather);

    // Hero glass curtain-wall skyscraper + secondary adjacent cool-tinted glass tower.
    let tower_mesh = r.upload_mesh(&glass_tower_box(6.0, 34.0, 6.0, 4.0, 11.0, 4.0));
    let tower_mat = make_glass_material(&mut r, 0.92, 0.34, 0.072, [0.95, 0.98, 1.0, 1.0]);

    let bg_tower_mesh = r.upload_mesh(&glass_tower_box(5.5, 42.0, 5.5, 4.0, 14.0, 4.0));
    let bg_tower_mat = make_glass_material(&mut r, 1.05, 0.28, 0.068, [0.78, 0.90, 1.0, 1.0]);

    // Dark architectural granite/steel corner piers, roof parapet, lobby plinth & wet asphalt plaza.
    let pier_mesh = r.upload_mesh(&solid_box(0.55, 34.6, 0.55));
    let parapet_mesh = r.upload_mesh(&solid_box(6.35, 1.2, 6.35));
    let plinth_mesh = r.upload_mesh(&solid_box(6.45, 2.2, 6.45));
    let ground_mesh = r.upload_mesh(&ground_quad(65.0));

    let steel_mat = make_solid_material(&mut r, [38, 42, 50, 255], 110, 165);
    let asphalt_mat = make_solid_material(&mut r, [28, 30, 36, 255], 175, 0);

    let mut instances = Vec::new();
    // Main hero tower at origin
    instances.push(MeshInstance::new(tower_mesh, tower_mat, Mat4::from_translation(Vec3::new(0.0, 2.0, 0.0))));
    // Architectural steel corner piers & roof crown on hero tower
    for &(cx, cz) in &[(-6.0, 6.0), (6.0, 6.0), (6.0, -6.0), (-6.0, -6.0)] {
        instances.push(MeshInstance::new(pier_mesh, steel_mat, Mat4::from_translation(Vec3::new(cx, 2.0, cz))));
    }
    instances.push(MeshInstance::new(plinth_mesh, steel_mat, Mat4::IDENTITY));
    instances.push(MeshInstance::new(parapet_mesh, steel_mat, Mat4::from_translation(Vec3::new(0.0, 36.0, 0.0))));

    // Secondary skyline tower behind & to the right
    instances.push(MeshInstance::new(
        bg_tower_mesh,
        bg_tower_mat,
        Mat4::from_translation(Vec3::new(-16.5, 0.0, -14.0)),
    ));
    instances.push(MeshInstance::new(
        bg_tower_mesh,
        bg_tower_mat,
        Mat4::from_translation(Vec3::new(18.0, 0.0, -12.5)),
    ));

    // Wet night street plaza
    instances.push(MeshInstance::new(ground_mesh, asphalt_mat, Mat4::IDENTITY));

    // Neon street-level & mid-facade city lights (realistic night-city kilocandela units)
    // that cast subtle specular reflections across the pillowed glass panes & brushed mullions.
    let lights = [
        Light::point(Vec3::new(-11.0, 10.0, 13.5), [0.16, 0.86, 1.0], 1.6, 36.0),
        Light::point(Vec3::new(13.5, 8.0, 12.0), [1.0, 0.28, 0.54], 1.5, 34.0),
        Light::point(Vec3::new(1.5, 5.5, 16.0), [1.0, 0.70, 0.34], 1.2, 30.0),
        Light::point(Vec3::new(14.5, 20.0, 2.0), [0.24, 0.78, 1.0], 1.3, 34.0),
    ];

    let mut env = Environment::at_time(22.8);
    env.exposure_bias = 0.25;

    // Two contrasting camera angles on the SAME 3D glass tower corner (left-street & right-elevated)
    // so both halves show the same front facade shifting in real 3D parallax + Fresnel reflections + wet plaza.
    let cam_a = Camera::look_at(Vec3::new(-14.5, 7.0, 20.5), Vec3::new(0.5, 14.5, 1.0), 46f32.to_radians());
    let cam_b = Camera::look_at(Vec3::new(15.5, 13.5, 19.5), Vec3::new(-0.5, 14.0, 0.5), 46f32.to_radians());

    let left_rgba = render_frame(&mut r, cam_a, env, &instances, &lights);
    r.reset_history();
    let right_rgba = render_frame(&mut r, cam_b, env, &instances, &lights);

    // Stitch side-by-side into 1280x720 with a crisp 2px divider.
    let full_w = half_w * 2;
    let mut combined = vec![0u8; (full_w * h * 4) as usize];
    for y in 0..h {
        let dst_row = (y * full_w * 4) as usize;
        let src_row = (y * half_w * 4) as usize;
        let half_bytes = (half_w * 4) as usize;
        combined[dst_row..dst_row + half_bytes].copy_from_slice(&left_rgba[src_row..src_row + half_bytes]);
        combined[dst_row + half_bytes..dst_row + half_bytes * 2].copy_from_slice(&right_rgba[src_row..src_row + half_bytes]);
        // 2px crisp seam divider at center
        for dx in 0..2u32 {
            let seam = dst_row + ((half_w - 1 + dx) * 4) as usize;
            combined[seam..seam + 4].copy_from_slice(&[20, 24, 32, 255]);
        }
    }

    let out_path = out_dir().join("glass_parallax_proof.png");
    save_png(&out_path, full_w, h, &combined);

    assert!(out_path.exists(), "proof image must be written to {}", out_path.display());
    let file_len = std::fs::metadata(&out_path).expect("stat proof PNG").len();
    assert!(file_len > 20_000, "proof PNG should be non-trivial ({file_len} bytes)");
    assert_eq!(gpu.errors(), 0, "zero wgpu validation errors expected");
    eprintln!("wrote proof capture: {} ({file_len} bytes)", out_path.display());
}
