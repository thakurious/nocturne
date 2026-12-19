//! W9-B1 GPU integration tests: reverse-Z Hi-Z depth pyramid + crisp roughness-gated screen-space
//! reflections with temporal reprojection and environment fallback.
//! All GPU tests serialise on GPU_LOCK (Mesa crashes with concurrent devices).

use glam::{Mat4, Vec2, Vec3};
use nocturne_core::{MeshData, TextureData, TextureKind};
use nocturne_render::*;
use std::path::Path;

static GPU_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn out_dir() -> std::path::PathBuf {
    std::env::var_os("NOCTURNE_TEST_OUT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("nocturne-tests/hiz_ssr"))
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
    s.clouds_quality = Level::High;
    s.volumetric_fog_quality = Level::Off;
    s.gi_quality = Level::Off;
    s.shadows.cascades = 0;
    s.dynamic_resolution = false;
    s
}

fn setup(w: u32, h: u32, preset: QualityPreset, render_scale: f32) -> Option<(std::sync::MutexGuard<'static, ()>, Gpu, Renderer)> {
    let guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return None;
        }
    };
    let mut settings = base_settings(preset);
    settings.render_scale = render_scale;
    let r = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, settings);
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
    let base = 0u32;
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
    m.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    m
}

/// Solid box with CCW outward faces, base at y = 0.
fn solid_box(half_w: f32, height: f32, half_d: f32) -> MeshData {
    let mut m = MeshData::default();
    // +Z
    push_quad(&mut m, [-half_w, 0.0, half_d], [half_w, 0.0, half_d], [half_w, height, half_d], [-half_w, height, half_d], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0]);
    // +X
    push_quad(&mut m, [half_w, 0.0, half_d], [half_w, 0.0, -half_d], [half_w, height, -half_d], [half_w, height, half_d], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0, 1.0]);
    // -Z
    push_quad(&mut m, [half_w, 0.0, -half_d], [-half_w, 0.0, -half_d], [-half_w, height, -half_d], [half_w, height, -half_d], [0.0, 0.0, -1.0], [-1.0, 0.0, 0.0, 1.0]);
    // -X
    push_quad(&mut m, [-half_w, 0.0, -half_d], [-half_w, 0.0, half_d], [-half_w, height, half_d], [-half_w, height, -half_d], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 1.0]);
    // +Y
    push_quad(&mut m, [-half_w, height, half_d], [half_w, height, half_d], [half_w, height, -half_d], [-half_w, height, -half_d], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0, 1.0]);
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

fn build_calibration_street(r: &mut Renderer) -> Vec<MeshInstance> {
    let flat_n = TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255]);
    let asphalt_n = bumpy_asphalt_normal(64);
    let asphalt = make_material(r, [64, 64, 64, 255], &asphalt_n, 238, 0, [0.0; 3], 7.0);
    let concrete = make_material(r, [44, 44, 46, 255], &flat_n, 215, 0, [0.0; 3], 1.0);
    let cyan = make_material(r, [0, 0, 0, 255], &flat_n, 255, 0, [0.004, 0.060, 0.075], 1.0);
    let magenta = make_material(r, [0, 0, 0, 255], &flat_n, 255, 0, [0.070, 0.004, 0.060], 1.0);
    let amber = make_material(r, [0, 0, 0, 255], &flat_n, 255, 0, [0.075, 0.035, 0.004], 1.0);

    let floor_mesh = r.upload_mesh(&ground_quad(26.0));
    let pillar_mesh = r.upload_mesh(&solid_box(0.22, 4.2, 0.22));
    let building_mesh = r.upload_mesh(&solid_box(1.0, 1.0, 1.0));

    vec![
        MeshInstance::new(floor_mesh, asphalt, Mat4::IDENTITY),
        // Dark buildings framing the street and closing the far end (low enough to show overcast sky).
        MeshInstance::new(building_mesh, concrete, Mat4::from_scale_rotation_translation(Vec3::new(9.0, 6.5, 2.0), glam::Quat::IDENTITY, Vec3::new(-16.0, 0.0, -11.5))),
        MeshInstance::new(building_mesh, concrete, Mat4::from_scale_rotation_translation(Vec3::new(9.0, 6.5, 2.0), glam::Quat::IDENTITY, Vec3::new(16.0, 0.0, -11.5))),
        MeshInstance::new(building_mesh, concrete, Mat4::from_scale_rotation_translation(Vec3::new(22.0, 5.2, 1.0), glam::Quat::IDENTITY, Vec3::new(0.0, 0.0, -13.5))),
        // Three emissive neon pillars in cyan, magenta and amber.
        MeshInstance::new(pillar_mesh, cyan, Mat4::from_translation(Vec3::new(-4.8, 0.9, -6.2))),
        MeshInstance::new(pillar_mesh, magenta, Mat4::from_translation(Vec3::new(0.0, 0.9, -6.8))),
        MeshInstance::new(pillar_mesh, amber, Mat4::from_translation(Vec3::new(4.8, 0.9, -6.2))),
        // Matching horizontal neon bars on the far facade broaden the wet-street colour reflections.
        MeshInstance::new(building_mesh, cyan, Mat4::from_scale_rotation_translation(Vec3::new(2.2, 0.40, 0.15), glam::Quat::IDENTITY, Vec3::new(-4.8, 2.0, -12.25))),
        MeshInstance::new(building_mesh, magenta, Mat4::from_scale_rotation_translation(Vec3::new(2.2, 0.40, 0.15), glam::Quat::IDENTITY, Vec3::new(0.0, 2.0, -12.25))),
        MeshInstance::new(building_mesh, amber, Mat4::from_scale_rotation_translation(Vec3::new(2.2, 0.40, 0.15), glam::Quat::IDENTITY, Vec3::new(4.8, 2.0, -12.25))),
    ]
}

