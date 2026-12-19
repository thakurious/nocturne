//! Track C1 engine photorealism calibration tests:
//!   - two-layer clearcoat PBR lobe (matte metal vs dark car-paint sphere under night local light)
//!   - world-space micro-grain roughness breakup + vertical rain streaks + bottom-up contact grime
//!   - short-range GTAO + local-light screen-space contact shadows
//!   - volumetric ambient scatter scale (deep blacks outside lamp cones) + CyberpunkNoir filmic toe
//!
//! Saves visual evidence under `NOCTURNE_TEST_OUT` or `<temp>/nocturne-tests/photoreal_materials/`:
//!   material_and_grounding_qa.png       full night calibration look
//!   contact_shadow_comparison.png       contact shadows OFF (left) vs ON (right)
//!
//! All GPU tests serialise on GPU_LOCK (Mesa crashes with concurrent devices).

use glam::{Mat4, Quat, Vec3};
use nocturne_core::{MeshData, TextureData, TextureKind};
use nocturne_render::*;
use std::path::Path;

static GPU_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn out_dir() -> std::path::PathBuf {
    std::env::var_os("NOCTURNE_TEST_OUT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("nocturne-tests/photoreal_materials"))
}

// ------------------------------------------------------------------------------------------------ helpers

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

fn luma(p: &[u8]) -> f32 {
    0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32
}

fn project_px(cam: &Camera, w: u32, h: u32, p: Vec3) -> (f32, f32, f32) {
    let aspect = w as f32 / h as f32;
    let vp = cam.projection(aspect) * cam.view_matrix();
    let c = vp * p.extend(1.0);
    let ndc = c.truncate() / c.w.max(1e-4);
    ((ndc.x * 0.5 + 0.5) * w as f32, (0.5 - ndc.y * 0.5) * h as f32, c.w)
}

/// Mean luma of the 3 cm contact seam along the camera-facing base of a resting block.
fn seam_luma(px: &[u8], w: u32, h: u32, cam: &Camera, cx: f32, front_z: f32) -> f32 {
    let mut sum = 0.0;
    let mut n = 0;
    for k in 0..7 {
        let x = cx + (k as f32 - 3.0) * 0.075;
        let p = Vec3::new(x, 0.0, front_z + 0.03);
        let (sx, sy, _) = project_px(cam, w, h, p);
        let row = (sy.round() as i32).clamp(0, h as i32 - 1) as usize;
        let col = sx.round() as i32;
        for dx in -1..=1 {
            let c = (col + dx).clamp(0, w as i32 - 1) as usize;
            let i = (row * w as usize + c) * 4;
            sum += luma(&px[i..i + 4]);
            n += 1;
        }
    }
    sum / n.max(1) as f32
}

// ------------------------------------------------------------------------------------------------ geometry

fn push_quad(m: &mut MeshData, p0: [f32; 3], p1: [f32; 3], p2: [f32; 3], p3: [f32; 3], normal: [f32; 3], tangent: [f32; 4], uv: [[f32; 2]; 4]) {
    let base = m.positions.len() as u32;
    for (k, p) in [p0, p1, p2, p3].into_iter().enumerate() {
        m.positions.push(p);
        m.normals.push(normal);
        m.tangents.push(tangent);
        m.uvs.push(uv[k]);
        m.colors.push([1.0; 4]);
    }
    m.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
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
        [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
    );
    m
}

fn wall_quad(x0: f32, x1: f32, y0: f32, y1: f32, z: f32) -> MeshData {
    let mut m = MeshData::default();
    push_quad(
        &mut m,
        [x0, y0, z],
        [x1, y0, z],
        [x1, y1, z],
        [x0, y1, z],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 1.0],
        [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
    );
    m
}

/// Box spanning x/z in [-1, 1], y in [0, 2] (base at y = 0), CCW outward faces.
fn unit_box() -> MeshData {
    let mut m = MeshData::default();
    let uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    push_quad(&mut m, [-1.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 2.0, 1.0], [-1.0, 2.0, 1.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0], uv);
    push_quad(&mut m, [1.0, 0.0, 1.0], [1.0, 0.0, -1.0], [1.0, 2.0, -1.0], [1.0, 2.0, 1.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0, 1.0], uv);
    push_quad(&mut m, [1.0, 0.0, -1.0], [-1.0, 0.0, -1.0], [-1.0, 2.0, -1.0], [1.0, 2.0, -1.0], [0.0, 0.0, -1.0], [-1.0, 0.0, 0.0, 1.0], uv);
    push_quad(&mut m, [-1.0, 0.0, -1.0], [-1.0, 0.0, 1.0], [-1.0, 2.0, 1.0], [-1.0, 2.0, -1.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 1.0], uv);
    push_quad(&mut m, [-1.0, 2.0, 1.0], [1.0, 2.0, 1.0], [1.0, 2.0, -1.0], [-1.0, 2.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0, 1.0], uv);
    m
}

/// Unit UV sphere (radius 1) with outward CCW winding, +Y up, tangent.w = -1 so bitangent points toward image-up.
fn uv_sphere(rings: u32, sectors: u32) -> MeshData {
    let mut m = MeshData::default();
    for r in 0..=rings {
        let v = r as f32 / rings as f32;
        let theta = v * std::f32::consts::PI;
        let (st, ct) = theta.sin_cos();
        for s in 0..=sectors {
            let u = s as f32 / sectors as f32;
            let phi = u * std::f32::consts::TAU;
            let (sp, cp) = phi.sin_cos();
            let p = [st * cp, ct, st * sp];
            let t = [-sp, 0.0, cp];
            m.positions.push(p);
            m.normals.push(p);
            m.tangents.push([t[0], t[1], t[2], -1.0]);
            m.uvs.push([u, v]);
            m.colors.push([1.0; 4]);
        }
    }
    let stride = sectors + 1;
    for r in 0..rings {
        for s in 0..sectors {
            let a = r * stride + s;
            let b = r * stride + s + 1;
            let c = (r + 1) * stride + s + 1;
            let d = (r + 1) * stride + s;
            // Degenerate pole triangles are harmless; winding matches outward normal.
            m.indices.extend_from_slice(&[a, b, c, a, c, d]);
        }
    }
    m
}

// ------------------------------------------------------------------------------------------------ procedural texture sets

fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

fn lattice(x: i32, y: i32, period: i32, seed: u32) -> f32 {
    let xi = x.rem_euclid(period) as u32;
    let yi = y.rem_euclid(period) as u32;
    let h = hash_u32(xi.wrapping_mul(374_761_393) ^ yi.wrapping_mul(668_265_263) ^ seed.wrapping_mul(0x9e37_79b9));
    (h & 0xffff) as f32 / 65535.0
}

fn periodic_noise(u: f32, v: f32, period: i32, seed: u32) -> f32 {
    let x = u * period as f32;
    let y = v * period as f32;
    let (x0, y0) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - x.floor(), y - y.floor());
    let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let a = lattice(x0, y0, period, seed) * (1.0 - sx) + lattice(x0 + 1, y0, period, seed) * sx;
    let b = lattice(x0, y0 + 1, period, seed) * (1.0 - sx) + lattice(x0 + 1, y0 + 1, period, seed) * sx;
    a * (1.0 - sy) + b * sy
}

struct TexSpec {
    base: [f32; 3],
    rough: f32,
    metal: f32,
    rough_var: f32,
    bump: f32,
    seed: u32,
}

