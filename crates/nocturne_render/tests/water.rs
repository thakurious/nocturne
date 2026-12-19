//! Water acceptance tests (docs/wave4/W1-water.md). CPU wave model tests run first; GPU tests serialise on the
//! process-wide lock because the Mesa driver crashes when several devices are live at once.

use glam::{Mat4, Quat, Vec2, Vec3};
use nocturne_core::{MeshData, Rng, TextureData, TextureKind};
use nocturne_render::water::*;
use nocturne_render::*;

const G: f32 = 9.81;

// All GPU tests in this file serialise on this lock: the Mesa driver crashes when several devices are live in
// one process.
static GPU_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn wind_of(speed: f32) -> Vec2 {
    // Wind along +X for predictable dispersion; magnitude = speed.
    Vec2::new(speed, 0.0)
}

fn band_displacement(set: &WaveSet, band: usize, x: Vec2, t: f32) -> Vec3 {
    let mut d = Vec3::ZERO;
    for w in &set.bands[band] {
        let theta = w.k.dot(x) - w.omega * t + w.phase;
        let (s, c) = theta.sin_cos();
        let k_abs = w.k.length();
        d.y += w.amplitude * c;
        d.x += -set.chop * w.amplitude * (w.k.x / k_abs) * s;
        d.z += -set.chop * w.amplitude * (w.k.y / k_abs) * s;
    }
    d
}

fn band_jacobian(set: &WaveSet, band: usize, x: Vec2, t: f32) -> f32 {
    let (mut dxx, mut dzz, mut dxz) = (0.0f32, 0.0f32, 0.0f32);
    for w in &set.bands[band] {
        let theta = w.k.dot(x) - w.omega * t + w.phase;
        let c = theta.cos();
        let k_abs = w.k.length();
        let ch = -set.chop * w.amplitude * c / k_abs;
        dxx += ch * w.k.x * w.k.x;
        dzz += ch * w.k.y * w.k.y;
        dxz += ch * w.k.x * w.k.y;
    }
    (1.0 + dxx) * (1.0 + dzz) - dxz * dxz
}

#[test]
fn criterion_1_significant_height() {
    for v in [2.0f32, 5.0, 10.0, 15.0] {
        let set = WaveSet::new(wind_of(v), 200.0, 1.0, 32, 0x5EED_4A11);
        let want = 0.21 * v * v / G;
        let got = set.significant_height();
        let err = (got - want).abs() / want;
        assert!(err <= 0.02, "V={v}: Hs {got} vs {want} (err {err})");
    }
}

#[test]
fn criterion_2_zero_wind_or_scale_is_flat() {
    let mut rng = Rng::new(7);
    for set in [
        WaveSet::new(Vec2::ZERO, 200.0, 1.0, 32, 99),
        WaveSet::new(Vec2::new(3.0, 1.0), 200.0, 0.0, 32, 99),
    ] {
        assert_eq!(set.significant_height(), 0.0);
        for _ in 0..100 {
            let x = Vec2::new(rng.range(-100.0, 100.0), rng.range(-100.0, 100.0));
            let t = rng.range(0.0, 100.0);
            let d = set.displacement(x, t);
            assert_eq!(d.x, 0.0);
            assert_eq!(d.y, 0.0);
            assert_eq!(d.z, 0.0);
        }
    }
}

#[test]
fn criterion_3_band_tiling() {
    let set = WaveSet::new(Vec2::new(4.0, 1.5), 200.0, 1.0, 32, 0x5EED_4A11);
    let mut rng = Rng::new(1234);
    for band in 0..4 {
        let l = BAND_TILES[band];
        for _ in 0..32 {
            let x = Vec2::new(rng.range(0.0, l), rng.range(0.0, l));
            let t = rng.range(0.0, 50.0);
            let d0 = band_displacement(&set, band, x, t);
            let dx = band_displacement(&set, band, x + Vec2::new(l, 0.0), t);
            let dz = band_displacement(&set, band, x + Vec2::new(0.0, l), t);
            assert!((d0 - dx).length() < 1e-4, "band {band} x tile seam: {d0:?} vs {dx:?}");
            assert!((d0 - dz).length() < 1e-4, "band {band} z tile seam: {d0:?} vs {dz:?}");
        }
    }
}

#[test]
fn criterion_4_dispersion() {
    // Deep water: 10 m wavelength, depth 200 m.
    let set = WaveSet::new(Vec2::new(8.0, 0.0), 200.0, 1.0, 128, 42);
    let mut best: Option<&Wave> = None;
    for band in &set.bands {
        for w in band {
            let lambda = std::f32::consts::TAU / w.k.length();
            if best.map_or(true, |b| (lambda - 10.0).abs() < (std::f32::consts::TAU / b.k.length() - 10.0).abs()) {
                best = Some(w);
            }
        }
    }
    let w = best.expect("a wave near 10 m");
    let k = w.k.length();
    let deep = (G * k).sqrt();
    let err = (w.omega - deep).abs() / deep;
    assert!(err < 0.005, "deep water dispersion: omega {} vs {deep} (k={k}, err={err})", w.omega);

    // Shallow water: 20 m wavelength, depth 0.5 m.
    let set = WaveSet::new(Vec2::new(8.0, 0.0), 0.5, 1.0, 128, 43);
    let mut best: Option<&Wave> = None;
    for band in &set.bands {
        for w in band {
            let lambda = std::f32::consts::TAU / w.k.length();
            if best.map_or(true, |b| (lambda - 20.0).abs() < (std::f32::consts::TAU / b.k.length() - 20.0).abs()) {
                best = Some(w);
            }
        }
    }
    let w = best.expect("a wave near 20 m");
    let k = w.k.length();
    let shallow = k * (G * 0.5).sqrt();
    let err = (w.omega - shallow).abs() / shallow;
    assert!(err < 0.02, "shallow dispersion: omega {} vs {shallow} (k={k}, err={err})", w.omega);
}

#[test]
fn criterion_5_height_at_matches_displaced_surface() {
    let set = WaveSet::new(wind_of(5.0), 200.0, 1.0, 32, 0x5EED_4A11);
    let mut rng = Rng::new(2026);
    let mut worst = 0.0f32;
    for _ in 0..1000 {
        let world = Vec2::new(rng.range(-200.0, 200.0), rng.range(-200.0, 200.0));
        let t = rng.range(0.0, 300.0);
        // Accurate inverse of x + D.xz(x) = world by many fixed-point steps.
        let mut x = world;
        for _ in 0..40 {
            let d = set.displacement(x, t);
            x = world - Vec2::new(d.x, d.z);
        }
        let truth = set.displacement(x, t).y;
        let got = set.height_at(world, t);
        let e = (got - truth).abs();
        worst = worst.max(e);
        assert!(e < 0.005, "height_at at {world:?} t={t}: {got} vs {truth} (err {e})");
    }
    eprintln!("height_at worst error: {:.4} mm", worst * 1000.0);
}

#[test]
fn criterion_6_determinism() {
    let a = WaveSet::new(Vec2::new(5.0, 2.0), 200.0, 1.0, 32, 0xABCD);
    let b = WaveSet::new(Vec2::new(5.0, 2.0), 200.0, 1.0, 32, 0xABCD);
    assert_eq!(a.chop.to_bits(), b.chop.to_bits());
    assert_eq!(a.significant_height().to_bits(), b.significant_height().to_bits());
    for band in 0..4 {
        assert_eq!(a.bands[band].len(), b.bands[band].len());
        for (wa, wb) in a.bands[band].iter().zip(&b.bands[band]) {
            assert_eq!(wa.k.x.to_bits(), wb.k.x.to_bits());
            assert_eq!(wa.k.y.to_bits(), wb.k.y.to_bits());
            assert_eq!(wa.amplitude.to_bits(), wb.amplitude.to_bits());
            assert_eq!(wa.omega.to_bits(), wb.omega.to_bits());
            assert_eq!(wa.phase.to_bits(), wb.phase.to_bits());
        }
        assert_eq!(a.slope_variance(band).to_bits(), b.slope_variance(band).to_bits());
    }
}


#[test]
fn water_shaders_validate_with_naga() {
    for (entry, defs) in [
        ("water.wgsl", &[][..]),
        ("water.wgsl", &[("BOUNDED", "")][..]),
        ("water_bands.wgsl", &[][..]),
        ("water_history.wgsl", &[][..]),
    ] {
        let pre = nocturne_render::water::shader::preprocess(entry, defs).unwrap_or_else(|e| panic!("{e}"));
        nocturne_render::shader::validate(&pre, entry).unwrap_or_else(|e| panic!("{e}"));
    }
}

#[test]
fn criterion_8_gpu_band_tiles_match_cpu() {
    let _guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match nocturne_render::create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return;
        }
    };
    let set = WaveSet::new(Vec2::new(6.0, 2.5), 200.0, 1.0, 32, 0x5EED_4A11);
    let time = 3.7f32;
    let mut tiles = BandTiles::new(&gpu.device, &gpu.queue);
    let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("water tiles test") });
    tiles.render(&gpu.device, &gpu.queue, &mut enc, &set, time, true);
    gpu.queue.submit([enc.finish()]);
    let mut rng = Rng::new(55);
    let mut worst = 0.0f32;
    for band in 0..4 {
        let data = tiles.read_displacement(&gpu.device, &gpu.queue, band);
        for _ in 0..16 {
            let ix = rng.range_u32(0, 256);
            let iy = rng.range_u32(0, 256);
            let world = band_tile_center(band, ix, iy);
            let cpu = band_displacement(&set, band, world, time);
            let g = data[(iy * 256 + ix) as usize];
            let diff = (Vec3::new(g[0], g[1], g[2]) - cpu).length();
            worst = worst.max(diff);
            assert!(diff < 0.002, "band {band} texel ({ix},{iy}): GPU {:?} vs CPU {cpu:?}", &g[..3]);
        }
    }
    eprintln!("GPU band tile worst difference: {:.4} mm", worst * 1000.0);
    assert_eq!(gpu.errors(), 0);
}

#[test]
fn criterion_7_jacobian_stays_bounded() {
    const N: usize = 256;
    let mut rng = Rng::new(77);
    for v in [2.0f32, 4.0, 6.0, 8.0, 10.0, 12.0, 14.0, 16.0, 18.0, 20.0] {
        let set = WaveSet::new(wind_of(v), 200.0, 1.0, 32, 0x5EED_4A11);
        for band in 0..4 {
            let l = BAND_TILES[band];
            let mut min_j = f32::INFINITY;
            for iy in 0..N {
                for ix in 0..N {
                    let x = Vec2::new(ix as f32 / N as f32 * l, iy as f32 / N as f32 * l);
                    let j = band_jacobian(&set, band, x, 0.0);
                    if j < min_j {
                        min_j = j;
                    }
                }
            }
            assert!(min_j >= 0.05, "V={v} band={band}: min Jacobian {min_j} < 0.05 (chop {})", set.chop);
        }
        // A few irregular sample times for extra safety.
        let t = rng.range(0.0, 100.0);
        for band in 0..4 {
            let l = BAND_TILES[band];
            for _ in 0..200 {
                let x = Vec2::new(rng.range(0.0, l), rng.range(0.0, l));
                let j = band_jacobian(&set, band, x, t);
                assert!(j >= 0.05, "V={v} band={band} t={t}: Jacobian {j}");
            }
        }
    }
}


// ---------------------------------------------------------------- GPU rendering acceptance tests

fn test_renderer(gpu: &Gpu, w: u32, h: u32) -> Renderer {
    let mut settings = RenderSettings::preset(QualityPreset::High);
    settings.render_scale = 1.0;
    settings.auto_exposure = false;
    settings.taa = false;
    settings.bloom = false;
    settings.gtao_quality = Level::Off;
    settings.clouds_quality = Level::Off;
    settings.volumetric_fog_quality = Level::Off; // water acceptance tests isolate the water pass
    settings.shadows.cascades = 0;
    settings.material.detail = false;
    settings.material.macro_variation = 0.0;
    settings.material.dust = 0.0;
    settings.material.skirt = 0.0;
    Renderer::new(gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, settings)
}