fn night_camera() -> Camera {
    Camera::look_at(Vec3::new(0.0, 2.1, 7.0), Vec3::new(0.0, 0.7, -5.0), 56f32.to_radians())
}

fn calibration_env() -> Environment {
    let mut env = Environment::at_time(0.0);
    // Slightly lifted cool overcast night sky so wet puddles have a readable environment fallback.
    let sky = Vec3::new(0.020, 0.021, 0.0225);
    env.sky_zenith = sky;
    env.sky_horizon = sky * 1.35;
    env.ground_ambient = Vec3::new(0.0095, 0.010, 0.0105);
    env.ambient_fill = Vec3::new(0.0145, 0.015, 0.0155);
    env.ambient_cube = [Vec3::new(0.020, 0.021, 0.022); 6];
    env.fog_density = 0.0035;
    env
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

fn chroma(px: &[u8]) -> f32 {
    let r = px[0] as f32;
    let g = px[1] as f32;
    let b = px[2] as f32;
    ((r - g).abs() + (g - b).abs() + (r - b).abs()) / 3.0
}

#[derive(Default)]
struct FloorStats {
    mean_luma: f32,
    mean_chroma: f32,
    gradient: f32,
    isolated_bright: usize,
    puddle_dark_voids: usize,
}

fn floor_stats(img: &[u8], w: usize, h: usize) -> FloorStats {
    let x0 = w * 8 / 100;
    let x1 = w * 92 / 100;
    let y0 = h * 54 / 100;
    let y1 = h * 94 / 100;
    let mut sum_l = 0.0;
    let mut sum_c = 0.0;
    let mut sum_g = 0.0;
    let mut n = 0usize;
    let mut isolated = 0usize;
    let mut voids = 0usize;
    for y in y0.max(2)..(y1.min(h - 2)) {
        for x in x0.max(2)..(x1.min(w - 2)) {
            let i = (y * w + x) * 4;
            let p = &img[i..i + 4];
            let l = luma(p);
            sum_l += l;
            sum_c += chroma(p);
            let rc = p[0] as f32;
            let gc = p[1] as f32;
            let bc = p[2] as f32;
            if l < 3.0 && rc + gc + bc < 10.0 {
                voids += 1;
            }
            let gx = (luma(&img[i + 4..i + 8]) - luma(&img[i - 4..i])).abs();
            let gy = (luma(&img[(i + w * 4)..(i + w * 4 + 4)]) - luma(&img[(i - w * 4)..(i - w * 4 + 4)])).abs();
            sum_g += gx + gy;
            let mut nb_max = 0.0f32;
            for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let j = ((y as i32 + dy) as usize * w + (x as i32 + dx) as usize) * 4;
                    nb_max = nb_max.max(luma(&img[j..j + 4]));
                }
            }
            if l > 36.0 && l > nb_max + 22.0 {
                isolated += 1;
            }
            n += 1;
        }
    }
    let nf = n.max(1) as f32;
    FloorStats {
        mean_luma: sum_l / nf,
        mean_chroma: sum_c / nf,
        gradient: sum_g / nf,
        isolated_bright: isolated,
        puddle_dark_voids: voids,
    }
}