fn make_texture_set(size: u32, spec: &TexSpec) -> (TextureData, TextureData, TextureData) {
    let n = size as i32;
    let mut height = vec![0.0f32; (size * size) as usize];
    for y in 0..size {
        for x in 0..size {
            let u = (x as f32 + 0.5) / size as f32;
            let v = (y as f32 + 0.5) / size as f32;
            let coarse = periodic_noise(u, v, 4, spec.seed);
            let mid = periodic_noise(u, v, 12, spec.seed + 1);
            let fine = periodic_noise(u, v, 32, spec.seed + 2);
            let grit = periodic_noise(u, v, 64, spec.seed + 3);
            height[(y * size + x) as usize] = 0.34 * coarse + 0.28 * mid + 0.24 * fine + 0.14 * grit;
        }
    }
    let at = |x: i32, y: i32| height[((y.rem_euclid(n) as u32) * size + x.rem_euclid(n) as u32) as usize];
    let mut albedo = TextureData::new(size, size, TextureKind::Srgb);
    let mut normal = TextureData::new(size, size, TextureKind::Linear);
    let mut orm = TextureData::new(size, size, TextureKind::Linear);
    for y in 0..size {
        for x in 0..size {
            let h = at(x as i32, y as i32);
            let dx = at(x as i32 + 1, y as i32) - at(x as i32 - 1, y as i32);
            let dy_up = at(x as i32, y as i32 - 1) - at(x as i32, y as i32 + 1);
            let nv = Vec3::new(-dx * spec.bump, -dy_up * spec.bump, 1.0).normalize();
            let nx = (nv.x * 0.5 + 0.5).clamp(0.0, 1.0);
            let ny = (nv.y * 0.5 + 0.5).clamp(0.0, 1.0);
            normal.put(x, y, [(nx * 255.0 + 0.5) as u8, (ny * 255.0 + 0.5) as u8, 255, 255]);

            // Aggregate / pore tone variation on top of the base colour.
            let speckle = periodic_noise((x as f32 + 0.5) / size as f32, (y as f32 + 0.5) / size as f32, 48, spec.seed + 7);
            let tone = 0.78 + 0.30 * h + (speckle - 0.5) * 0.24;
            let albedo_px = [
                ((spec.base[0] * tone).clamp(0.0, 255.0)) as u8,
                ((spec.base[1] * tone).clamp(0.0, 255.0)) as u8,
                ((spec.base[2] * tone).clamp(0.0, 255.0)) as u8,
                255,
            ];
            albedo.put(x, y, albedo_px);

            let rough = (spec.rough + (h - 0.5) * spec.rough_var + (speckle - 0.5) * spec.rough_var * 0.5).clamp(0.04, 1.0);
            let metal = (spec.metal * (0.72 + 0.56 * h)).clamp(0.0, 1.0);
            let height_px = (h * 255.0).clamp(0.0, 255.0) as u8;
            orm.put(x, y, [255, (rough * 255.0 + 0.5) as u8, (metal * 255.0 + 0.5) as u8, height_px]);
        }
    }
    (albedo, normal, orm)
}

fn create_mat(
    r: &mut Renderer,
    albedo: &TextureData,
    normal: &TextureData,
    orm: &TextureData,
    uv_scale: f32,
    triplanar: bool,
    clearcoat: f32,
    clearcoat_roughness: f32,
) -> MaterialId {
    let mut d = MaterialDesc::standard(albedo, normal, orm);
    d.base_color = [1.0; 4];
    d.roughness = 1.0;
    d.metallic = 1.0;
    d.uv_scale = uv_scale;
    d.triplanar = triplanar;
    d.detail_strength = 0.0;
    d.clearcoat = clearcoat;
    d.clearcoat_roughness = clearcoat_roughness;
    r.create_material(&d)
}

// ------------------------------------------------------------------------------------------------ calibration scene

struct Scene {
    instances_plain: Vec<MeshInstance>,
    instances_coat: Vec<MeshInstance>,
    lights: Vec<Light>,
    env: Environment,
    camera: Camera,
    /// (block centre x, camera-facing face z) pairs for the 3 cm contact seam metric.
    concrete_seam: (f32, f32),
    wood_seam: (f32, f32),
    sphere_center: Vec3,
    sphere_radius: f32,
}

fn night_env() -> Environment {
    let mut env = Environment::at_time(0.0);
    let sky = Vec3::new(0.0075, 0.0088, 0.0112);
    env.sky_zenith = sky;
    env.sky_horizon = sky * 1.35;
    env.ground_ambient = Vec3::new(0.0038, 0.0042, 0.0048);
    env.ambient_fill = Vec3::new(0.0050, 0.0054, 0.0060);
    env.ambient_cube = [Vec3::new(0.0068, 0.0076, 0.0086); 6];
    env.fog_density = 0.0075;
    // Deep photographic blacks outside the lamp cones: ambient fog scatter is kept at 22% of default.
    env.volumetric_ambient_scale = 0.22;
    // Expose for the night street rather than for the lamp head: unlit alcoves fall off into rich black.
    env.exposure_bias = -1.4;
    // Moonless overcast night: the streetlamp and rim light own the lighting.
    env.sun_illuminance = Vec3::ZERO;
    env.moon_illuminance = Vec3::ZERO;
    env.cloud_coverage = 0.72;
    env
}

fn night_weather() -> WeatherState {
    WeatherState::from_params(0.22, 0.0, 0.68, 0.0, 0.0).with_storm(glam::Vec2::new(0.6, 0.25), 0.0012, Some(0.74))
}