fn srgb_to_lin(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}
fn px_lum_linear(px: &[u8], i: usize) -> f32 {
    let r = srgb_to_lin(px[i] as f32 / 255.0);
    let g = srgb_to_lin(px[i + 1] as f32 / 255.0);
    let b = srgb_to_lin(px[i + 2] as f32 / 255.0);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn flat_set(color: [u8; 4], srgb: bool) -> TextureData {
    let kind = if srgb { TextureKind::Srgb } else { TextureKind::Linear };
    TextureData::solid(16, 16, kind, color)
}

fn xz_plane(half: f32) -> MeshData {
    let mut m = MeshData::default();
    for p in [Vec3::new(-half, 0.0, -half), Vec3::new(-half, 0.0, half), Vec3::new(half, 0.0, -half), Vec3::new(half, 0.0, half)] {
        m.positions.push(p.to_array());
        m.normals.push([0.0, 1.0, 0.0]);
        m.tangents.push([1.0, 0.0, 0.0, 1.0]);
        m.uvs.push([p.x * 0.1, p.z * 0.1]);
        m.colors.push([1.0; 4]);
    }
    m.indices = vec![0, 1, 2, 2, 1, 3];
    m
}

#[test]
fn criterion_10_mirror_reflects_sky() {
    let _g = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return;
        }
    };
    let (w, h) = (480u32, 320u32);
    let mut r = test_renderer(&gpu, w, h);
    let ui = UiDrawList::default();
    let fov: f32 = 60f32.to_radians();
    let cam = Camera::look_at(Vec3::new(0.0, 0.2, 0.0), Vec3::new(0.0, 0.2, -100.0), fov);
    let mut body = WaterBody::ocean(0.0);
    body.wave_scale = 0.0;
    let water = [body];
    let frame = |env: Environment| RenderFrame {
        camera: cam,
        time: 0.0,
        dt: 1.0 / 60.0,
        env,
        instances: &[],
        lights: &[],
        particles: &[],
        decals: &[],
        lines: &[],
        ui: &ui,
        water: &water,
        grass: None,
        impostors: &[],
    };
    let env = Environment::at_time(13.0);
    let _ = r.render_to_rgba8(&frame(env));
    let px = r.render_to_rgba8(&frame(env));
    let ndc = 2f32.to_radians().tan() / (fov * 0.5).tan();
    let row_above = (((1.0 - ndc) * 0.5 * h as f32).round() as usize).min(h as usize - 1);
    let row_below = (((1.0 + ndc) * 0.5 * h as f32).round() as usize).min(h as usize - 1);
    let row_mean = |y: usize| -> f32 {
        let mut sum = 0.0;
        let mut n = 0.0;
        for x in 0..w as usize {
            sum += px_lum_linear(&px, (y * w as usize + x) * 4);
            n += 1.0;
        }
        sum / n
    };
    let above = row_mean(row_above);
    let below = row_mean(row_below);
    let ratio = below / above.max(1e-8);
    eprintln!("mirror test: sky +2deg row {row_above} lum {above:.5}, water -2deg row {row_below} lum {below:.5}, ratio {ratio:.4}");
    assert!(ratio >= 0.85 && ratio <= 1.0, "mirror ratio {ratio:.4} outside [0.85, 1.0] (above {above:.5}, below {below:.5})");
    assert_eq!(gpu.errors(), 0);
}

fn depth_colour_pixel(r: &mut Renderer, mesh: MeshId, mat: MaterialId, ui: &UiDrawList, bed_y: f32, water: &[WaterBody]) -> [f32; 3] {
    let inst = [MeshInstance::new(mesh, mat, Mat4::from_translation(Vec3::new(0.0, bed_y, 0.0)))];
    let cam = Camera { pos: Vec3::new(0.0, 2.0, 0.0), rot: Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2), fov_y: 20f32.to_radians(), near: 0.05 };
    let frame = RenderFrame {
        camera: cam,
        time: 0.0,
        dt: 1.0 / 60.0,
        env: Environment::at_time(12.0),
        instances: &inst,
        lights: &[],
        particles: &[],
        decals: &[],
        lines: &[],
        ui,
        water,
        grass: None,
        impostors: &[],
    };
    let _ = r.render_to_rgba8(&frame);
    let px = r.render_to_rgba8(&frame);
    let w = r.output_size().0;
    let h = r.output_size().1;
    let i = (((h / 2) * w + w / 2) * 4) as usize;
    [srgb_to_lin(px[i] as f32 / 255.0), srgb_to_lin(px[i + 1] as f32 / 255.0), srgb_to_lin(px[i + 2] as f32 / 255.0)]
}

#[test]
fn criterion_11_depth_colour() {
    let _g = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return;
        }
    };
    let mut r = test_renderer(&gpu, 160, 160);
    // A colour-preserving display curve so the red/green ratio of the rendered result reflects the water's
    // absorption instead of the AgX toe lifting the dark red channel.
    {
        let mut s = *r.settings();
        s.post.tonemapper = Tonemapper::Neutral;
        s.post.contrast = 1.0;
        s.post.saturation = 1.0;
        s.post.vignette = 0.0;
        s.post.grain = 0.0;
        r.set_settings(s);
    }
    let albedo = flat_set([188, 188, 188, 255], true);
    let normal = flat_set([128, 128, 255, 255], false);
    let orm = flat_set([255, 230, 0, 128], false);
    let mut desc = MaterialDesc::standard(&albedo, &normal, &orm);
    desc.roughness = 1.0;
    desc.metallic = 0.0;
    desc.detail_strength = 0.0;
    let mat = r.create_material(&desc);
    let mesh = r.upload_mesh(&xz_plane(20.0));
    let ui = UiDrawList::default();
    let mut body = WaterBody::pond(0.0, Vec2::ZERO, Vec2::new(20.0, 20.0), 8.0);
    body.wave_scale = 0.0;
    let water = [body];

    let ref_shallow = depth_colour_pixel(&mut r, mesh, mat, &ui, -0.1, &[]);
    let wet_shallow = depth_colour_pixel(&mut r, mesh, mat, &ui, -0.1, &water);
    let mut worst = 0.0f32;
    for c in 0..3 {
        let ratio = wet_shallow[c] / ref_shallow[c].max(1e-8);
        worst = worst.max((ratio - 1.0).abs());
        assert!((ratio - 1.0).abs() <= 0.12, "shallow 0.1 m channel {c}: wet {:?} vs dry {:?} ratio {ratio}", wet_shallow, ref_shallow);
    }

    let ref_deep = depth_colour_pixel(&mut r, mesh, mat, &ui, -8.0, &[]);
    let wet_deep = depth_colour_pixel(&mut r, mesh, mat, &ui, -8.0, &water);
    let wet_rg = wet_deep[0] / wet_deep[1].max(1e-8);
    let dry_rg = ref_deep[0] / ref_deep[1].max(1e-8);
    let deep_ratio = wet_rg / dry_rg.max(1e-8);
    eprintln!("depth colour: shallow worst rel err {:.4}, wet {wet_shallow:?} dry {ref_shallow:?}", worst);
    eprintln!("depth colour: deep wet {wet_deep:?} dry {ref_deep:?}, r/g ratio {deep_ratio:.4}");
    assert!(deep_ratio < 0.10, "deep 8 m red/green ratio {deep_ratio:.4} not below 0.10");
    assert_eq!(gpu.errors(), 0);
}

fn slope_terrain() -> MeshData {
    let mut m = MeshData::default();
    let n = 100u32;
    let size = 100.0f32;
    let step = size / n as f32;
    for iz in 0..=n {
        for ix in 0..=n {
            let x = -size * 0.5 + ix as f32 * step;
            let z = -size * 0.65 + iz as f32 * step; // more sea than land
            let h = if z >= 0.0 { (0.05 * z).min(0.5) } else { (0.5 * z).max(-12.0) };
            m.positions.push([x, h, z]);
            m.normals.push([0.0, 1.0, 0.0]);
            m.tangents.push([1.0, 0.0, 0.0, 1.0]);
            m.uvs.push([x * 0.1, z * 0.1]);
            m.colors.push([1.0; 4]);
        }
    }
    let stride = n + 1;
    for iz in 0..n {
        for ix in 0..n {
            let a = iz * stride + ix;
            let b = a + stride;
            let c = a + 1;
            let d = b + 1;
            m.indices.extend_from_slice(&[a, b, c, c, b, d]);
        }
    }
    m
}

#[test]
fn criterion_12_hdr_has_no_invalid_values() {
    let _g = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return;
        }
    };
    let (w, h) = (640u32, 400u32);
    let ui = UiDrawList::default();
    let cam = Camera::look_at(Vec3::new(1.2, 1.9, 4.0), Vec3::new(0.0, 0.8, -35.0), 62f32.to_radians());
    let mut body = WaterBody::ocean(0.0);
    body.wave_scale = 1.0;
    let water = [body];
    std::env::set_var("NOCTURNE_WATER_HDR_PROBE", "1");
    let mut r = test_renderer(&gpu, w, h);
    let albedo = flat_set([170, 150, 120, 255], true);
    let normal = flat_set([128, 128, 255, 255], false);
    let orm = flat_set([255, 230, 0, 128], false);
    let mut desc = MaterialDesc::standard(&albedo, &normal, &orm);
    desc.roughness = 0.95;
    desc.metallic = 0.0;
    desc.detail_strength = 0.0;
    let mat = r.create_material(&desc);
    let mesh = r.upload_mesh(&slope_terrain());
    let inst = [MeshInstance::new(mesh, mat, Mat4::IDENTITY)];
    // The probe checks the previous frame's HDR copy at the start of the next water pass: render several
    // frames across day and night so every copy is checked.
    for hour in [13.0f32, 23.0, 13.0] {
        let env = Environment::at_time(hour);
        let frame = RenderFrame {
            camera: cam, time: 1.0, dt: 1.0 / 60.0, env,
            instances: &inst, lights: &[], particles: &[], decals: &[], lines: &[], ui: &ui, water: &water,
            grass: None,
            impostors: &[],
        };
        let px = r.render_to_rgba8(&frame);
        assert_eq!(px.len(), (w * h * 4) as usize);
    }
    // One more frame so the last copy is checked before dropping the renderer.
    let env = Environment::at_time(13.0);
    let frame = RenderFrame {
        camera: cam, time: 1.0, dt: 1.0 / 60.0, env,
        instances: &inst, lights: &[], particles: &[], decals: &[], lines: &[], ui: &ui, water: &water,
        grass: None,
        impostors: &[],
    };
    let _ = r.render_to_rgba8(&frame);
    let _ = r.render_to_rgba8(&frame);
    drop(r);
    std::env::remove_var("NOCTURNE_WATER_HDR_PROBE");
    assert_eq!(gpu.errors(), 0);
}