#[test]
fn hiz_pyramid_builds_conservative_max_chain_on_odd_resolution() {
    let (w, h) = (321u32, 201u32);
    let Some((_guard, gpu, mut r)) = setup(w, h, QualityPreset::High, 1.0) else { return };
    let instances = build_calibration_street(&mut r);
    r.set_weather(&WeatherState::preset(WeatherPreset::HeavyRain));
    let env = calibration_env();
    let cam = night_camera();
    let _ = render(&mut r, cam, env, 0.05, &instances);
    assert_eq!(gpu.errors(), 0, "odd-resolution Hi-Z frame must have zero wgpu validation errors");
    r.wait_idle();

    let expected_sizes = nocturne_render::passes::hiz::mip_sizes_for((w, h));
    let hiz = r.hiz();
    let sizes = hiz.mip_sizes().to_vec();
    assert_eq!(sizes, expected_sizes, "Hi-Z mip chain dimensions must match ceil-halving rule");
    assert!(sizes.len() >= 5, "expected a full mip chain, got {}", sizes.len());
    assert!(*sizes.last().unwrap() <= (16, 16) || sizes.len() == 8);
    let texture = hiz.texture().expect("Hi-Z texture must be allocated after render");

    let mut mip_data: Vec<Vec<f32>> = Vec::new();
    for (level, &(mw, mh)) in sizes.iter().enumerate() {
        let row_bytes = mw * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = row_bytes.div_ceil(align) * align;
        let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hiz readback"),
            size: (padded * mh) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("hiz readback") });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: level as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(mh),
                },
            },
            wgpu::Extent3d { width: mw, height: mh, depth_or_array_layers: 1 },
        );
        gpu.queue.submit([enc.finish()]);
        let slice = buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().expect("map recv").expect("map Hi-Z mip");
        {
            let data = slice.get_mapped_range().expect("mapped range");
            let mut values = Vec::with_capacity((mw * mh) as usize);
            for y in 0..mh as usize {
                let row = &data[y * padded as usize..y * padded as usize + row_bytes as usize];
                let floats: &[f32] = bytemuck::cast_slice(row);
                values.extend_from_slice(floats);
            }
            mip_data.push(values);
        }
        buf.unmap();
    }

    // Every texel finite and inside reverse-Z [0, 1].
    for (level, values) in mip_data.iter().enumerate() {
        for &v in values {
            assert!(v.is_finite(), "Hi-Z mip {level} has non-finite texel {v}");
            assert!((0.0..=1.0).contains(&v), "Hi-Z mip {level} depth out of range: {v}");
        }
    }
    // Every coarser level is exactly the MAX of its child footprint, including extra odd-dimension
    // border texels folded into the last coarse cell.
    for level in 1..mip_data.len() {
        let (sw, sh) = sizes[level - 1];
        let (dw, dh) = sizes[level];
        let src = &mip_data[level - 1];
        let dst = &mip_data[level];
        for y in 0..dh {
            for x in 0..dw {
                let sx0 = (x * 2).min(sw - 1);
                let sx1 = if x == dw - 1 && sw % 2 == 1 { sw - 1 } else { (x * 2 + 1).min(sw - 1) };
                let sy0 = (y * 2).min(sh - 1);
                let sy1 = if y == dh - 1 && sh % 2 == 1 { sh - 1 } else { (y * 2 + 1).min(sh - 1) };
                let mut m = 0.0f32;
                for sy in sy0..=sy1 {
                    for sx in sx0..=sx1 {
                        m = m.max(src[sy as usize * sw as usize + sx as usize]);
                    }
                }
                let got = dst[y as usize * dw as usize + x as usize];
                assert!(
                    (got - m).abs() < 1e-5,
                    "Hi-Z mip {level} ({dw}x{dh}) cell ({x},{y}) = {got}, expected max {m}"
                );
            }
        }
    }
    eprintln!("Hi-Z pyramid verified on odd {w}x{h}: {} mips, exact conservative max chain", sizes.len());
}