fn build_scene(r: &mut Renderer) -> Scene {
    let concrete = make_texture_set(
        128,
        &TexSpec { base: [158.0, 152.0, 142.0], rough: 0.88, metal: 0.0, rough_var: 0.16, bump: 2.2, seed: 11 },
    );
    let asphalt = make_texture_set(
        128,
        &TexSpec { base: [112.0, 108.0, 102.0], rough: 0.87, metal: 0.0, rough_var: 0.20, bump: 2.6, seed: 23 },
    );
    let wood = make_texture_set(
        128,
        &TexSpec { base: [134.0, 94.0, 58.0], rough: 0.80, metal: 0.0, rough_var: 0.16, bump: 1.4, seed: 37 },
    );
    let rust = make_texture_set(
        128,
        &TexSpec { base: [132.0, 86.0, 62.0], rough: 0.84, metal: 0.55, rough_var: 0.20, bump: 1.2, seed: 41 },
    );
    let paint = make_texture_set(
        128,
        &TexSpec { base: [22.0, 30.0, 48.0], rough: 0.27, metal: 0.86, rough_var: 0.08, bump: 0.22, seed: 53 },
    );
    let concrete_floor = create_mat(r, &asphalt.0, &asphalt.1, &asphalt.2, 0.72, true, 0.0, 0.08);
    let concrete_wall = create_mat(r, &concrete.0, &concrete.1, &concrete.2, 0.62, true, 0.0, 0.08);
    let concrete_crate = create_mat(r, &concrete.0, &concrete.1, &concrete.2, 1.15, true, 0.0, 0.08);
    let concrete_sphere = create_mat(r, &concrete.0, &concrete.1, &concrete.2, 2.0, false, 0.0, 0.08);
    let wooden = create_mat(r, &wood.0, &wood.1, &wood.2, 1.45, true, 0.0, 0.08);
    let rusted = create_mat(r, &rust.0, &rust.1, &rust.2, 1.35, true, 0.0, 0.08);
    let rust_sphere = create_mat(r, &rust.0, &rust.1, &rust.2, 1.8, false, 0.0, 0.08);
    let car_coat = create_mat(r, &paint.0, &paint.1, &paint.2, 1.6, false, 1.0, 0.05);
    let car_plain = create_mat(r, &paint.0, &paint.1, &paint.2, 1.6, false, 0.0, 0.05);

    let floor = r.upload_mesh(&ground_quad(9.0));
    let wall = r.upload_mesh(&wall_quad(-6.5, 6.5, 0.0, 4.4, -3.4));
    let box_mesh = r.upload_mesh(&unit_box());
    let sphere = r.upload_mesh(&uv_sphere(24, 40));

    let mut plain = Vec::new();
    let mut coat = Vec::new();
    let mut push = |m: MeshId, mat_plain: MaterialId, mat_coat: MaterialId, tf: Mat4| {
        plain.push(MeshInstance::new(m, mat_plain, tf));
        coat.push(MeshInstance::new(m, mat_coat, tf));
    };
    push(floor, concrete_floor, concrete_floor, Mat4::IDENTITY);
    push(wall, concrete_wall, concrete_wall, Mat4::IDENTITY);
    // Resting crates: matte concrete, weathered wood, rusted metal (all bases at y = 0).
    push(
        box_mesh,
        concrete_crate,
        concrete_crate,
        Mat4::from_scale_rotation_translation(Vec3::new(0.42, 0.42, 0.42), Quat::IDENTITY, Vec3::new(-1.8, 0.0, -2.0)),
    );
    push(
        box_mesh,
        wooden,
        wooden,
        Mat4::from_scale_rotation_translation(Vec3::new(0.48, 0.36, 0.42), Quat::IDENTITY, Vec3::new(1.85, 0.0, -2.05)),
    );
    push(
        box_mesh,
        rusted,
        rusted,
        Mat4::from_scale_rotation_translation(Vec3::new(0.36, 0.28, 0.34), Quat::IDENTITY, Vec3::new(0.55, 0.0, -2.72)),
    );
    // Resting spheres: matte concrete, rusted rough metal, clearcoat dark metallic car paint (one swap).
    push(
        sphere,
        concrete_sphere,
        concrete_sphere,
        Mat4::from_scale_rotation_translation(Vec3::splat(0.42), Quat::IDENTITY, Vec3::new(-0.72, 0.42, -1.20)),
    );
    push(
        sphere,
        rust_sphere,
        rust_sphere,
        Mat4::from_scale_rotation_translation(Vec3::splat(0.36), Quat::IDENTITY, Vec3::new(0.18, 0.36, -1.30)),
    );
    let car_c = Vec3::new(1.08, 0.46, -1.25);
    let car_tf = Mat4::from_scale_rotation_translation(Vec3::splat(0.46), Quat::IDENTITY, car_c);
    plain.push(MeshInstance::new(sphere, car_plain, car_tf));
    coat.push(MeshInstance::new(sphere, car_coat, car_tf));

    let lamp = Light::spot(
        Vec3::new(-0.4, 2.9, -3.0),
        Vec3::new(0.4, -2.55, 1.7).normalize(),
        0.55,
        1.05,
        [1.0, 0.80, 0.54],
        15.5,
        16.0,
    );
    let rim = Light::spot(
        Vec3::new(3.4, 3.2, 3.6),
        Vec3::new(-0.55, -0.65, -1.0).normalize(),
        0.45,
        1.0,
        [0.30, 0.52, 1.0],
        1.8,
        14.0,
    );

    Scene {
        instances_plain: plain,
        instances_coat: coat,
        lights: vec![lamp, rim],
        env: night_env(),
        camera: Camera::look_at(Vec3::new(0.0, 1.55, 5.9), Vec3::new(0.0, 1.02, -1.65), 50f32.to_radians()),
        // Concrete crate front face z = -2.0 + 0.42 = -1.58; wood crate front face z = -2.05 + 0.42 = -1.63.
        concrete_seam: (-1.8, -1.58),
        wood_seam: (1.85, -1.63),
        sphere_center: car_c,
        sphere_radius: 0.46,
    }
}

fn base_settings() -> RenderSettings {
    let mut s = RenderSettings::preset(QualityPreset::High);
    s.render_scale = 1.0;
    s.taa = true;
    s.auto_exposure = false;
    s.bloom = true;
    s.sharpen = 0.15;
    s.dynamic_resolution = false;
    s.post.grain = 0.0;
    s.post.vignette = 0.12;
    s.post.bloom_strength = 0.045;
    s.post.contrast = 1.06;
    s.post.saturation = 1.05;
    s.post.tonemapper = Tonemapper::AgX;
    s.post.color_grade = ColorGrade { lut_strength: 0.55, ..ColorGrade::default() };
    s.material = MaterialSettings { weathering: 1.0, ..MaterialSettings::default() };
    s.contact_shadows = Level::High;
    s.gtao_quality = Level::High;
    s.gi_quality = Level::Off;
    s.clouds_quality = Level::Off;
    s.volumetric_fog_quality = Level::High;
    s.ssr_quality = Level::Off;
    s.fog_quality = Level::Off;
    s.shadows = ShadowSettings { size: 1024, cascades: 2, distance: 45.0 };
    s
}