#[test]
fn criterion_13_night_foam_is_dark() {
    let _g = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return;
        }
    };
    let (w, h) = (960u32, 600u32);
    let ui = UiDrawList::default();
    let cam = Camera::look_at(Vec3::new(1.2, 1.9, 4.0), Vec3::new(0.0, 0.8, -35.0), 62f32.to_radians());
    let mut body = WaterBody::ocean(0.0);
    body.wave_scale = 1.0;
    let water = [body];
    // Build the mesh/material in the first renderer.
    let make_scene = |r: &mut Renderer| -> (MeshId, MaterialId) {
        let albedo = flat_set([170, 150, 120, 255], true);
        let normal = flat_set([128, 128, 255, 255], false);
        let orm = flat_set([255, 230, 0, 128], false);
        let mut desc = MaterialDesc::standard(&albedo, &normal, &orm);
        desc.roughness = 0.95;
        desc.metallic = 0.0;
        desc.detail_strength = 0.0;
        let mat = r.create_material(&desc);
        let mesh = r.upload_mesh(&slope_terrain());
        (mesh, mat)
    };

    // 1. Foam mask from the debug output.
    std::env::set_var("NOCTURNE_WATER_DEBUG_FOAM", "1");
    let mut r_dbg = test_renderer(&gpu, w, h);
    let (mesh_dbg, mat_dbg) = make_scene(&mut r_dbg);
    let inst_dbg = [MeshInstance::new(mesh_dbg, mat_dbg, Mat4::IDENTITY)];
    let env = Environment::at_time(13.0);
    let frame_dbg = RenderFrame {
        camera: cam, time: 1.0, dt: 1.0 / 60.0, env,
        instances: &inst_dbg, lights: &[], particles: &[], decals: &[], lines: &[], ui: &ui, water: &water,
        grass: None,
        impostors: &[],
    };
    let _ = r_dbg.render_to_rgba8(&frame_dbg);
    let mask_px = r_dbg.render_to_rgba8(&frame_dbg);
    drop(r_dbg);
    std::env::remove_var("NOCTURNE_WATER_DEBUG_FOAM");

    let mut mask = Vec::new();
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = ((y * w + x) * 4) as usize;
            let (r, g, b) = (mask_px[i] as i32, mask_px[i + 1] as i32, mask_px[i + 2] as i32);
            // Debug output is (foam, 0, 0): water fragments only, so sky/bed pixels never enter the mask. The
            // tonemapper and grade add a little green/blue, so accept clearly red-dominant pixels.
            if r > 60 && r > g + 25 && r > b + 25 {
                mask.push((y * w + x) as usize);
            }
        }
    }
    assert!(mask.len() > 100, "too few foam pixels found: {}", mask.len());

    // 2. Lit renders at 13:00 and 23:00.
    let mut r = test_renderer(&gpu, w, h);
    let (mesh, mat) = make_scene(&mut r);
    let inst = [MeshInstance::new(mesh, mat, Mat4::IDENTITY)];
    let render_frame = |r: &mut Renderer, hour: f32| -> Vec<u8> {
        let env = Environment::at_time(hour);
        let frame = RenderFrame {
            camera: cam, time: 1.0, dt: 1.0 / 60.0, env,
            instances: &inst, lights: &[], particles: &[], decals: &[], lines: &[], ui: &ui, water: &water,
            grass: None,
            impostors: &[],
        };
        let _ = r.render_to_rgba8(&frame);
        r.render_to_rgba8(&frame)
    };
    let day = render_frame(&mut r, 13.0);
    let night = render_frame(&mut r, 23.0);
    let mean = |px: &[u8]| -> f32 {
        let mut s = 0.0;
        for &idx in &mask {
            s += px_lum_linear(px, idx * 4);
        }
        s / mask.len() as f32
    };
    let day_mean = mean(&day);
    let night_mean = mean(&night);
    let ratio = night_mean / day_mean.max(1e-8);
    eprintln!("night foam: {} pixels, day lum {day_mean:.5}, night lum {night_mean:.5}, ratio {ratio:.4}", mask.len());
    assert!(ratio < 0.05, "night foam luminance ratio {ratio:.4} not below 5 percent");
    assert_eq!(gpu.errors(), 0);
}

#[test]
fn wave_set_new_build_time() {
    let _ = WaveSet::new(Vec2::new(6.0, 2.0), 200.0, 1.0, 32, 1);
    let t = std::time::Instant::now();
    let n = 32;
    for i in 0..n {
        let _ = WaveSet::new(Vec2::new(6.0, 2.0), 200.0, 1.0, 32, i as u64);
    }
    let avg_ms = t.elapsed().as_secs_f32() * 1000.0 / n as f32;
    eprintln!("WaveSet::new average: {:.3} ms", avg_ms);
    assert!(avg_ms < 2.0, "WaveSet::new too slow: {avg_ms:.3} ms");
}


fn subrange_of(band: usize, wavelength: f64) -> usize {
    let (lo, hi) = band_wavelength_bounds(band);
    let t = ((wavelength / lo).ln() / (hi / lo).ln()).clamp(0.0, 1.0);
    ((t * BAND_SUBRANGES as f64).floor() as usize).min(BAND_SUBRANGES - 1)
}

fn report_wave_set(label: &str, speed: f32, set: &WaveSet) {
    eprintln!(
        "{label} wind {speed} m/s: waves={} Hs={:.4} chop={:.4} rescale={:.5} sum_slope_var={:.6} mss_total={:.6} mss_missing={:.6}",
        set.bands.iter().map(|b| b.len()).sum::<usize>(),
        set.significant_height(),
        set.chop,
        set.rescale_factor(),
        (0..4).map(|b| set.slope_variance(b)).sum::<f32>(),
        set.mss_total(),
        set.mss_missing()
    );
    for b in 0..4 {
        let mut counts = [0usize; BAND_SUBRANGES];
        let mut sv = [0f32; BAND_SUBRANGES];
        for w in &set.bands[b] {
            let lam = std::f32::consts::TAU / w.k.length();
            let j = subrange_of(b, lam as f64);
            counts[j] += 1;
            sv[j] += (w.amplitude * w.k.length()).powi(2) * 0.5;
        }
        eprintln!(
            "  band {b}: n={} slope_var={:.6} sub_counts={:?} sub_sv=[{:.7},{:.7},{:.7},{:.7}]",
            set.bands[b].len(), set.slope_variance(b), counts, sv[0], sv[1], sv[2], sv[3]
        );
    }
}

#[test]
fn t1_all_subranges_hold_waves() {
    for speed in [3.0f32, 8.0, 15.0] {
        let set = WaveSet::new(wind_of(speed), 200.0, 1.0, 32, 0x5EED_4A11);
        report_wave_set("after", speed, &set);
        let mut total = 0usize;
        for b in 0..4 {
            let mut counts = [0usize; BAND_SUBRANGES];
            for w in &set.bands[b] {
                let lam = std::f32::consts::TAU / w.k.length();
                let j = subrange_of(b, lam as f64);
                if w.amplitude != 0.0 {
                    counts[j] += 1;
                }
            }
            for sub in 0..BAND_SUBRANGES {
                total += 1;
                assert!(counts[sub] >= 2, "wind {speed} band {b} sub-range {sub}: only {} non-zero waves", counts[sub]);
            }
        }
        assert_eq!(total, 16);
        assert!(set.rescale_factor() > 0.0);
    }
}

fn integrate_band_moment(lam_lo: f64, lam_hi: f64, depth: f64, speed: f32, k_power: f64) -> f64 {
    let omega_p = peak_omega(speed);
    let nu = 1024usize;
    let nth = 32usize;
    let u0 = lam_lo.ln();
    let u1 = lam_hi.ln();
    let du = (u1 - u0) / nu as f64;
    let dth = std::f64::consts::PI / nth as f64;
    let mut sum = 0.0;
    for iu in 0..nu {
        let u = u0 + (iu as f64 + 0.5) * du;
        let lam = u.exp();
        let k = std::f64::consts::TAU / lam;
        let mut ang = 0.0;
        for it in 0..nth {
            let th = -std::f64::consts::FRAC_PI_2 + (it as f64 + 0.5) * dth;
            ang += jonswap_energy(k, depth, omega_p, th.cos());
        }
        ang *= dth;
        // radial spectrum * k_power moment, d^2k = k dk and dk = k du.
        sum += ang * k.powf(k_power + 2.0);
    }
    sum * du
}

#[test]
fn t2_band_slope_variance_matches_spectrum_integral() {
    let depth = 200.0f64;
    for speed in [3.0f32, 8.0, 15.0] {
        let set = WaveSet::new(wind_of(speed), depth as f32, 1.0, 32, 0x5EED_4A11);
        let s = set.rescale_factor() as f64;
        for b in 0..4 {
            let (lo, hi) = band_wavelength_bounds(b);
            let integral = integrate_band_moment(lo, hi, depth, speed, 2.0) * s * s;
            let got = set.slope_variance(b) as f64;
            let rel = (got - integral).abs() / integral.abs().max(1e-30);
            eprintln!("T2 wind {speed} band {b}: got {got:.9e} integral*s^2 {integral:.9e} rel err {rel:.4}");
            assert!(rel <= 0.20, "wind {speed} band {b}: slope_var {got:.6e} vs integral {integral:.6e} (rel {rel:.4})");
        }
    }
}

#[test]
fn t3_roughness_uses_missing_slope_variance() {
    for speed in [2.0f32, 3.0, 5.0, 6.0, 8.0, 12.0, 15.0, 20.0] {
        for scale in [0.5f32, 1.0] {
            let set = WaveSet::new(wind_of(speed), 200.0, scale, 32, 0x5EED_4A11);
            let total = set.mss_total() * scale * scale;
            let bands: f32 = (0..4).map(|b| set.slope_variance(b)).sum();
            let missing = set.mss_missing();
            if bands < total {
                let err = ((bands + missing) - total).abs() / total.max(1e-8);
                assert!(err <= 0.10, "wind {speed} scale {scale}: bands {bands:.6} + missing {missing:.6} vs total {total:.6} (err {err:.4})");
                assert!(missing > 0.0);
            } else {
                assert_eq!(missing, 0.0, "wind {speed} scale {scale}: missing should be 0 when bands {bands:.6} >= total {total:.6}");
            }
            let expected_alpha_sq = (0.0004 + missing).clamp(0.0004, 0.09);
            let got = set.base_alpha_sq(1.0);
            assert!((got - expected_alpha_sq).abs() < 1e-6, "wind {speed} scale {scale}: alpha_sq {got} vs {expected_alpha_sq}");
        }
    }
    // Per-body extra scale in the renderer: a unit WaveSet scaled by the body's wave_scale.
    let set = WaveSet::new(wind_of(6.0), 200.0, 1.0, 32, 0x5EED_4A11);
    for scale in [0.0f32, 0.5, 1.0, 2.0] {
        let total = set.mss_total() * scale * scale;
        let bands: f32 = (0..4).map(|b| set.slope_variance(b)).sum::<f32>() * scale * scale;
        let missing = set.mss_missing() * scale * scale;
        let expected = (0.0004 + (total - bands).max(0.0)).clamp(0.0004, 0.09);
        let got = set.base_alpha_sq(scale);
        assert!((got - expected).abs() < 1e-6, "extra scale {scale}: alpha_sq {got} vs {expected} (missing {missing})");
    }
}