#[test]
fn ssr_calibration_night_and_puddle_damp_split() {
    let (w, h) = (1280u32, 720u32);
    let Some((_guard, gpu, mut r)) = setup(w, h, QualityPreset::High, 1.0) else { return };
    let instances = build_calibration_street(&mut r);
    let cam = night_camera();
    let env = calibration_env();

    // Heavy rain wet street with broad standing mirror puddles.
    let wet_street = WeatherState::from_params(0.82, 0.0, 0.95, 0.85, 0.0)
        .with_storm(Vec2::new(1.9, 0.9), 0.0026, Some(0.89));
    r.set_weather(&wet_street);
    let mut frame_stats = FrameStats::default();
    for f in 0..5 {
        let (_, st) = render(&mut r, cam, env, 0.26 + f as f32 / 60.0, &instances);
        frame_stats = st;
    }
    let (night, st_night) = render(&mut r, cam, env, 0.36, &instances);
    assert_eq!(gpu.errors(), 0, "Hi-Z SSR night calibration must have zero wgpu validation errors");
    let night_path = out_dir().join("ssr_calibration_night.png");
    save_png(&night_path, w, h, &night);
    let ns = floor_stats(&night, w as usize, h as usize);
    eprintln!(
        "SSR calibration night: floor mean luma {:.2}, chroma {:.2}, gradient {:.2}, isolated bright {}, dark voids {}; hiz {:?} ms ssr {:?} ms",
        ns.mean_luma,
        ns.mean_chroma,
        ns.gradient,
        ns.isolated_bright,
        ns.puddle_dark_voids,
        st_night.passes.iter().find(|p| p.name == pass_names::HIZ).and_then(|p| p.gpu_ms),
        st_night.passes.iter().find(|p| p.name == pass_names::SSR).and_then(|p| p.gpu_ms),
    );
    assert!(ns.mean_luma > 4.0, "night wet street should not render as a black void: mean luma {:.2}", ns.mean_luma);
    assert!(ns.puddle_dark_voids * 200 < w as usize * h as usize, "puddles should not leave large dead-black voids: {} dark pixels (<0.5% budget)", ns.puddle_dark_voids);
    assert!(ns.isolated_bright * 100 < w as usize * h as usize, "mirror SSR must not produce confetti speckles: {}", ns.isolated_bright);
    let _ = frame_stats;

    // Split proof: left = standing puddles in heavy rain, right = damp-only asphalt (puddle level 0).
    let (sw, sh) = (640u32, 360u32);
    let mut split = vec![0u8; (sw as usize * 2) * sh as usize * 4];

    let puddle_weather = wet_street;
    r.resize(sw, sh);
    r.reset_history();
    r.set_weather(&puddle_weather);
    for f in 0..4 {
        let _ = render(&mut r, cam, env, 0.5 + f as f32 / 60.0, &instances);
    }
    let (left, _) = render(&mut r, cam, env, 0.58, &instances);

    let damp_weather = WeatherState::from_params(0.0, 0.0, 0.78, 0.0, 0.0).with_storm(Vec2::new(1.8, 0.8), 0.0026, Some(0.89));
    r.reset_history();
    r.set_weather(&damp_weather);
    for f in 0..4 {
        let _ = render(&mut r, cam, env, 0.7 + f as f32 / 60.0, &instances);
    }
    let (right, _) = render(&mut r, cam, env, 0.78, &instances);
    assert_eq!(gpu.errors(), 0, "puddle/damp split renders must have zero wgpu validation errors");

    for y in 0..sh as usize {
        for x in 0..sw as usize {
            let src = (y * sw as usize + x) * 4;
            let dst_l = (y * (sw as usize * 2) + x) * 4;
            split[dst_l..dst_l + 4].copy_from_slice(&left[src..src + 4]);
            let dst_r = (y * (sw as usize * 2) + sw as usize + x) * 4;
            split[dst_r..dst_r + 4].copy_from_slice(&right[src..src + 4]);
        }
    }
    let split_path = out_dir().join("ssr_calibration_split.png");
    save_png(&split_path, sw * 2, sh, &split);

    let ls = floor_stats(&left, sw as usize, sh as usize);
    let rs = floor_stats(&right, sw as usize, sh as usize);
    eprintln!(
        "SSR split floor: puddle luma {:.2} chroma {:.2} grad {:.2} isolated {} | damp luma {:.2} chroma {:.2} grad {:.2} isolated {}",
        ls.mean_luma, ls.mean_chroma, ls.gradient, ls.isolated_bright, rs.mean_luma, rs.mean_chroma, rs.gradient, rs.isolated_bright
    );
    assert!(
        ls.mean_chroma > rs.mean_chroma * 1.25 && ls.mean_chroma > 2.5,
        "puddle reflections must show clearly stronger neon colour contrast than damp asphalt: puddle {:.2} vs damp {:.2}",
        ls.mean_chroma,
        rs.mean_chroma
    );
    assert!(
        ls.mean_luma > rs.mean_luma * 1.05,
        "puddle mirror reflections should lift the wet floor above damp asphalt: puddle {:.2} vs damp {:.2}",
        ls.mean_luma,
        rs.mean_luma
    );
    // Dielectric water F0 (0.02..0.05) carries less reflection energy at steep view angles than the old
    // chrome-like fallback, so the crispness proof compares the sharp reflection gradient against damp
    // asphalt's normal-map gradient with a physically realistic margin.
    assert!(
        ls.gradient > rs.gradient * 1.20,
        "puddle mirror reflections must stay crisp (sharp edges from reflected pillars/bars), not smeared: puddle {:.2} vs damp {:.2}",
        ls.gradient,
        rs.gradient
    );
    assert!(
        ls.puddle_dark_voids * 200 < sw as usize * sh as usize,
        "puddles must not contain large dead-black reflection voids: {} dark pixels (<0.5% budget)",
        ls.puddle_dark_voids
    );
    assert!(
        ls.isolated_bright * 80 < sw as usize * sh as usize,
        "puddles must not show confetti/speckle artifacts: {} isolated bright pixels",
        ls.isolated_bright
    );
}