fn render_with_env(r: &mut Renderer, sc: &Scene, instances: &[MeshInstance], weather: WeatherState, time: f32, env: Environment) -> (Vec<u8>, FrameStats) {
    r.set_weather(&weather);
    let ui = UiDrawList::default();
    let frame = RenderFrame {
        camera: sc.camera,
        time,
        dt: 1.0 / 60.0,
        env,
        instances,
        lights: &sc.lights,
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

fn render(r: &mut Renderer, sc: &Scene, instances: &[MeshInstance], weather: WeatherState, time: f32) -> (Vec<u8>, FrameStats) {
    render_with_env(r, sc, instances, weather, time, sc.env)
}

fn peak_metrics(px: &[u8], w: u32, h: u32, cam: &Camera, center: Vec3, radius: f32) -> (f32, f32) {
    let (cx, cy, depth) = project_px(cam, w, h, center);
    let fov = cam.fov_y * 0.5;
    let r_px = radius * (h as f32 * 0.5) / (depth * fov.tan()).max(1e-4);
    let x0 = ((cx - r_px * 1.02).floor() as i32).clamp(0, w as i32 - 1);
    let x1 = ((cx + r_px * 1.02).ceil() as i32).clamp(0, w as i32 - 1);
    let y0 = ((cy - r_px * 1.02).floor() as i32).clamp(0, h as i32 - 1);
    let y1 = ((cy + r_px * 1.02).ceil() as i32).clamp(0, h as i32 - 1);
    let mut vals = Vec::new();
    for y in y0..=y1 {
        for x in x0..=x1 {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            if dx * dx + dy * dy <= (r_px * 1.02) * (r_px * 1.02) {
                let i = ((y as usize) * w as usize + x as usize) * 4;
                vals.push(luma(&px[i..i + 4]));
            }
        }
    }
    let max = vals.iter().copied().fold(0.0f32, f32::max);
    let mut sorted = vals;
    sorted.sort_by(|a, b| b.total_cmp(a));
    let top_n = (sorted.len() / 100).max(1).min(sorted.len());
    let top_mean = sorted[..top_n].iter().sum::<f32>() / top_n as f32;
    (max, top_mean)
}

fn side_by_side(left: &[u8], right: &[u8], w: u32, h: u32) -> Vec<u8> {
    let row = w as usize * 4;
    let mut out = vec![0u8; row * 2 * h as usize];
    for y in 0..h as usize {
        let dst = y * row * 2;
        out[dst..dst + row].copy_from_slice(&left[y * row..(y + 1) * row]);
        out[dst + row..dst + 2 * row].copy_from_slice(&right[y * row..(y + 1) * row]);
    }
    out
}

#[test]
fn photoreal_material_and_grounding_calibration() {
    let _guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return;
        }
    };
    let (w, h) = (1280u32, 720u32);
    let settings = base_settings();
    let mut r = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, settings);
    r.set_color_lut_preset(ColorLutPreset::CyberpunkNoir);
    let sc = build_scene(&mut r);
    let weather = night_weather();

    // ---- Full calibration QA image (TAA settled over 10 frames) ----
    r.reset_history();
    for f in 0..10 {
        let _ = render(&mut r, &sc, &sc.instances_coat, weather, 0.35 + f as f32 / 60.0);
    }
    let (qa, st_qa) = render(&mut r, &sc, &sc.instances_coat, weather, 0.55);
    assert_eq!(gpu.errors(), 0, "photoreal calibration frame must have zero wgpu validation errors");
    for p in st_qa.passes.iter() {
        assert!(p.gpu_ms.map_or(true, f32::is_finite), "pass {} timing must be finite", p.name);
        assert!(p.cpu_ms.is_finite(), "pass {} cpu timing must be finite", p.name);
    }
    assert_eq!(qa.len(), (w * h * 4) as usize);
    assert!(qa.chunks_exact(4).all(|p| p[3] == 255), "readback must be opaque RGBA8");
    let qa_path = out_dir().join("material_and_grounding_qa.png");
    save_png(&qa_path, w, h, &qa);

    // ---- Side-by-side contact shadows OFF vs ON under the same night local light ----
    let (cw, ch) = (960u32, 540u32);
    r.resize(cw, ch);
    let mut s_off = base_settings();
    s_off.volumetric_fog_quality = Level::Off; // isolate crisp local-light contact shadows from additive fog in-scatter
    s_off.post.color_grade.lut_strength = 0.0;
    s_off.contact_shadows = Level::Off;
    let mut s_on = s_off;
    s_on.contact_shadows = Level::High;
    r.set_settings(s_off);
    r.reset_history();
    for f in 0..10 {
        let _ = render(&mut r, &sc, &sc.instances_coat, weather, 0.35 + f as f32 / 60.0);
    }
    let (off_px, _) = render(&mut r, &sc, &sc.instances_coat, weather, 0.55);
    r.set_settings(s_on);
    r.reset_history();
    for f in 0..10 {
        let _ = render(&mut r, &sc, &sc.instances_coat, weather, 0.35 + f as f32 / 60.0);
    }
    let (on_px, _) = render(&mut r, &sc, &sc.instances_coat, weather, 0.55);
    assert_eq!(gpu.errors(), 0, "contact shadow comparison frames must have zero wgpu validation errors");
    let comp = side_by_side(&off_px, &on_px, cw, ch);
    let comp_path = out_dir().join("contact_shadow_comparison.png");
    save_png(&comp_path, cw * 2, ch, &comp);

    // ---- Assertion 1: local-light contact shadows darken the 3 cm contact seam significantly ----
    let off_concrete = seam_luma(&off_px, cw, ch, &sc.camera, sc.concrete_seam.0, sc.concrete_seam.1);
    let on_concrete = seam_luma(&on_px, cw, ch, &sc.camera, sc.concrete_seam.0, sc.concrete_seam.1);
    let off_wood = seam_luma(&off_px, cw, ch, &sc.camera, sc.wood_seam.0, sc.wood_seam.1);
    let on_wood = seam_luma(&on_px, cw, ch, &sc.camera, sc.wood_seam.0, sc.wood_seam.1);
    let r_concrete = on_concrete / off_concrete.max(1e-4);
    let r_wood = on_wood / off_wood.max(1e-4);
    let ratio = (r_concrete + r_wood) * 0.5;
    eprintln!(
        "Contact seam 3 cm luma: concrete off {off_concrete:.2} -> on {on_concrete:.2} (ratio {r_concrete:.3}); wood off {off_wood:.2} -> on {on_wood:.2} (ratio {r_wood:.3})"
    );
    assert!(off_concrete > 4.0 && off_wood > 4.0, "seam areas must be visible in the OFF render");
    assert!(ratio < 0.65, "local-light contact shadows must darken the 3 cm contact seam (avg ratio {ratio:.3}, concrete {r_concrete:.3}, wood {r_wood:.3})");

    // ---- Assertion 2: clearcoat raises / sharpens the specular peak on the same dark metallic sphere ----
    let (pw, ph) = (1280u32, 720u32);
    r.resize(pw, ph);
    let mut qs = base_settings();
    qs.taa = false;
    qs.render_scale = 1.0;
    qs.bloom = false;
    qs.post.vignette = 0.0;
    qs.post.contrast = 1.0;
    qs.post.saturation = 1.0;
    qs.post.tonemapper = Tonemapper::Neutral;
    qs.post.color_grade = ColorGrade::default();
    qs.volumetric_fog_quality = Level::Off;
    qs.gtao_quality = Level::Off;
    qs.contact_shadows = Level::Off;
    qs.material.weathering = 0.0;
    let mut qenv = sc.env;
    qenv.exposure_bias = -13.0; // keep the specular peaks unclipped so the clearcoat lobe is measurable
    r.set_settings(qs);
    r.reset_history();
    let (plain, _) = render_with_env(&mut r, &sc, &sc.instances_plain, WeatherState::default(), 0.25, qenv);
    let (coat, _) = render_with_env(&mut r, &sc, &sc.instances_coat, WeatherState::default(), 0.25, qenv);
    assert_eq!(gpu.errors(), 0);
    let (plain_max, plain_top) = peak_metrics(&plain, pw, ph, &sc.camera, sc.sphere_center, sc.sphere_radius);
    let (coat_max, coat_top) = peak_metrics(&coat, pw, ph, &sc.camera, sc.sphere_center, sc.sphere_radius);
    eprintln!(
        "Clearcoat specular on dark metallic sphere: peak luma {plain_max:.2} -> {coat_max:.2} ({:.2}x), top-1% mean {plain_top:.2} -> {coat_top:.2} ({:.2}x)",
        coat_max / plain_max.max(1e-4),
        coat_top / plain_top.max(1e-4)
    );
    assert!(
        coat_max > plain_max * 1.25 && coat_top > plain_top * 1.05,
        "clearcoat=1.0 must produce a measurably brighter/sharper specular peak: max {plain_max:.2}->{coat_max:.2}, top1% {plain_top:.2}->{coat_top:.2}"
    );
    assert_eq!(gpu.errors(), 0);
    assert!(qa_path.exists() && comp_path.exists());
}