fn test_out_dir(subdir: &str) -> std::path::PathBuf {
    std::env::var_os("NOCTURNE_TEST_OUT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("nocturne-tests").join(subdir))
}

fn unique_prefix(tag: &str) -> String {
    let dir = test_out_dir("water_w1b");
    let _ = std::fs::create_dir_all(&dir);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    dir.join(format!("{tag}_{}_{}", std::process::id(), nanos)).to_string_lossy().into_owned()
}

fn read_f32_dump(path: &str) -> (u32, u32, Vec<f32>) {
    let data = std::fs::read(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    assert!(data.len() >= 8, "dump {path} too short: {}", data.len());
    let w = u32::from_le_bytes(data[0..4].try_into().unwrap());
    let h = u32::from_le_bytes(data[4..8].try_into().unwrap());
    let body = &data[8..];
    assert_eq!(body.len(), (w * h * 4) as usize, "dump {path} size mismatch: {} vs {}x{} f32", body.len(), w, h);
    let vals: Vec<f32> = body.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
    (w, h, vals)
}

fn read_hdr_dump(path: &str) -> (u32, u32, Vec<[f32; 4]>) {
    let data = std::fs::read(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    assert!(data.len() >= 8, "dump {path} too short: {}", data.len());
    let w = u32::from_le_bytes(data[0..4].try_into().unwrap());
    let h = u32::from_le_bytes(data[4..8].try_into().unwrap());
    let body = &data[8..];
    assert_eq!(body.len(), (w * h * 8) as usize, "dump {path} size mismatch: {} vs {}x{} f16x4", body.len(), w, h);
    let half: &[u16] = bytemuck::cast_slice(body);
    let vals: Vec<[f32; 4]> = half.chunks_exact(4)
        .map(|p| [nocturne_render::water::tiles::f16_to_f32(p[0]), nocturne_render::water::tiles::f16_to_f32(p[1]), nocturne_render::water::tiles::f16_to_f32(p[2]), nocturne_render::water::tiles::f16_to_f32(p[3])])
        .collect();
    (w, h, vals)
}

#[test]
fn t4_wave_height_reaches_the_picture() {
    let _g = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return;
        }
    };
    let (w, h) = (320u32, 320u32);
    let fov = 2.0 * (100.0f32 / 30.0).atan(); // 200 x 200 m at 30 m above, square view
    let cam = Camera::new(Vec3::new(0.0, 30.0, 0.0), Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2), fov);
    let mut env = Environment::at_time(13.0);
    env.wind = wind_of(15.0);
    let mut body = WaterBody::ocean(0.0);
    body.wave_scale = 1.0;
    let water = [body];
    let ui = UiDrawList::default();
    let prefix = unique_prefix("t4_depth");
    std::env::set_var("NOCTURNE_WATER_DEPTH_DUMP", &prefix);
    let mut r = test_renderer(&gpu, w, h);
    let frame = RenderFrame {
        camera: cam, time: 1.0, dt: 1.0 / 60.0, env,
        instances: &[], lights: &[], particles: &[], decals: &[], lines: &[], ui: &ui, water: &water,
        grass: None,
        impostors: &[],
    };
    let _ = r.render_to_rgba8(&frame);
    let _ = r.render_to_rgba8(&frame); // flushes the first frame's depth dump
    drop(r);
    std::env::remove_var("NOCTURNE_WATER_DEPTH_DUMP");
    let path = format!("{prefix}_0000.raw");
    let (dw, dh, depths) = read_f32_dump(&path);
    let view = cam.view_matrix();
    let proj = cam.projection(dw as f32 / dh as f32);
    let inv = (proj * view).inverse();
    let set = WaveSet::new(wind_of(15.0), 200.0, 1.0, 32, 0x5EED_4A11);
    let hs = set.significant_height();
    let mut heights = Vec::new();
    let mut ref_heights = Vec::new();
    for y in 0..dh {
        for x in 0..dw {
            let d = depths[(y * dw + x) as usize];
            if !(d > 1.0e-6) || !d.is_finite() {
                continue;
            }
            let u = (x as f32 + 0.5) / dw as f32;
            let v = (y as f32 + 0.5) / dh as f32;
            let ndc = Vec3::new(u * 2.0 - 1.0, 1.0 - v * 2.0, d);
            let p = inv * glam::Vec4::new(ndc.x, ndc.y, ndc.z, 1.0);
            let world = p.truncate() / p.w;
            if world.x.abs() > 100.0 || world.z.abs() > 100.0 {
                // Keep the requested 200 x 200 m area.
                continue;
            }
            heights.push(world.y);
            ref_heights.push(set.height_at(Vec2::new(world.x, world.z), 1.0));
        }
    }
    assert!(heights.len() > 20_000, "too few water pixels reconstructed: {}", heights.len());
    let std_of = |v: &[f32]| -> f32 {
        let mean = v.iter().sum::<f32>() / v.len() as f32;
        (v.iter().map(|x| (x - mean) * (x - mean)).sum::<f32>() / v.len() as f32).sqrt()
    };
    let std_gpu = std_of(&heights);
    let std_ref = std_of(&ref_heights);
    let target = hs / 4.0;
    eprintln!(
        "T4: {} pixels, std_gpu {std_gpu:.4} m, std_height_at {std_ref:.4} m, Hs/4 {target:.4} m, ratios {:.4} and {:.4}",
        heights.len(), std_gpu / target, std_gpu / std_ref
    );
    assert!(((std_gpu - target) / target).abs() <= 0.20, "std_gpu {std_gpu:.4} vs Hs/4 {target:.4} (ratio {:.4})", std_gpu / target);
    assert!(((std_gpu - std_ref) / std_ref).abs() <= 0.10, "std_gpu {std_gpu:.4} vs height_at {std_ref:.4} (ratio {:.4})", std_gpu / std_ref);
    assert_eq!(gpu.errors(), 0);
}

const T5_HOUR: f32 = 17.271873; // sun elevation 20 degrees

fn glitter_view() -> (Camera, f32) {
    // 3 m above the sea looking toward the sun's compass direction, horizon at 40% from the top.
    let env = Environment::at_time(T5_HOUR);
    let sun = env.sun_dir;
    let hdir = Vec3::new(sun.x, 0.0, sun.z).normalize_or_zero();
    let fov = 58f32.to_radians();
    let ndc_horizon = 1.0 - 2.0 * 0.40; // +0.2 -> above screen centre
    let pitch = (ndc_horizon * (fov * 0.5).tan()).atan();
    let forward = Vec3::new(hdir.x * pitch.cos(), -pitch.sin(), hdir.z * pitch.cos());
    let eye = Vec3::new(0.0, 3.0, 0.0);
    (Camera::look_at(eye, eye + forward * 10.0, fov), pitch)
}

fn render_hdr_frames(gpu: &Gpu, w: u32, h: u32, frames: &[(Camera, RenderFrameEnv)]) -> Vec<String> {
    let prefix = unique_prefix("t5_hdr");
    std::env::set_var("NOCTURNE_WATER_HDR_DUMP", &prefix);
    let mut r = test_renderer(gpu, w, h);
    let ui = UiDrawList::default();
    let mut body = WaterBody::ocean(0.0);
    body.wave_scale = 1.0;
    let water = [body];
    for (cam, fe) in frames {
        let frame = RenderFrame {
            camera: *cam, time: fe.time, dt: fe.dt, env: fe.env,
            instances: &[], lights: &[], particles: &[], decals: &[], lines: &[], ui: &ui, water: &water,
            grass: None,
            impostors: &[],
        };
        let _ = r.render_to_rgba8(&frame);
    }
    // One extra frame flushes the last scheduled dump.
    let (cam, fe) = frames.last().expect("at least one frame");
    let frame = RenderFrame {
        camera: *cam, time: fe.time + fe.dt, dt: fe.dt, env: fe.env,
        instances: &[], lights: &[], particles: &[], decals: &[], lines: &[], ui: &ui, water: &water,
        grass: None,
        impostors: &[],
    };
    let _ = r.render_to_rgba8(&frame);
    drop(r);
    std::env::remove_var("NOCTURNE_WATER_HDR_DUMP");
    let mut paths = Vec::new();
    if let Ok(rd) = std::fs::read_dir(test_out_dir("water_w1b")) {
        for e in rd.flatten() {
            let p = e.path();
            let name = p.to_string_lossy().to_string();
            if name.starts_with(&prefix) && name.ends_with(".raw") {
                paths.push(name);
            }
        }
    }
    paths.sort();
    paths
}

#[derive(Clone, Copy)]
struct RenderFrameEnv {
    time: f32,
    dt: f32,
    env: Environment,
}

fn pixel_water_azimuth(cam: &Camera, w: u32, h: u32, x: u32, y: u32, sun: Vec3) -> Option<f32> {
    let aspect = w as f32 / h as f32;
    let tan_half = (cam.fov_y * 0.5).tan();
    let nx = (x as f32 + 0.5) / w as f32 * 2.0 - 1.0;
    let ny = 1.0 - (y as f32 + 0.5) / h as f32 * 2.0;
    let local = Vec3::new(nx * aspect * tan_half, ny * tan_half, -1.0).normalize();
    let dir = cam.rot * local;
    if dir.y >= -1.0e-4 {
        return None;
    }
    let t = cam.pos.y / (-dir.y);
    if t <= 0.0 || t > 15000.0 {
        return None;
    }
    let hit = cam.pos + dir * t;
    let horiz = Vec2::new(hit.x, hit.z);
    if horiz.length() < 1.0e-3 {
        return None;
    }
    let sun_h = Vec2::new(sun.x, sun.z).normalize_or_zero();
    Some(horiz.normalize().dot(sun_h).clamp(-1.0, 1.0).acos().to_degrees())
}

fn luminance_hdr(px: [f32; 4]) -> f32 {
    0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2]
}

#[test]
fn t5_sun_glitter() {
    let _g = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return;
        }
    };
    let (w, h) = (1600u32, 200u32);
    let (cam, pitch) = glitter_view();
    let mut env = Environment::at_time(T5_HOUR);
    assert!((env.sun_dir.y.asin().to_degrees() - 20.0).abs() < 0.05, "sun elevation {}", env.sun_dir.y.asin().to_degrees());
    env.wind = wind_of(6.0);
    eprintln!("T5: hour {T5_HOUR}, sun elevation {:.2} deg, pitch {:.2} deg", env.sun_dir.y.asin().to_degrees(), pitch.to_degrees());
    let paths = render_hdr_frames(&gpu, w, h, &[(cam, RenderFrameEnv { time: 1.0, dt: 1.0 / 60.0, env })]);
    assert!(!paths.is_empty(), "no HDR dump written");
    let (dw, dh, px) = read_hdr_dump(paths.last().unwrap());
    let mut near = Vec::new();
    let mut far = Vec::new();
    for y in 0..dh {
        for x in 0..dw {
            let Some(az) = pixel_water_azimuth(&cam, dw, dh, x, y, env.sun_dir) else { continue };
            let lum = luminance_hdr(px[(y * dw + x) as usize]);
            if !lum.is_finite() || lum <= 0.0 {
                continue;
            }
            if az <= 10.0 {
                near.push(lum);
            } else if az > 50.0 {
                far.push(lum);
            }
        }
    }
    assert!(near.len() > 500, "too few water pixels near sun azimuth: {}", near.len());
    assert!(far.len() > 500, "too few water pixels far from sun azimuth: {}", far.len());
    let stats = |v: &mut Vec<f32>| -> (f32, f32, f32) {
        v.sort_by(|a, b| a.total_cmp(b));
        let n = v.len();
        let median = v[n / 2];
        let p995 = v[((n - 1) as f64 * 0.995).round() as usize];
        (median, p995, p995 / median.max(1e-12))
    };
    let (nm, np, nr) = stats(&mut near);
    let (fm, fp, fr) = stats(&mut far);
    eprintln!("T5: near n={} median {nm:.4} p99.5 {np:.4} ratio {nr:.3}; far n={} median {fm:.4} p99.5 {fp:.4} ratio {fr:.3}", near.len(), far.len());
    assert!(nr >= 6.0, "sun glitter ratio {nr:.3} below 6 (median {nm:.5}, p99.5 {np:.5})");
    assert!(fr <= 2.5, "far-from-sun ratio {fr:.3} above 2.5 (median {fm:.5}, p99.5 {fp:.5})");
    assert_eq!(gpu.errors(), 0);
}

#[test]
fn t6_glitter_is_stable_between_frames() {
    let _g = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return;
        }
    };
    let (w, h) = (1600u32, 200u32);
    let (cam, _) = glitter_view();
    let mut env = Environment::at_time(T5_HOUR);
    env.wind = wind_of(6.0);
    let dt = 1.0 / 60.0;
    let mut frames = Vec::new();
    for i in 0..34 {
        frames.push((cam, RenderFrameEnv { time: i as f32 * dt, dt, env }));
    }
    let paths = render_hdr_frames(&gpu, w, h, &frames);
    assert!(paths.len() >= 2, "expected at least two HDR dumps, got {}", paths.len());
    let a = read_hdr_dump(&paths[paths.len() - 2]);
    let b = read_hdr_dump(&paths[paths.len() - 1]);
    assert_eq!((a.0, a.1), (b.0, b.1));
    let (dw, dh) = (a.0, a.1);
    let mut diff_sum = 0.0f64;
    let mut lum_sum = 0.0f64;
    let mut n = 0usize;
    for y in 0..dh {
        for x in 0..dw {
            if pixel_water_azimuth(&cam, dw, dh, x, y, env.sun_dir).is_none() {
                continue;
            }
            let la = luminance_hdr(a.2[(y * dw + x) as usize]);
            let lb = luminance_hdr(b.2[(y * dw + x) as usize]);
            if la <= 0.0 && lb <= 0.0 {
                continue;
            }
            diff_sum += (la - lb).abs() as f64;
            lum_sum += (0.5 * (la + lb)) as f64;
            n += 1;
        }
    }
    assert!(n > 500, "too few water pixels: {n}");
    let rel = diff_sum / lum_sum.max(1e-12);
    eprintln!("T6: {n} water pixels, mean |dL| / mean L = {:.4}", rel);
    assert!(rel < 0.12, "frame diff {rel:.4} not below 0.12");
    assert_eq!(gpu.errors(), 0);
}