#[test]
fn ssr_hi_z_gpu_cost_under_budget_at_1920x1200_high() {
    let (w, h) = (1920u32, 1200u32);
    let Some((_guard, gpu, mut r)) = setup(w, h, QualityPreset::High, 0.80) else { return };
    let instances = build_calibration_street(&mut r);
    let cam = night_camera();
    let env = calibration_env();
    r.set_weather(&WeatherState::preset(WeatherPreset::HeavyRain));
    r.set_sync_timings(true);
    for f in 0..10 {
        let _ = render(&mut r, cam, env, 0.2 + f as f32 / 60.0, &instances);
    }
    let mut hiz_samples: Vec<f32> = Vec::new();
    let mut ssr_samples: Vec<f32> = Vec::new();
    let mut last: FrameStats = FrameStats::default();
    for f in 0..6 {
        let (_, st) = render(&mut r, cam, env, 0.3 + f as f32 / 60.0, &instances);
        if let Some(p) = st.passes.iter().find(|p| p.name == pass_names::HIZ) {
            if let Some(ms) = p.gpu_ms {
                hiz_samples.push(ms);
            }
        }
        if let Some(p) = st.passes.iter().find(|p| p.name == pass_names::SSR) {
            if let Some(ms) = p.gpu_ms {
                ssr_samples.push(ms);
            }
        }
        last = st;
    }
    // Report the median of the timed frames: robust to a single scheduling hiccup while measuring the
    // real per-frame GPU pass cost.
    let median = |samples: &mut Vec<f32>| -> Option<f32> {
        if samples.is_empty() {
            return None;
        }
        samples.sort_by(|a, b| a.total_cmp(b));
        Some(samples[samples.len() / 2])
    };
    let hiz_count = hiz_samples.len() as u32;
    let ssr_count = ssr_samples.len() as u32;
    let hiz_avg = median(&mut hiz_samples).unwrap_or(0.0);
    let ssr_avg = median(&mut ssr_samples).unwrap_or(0.0);
    let total = hiz_avg + ssr_avg;
    assert_eq!(gpu.errors(), 0, "1920x1200 High Hi-Z SSR timing frame must have zero wgpu validation errors");
    assert_eq!(last.render_size, (1536, 960), "High preset should render at 0.80 scale for the 1920x1200 benchmark");
    eprintln!(
        "Hi-Z + SSR GPU cost @1920x1200 High (render {}x{}): hiz {:.3} ms + ssr {:.3} ms = {:.3} ms ({} / {} timed frames)",
        last.render_size.0, last.render_size.1, hiz_avg, ssr_avg, total, hiz_count, ssr_count
    );
    let hiz_rec = last.passes.iter().find(|p| p.name == pass_names::HIZ);
    let ssr_rec = last.passes.iter().find(|p| p.name == pass_names::SSR);
    assert!(hiz_rec.is_some(), "renderer must record the 'hiz' pass timing scope");
    assert!(ssr_rec.is_some(), "renderer must record the 'ssr' pass timing scope");
    if hiz_rec.and_then(|p| p.gpu_ms).is_some() && ssr_rec.and_then(|p| p.gpu_ms).is_some() {
        assert!(total <= 1.8, "Hi-Z + SSR GPU pass budget exceeded: {:.3} ms > 1.8 ms", total);
    }
}