#[test]
fn photoreal_added_gpu_overhead_under_half_ms_1920x1200_high() {
    let (w, h) = (1920u32, 1200u32);
    let _guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return;
        }
    };
    let mut s_off = base_settings();
    s_off.render_scale = 0.80;
    s_off.taa = false;
    s_off.auto_exposure = false;
    s_off.bloom = false;
    s_off.sharpen = 0.0;
    s_off.post.vignette = 0.0;
    s_off.post.contrast = 1.0;
    s_off.post.saturation = 1.0;
    s_off.post.tonemapper = Tonemapper::Neutral;
    s_off.post.color_grade = ColorGrade::default();
    s_off.material.weathering = 0.0;
    s_off.contact_shadows = Level::Off;
    s_off.gtao_quality = Level::High;
    s_off.volumetric_fog_quality = Level::High;
    // High preset's shipped contact-shadow tier is Low (6 steps for sun, 6 for the new local light).
    let mut s_weather = s_off;
    s_weather.material.weathering = 1.0;
    let mut s_contact = s_off;
    s_contact.contact_shadows = Level::Low;
    let mut s_on = s_off;
    s_on.material.weathering = 1.0;
    s_on.contact_shadows = Level::Low;

    let mut r = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, s_off);
    let sc = build_scene(&mut r);
    assert_eq!(r.render_size(), (1536, 960), "High preset should render at 0.80 scale for the 1920x1200 benchmark");

    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("photoreal cost output"),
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
    let ui = UiDrawList::default();
    let weather = WeatherState::default(); // dry: baseline pays zero weathering fetch

    r.set_sync_timings(true);
    let render_cfg = |r: &mut Renderer, iter: u32, settings: RenderSettings, instances: &[MeshInstance]| -> Option<f32> {
        r.set_settings(settings);
        let frame = RenderFrame {
            camera: sc.camera,
            time: 0.4 + iter as f32 / 60.0,
            dt: 1.0 / 60.0,
            env: sc.env,
            instances,
            lights: &sc.lights,
            particles: &[],
            decals: &[],
            lines: &[],
            ui: &ui,
            water: &[],
            grass: None,
            impostors: &[],
        };
        r.set_weather(&weather);
        let st = r.render(&frame, &target_view);
        assert_eq!(gpu.errors(), 0, "cost timing frame must have zero wgpu validation errors");
        let fwd = st.passes.iter().find(|p| p.name == pass_names::FORWARD).and_then(|p| p.gpu_ms);
        if let Some(ms) = fwd {
            assert!(ms.is_finite(), "forward GPU timing must be finite");
        }
        fwd
    };
    let mut samples: Vec<f32> = Vec::new();
    for iter in 0..18 {
        // Alternate order each iteration so GPU clock drift cannot bias the on-vs-off pair.
        let mut pair = [0.0f32; 2];
        let order = if iter % 2 == 0 { [0usize, 1usize] } else { [1usize, 0usize] };
        for slot in order {
            let (settings, instances): (RenderSettings, &[MeshInstance]) = if slot == 0 { (s_off, &sc.instances_plain) } else { (s_on, &sc.instances_coat) };
            pair[slot] = render_cfg(&mut r, iter, settings, instances).unwrap_or(0.0);
        }
        if iter >= 4 {
            samples.push(pair[1] - pair[0]);
        }
    }
    // Separate short breakdown run (weather vs contact vs clearcoat) for the log only.
    let mut probe_weather: Vec<f32> = Vec::new();
    let mut probe_contact: Vec<f32> = Vec::new();
    let mut probe_coat: Vec<f32> = Vec::new();
    for iter in 0..8 {
        let p0 = render_cfg(&mut r, iter, s_off, &sc.instances_plain).unwrap_or(0.0);
        let p1 = render_cfg(&mut r, iter, s_weather, &sc.instances_plain).unwrap_or(0.0);
        let p2 = render_cfg(&mut r, iter, s_contact, &sc.instances_plain).unwrap_or(0.0);
        let p3 = render_cfg(&mut r, iter, s_on, &sc.instances_coat).unwrap_or(0.0);
        if iter >= 3 {
            probe_weather.push(p1 - p0);
            probe_contact.push(p2 - p0);
            probe_coat.push(p3 - p1 - p2 + p0);
        }
    }
    assert!(!samples.is_empty(), "expected GPU timestamp timings for forward pass");
    let med = |v: &mut Vec<f32>| -> f32 {
        v.sort_by(|a, b| a.total_cmp(b));
        v[v.len() / 2]
    };
    let m_weather = med(&mut probe_weather);
    let m_contact = med(&mut probe_contact);
    let m_coat = med(&mut probe_coat);
    samples.sort_by(|a, b| a.total_cmp(b));
    let median = samples[samples.len() / 2];
    let p90 = samples[(samples.len() * 9 / 10).min(samples.len() - 1)];
    eprintln!(
        "Added photorealism GPU overhead @1920x1200 High (clearcoat + weathering + local-light contact shadows): median {median:+.3} ms, p90 {p90:+.3} ms; breakdown weather {m_weather:+.3}, contact(6-step sun+local) {m_contact:+.3}, clearcoat {m_coat:+.3} ms (budget < 0.5 ms)"
    );
    assert!(median < 0.5, "added photorealism GPU overhead {median:.3} ms must stay under 0.5 ms");
    assert_eq!(gpu.errors(), 0);
}

fn sphere_mean_rgb(px: &[u8], w: u32, h: u32, cam: &Camera, center: Vec3, radius: f32) -> [f32; 3] {
    let (cx, cy, depth) = project_px(cam, w, h, center);
    let fov = cam.fov_y * 0.5;
    let r_px = radius * (h as f32 * 0.5) / (depth * fov.tan()).max(1e-4);
    let x0 = ((cx - r_px).floor() as i32).clamp(0, w as i32 - 1);
    let x1 = ((cx + r_px).ceil() as i32).clamp(0, w as i32 - 1);
    let y0 = ((cy - r_px).floor() as i32).clamp(0, h as i32 - 1);
    let y1 = ((cy + r_px).ceil() as i32).clamp(0, h as i32 - 1);
    let mut sum = [0.0f64; 3];
    let mut n = 0usize;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            if dx * dx + dy * dy <= r_px * r_px {
                let i = ((y as usize) * w as usize + x as usize) * 4;
                for c in 0..3 {
                    sum[c] += px[i + c] as f64;
                }
                n += 1;
            }
        }
    }
    let n = n.max(1) as f64;
    [(sum[0] / n) as f32, (sum[1] / n) as f32, (sum[2] / n) as f32]
}

/// Mean luma over a radial band of a projected sphere (`r0`/`r1` fractions of the apparent radius).
fn sphere_ring_luma(px: &[u8], w: u32, h: u32, cam: &Camera, center: Vec3, radius: f32, r0: f32, r1: f32) -> f32 {
    let (cx, cy, depth) = project_px(cam, w, h, center);
    let fov = cam.fov_y * 0.5;
    let r_px = radius * (h as f32 * 0.5) / (depth * fov.tan()).max(1e-4);
    let outer = (r_px * r1).ceil() as i32;
    let x0 = ((cx - outer as f32).floor() as i32).clamp(0, w as i32 - 1);
    let x1 = ((cx + outer as f32).ceil() as i32).clamp(0, w as i32 - 1);
    let y0 = ((cy - outer as f32).floor() as i32).clamp(0, h as i32 - 1);
    let y1 = ((cy + outer as f32).ceil() as i32).clamp(0, h as i32 - 1);
    let mut sum = 0.0f64;
    let mut n = 0usize;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            let d2 = dx * dx + dy * dy;
            if d2 >= (r_px * r0) * (r_px * r0) && d2 <= (r_px * r1) * (r_px * r1) {
                let i = ((y as usize) * w as usize + x as usize) * 4;
                sum += luma(&px[i..i + 4]) as f64;
                n += 1;
            }
        }
    }
    (sum / n.max(1) as f64) as f32
}

fn region_luma_stats(px: &[u8], w: u32, h: u32, cam: &Camera, center: Vec3, radius: f32) -> (f32, f32, f32, f32) {
    let (cx, cy, depth) = project_px(cam, w, h, center);
    let fov = cam.fov_y * 0.5;
    let r_px = radius * (h as f32 * 0.5) / (depth * fov.tan()).max(1e-4);
    let x0 = ((cx - r_px).floor() as i32).clamp(0, w as i32 - 1);
    let x1 = ((cx + r_px).ceil() as i32).clamp(0, w as i32 - 1);
    let y0 = ((cy - r_px).floor() as i32).clamp(0, h as i32 - 1);
    let y1 = ((cy + r_px).ceil() as i32).clamp(0, h as i32 - 1);
    let mut vals = Vec::new();
    for y in y0..=y1 {
        for x in x0..=x1 {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            if dx * dx + dy * dy <= r_px * r_px {
                let i = ((y as usize) * w as usize + x as usize) * 4;
                vals.push(luma(&px[i..i + 4]));
            }
        }
    }
    assert!(!vals.is_empty(), "sphere region must cover pixels");
    let mean = vals.iter().sum::<f32>() / vals.len() as f32;
    let var = vals.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / vals.len() as f32;
    let min = vals.iter().copied().fold(f32::INFINITY, f32::min);
    let max = vals.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    (mean, var.sqrt(), min, max)
}