fn beach_mesh() -> MeshData {
    let mut m = MeshData::default();
    let nx = 160u32;
    let nz = 168u32;
    let x0 = -20.0f32;
    let x1 = 20.0f32;
    let z0 = -32.0f32;
    let z1 = 10.0f32;
    for iz in 0..=nz {
        for ix in 0..=nx {
            let x = x0 + (x1 - x0) * ix as f32 / nx as f32;
            let z = z0 + (z1 - z0) * iz as f32 / nz as f32;
            let h = if z >= 0.0 { (z / 12.0).min(0.5) } else { (z / 12.0).max(-12.0) };
            m.positions.push([x, h, z]);
            m.normals.push([0.0, 1.0, 0.0]);
            m.tangents.push([1.0, 0.0, 0.0, 1.0]);
            m.uvs.push([x * 0.1, z * 0.1]);
            m.colors.push([1.0; 4]);
        }
    }
    let stride = nx + 1;
    for iz in 0..nz {
        for ix in 0..nx {
            let a = iz * stride + ix;
            let b = a + stride;
            let c = a + 1;
            let d = b + 1;
            m.indices.extend_from_slice(&[a, b, c, c, b, d]);
        }
    }
    m
}

fn foam_debug_renderer(gpu: &Gpu, w: u32, h: u32) -> Renderer {
    std::env::set_var("NOCTURNE_WATER_DEBUG_FOAM", "3");
    let mut settings = RenderSettings::preset(QualityPreset::High);
    settings.render_scale = 1.0;
    settings.auto_exposure = false;
    settings.taa = false;
    settings.bloom = false;
    settings.gtao_quality = Level::Off;
    settings.clouds_quality = Level::Off;
    settings.volumetric_fog_quality = Level::Off; // water acceptance tests isolate the water pass
    settings.shadows.cascades = 0;
    settings.material.detail = false;
    settings.material.macro_variation = 0.0;
    settings.material.dust = 0.0;
    settings.material.skirt = 0.0;
    settings.dynamic_resolution = false;
    settings.post.tonemapper = Tonemapper::Neutral;
    settings.post.contrast = 1.0;
    settings.post.saturation = 1.0;
    settings.post.vignette = 0.0;
    settings.post.grain = 0.0;
    let r = Renderer::new(gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, settings);
    std::env::remove_var("NOCTURNE_WATER_DEBUG_FOAM");
    r
}

/// Render debug mode 3: returns per-pixel (foam 0..1, vertical water depth metres) for water pixels, encoded as
/// Some((foam, depth, x, y)) in row-major order with full image dimensions.
struct FoamSample {
    foam: Vec<f32>,
    depth: Vec<f32>,
    water: Vec<bool>,
}

fn render_foam_debug(gpu: &Gpu, w: u32, h: u32, cam: Camera, env: Environment, wind_speed: f32, time: f32) -> FoamSample {
    let mut r = foam_debug_renderer(gpu, w, h);
    let albedo = flat_set([0, 0, 0, 255], true);
    let normal = flat_set([128, 128, 255, 255], false);
    let orm = flat_set([255, 230, 0, 128], false);
    let mut desc = MaterialDesc::standard(&albedo, &normal, &orm);
    desc.roughness = 1.0;
    desc.metallic = 0.0;
    desc.detail_strength = 0.0;
    let mat = r.create_material(&desc);
    let mesh = r.upload_mesh(&beach_mesh());
    let inst = [MeshInstance::new(mesh, mat, Mat4::IDENTITY)];
    let mut env = env;
    env.wind = wind_of(wind_speed);
    let ui = UiDrawList::default();
    let mut body = WaterBody::ocean(0.0);
    body.wave_scale = 1.0;
    let water = [body];
    let frame = RenderFrame {
        camera: cam, time, dt: 1.0 / 60.0, env,
        instances: &inst, lights: &[], particles: &[], decals: &[], lines: &[], ui: &ui, water: &water,
        grass: None,
        impostors: &[],
    };
    let _ = r.render_to_rgba8(&frame);
    let px = r.render_to_rgba8(&frame);
    drop(r);
    let n = (w * h) as usize;
    let mut foam = vec![0.0f32; n];
    let mut depth = vec![0.0f32; n];
    let mut water = vec![false; n];
    for i in 0..n {
        let c = i * 4;
        let rl = srgb_to_lin(px[c] as f32 / 255.0);
        let gl = srgb_to_lin(px[c + 1] as f32 / 255.0);
        let bl = srgb_to_lin(px[c + 2] as f32 / 255.0);
        if bl > 0.35 {
            water[i] = true;
            foam[i] = ((rl - 0.05) / 0.69).clamp(0.0, 1.0);
            let depth_code = ((gl - 0.05) / 0.69).clamp(0.0, 1.0);
            depth[i] = depth_code * depth_code * 4.0;
        }
    }
    FoamSample { foam, depth, water }
}

fn pixel_ray(cam: &Camera, w: u32, h: u32, x: u32, y: u32) -> Vec3 {
    let aspect = w as f32 / h as f32;
    let tan_half = (cam.fov_y * 0.5).tan();
    let nx = (x as f32 + 0.5) / w as f32 * 2.0 - 1.0;
    let ny = 1.0 - (y as f32 + 0.5) / h as f32 * 2.0;
    let local = Vec3::new(nx * aspect * tan_half, ny * tan_half, -1.0);
    (cam.rot * local).normalize()
}

fn count_components(w: u32, h: u32, mask: &[bool]) -> usize {
    let mut seen = vec![false; mask.len()];
    let mut stack = Vec::new();
    let mut count = 0;
    for start in 0..mask.len() {
        if !mask[start] || seen[start] {
            continue;
        }
        count += 1;
        seen[start] = true;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let x = (i % w as usize) as i32;
            let y = (i / w as usize) as i32;
            for dy in -1..=1i32 {
                for dx in -1..=1i32 {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let nx = x + dx;
                    let ny = y + dy;
                    if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                        continue;
                    }
                    let j = (ny as usize) * w as usize + nx as usize;
                    if mask[j] && !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
    }
    count
}

#[test]
fn t7_shore_foam_lace() {
    let _g = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return;
        }
    };
    let (w, h) = (800u32, 600u32);
    let cam = Camera::look_at(Vec3::new(0.0, 8.0, 4.0), Vec3::new(0.0, 0.0, -0.8), 55f32.to_radians());
    let env = Environment::at_time(13.0);
    let sample = render_foam_debug(&gpu, w, h, cam, env, 6.0, 2.0);
    let mut strip_count = 0usize;
    let mut foam_count = 0usize;
    let mut foam_mask = vec![false; (w * h) as usize];
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) as usize;
            if !sample.water[i] {
                continue;
            }
            let d = sample.depth[i];
            if d < 0.02 || d > 0.30 {
                continue;
            }
            strip_count += 1;
            // U8: foam is counted as coverage above 0.5.
            if sample.foam[i] > 0.5 {
                foam_count += 1;
                foam_mask[i] = true;
            }
            let dir = pixel_ray(&cam, w, h, x, y);
            if dir.y < -1e-4 {
                let t = cam.pos.y / (-dir.y);
                let hit = cam.pos + dir * t;
                min_x = min_x.min(hit.x);
                max_x = max_x.max(hit.x);
            }
        }
    }
    assert!(strip_count > 2000, "too few pixels in depth strip 0.02..0.30 m: {strip_count}");
    let coverage = foam_count as f32 / strip_count as f32;
    let patches = count_components(w, h, &foam_mask);
    let shoreline_m = (max_x - min_x).max(0.1);
    let per_10m = patches as f32 / shoreline_m * 10.0;
    eprintln!(
        "T7: strip pixels {strip_count}, foam {foam_count}, coverage {:.3}, patches {patches} over {:.2} m shoreline = {:.1} per 10 m",
        coverage, shoreline_m, per_10m
    );
    assert!((0.25..=0.70).contains(&coverage), "shore foam coverage {coverage:.3} outside 25..70 percent");
    assert!(per_10m >= 12.0, "shore foam patches {per_10m:.1} per 10 m below 12");
    assert_eq!(gpu.errors(), 0);
}

#[test]
fn t8_deep_water_foam_coverage() {
    let _g = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return;
        }
    };
    let (w, h) = (640u32, 480u32);
    let cam = Camera::look_at(Vec3::new(0.0, 8.0, -12.0), Vec3::new(0.0, 0.0, -22.0), 60f32.to_radians());
    let env = Environment::at_time(13.0);
    let coverage_at = |wind: f32| -> (f32, usize) {
        let sample = render_foam_debug(&gpu, w, h, cam, env, wind, 2.0);
        let mut deep = 0usize;
        let mut foam = 0usize;
        for i in 0..(w * h) as usize {
            if !sample.water[i] || sample.depth[i] <= 1.5 {
                continue;
            }
            deep += 1;
            // U8: foam is counted as coverage above 0.5.
            if sample.foam[i] > 0.5 {
                foam += 1;
            }
        }
        (foam as f32 / deep.max(1) as f32, deep)
    };
    let (calm, deep3) = coverage_at(3.0);
    let (strong, deep15) = coverage_at(15.0);
    eprintln!("T8: wind 3 deep pixels {deep3} coverage {calm:.4}; wind 15 deep pixels {deep15} coverage {strong:.4}");
    assert!(deep3 > 5000 && deep15 > 5000, "too few deep-water pixels: {deep3}, {deep15}");
    assert!(calm < 0.01, "wind 3 deep-water foam coverage {calm:.4} not below 1 percent");
    assert!((0.01..=0.12).contains(&strong), "wind 15 crest foam coverage {strong:.4} outside 1..12 percent");
    assert_eq!(gpu.errors(), 0);
}

fn pond_night_frame_px(r: &mut Renderer, mesh: MeshId, mat: MaterialId, ui: &UiDrawList, light: Option<Light>, water: &[WaterBody], cam: Camera) -> (u32, u32, Vec<u8>) {
    let inst = [MeshInstance::new(mesh, mat, Mat4::from_translation(Vec3::new(0.0, -2.2, 0.0)))];
    let lights: Vec<Light> = light.into_iter().collect();
    let frame = RenderFrame {
        camera: cam,
        time: 0.0,
        dt: 1.0 / 60.0,
        env: Environment::at_time(23.0),
        instances: &inst,
        lights: &lights,
        particles: &[],
        decals: &[],
        lines: &[],
        ui,
        water,
        grass: None,
        impostors: &[],
    };
    let _ = r.render_to_rgba8(&frame);
    let px = r.render_to_rgba8(&frame);
    let (w, h) = r.output_size();
    (w, h, px)
}