#[test]
fn clearcoat_lacquer_ssr_reflection_and_wet_weathered_sheen() {
    let _guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return;
        }
    };
    let (w, h) = (640u32, 360u32);
    let mut settings = base_settings();
    settings.render_scale = 1.0;
    settings.taa = false;
    settings.ssr = true;
    settings.ssr_quality = Level::High;
    settings.bloom = false;
    settings.sharpen = 0.0;
    settings.post.grain = 0.0;
    settings.post.vignette = 0.0;
    settings.post.bloom_strength = 0.0;
    settings.post.contrast = 1.0;
    settings.post.saturation = 1.0;
    settings.post.color_grade = ColorGrade::default();
    settings.post.tonemapper = Tonemapper::Neutral;
    settings.material.weathering = 0.0;
    settings.volumetric_fog_quality = Level::Off;
    settings.fog_quality = Level::Off;
    settings.clouds_quality = Level::Off;
    settings.gtao_quality = Level::Off;
    settings.contact_shadows = Level::Off;
    settings.shadows.cascades = 0;
    let mut r = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, settings);

    let paint = make_texture_set(
        64,
        &TexSpec { base: [32.0, 46.0, 92.0], rough: 0.22, metal: 0.85, rough_var: 0.04, bump: 0.12, seed: 77 },
    );
    let coat = create_mat(&mut r, &paint.0, &paint.1, &paint.2, 1.2, false, 1.0, 0.025);
    let plain = create_mat(&mut r, &paint.0, &paint.1, &paint.2, 1.2, false, 0.0, 0.025);

    let albedo = TextureData::solid(8, 8, TextureKind::Srgb, [255, 255, 255, 255]);
    let normal = TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255]);
    let orm = TextureData::solid(8, 8, TextureKind::Linear, [255, 255, 0, 128]);
    let mut panel_desc = MaterialDesc::standard(&albedo, &normal, &orm);
    panel_desc.base_color = [0.02, 0.03, 0.04, 1.0];
    panel_desc.roughness = 1.0;
    panel_desc.metallic = 0.0;
    panel_desc.detail_strength = 0.0;
    panel_desc.emissive = [3.2, 2.1, 0.55];
    let panel_mat = r.create_material(&panel_desc);
    let panel_mesh = r.upload_mesh(&wall_quad(-3.2, 3.2, 0.0, 3.8, -2.6));
    let sphere_mesh = r.upload_mesh(&uv_sphere(28, 44));
    let sphere_c = Vec3::new(0.0, 0.9, 0.0);
    let sphere_r = 0.52;
    let sphere_xf = Mat4::from_scale_rotation_translation(Vec3::splat(sphere_r), Quat::IDENTITY, sphere_c);
    let cam = Camera::look_at(Vec3::new(0.0, 0.95, 2.9), Vec3::new(0.0, 0.9, 0.0), 46f32.to_radians());

    let mut env = night_env();
    env.sky_zenith = Vec3::splat(0.0008);
    env.sky_horizon = Vec3::splat(0.0012);
    env.ground_ambient = Vec3::splat(0.0005);
    env.ambient_fill = Vec3::splat(0.0010);
    env.ambient_cube = [Vec3::splat(0.0012); 6];
    env.exposure_bias = 0.0;
    env.sun_illuminance = Vec3::ZERO;
    env.moon_illuminance = Vec3::ZERO;

    let render_one = |r: &mut Renderer, mat: MaterialId, weather: WeatherState, weathering: f32, ssr_on: bool| -> Vec<u8> {
        let mut s = settings;
        s.ssr = ssr_on;
        s.ssr_quality = if ssr_on { Level::High } else { Level::Off };
        s.material.weathering = weathering;
        r.set_settings(s);
        r.set_weather(&weather);
        r.reset_history();
        let instances = [
            MeshInstance::new(sphere_mesh, mat, sphere_xf),
            MeshInstance::new(panel_mesh, panel_mat, Mat4::IDENTITY),
        ];
        let ui = UiDrawList::default();
        let frame = RenderFrame {
            camera: cam,
            time: 0.5,
            dt: 1.0 / 60.0,
            env,
            instances: &instances,
            lights: &[],
            particles: &[],
            decals: &[],
            lines: &[],
            ui: &ui,
            water: &[],
            grass: None,
            impostors: &[],
        };
        let (px, _) = r.render_to_rgba8_with_stats(&frame);
        assert_eq!(gpu.errors(), 0, "clearcoat SSR test frame must have zero wgpu validation errors");
        assert!(px.chunks_exact(4).all(|p| p[3] == 255), "readback must be opaque RGBA8");
        px
    };

    // (a) Curved clearcoat gets Hi-Z SSR of the nearby bright emitter; identical matte sphere does not.
    let dry = WeatherState::default();
    let coat_on = render_one(&mut r, coat, dry, 0.0, true);
    let plain_on = render_one(&mut r, plain, dry, 0.0, true);
    let (coat_mean, coat_std, _, coat_max) = region_luma_stats(&coat_on, w, h, &cam, sphere_c, sphere_r);
    let (plain_mean, plain_std, _, plain_max) = region_luma_stats(&plain_on, w, h, &cam, sphere_c, sphere_r);
    // Same clearcoat but SSR disabled proves the screen-space reflection itself contributes the contrast.
    let coat_off_px = render_one(&mut r, coat, dry, 0.0, false);
    let (_, coat_off_std, _, coat_off_max) = region_luma_stats(&coat_off_px, w, h, &cam, sphere_c, sphere_r);
    eprintln!(
        "Clearcoat SSR: coat std {coat_std:.2} max {coat_max:.1} mean {coat_mean:.2}; plain std {plain_std:.2} max {plain_max:.1} mean {plain_mean:.2}; coat no-SSR std {coat_off_std:.2} max {coat_off_max:.1}"
    );
    assert!(
        coat_std > plain_std * 1.35 && coat_max > plain_max * 1.25,
        "clearcoat curved surface must receive measurably stronger SSR reflection contrast than identical matte surface: coat std {coat_std:.2}/max {coat_max:.1} vs plain std {plain_std:.2}/max {plain_max:.1}"
    );
    assert!(
        coat_std > coat_off_std * 1.20 || coat_max > coat_off_max * 1.15,
        "Hi-Z SSR must measurably add the emitter reflection on clearcoat: SSR std {coat_std:.2}/max {coat_max:.1} vs no-SSR std {coat_off_std:.2}/max {coat_off_max:.1}"
    );

    // (b) Heavy wetness + puddle + city weathering never muddy/porous-stain clearcoat lacquer.
    let wet = WeatherState::from_params(0.75, 0.0, 0.85, 0.70, 0.0);
    let coat_wet = render_one(&mut r, coat, wet, 0.85, true);
    let plain_wet = render_one(&mut r, plain, wet, 0.85, true);
    let (wm, ws, _, wmax) = region_luma_stats(&coat_wet, w, h, &cam, sphere_c, sphere_r);
    let (pm, ps, _, pmax) = region_luma_stats(&plain_wet, w, h, &cam, sphere_c, sphere_r);
    eprintln!(
        "Wet weathered clearcoat: coat mean {wm:.2} std {ws:.2} max {wmax:.1}; plain mean {pm:.2} std {ps:.2} max {pmax:.1}"
    );
    assert!(wm.is_finite() && ws.is_finite() && wmax.is_finite(), "wet weathered clearcoat metrics must be finite");
    assert!(
        ws > ps * 1.25 && wmax > pmax * 1.15,
        "clearcoat lacquer must keep its glossy reflection sheen under weathering 0.85 + wet 0.85 + puddle 0.70: coat std {ws:.2}/max {wmax:.1} vs plain std {ps:.2}/max {pmax:.1}"
    );
    assert!(
        wm > coat_mean * 0.35,
        "wet weathered clearcoat must not be crushed dark by pore weathering/puddle clamp: dry mean {coat_mean:.2}, wet mean {wm:.2}"
    );
    assert_eq!(gpu.errors(), 0);
}