#[test]
fn t9_pond_night_does_not_add_light() {
    let _g = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return;
        }
    };
    let (w, h) = (480u32, 320u32);
    let cam = Camera::look_at(Vec3::new(0.0, 1.5, 6.0), Vec3::new(0.0, 0.0, 0.0), 50f32.to_radians());
    let make = |r: &mut Renderer| -> (MeshId, MaterialId) {
        let albedo = flat_set([190, 170, 140, 255], true);
        let normal = flat_set([128, 128, 255, 255], false);
        let orm = flat_set([255, 230, 0, 128], false);
        let mut desc = MaterialDesc::standard(&albedo, &normal, &orm);
        desc.roughness = 0.95;
        desc.metallic = 0.0;
        desc.detail_strength = 0.0;
        let mat = r.create_material(&desc);
        let mesh = r.upload_mesh(&xz_plane(20.0));
        (mesh, mat)
    };
    let tune = |r: &mut Renderer| {
        let mut s = *r.settings();
        s.post.tonemapper = Tonemapper::Neutral;
        s.post.contrast = 1.0;
        s.post.saturation = 1.0;
        s.post.vignette = 0.0;
        s.post.grain = 0.0;
        r.set_settings(s);
    };
    let mut r = test_renderer(&gpu, w, h);
    tune(&mut r);
    let (mesh, mat) = make(&mut r);
    let ui = UiDrawList::default();
    let mut body = WaterBody::pond(0.0, Vec2::ZERO, Vec2::new(20.0, 20.0), 2.2);
    body.wave_scale = 0.08;
    let water = [body];
    let lamp = Some(Light::point(Vec3::new(2.0, 3.0, 2.0), [1.0, 0.78, 0.5], 20.0, 16.0));
    let (dw, dh, dry) = pond_night_frame_px(&mut r, mesh, mat, &ui, lamp, &[], cam);
    let (ww, wh, wet) = pond_night_frame_px(&mut r, mesh, mat, &ui, lamp, &water, cam);
    assert_eq!((dw, dh), (ww, wh));
    let points = [(0.25, 0.30), (0.50, 0.30), (0.72, 0.34), (0.35, 0.65), (0.62, 0.68)];
    let mut worst = 0.0f32;
    for (fx, fy) in points {
        let x = ((fx * dw as f32) as u32).min(dw - 1);
        let y = ((fy * dh as f32) as u32).min(dh - 1);
        let i = ((y * dw + x) * 4) as usize;
        let dry_l = px_lum_linear(&dry, i);
        let wet_l = px_lum_linear(&wet, i);
        let ratio = wet_l / dry_l.max(1e-8);
        worst = worst.max(ratio);
        eprintln!("T9 point ({x},{y}): dry lum {dry_l:.5}, wet lum {wet_l:.5}, ratio {ratio:.4}");
        // Looking steeply down (lower half of the picture) the water mostly transmits, so it cannot be brighter
        // than the bed by more than 10 percent. Toward the far bank the view grazes the surface and the water
        // mirrors the night sky, which is legitimately several times brighter than dark ground lit by that same
        // sky (ground luminance is albedo x sky light / pi): allow up to 3 times there. (Orchestrator, 15 Dec 2026:
        // the original single 10 percent limit only held while the night sky was drawn with the wrong brightness.)
        let limit = if fy > 0.5 { 1.10 } else { 3.0 };
        assert!(wet_l <= dry_l * limit, "pond night point ({x},{y}): wet {wet_l:.5} > {limit} * dry {dry_l:.5} (ratio {ratio:.3})");
    }
    eprintln!("T9 worst wet/dry luminance ratio: {worst:.4}");
    assert_eq!(gpu.errors(), 0);
}

// ---------------------------------------------------------------- W1c third pass: sharp bed, soft foam

fn test_out_dir_w1c() -> std::path::PathBuf {
    std::env::var_os("NOCTURNE_TEST_OUT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("nocturne-tests").join("water_w1c"))
}

fn w1c_prefix(tag: &str) -> String {
    let dir = test_out_dir_w1c();
    let _ = std::fs::create_dir_all(&dir);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    dir.join(format!("{tag}_{}_{}", std::process::id(), nanos)).to_string_lossy().into_owned()
}

fn checker_texture() -> TextureData {
    // 256 x 256 with two 128-pixel black/white squares per axis: one texture tile is 0.2 m in world space, so
    // each square is a crisp 10 cm checker cell with sub-millimetre bilinear edge width.
    let mut t = TextureData::new(256, 256, TextureKind::Srgb);
    for y in 0..256u32 {
        for x in 0..256u32 {
            let white = ((x / 128) + (y / 128)) % 2 == 0;
            t.put(x, y, if white { [255, 255, 255, 255] } else { [0, 0, 0, 255] });
        }
    }
    t
}

fn checker_bed_mesh(half: f32) -> MeshData {
    let mut m = MeshData::default();
    for p in [Vec3::new(-half, 0.0, -half), Vec3::new(-half, 0.0, half), Vec3::new(half, 0.0, -half), Vec3::new(half, 0.0, half)] {
        m.positions.push(p.to_array());
        m.normals.push([0.0, 1.0, 0.0]);
        m.tangents.push([1.0, 0.0, 0.0, 1.0]);
        m.uvs.push([p.x * 5.0, p.z * 5.0]);
        m.colors.push([1.0; 4]);
    }
    m.indices = vec![0, 1, 2, 2, 1, 3];
    m
}

fn checker_view() -> Camera {
    // 4 m above the still level, looking 60 degrees down.
    let eye = Vec3::new(0.0, 4.0, 0.0);
    let pitch = 60f32.to_radians();
    let fwd = Vec3::new(0.0, -pitch.sin(), -pitch.cos());
    Camera::look_at(eye, eye + fwd * 10.0, 60f32.to_radians())
}

fn render_checker_hdr(gpu: &Gpu, w: u32, h: u32, wind_speed: f32, with_water: bool, wave_scale: f32, tag: &str) -> (u32, u32, Vec<[f32; 4]>) {
    let prefix = w1c_prefix(tag);
    std::env::set_var("NOCTURNE_WATER_HDR_DUMP", &prefix);
    let mut r = test_renderer(gpu, w, h);
    let albedo = checker_texture();
    let normal = flat_set([128, 128, 255, 255], false);
    let orm = flat_set([255, 230, 0, 128], false);
    let mut desc = MaterialDesc::standard(&albedo, &normal, &orm);
    desc.roughness = 0.9;
    desc.metallic = 0.0;
    desc.detail_strength = 0.0;
    let mat = r.create_material(&desc);
    let mesh = r.upload_mesh(&checker_bed_mesh(200.0));
    let inst = [MeshInstance::new(mesh, mat, Mat4::from_translation(Vec3::new(0.0, -0.5, 0.0)))];
    let ui = UiDrawList::default();
    let mut env = Environment::at_time(13.0);
    env.wind = wind_of(wind_speed);
    // The dry reference keeps the pass alive with a tiny bounded body far below/behind the camera that discards
    // every fragment, so hdr[0] is the untouched opaque bed and can be dumped through the same HDR probe.
    let dry = [WaterBody::pond(-100.0, Vec2::new(1000.0, 1000.0), Vec2::new(0.01, 0.01), 1.0)];
    let mut body = WaterBody::ocean(0.0);
    body.wave_scale = wave_scale;
    let wet = [body];
    let water: &[WaterBody] = if with_water { &wet } else { &dry };
    let frame = RenderFrame {
        camera: checker_view(), time: 1.0, dt: 1.0 / 60.0, env,
        instances: &inst, lights: &[], particles: &[], decals: &[], lines: &[], ui: &ui, water,
        grass: None,
        impostors: &[],
    };
    let _ = r.render_to_rgba8(&frame);
    let _ = r.render_to_rgba8(&frame);
    drop(r);
    std::env::remove_var("NOCTURNE_WATER_HDR_DUMP");
    read_hdr_dump(&format!("{prefix}_0000.raw"))
}

fn mean_abs_dx(px: &[[f32; 4]], w: u32, h: u32) -> f32 {
    let mut sum = 0.0f64;
    let mut n = 0usize;
    for y in 2..h - 2 {
        for x in 2..w - 3 {
            let a = luminance_hdr(px[(y * w + x) as usize]);
            let b = luminance_hdr(px[(y * w + x + 1) as usize]);
            sum += (a - b).abs() as f64;
            n += 1;
        }
    }
    (sum / n.max(1) as f64) as f32
}

#[test]
fn u1_checker_stays_sharp_through_water() {
    let _g = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return;
        }
    };
    let (w, h) = (1600u32, 1000u32);
    let (_, _, dry) = render_checker_hdr(&gpu, w, h, 3.0, false, 1.0, "u1_dry");
    let g_dry = mean_abs_dx(&dry, w, h);
    for (speed, min_ratio) in [(3.0f32, 0.55f32), (8.0, 0.35)] {
        let (_, _, wet) = render_checker_hdr(&gpu, w, h, speed, true, 1.0, &format!("u1_wet_{speed}"));
        let g_wet = mean_abs_dx(&wet, w, h);
        let ratio = g_wet / g_dry.max(1e-12);
        eprintln!("U1 wind {speed} m/s: G dry {g_dry:.6}, wet {g_wet:.6}, ratio {ratio:.3} (need >= {min_ratio})");
        assert!(ratio >= min_ratio, "wind {speed}: checker sharpness {ratio:.3} below {min_ratio}");
    }
    assert_eq!(gpu.errors(), 0);
}

fn checker_gradient_ratio(px: &[[f32; 4]], w: u32, h: u32, cam: &Camera, bed_y: f32) -> f32 {
    let aspect = w as f32 / h as f32;
    let view = cam.view_matrix();
    let proj = cam.projection(aspect);
    let clip = proj * view * glam::Vec4::new(cam.pos.x, bed_y, cam.pos.z, 1.0);
    let ndc = clip.truncate() / clip.w;
    let nx = (ndc.x * 0.5 + 0.5) * w as f32;
    let ny = (0.5 - ndc.y * 0.5) * h as f32;
    let mut e_rad = 0.0f64;
    let mut e_tan = 0.0f64;
    for y in 2..h - 2 {
        for x in 2..w - 2 {
            let l = |xi: u32, yi: u32| luminance_hdr(px[(yi * w + xi) as usize]) as f64;
            let gx = 0.5 * (l(x + 1, y) - l(x - 1, y));
            let gy = 0.5 * (l(x, y + 1) - l(x, y - 1));
            let vx = x as f32 + 0.5 - nx;
            let vy = y as f32 + 0.5 - ny;
            let len = (vx * vx + vy * vy).sqrt().max(1e-4);
            let rx = (vx / len) as f64;
            let ry = (vy / len) as f64;
            let gr = gx * rx + gy * ry;
            let gt = gx * (-ry) + gy * rx;
            e_rad += gr * gr;
            e_tan += gt * gt;
        }
    }
    (e_tan / e_rad.max(1e-18)) as f32
}

#[test]
fn u2_no_radial_streaks() {
    let _g = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return;
        }
    };
    let (w, h) = (1600u32, 1000u32);
    let cam = checker_view();
    let (_, _, dry) = render_checker_hdr(&gpu, w, h, 3.0, false, 1.0, "u2_dry");
    let dry_ratio = checker_gradient_ratio(&dry, w, h, &cam, -0.5);
    for speed in [3.0f32, 8.0] {
        let (_, _, wet) = render_checker_hdr(&gpu, w, h, speed, true, 1.0, &format!("u2_wet_{speed}"));
        let wet_ratio = checker_gradient_ratio(&wet, w, h, &cam, -0.5);
        let rel = (wet_ratio / dry_ratio.max(1e-9) - 1.0).abs();
        eprintln!(
            "U2 wind {speed} m/s: tangential/radial energy dry {dry_ratio:.4}, wet {wet_ratio:.4}, rel diff {rel:.3} (need <= 0.35)"
        );
        assert!(rel <= 0.35, "wind {speed}: streak gradient ratio {wet_ratio:.4} vs dry {dry_ratio:.4} (rel {rel:.3})");
    }
    assert_eq!(gpu.errors(), 0);
}