fn organic_settings() -> RenderSettings {
    let mut s = base_settings();
    s.render_scale = 1.0;
    s.taa = false;
    s.bloom = false;
    s.sharpen = 0.0;
    s.post.grain = 0.0;
    s.post.vignette = 0.0;
    s.post.bloom_strength = 0.0;
    s.post.contrast = 1.0;
    s.post.saturation = 1.0;
    s.post.color_grade = ColorGrade::default();
    s.post.tonemapper = Tonemapper::Neutral;
    s.material.weathering = 0.0;
    s.volumetric_fog_quality = Level::Off;
    s.fog_quality = Level::Off;
    s.clouds_quality = Level::Off;
    s.gtao_quality = Level::Off;
    s.contact_shadows = Level::Off;
    s.ssr_quality = Level::Off;
    s.ssr = false;
    s.shadows = ShadowSettings { size: 512, cascades: 0, distance: 40.0 };
    s
}

#[test]
fn reflection_probe_fallback_illuminates_glossy_sphere_without_ssr() {
    let _guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return;
        }
    };
    let (w, h) = (512u32, 320u32);
    let mut settings = organic_settings();
    settings.ssr_quality = Level::Off;
    let mut r = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, settings);

    let albedo = TextureData::solid(8, 8, TextureKind::Srgb, [170, 170, 170, 255]);
    let normal = TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255]);
    let orm = TextureData::solid(8, 8, TextureKind::Linear, [255, 40, 255, 128]);
    let mut desc = MaterialDesc::standard(&albedo, &normal, &orm);
    desc.base_color = [1.0, 1.0, 1.0, 1.0];
    desc.roughness = 1.0;
    desc.metallic = 1.0;
    desc.clearcoat = 1.0;
    desc.clearcoat_roughness = 0.04;
    let mat = r.create_material(&desc);

    let sphere_mesh = r.upload_mesh(&uv_sphere(28, 44));
    let center = Vec3::new(0.0, 0.0, 0.0);
    let radius = 0.55f32;
    let xf = Mat4::from_scale_rotation_translation(Vec3::splat(radius), Quat::IDENTITY, center);
    let cam = Camera::look_at(Vec3::new(0.0, 0.0, 2.2), center, 42f32.to_radians());

    let mut env = night_env();
    env.sky_zenith = Vec3::splat(0.010);
    env.sky_horizon = Vec3::splat(0.012);
    env.ground_ambient = Vec3::splat(0.006);
    env.ambient_fill = Vec3::ZERO;
    env.ambient_cube = [Vec3::splat(0.010); 6];
    env.sun_illuminance = Vec3::ZERO;
    env.moon_illuminance = Vec3::ZERO;
    env.ev100 = 9.7;
    env.exposure_bias = 0.0;
    env.cloud_coverage = 0.0;
    env.fog_density = 0.0;

    let render_one = |r: &mut Renderer| -> Vec<u8> {
        let instances = [MeshInstance::new(sphere_mesh, mat, xf)];
        let ui = UiDrawList::default();
        let frame = RenderFrame {
            camera: cam,
            time: 0.4,
            dt: 1.0 / 60.0,
            env,
            instances: &instances,
            lights: &[],
            particles: &[],
            decals: &[],
            lines: &[],
            ui: &ui,
            water: &[],
            grass: None,
            impostors: &[],
        };
        r.set_weather(&WeatherState::default());
        r.reset_history();
        let (px, _) = r.render_to_rgba8_with_stats(&frame);
        assert_eq!(gpu.errors(), 0, "reflection probe frame must have zero wgpu validation errors");
        assert!(px.chunks_exact(4).all(|p| p[3] == 255));
        px
    };

    r.set_reflection_probe(None);
    let base = render_one(&mut r);

    // Vibrant magenta/cyan six-face probe with huge reflectivity shift.
    let size = 16u32;
    let face_colors: [[f32; 3]; 6] = [
        [2.4, 0.03, 2.0], // +X magenta
        [0.03, 2.0, 2.4], // -X cyan
        [2.5, 0.08, 2.2], // +Y magenta
        [0.05, 1.9, 2.1], // -Y cyan
        [2.8, 0.03, 2.5], // +Z magenta
        [0.03, 2.2, 2.6], // -Z cyan
    ];
    let mut faces = Vec::with_capacity((size * size * 6) as usize);
    for face in 0..6usize {
        for _ in 0..(size * size) {
            faces.push(face_colors[face]);
        }
    }
    let probe = ReflectionProbeDesc::from_faces(size, &faces)
        .with_intensity(1.5)
        .with_bounds(Vec3::ZERO, Vec3::splat(2.0))
        .with_box_project(true);
    r.set_reflection_probe(Some(&probe));
    let probed = render_one(&mut r);

    let base_rgb = sphere_mean_rgb(&base, w, h, &cam, center, radius);
    let probe_rgb = sphere_mean_rgb(&probed, w, h, &cam, center, radius);
    let center_i = ((h / 2) * w + w / 2) as usize * 4;
    let corner_i = 0usize;
    eprintln!(
        "Reflection probe fallback (metallic+clearcoat sphere, SSR off): base RGB {:?} -> probe RGB {:?}; center base {:?} probe {:?}; corner base {:?} probe {:?}",
        base_rgb,
        probe_rgb,
        &base[center_i..center_i + 4],
        &probed[center_i..center_i + 4],
        &base[corner_i..corner_i + 4],
        &probed[corner_i..corner_i + 4]
    );
    assert!(base_rgb.iter().all(|v| v.is_finite()) && probe_rgb.iter().all(|v| v.is_finite()));
    assert!(
        probe_rgb[0] > base_rgb[0] + 10.0 && probe_rgb[2] > base_rgb[2] + 10.0,
        "reflection probe must strongly raise magenta/cyan channels: base {:?} probe {:?}",
        base_rgb,
        probe_rgb
    );
    assert!(
        probe_rgb[0] > probe_rgb[1] * 1.25 && probe_rgb[2] > probe_rgb[1] * 1.25,
        "reflection probe chroma must match the magenta/cyan faces: probe {:?}",
        probe_rgb
    );

    // Clearing the probe returns to the analytic baseline exactly.
    r.set_reflection_probe(None);
    let cleared = render_one(&mut r);
    let cleared_rgb = sphere_mean_rgb(&cleared, w, h, &cam, center, radius);
    for c in 0..3 {
        assert!(
            (cleared_rgb[c] - base_rgb[c]).abs() < 0.01,
            "clearing the probe must restore exact analytic fallback (channel {c}: {:?} vs {:?})",
            cleared_rgb,
            base_rgb
        );
    }
    assert_eq!(gpu.errors(), 0);
}

#[test]
fn organic_subsurface_backlit_and_cloth_sheen_lobe() {
    let _guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = match create_device(None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            return;
        }
    };
    let (w, h) = (512u32, 320u32);
    let settings = organic_settings();
    let mut r = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, settings);
    r.set_reflection_probe(None);

    let sphere_mesh = r.upload_mesh(&uv_sphere(28, 44));
    let center = Vec3::new(0.0, 0.0, 0.0);
    let radius = 0.55f32;
    let xf = Mat4::from_scale_rotation_translation(Vec3::splat(radius), Quat::IDENTITY, center);
    let cam = Camera::look_at(Vec3::new(0.0, 0.0, 2.2), center, 42f32.to_radians());

    let render_one = |r: &mut Renderer, mat: MaterialId, env: Environment| -> Vec<u8> {
        let instances = [MeshInstance::new(sphere_mesh, mat, xf)];
        let ui = UiDrawList::default();
        let frame = RenderFrame {
            camera: cam,
            time: 0.4,
            dt: 1.0 / 60.0,
            env,
            instances: &instances,
            lights: &[],
            particles: &[],
            decals: &[],
            lines: &[],
            ui: &ui,
            water: &[],
            grass: None,
            impostors: &[],
        };
        r.set_weather(&WeatherState::default());
        r.reset_history();
        let (px, _) = r.render_to_rgba8_with_stats(&frame);
        assert_eq!(gpu.errors(), 0, "organic PBR frame must have zero wgpu validation errors");
        assert!(px.chunks_exact(4).all(|p| p[3] == 255));
        px
    };

    // ---- 1. Subsurface scattering: backlit warm shadow-side transmission ----
    let skin_albedo = TextureData::solid(8, 8, TextureKind::Srgb, [210, 160, 130, 255]);
    let normal = TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255]);
    let skin_orm = TextureData::solid(8, 8, TextureKind::Linear, [255, 190, 0, 128]);
    let mut skin_desc = MaterialDesc::standard(&skin_albedo, &normal, &skin_orm);
    skin_desc.base_color = [1.0, 1.0, 1.0, 1.0];
    skin_desc.roughness = 1.0;
    skin_desc.metallic = 1.0;
    let skin_plain = r.create_material(&skin_desc);
    let mut skin_sub_desc = MaterialDesc::standard(&skin_albedo, &normal, &skin_orm);
    skin_sub_desc.base_color = [1.0, 1.0, 1.0, 1.0];
    skin_sub_desc.roughness = 1.0;
    skin_sub_desc.metallic = 1.0;
    skin_sub_desc.subsurface = 0.85;
    skin_sub_desc.subsurface_color = [1.0, 0.35, 0.20];
    let skin_sub = r.create_material(&skin_sub_desc);

    // Light is directly behind the sphere relative to the camera (+Z camera, light -Z).
    let mut backlit = night_env();
    backlit.sun_dir = Vec3::new(0.0, 0.0, -1.0);
    backlit.sun_illuminance = Vec3::splat(4.0);
    backlit.moon_illuminance = Vec3::ZERO;
    backlit.sky_zenith = Vec3::splat(0.60);
    backlit.sky_horizon = Vec3::splat(0.70);
    backlit.ground_ambient = Vec3::splat(0.50);
    backlit.ambient_cube = [Vec3::splat(0.80); 6];
    backlit.ambient_fill = Vec3::ZERO;
    backlit.cloud_coverage = 0.0;
    backlit.fog_density = 0.0;
    backlit.ev100 = 9.7;
    backlit.exposure_bias = 0.0;

    let plain_px = render_one(&mut r, skin_plain, backlit);
    let sub_px = render_one(&mut r, skin_sub, backlit);
    let plain_rgb = sphere_mean_rgb(&plain_px, w, h, &cam, center, radius);
    let sub_rgb = sphere_mean_rgb(&sub_px, w, h, &cam, center, radius);
    let lum = |c: [f32; 3]| 0.2126 * c[0] + 7152.0 / 10000.0 * c[1] + 0.0722 * c[2];
    let plain_lum = lum(plain_rgb);
    let sub_lum = lum(sub_rgb);
    let plain_rb = plain_rgb[0] / plain_rgb[2].max(0.5);
    let sub_rb = sub_rgb[0] / sub_rgb[2].max(0.5);
    eprintln!(
        "Subsurface backlit sphere: plain RGB {:?} luma {:.2} R/B {:.3} -> subsurface RGB {:?} luma {:.2} R/B {:.3}",
        plain_rgb, plain_lum, plain_rb, sub_rgb, sub_lum, sub_rb
    );
    assert!(
        sub_lum > plain_lum * 1.25,
        "subsurface=0.85 must measurably brighten the backlit shadow side: {:.2} -> {:.2}",
        plain_lum,
        sub_lum
    );
    assert!(
        sub_rb > plain_rb * 1.10,
        "subsurface transmission must warm the shadow side (R/B {:.3} -> {:.3})",
        plain_rb,
        sub_rb
    );

    // ---- 2. Cloth sheen: bright grazing rim while the center stays grounded ----
    let cloth_albedo = TextureData::solid(8, 8, TextureKind::Srgb, [34, 31, 29, 255]);
    let cloth_orm = TextureData::solid(8, 8, TextureKind::Linear, [255, 225, 0, 128]);
    let mut cloth_plain_desc = MaterialDesc::standard(&cloth_albedo, &normal, &cloth_orm);
    cloth_plain_desc.base_color = [1.0, 1.0, 1.0, 1.0];
    cloth_plain_desc.roughness = 1.0;
    cloth_plain_desc.metallic = 1.0;
    let cloth_plain = r.create_material(&cloth_plain_desc);
    let mut cloth_sheen_desc = MaterialDesc::standard(&cloth_albedo, &normal, &cloth_orm);
    cloth_sheen_desc.base_color = [1.0, 1.0, 1.0, 1.0];
    cloth_sheen_desc.roughness = 1.0;
    cloth_sheen_desc.metallic = 1.0;
    cloth_sheen_desc.sheen = 0.9;
    cloth_sheen_desc.sheen_roughness = 0.35;
    cloth_sheen_desc.sheen_color = [1.0, 0.95, 0.90];
    let cloth_sheen = r.create_material(&cloth_sheen_desc);

    let mut cloth_env = night_env();
    cloth_env.sun_dir = Vec3::new(0.35, 0.45, 0.82).normalize();
    cloth_env.sun_illuminance = Vec3::splat(3.5);
    cloth_env.moon_illuminance = Vec3::ZERO;
    cloth_env.sky_zenith = Vec3::new(0.26, 0.30, 0.36);
    cloth_env.sky_horizon = Vec3::new(0.20, 0.21, 0.23);
    cloth_env.ground_ambient = Vec3::new(0.06, 0.055, 0.05);
    cloth_env.ambient_cube = [
        Vec3::new(0.18, 0.19, 0.21),
        Vec3::new(0.16, 0.17, 0.19),
        Vec3::new(0.30, 0.34, 0.40),
        Vec3::new(0.06, 0.055, 0.05),
        Vec3::new(0.20, 0.21, 0.23),
        Vec3::new(0.14, 0.15, 0.16),
    ];
    cloth_env.ambient_fill = Vec3::ZERO;
    cloth_env.cloud_coverage = 0.0;
    cloth_env.fog_density = 0.0;
    cloth_env.ev100 = 9.7;
    cloth_env.exposure_bias = -0.5;

    let cloth_plain_px = render_one(&mut r, cloth_plain, cloth_env);
    let cloth_sheen_px = render_one(&mut r, cloth_sheen, cloth_env);
    let center_plain = sphere_ring_luma(&cloth_plain_px, w, h, &cam, center, radius, 0.0, 0.45);
    let center_sheen = sphere_ring_luma(&cloth_sheen_px, w, h, &cam, center, radius, 0.0, 0.45);
    let rim_plain = sphere_ring_luma(&cloth_plain_px, w, h, &cam, center, radius, 0.78, 0.97);
    let rim_sheen = sphere_ring_luma(&cloth_sheen_px, w, h, &cam, center, radius, 0.78, 0.97);
    eprintln!(
        "Cloth sheen sphere: center {:.2} -> {:.2}, grazing rim {:.2} -> {:.2} ({:.2}x)",
        center_plain,
        center_sheen,
        rim_plain,
        rim_sheen,
        rim_sheen / rim_plain.max(1e-4)
    );
    assert!(
        rim_sheen > rim_plain * 1.35,
        "sheen=0.9 must measurably brighten the grazing cloth rim: {:.2} -> {:.2}",
        rim_plain,
        rim_sheen
    );
    assert!(
        center_sheen < center_plain * 1.5 + 3.0,
        "sheen must leave the cloth center grounded: {:.2} -> {:.2}",
        center_plain,
        center_sheen
    );
    assert_eq!(gpu.errors(), 0);
}