fn render_checker_debug4_hdr(gpu: &Gpu, w: u32, h: u32, wind_speed: f32, tag: &str) -> (u32, u32, Vec<[f32; 4]>) {
    let prefix = w1c_prefix(tag);
    std::env::set_var("NOCTURNE_WATER_DEBUG_FOAM", "4");
    std::env::set_var("NOCTURNE_WATER_HDR_DUMP", &prefix);
    let mut r = test_renderer(gpu, w, h);
    let albedo = checker_texture();
    let normal = flat_set([128, 128, 255, 255], false);
    let orm = flat_set([255, 230, 0, 128], false);
    let mut desc = MaterialDesc::standard(&albedo, &normal, &orm);
    desc.roughness = 0.9;
    desc.metallic = 0.0;
    desc.detail_strength = 0.0;
    let mat = r.create_material(&desc);
    let mesh = r.upload_mesh(&checker_bed_mesh(200.0));
    let inst = [MeshInstance::new(mesh, mat, Mat4::from_translation(Vec3::new(0.0, -0.5, 0.0)))];
    let ui = UiDrawList::default();
    let mut env = Environment::at_time(13.0);
    env.wind = wind_of(wind_speed);
    let mut body = WaterBody::ocean(0.0);
    body.wave_scale = 1.0;
    let wet = [body];
    let frame = RenderFrame {
        camera: checker_view(), time: 1.0, dt: 1.0 / 60.0, env,
        instances: &inst, lights: &[], particles: &[], decals: &[], lines: &[], ui: &ui, water: &wet,
        grass: None,
        impostors: &[],
    };
    let _ = r.render_to_rgba8(&frame);
    let _ = r.render_to_rgba8(&frame);
    drop(r);
    std::env::remove_var("NOCTURNE_WATER_HDR_DUMP");
    std::env::remove_var("NOCTURNE_WATER_DEBUG_FOAM");
    read_hdr_dump(&format!("{prefix}_0000.raw"))
}

#[test]
fn u3_refraction_offset_stays_within_limit() {
    let _g = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return;
        }
    };
    let (w, h) = (1600u32, 1000u32);
    let cam = checker_view();
    let (dw, dh, px) = render_checker_debug4_hdr(&gpu, w, h, 3.0, "u3_debug4");
    assert_eq!((dw, dh), (w, h));
    let cap_px = 0.02 * h as f32;
    let tan_half = (cam.fov_y * 0.5).tan();
    let fwd = cam.forward();
    let mut rng = Rng::new(4242);
    let mut worst_ratio = 0.0f32;
    let mut max_px = 0.0f32;
    let mut nonzero = 0usize;
    for _ in 0..1000 {
        let x = rng.range_u32(4, w - 4);
        let y = rng.range_u32(4, h - 4);
        let raw = px[(y * w + x) as usize];
        assert!(raw.iter().all(|v| v.is_finite()), "U3 non-finite debug offset at ({x},{y}): {:?}", &raw[..3]);
        let off_px = glam::Vec2::new((raw[0] - 0.5) * 2.0 * cap_px, (raw[1] - 0.5) * 2.0 * cap_px);
        let len = off_px.length();
        max_px = max_px.max(len);
        if len > 0.01 {
            nonzero += 1;
        }
        let dir = pixel_ray(&cam, w, h, x, y);
        assert!(dir.y < -0.05, "U3 ray does not hit bed at ({x},{y}): {dir:?}");
        let t_surf = (0.0 - cam.pos.y) / dir.y;
        let surf = cam.pos + dir * t_surf;
        let t_bed = (-0.5 - cam.pos.y) / dir.y;
        let bed = cam.pos + dir * t_bed;
        let view_depth = (surf - cam.pos).dot(fwd);
        let bed_z = (bed - cam.pos).dot(fwd);
        let view_cos = dir.dot(fwd).max(0.05);
        let path0 = ((bed_z - view_depth) / view_cos).clamp(0.0, 60.0);
        let depth0 = path0 * dir.y.abs().max(1e-3);
        let pixel_world_bed = bed_z.max(0.05) * 2.0 * tan_half / h as f32;
        let max_shift_px = 0.08 * depth0 / pixel_world_bed;
        let limit_px = cap_px.min(max_shift_px);
        let ratio = len / limit_px.max(1e-6);
        worst_ratio = worst_ratio.max(ratio);
        assert!(len <= limit_px + 0.02, "U3 pixel ({x},{y}): offset {len:.4} px exceeds limit {limit_px:.4} px (cap {cap_px:.2}, shift {max_shift_px:.2})");
    }
    eprintln!("U3: 1000 pixels, max offset {max_px:.3} px, worst/limit ratio {worst_ratio:.4}, {nonzero} non-zero offsets");
    assert!(nonzero > 50, "U3: only {nonzero} of 1000 pixels had a non-zero refraction offset");
    assert_eq!(gpu.errors(), 0);
}

fn edge_mask(px: &[[f32; 4]], w: u32, h: u32) -> (Vec<bool>, f32) {
    let lum = |x: u32, y: u32| luminance_hdr(px[(y * w + x) as usize]);
    let n = (w * h) as usize;
    let mut grads = vec![0.0f32; n];
    for y in 2..h - 2 {
        for x in 2..w - 2 {
            let gx = (lum(x + 1, y) - lum(x - 1, y)).abs();
            let gy = (lum(x, y + 1) - lum(x, y - 1)).abs();
            grads[(y * w + x) as usize] = gx.max(gy);
        }
    }
    let mut sorted: Vec<f32> = grads.iter().copied().filter(|v| *v > 1e-6).collect();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let peak = if sorted.is_empty() { 0.0 } else { sorted[(sorted.len() as f64 * 0.995) as usize] };
    let thr = 0.25 * peak;
    let mask = grads.iter().map(|g| *g > thr).collect();
    (mask, peak)
}

#[test]
fn u4_still_water_keeps_bed_in_place() {
    let _g = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return;
        }
    };
    let (w, h) = (800u32, 500u32);
    let (_, _, dry) = render_checker_hdr(&gpu, w, h, 3.0, false, 0.0, "u4_dry");
    let (_, _, wet) = render_checker_hdr(&gpu, w, h, 3.0, true, 0.0, "u4_wet");
    let (dry_edges, dry_peak) = edge_mask(&dry, w, h);
    let (wet_edges, wet_peak) = edge_mask(&wet, w, h);
    let mut dry_total = 0usize;
    let mut dry_matched = 0usize;
    let mut wet_total = 0usize;
    let mut wet_matched = 0usize;
    for y in 2..h - 2 {
        for x in 2..w - 2 {
            let i = (y * w + x) as usize;
            if dry_edges[i] {
                dry_total += 1;
                let mut hit = false;
                for dy in -1..=1i32 {
                    for dx in -1..=1i32 {
                        let j = ((y as i32 + dy) as u32 * w + (x as i32 + dx) as u32) as usize;
                        if wet_edges[j] {
                            hit = true;
                        }
                    }
                }
                if hit {
                    dry_matched += 1;
                }
            }
            if wet_edges[i] {
                wet_total += 1;
                let mut hit = false;
                for dy in -1..=1i32 {
                    for dx in -1..=1i32 {
                        let j = ((y as i32 + dy) as u32 * w + (x as i32 + dx) as u32) as usize;
                        if dry_edges[j] {
                            hit = true;
                        }
                    }
                }
                if hit {
                    wet_matched += 1;
                }
            }
        }
    }
    let dry_frac = dry_matched as f32 / dry_total.max(1) as f32;
    let wet_frac = wet_matched as f32 / wet_total.max(1) as f32;
    eprintln!(
        "U4: dry edges {dry_total} (peak {dry_peak:.4}), wet edges {wet_total} (peak {wet_peak:.4}), matched within 1 px dry {dry_frac:.4}, wet {wet_frac:.4}"
    );
    assert!(dry_total > 1000 && wet_total > 1000, "U4 too few checker edges: dry {dry_total}, wet {wet_total}");
    assert!(dry_frac >= 0.97 && wet_frac >= 0.97, "U4 edges shifted more than 1 px: dry {dry_frac:.4}, wet {wet_frac:.4}");
    assert_eq!(gpu.errors(), 0);
}

fn foam_view_cam() -> Camera {
    Camera::look_at(Vec3::new(0.0, 8.0, 4.0), Vec3::new(0.0, 0.0, -0.8), 55f32.to_radians())
}

fn foam_hdr_frame(gpu: &Gpu, w: u32, h: u32, cam: Camera, env: Environment, wind_speed: f32, time: f32, debug_coverage: bool, tag: &str) -> (u32, u32, Vec<[f32; 4]>) {
    let prefix = w1c_prefix(tag);
    if debug_coverage {
        std::env::set_var("NOCTURNE_WATER_DEBUG_FOAM", "3");
    }
    std::env::set_var("NOCTURNE_WATER_HDR_DUMP", &prefix);
    let mut r = test_renderer(gpu, w, h);
    let albedo = flat_set([180, 170, 150, 255], true);
    let normal = flat_set([128, 128, 255, 255], false);
    let orm = flat_set([255, 230, 0, 128], false);
    let mut desc = MaterialDesc::standard(&albedo, &normal, &orm);
    desc.roughness = 0.95;
    desc.metallic = 0.0;
    desc.detail_strength = 0.0;
    let mat = r.create_material(&desc);
    let mesh = r.upload_mesh(&beach_mesh());
    let inst = [MeshInstance::new(mesh, mat, Mat4::IDENTITY)];
    let ui = UiDrawList::default();
    let mut env = env;
    env.wind = wind_of(wind_speed);
    let mut body = WaterBody::ocean(0.0);
    body.wave_scale = 1.0;
    let water = [body];
    let frame = RenderFrame {
        camera: cam, time, dt: 1.0 / 60.0, env,
        instances: &inst, lights: &[], particles: &[], decals: &[], lines: &[], ui: &ui, water: &water,
        grass: None,
        impostors: &[],
    };
    let _ = r.render_to_rgba8(&frame);
    let _ = r.render_to_rgba8(&frame);
    drop(r);
    std::env::remove_var("NOCTURNE_WATER_HDR_DUMP");
    if debug_coverage {
        std::env::remove_var("NOCTURNE_WATER_DEBUG_FOAM");
    }
    read_hdr_dump(&format!("{prefix}_0000.raw"))
}

fn coverage_from_debug_hdr(px: &[[f32; 4]]) -> Vec<f32> {
    px.iter()
        .map(|p| {
            if (p[2] - 0.54).abs() < 0.02 {
                ((p[0] - 0.09) / 0.69).clamp(0.0, 1.0)
            } else {
                -1.0
            }
        })
        .collect()
}

#[test]
fn u5_foam_edges_are_soft() {
    let _g = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return;
        }
    };
    let (w, h) = (800u32, 600u32);
    let env = Environment::at_time(13.0);
    let (_, _, dbg) = foam_hdr_frame(&gpu, w, h, foam_view_cam(), env, 6.0, 2.0, true, "u5_dbg");
    let cov = coverage_from_debug_hdr(&dbg);
    let mut wet = 0usize;
    let mut soft = 0usize;
    let mut full = 0usize;
    for c in cov {
        if c > 0.02 {
            wet += 1;
            if c > 0.1 && c < 0.9 {
                soft += 1;
            }
            if c > 0.9 {
                full += 1;
            }
        }
    }
    let frac = soft as f32 / wet.max(1) as f32;
    eprintln!("U5: {} water pixels with coverage > 0.02, {soft} in (0.1, 0.9) = {frac:.3}, {full} above 0.9", wet);
    assert!(wet > 5000, "U5 too few foam pixels: {wet}");
    assert!(frac >= 0.35, "U5 soft-edge fraction {frac:.3} below 0.35");
    assert_eq!(gpu.errors(), 0);
}

#[test]
fn u6_foam_has_luminance_texture() {
    let _g = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return;
        }
    };
    let (w, h) = (800u32, 600u32);
    let env = Environment::at_time(13.0);
    let cam = foam_view_cam();
    let (_, _, dbg) = foam_hdr_frame(&gpu, w, h, cam, env, 6.0, 2.0, true, "u6_dbg");
    let cov = coverage_from_debug_hdr(&dbg);
    let (_, _, lit) = foam_hdr_frame(&gpu, w, h, cam, env, 6.0, 2.0, false, "u6_lit");
    let mut sum = 0.0f64;
    let mut sum2 = 0.0f64;
    let mut n = 0usize;
    for (i, c) in cov.iter().enumerate() {
        if *c > 0.5 {
            let l = luminance_hdr(lit[i]) as f64;
            sum += l;
            sum2 += l * l;
            n += 1;
        }
    }
    assert!(n > 500, "U6 too few thick foam pixels: {n}");
    let mean = sum / n as f64;
    let var = (sum2 / n as f64 - mean * mean).max(0.0);
    let std = var.sqrt();
    let ratio = std / mean.max(1e-12);
    eprintln!("U6: {n} pixels with coverage > 0.5, mean luminance {mean:.5}, std {std:.5}, std/mean {ratio:.3} (need 0.10..0.45)");
    assert!((0.10..=0.45).contains(&ratio), "U6 foam luminance variation {ratio:.3} outside 0.10..0.45");
    assert_eq!(gpu.errors(), 0);
}

#[test]
fn u7_foam_is_not_paper_white() {
    let _g = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return;
        }
    };
    let (w, h) = (800u32, 600u32);
    let env = Environment::at_time(12.0);
    let cam = foam_view_cam();
    let (_, _, dbg) = foam_hdr_frame(&gpu, w, h, cam, env, 6.0, 2.0, true, "u7_dbg");
    let cov = coverage_from_debug_hdr(&dbg);
    let (_, _, lit) = foam_hdr_frame(&gpu, w, h, cam, env, 6.0, 2.0, false, "u7_lit");
    let mut sum = 0.0f64;
    let mut n = 0usize;
    for (i, c) in cov.iter().enumerate() {
        if *c > 0.9 {
            sum += luminance_hdr(lit[i]) as f64;
            n += 1;
        }
    }
    assert!(n > 200, "U7 too few pixels with coverage > 0.9: {n}");

    // White diffuse (albedo 1) plane lying flat in the same light and same camera.
    let prefix = w1c_prefix("u7_white");
    std::env::set_var("NOCTURNE_WATER_HDR_DUMP", &prefix);
    let mut r = test_renderer(&gpu, w, h);
    let albedo = flat_set([255, 255, 255, 255], true);
    let normal = flat_set([128, 128, 255, 255], false);
    let orm = flat_set([255, 255, 0, 128], false);
    let mut desc = MaterialDesc::standard(&albedo, &normal, &orm);
    desc.roughness = 1.0;
    desc.metallic = 0.0;
    desc.detail_strength = 0.0;
    let mat = r.create_material(&desc);
    let mesh = r.upload_mesh(&xz_plane(100.0));
    let inst = [MeshInstance::new(mesh, mat, Mat4::from_translation(Vec3::new(0.0, 0.0, 0.0)))];
    let ui = UiDrawList::default();
    let dry = [WaterBody::pond(-100.0, Vec2::new(1000.0, 1000.0), Vec2::new(0.01, 0.01), 1.0)];
    let frame = RenderFrame {
        camera: cam, time: 2.0, dt: 1.0 / 60.0, env,
        instances: &inst, lights: &[], particles: &[], decals: &[], lines: &[], ui: &ui, water: &dry,
        grass: None,
        impostors: &[],
    };
    let _ = r.render_to_rgba8(&frame);
    let _ = r.render_to_rgba8(&frame);
    drop(r);
    std::env::remove_var("NOCTURNE_WATER_HDR_DUMP");
    let (_, _, white) = read_hdr_dump(&format!("{prefix}_0000.raw"));
    let mut wsum = 0.0f64;
    let mut wn = 0usize;
    for y in h / 4..3 * h / 4 {
        for x in w / 4..3 * w / 4 {
            wsum += luminance_hdr(white[(y * w + x) as usize]) as f64;
            wn += 1;
        }
    }
    let foam_mean = sum / n as f64;
    let white_mean = wsum / wn as f64;
    let ratio = foam_mean / white_mean.max(1e-12);
    eprintln!("U7: {n} pixels coverage > 0.9, foam mean {foam_mean:.5}, white diffuse mean {white_mean:.5}, ratio {ratio:.3} (need 0.55..0.85)");
    assert!((0.55..=0.85).contains(&ratio), "U7 foam/white luminance ratio {ratio:.3} outside 0.55..0.85");
    assert_eq!(gpu.errors(), 0);
}

fn jac012(set: &WaveSet, x: Vec2, t: f32) -> f32 {
    let (mut dxx, mut dzz, mut dxz) = (0.0f32, 0.0f32, 0.0f32);
    for b in 1..2 {
        for w in &set.bands[b] {
            let theta = w.k.dot(x) - w.omega * t + w.phase;
            let c = theta.cos();
            let k_abs = w.k.length();
            let ch = -set.chop * w.amplitude * c / k_abs;
            dxx += ch * w.k.x * w.k.x;
            dzz += ch * w.k.y * w.k.y;
            dxz += ch * w.k.x * w.k.y;
        }
    }
    (1.0 + dxx) * (1.0 + dzz) - dxz * dxz
}

fn crest_src012(set: &WaveSet, x: Vec2, t: f32) -> f32 {
    let jac = jac012(set, x, t);
    ((0.960 - jac) / 0.020).clamp(0.0, 1.0)
}

fn disp012(set: &WaveSet, x: Vec2, t: f32) -> Vec3 {
    let mut d = Vec3::ZERO;
    for b in 0..3 {
        for w in &set.bands[b] {
            let theta = w.k.dot(x) - w.omega * t + w.phase;
            let (s, c) = theta.sin_cos();
            let k_abs = w.k.length();
            d.y += w.amplitude * c;
            d.x += -set.chop * w.amplitude * (w.k.x / k_abs) * s;
            d.z += -set.chop * w.amplitude * (w.k.y / k_abs) * s;
        }
    }
    d
}

fn project_pixel(cam: &Camera, w: u32, h: u32, world: Vec3) -> Option<(u32, u32)> {
    let vp = cam.projection(w as f32 / h as f32) * cam.view_matrix();
    let clip = vp * glam::Vec4::new(world.x, world.y, world.z, 1.0);
    if clip.w <= 1e-6 {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    if ndc.x < -1.0 || ndc.x > 1.0 || ndc.y < -1.0 || ndc.y > 1.0 {
        return None;
    }
    let x = ((ndc.x * 0.5 + 0.5) * w as f32).floor() as i64;
    let y = ((0.5 - ndc.y * 0.5) * h as f32).floor() as i64;
    if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
        return None;
    }
    Some((x as u32, y as u32))
}

#[test]
fn u9_crest_foam_persists_then_fades() {
    let _g = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return;
        }
    };
    let set = WaveSet::new(wind_of(15.0), 200.0, 1.0, 32, 0x5EED_4A11);
    // Find a rest-space point near the camera axis with a strong crest event at t = 0 and no further crest
    // in the following 7 seconds, so the decay of the one patch can be followed cleanly.
    let mut chosen: Option<(Vec2, f32, f32, f32)> = None;
    'search: for t0i in 0..=24 {
        let t0 = t0i as f32 * 0.5;
        for iz in 0..86 {
            for ix in 0..86 {
                let x = Vec2::new(-3.4 + ix as f32 * 0.08, -3.4 + iz as f32 * 0.08);
                if x.length() > 3.4 {
                    continue;
                }
                if crest_src012(&set, x, t0) < 0.90 {
                    continue;
                }
                // Locate the end of this crest (the first drop below 5 percent), then require the next 6.1 s
                // to stay free of new crests.
                let mut t_pass_opt: Option<f32> = None;
                let mut tt = t0;
                while tt <= t0 + 1.5 {
                    if crest_src012(&set, x, tt) <= 0.05 {
                        t_pass_opt = Some(tt);
                        break;
                    }
                    tt += 0.02;
                }
                let Some(t_pass) = t_pass_opt else { continue };
                let mut quiet = true;
                let mut t = t_pass;
                while t <= t_pass + 6.08 {
                    if crest_src012(&set, x, t) > 0.04 {
                        quiet = false;
                        break;
                    }
                    t += 0.05;
                }
                if !quiet {
                    continue;
                }
                // The history texture is bilinear (texel 0.24 m) and the projected pixel can land a couple of
                // centimetres from the exact rest point: require the whole +-0.24 m patch to stay free of new
                // crests through the six-second measurement.
                let mut ok = true;
                'patch: for dz in -3..=3 {
                    for dx in -3..=3 {
                        let p = x + Vec2::new(dx as f32 * 0.08, dz as f32 * 0.08);
                        let mut tn = t_pass + 0.30;
                        while tn <= t_pass + 6.08 {
                            if crest_src012(&set, p, tn) > 0.04 {
                                ok = false;
                                break 'patch;
                            }
                            tn += 0.05;
                        }
                    }
                }
                if ok {
                    chosen = Some((x, t_pass, t0, 0.0));
                    break 'search;
                }
            }
        }
    }
    let (rest, t_pass, t0, _) = chosen.expect("U9: no quiet crest point at wind 15 m/s near the camera axis");
    eprintln!("U9: rest point {rest:?}, crest at t {t0:.2}, passes at {t_pass:.2} s, source {:.3}", crest_src012(&set, rest, t0));

    let (w, h) = (640u32, 640u32);
    let cam = Camera::new(Vec3::new(0.0, 60.0, 0.0), Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2), 12f32.to_radians());
    let mut env = Environment::at_time(13.0);
    env.wind = wind_of(15.0);
    let ui = UiDrawList::default();
    let mut body = WaterBody::ocean(0.0);
    body.wave_scale = 1.0;
    let water = [body];
    let mut r = foam_debug_renderer(&gpu, w, h);
    let dt = 0.05f32;
    let t_end = t_pass + 6.2;
    let frames = (((t_end - t0) / dt).ceil() as usize) + 1;
    let mut peak = 0.0f32;
    let mut cov_1s = 0.0f32;
    let mut cov_6s = 0.0f32;
    let mut sampled_1 = false;
    let mut sampled_6 = false;
    for fi in 0..frames {
        let t = t0 + fi as f32 * dt;
        let frame = RenderFrame {
            camera: cam, time: t, dt,
            env,
            instances: &[], lights: &[], particles: &[], decals: &[], lines: &[], ui: &ui, water: &water,
            grass: None,
            impostors: &[],
        };
        let px = r.render_to_rgba8(&frame);
        let d = disp012(&set, rest, t);
        let world = Vec3::new(rest.x + d.x, d.y, rest.y + d.z);
        let Some((px_x, px_y)) = project_pixel(&cam, w, h, world) else { continue };
        let c = ((px_y * w + px_x) * 4) as usize;
        let rl = srgb_to_lin(px[c] as f32 / 255.0);
        let bl = srgb_to_lin(px[c + 2] as f32 / 255.0);
        if bl <= 0.35 {
            continue;
        }
        let cov = ((rl - 0.05) / 0.69).clamp(0.0, 1.0);
        if t <= t_pass + 0.15 {
            peak = peak.max(cov);
        }
        if !sampled_1 && t >= t_pass + 1.0 {
            cov_1s = cov;
            sampled_1 = true;
        }
        if !sampled_6 && t >= t_pass + 6.0 {
            cov_6s = cov;
            sampled_6 = true;
        }
    }
    drop(r);
    let ratio_1 = cov_1s / peak.max(1e-6);
    let ratio_6 = cov_6s / peak.max(1e-6);
    eprintln!(
        "U9: peak coverage {peak:.3}, +1 s {cov_1s:.3} (ratio {ratio_1:.3}, need 0.20..0.80), +6 s {cov_6s:.3} (ratio {ratio_6:.4}, need < 0.05)"
    );
    assert!(peak > 0.5, "U9 peak crest coverage {peak:.3} too low");
    assert!(sampled_1 && sampled_6, "U9 did not reach both sample times");
    assert!((0.20..=0.80).contains(&ratio_1), "U9 persistence at 1 s {ratio_1:.3} outside 0.20..0.80");
    assert!(ratio_6 < 0.05, "U9 remaining coverage at 6 s {ratio_6:.4} not below 0.05");
    assert_eq!(gpu.errors(), 0);
}

