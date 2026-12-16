//! Measure the luminance of the sky the renderer actually draws, in kilonits, by rendering it next to unlit
//! grey patches of known luminance and comparing output pixels. Independent of exposure and tone mapping.
//! Run under the GPU lock: `flock target/gpu.lock cargo run --release -p nocturne_render --example sky_measure`.
use glam::{Mat4, Vec3};
use nocturne_core::{MeshData, TextureData, TextureKind};
use nocturne_render::lighting::{dome_radiance, dome_scale, luminance, SkyLight};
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

const LADDER: [f32; 9] = [0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0, 128.0];

fn main() {
    let gpu = create_device(None).expect("GPU");
    let (w, h) = (900u32, 300u32);
    let mut s = RenderSettings::preset(QualityPreset::High);
    s.taa = false;
    s.bloom = false;
    s.auto_exposure = false;
    s.dynamic_resolution = false;
    s.post.vignette = 0.0;
    s.post.grain = 0.0;
    s.post.tonemapper = Tonemapper::Neutral;
    let mut r = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, s);
    let t = TextureData::solid(8, 8, TextureKind::Srgb, [255, 255, 255, 255]);
    let n = TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255]);
    let mat = r.create_material(&MaterialDesc { emissive: [1.0; 3], ..MaterialDesc::standard(&t, &n, &n) });
    let mesh = r.upload_mesh(&quad());
    let ui = UiDrawList::default();
    println!("hour look     | sky as drawn (knit) | dome used for reflections (knit) | drawn / dome");
    for hour in [8.0f32, 13.0, 17.3] {
        let l = SkyLight::at_time(hour);
        let away = Vec3::new(-l.sun_dir.x, 0.0, -l.sun_dir.z).normalize_or_zero();
        let side = Vec3::new(away.z, 0.0, -away.x);
        for (name, dir) in [("zenith ", (Vec3::Y + away * 0.15).normalize()), ("horizon", (away + Vec3::Y * 0.09).normalize()), ("side 30", (side + Vec3::Y * 0.58).normalize())] {
            let mut env = Environment::at_time(hour);
            env.cloud_coverage = 0.0;
            let eye = Vec3::new(0.0, 50.0, 0.0);
            let cam = Camera::look_at(eye, eye + dir, 40f32.to_radians());
            // A row of unlit patches along the bottom of the picture, 6 m away, each of known luminance.
            let (right, up) = (cam.rot * Vec3::X, cam.rot * Vec3::Y);
            let inst: Vec<MeshInstance> = LADDER.iter().enumerate().map(|(i, &lum)| {
                let p = eye + dir * 6.0 + right * ((i as f32 - 4.0) * 0.7) - up * 1.6;
                let mut m = MeshInstance::new(mesh, mat, Mat4::from_scale_rotation_translation(Vec3::splat(0.6), cam.rot, p));
                m.flags = InstanceFlags::UNLIT;
                m.emissive = lum;
                m
            }).collect();
            let frame = RenderFrame { camera: cam, time: 0.0, dt: 1.0 / 60.0, env, instances: &inst, lights: &[], particles: &[], decals: &[], lines: &[], ui: &ui, water: &[], grass: None, impostors: &[] };
            let mut px = Vec::new();
            for _ in 0..4 {
                px = r.render_to_rgba8(&frame);
            }
            let luma = |x: u32, y: u32| { let p = &px[((y * w + x) * 4) as usize..]; 0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32 };
            // Where each patch lands on screen.
            let th = (cam.fov_y * 0.5).tan();
            let ladder: Vec<(f32, f32)> = LADDER.iter().enumerate().map(|(i, &lum)| {
                // The patch sits at camera-space ((i - 4) * 0.7, -1.6, -6).
                let (nx, ny) = ((i as f32 - 4.0) * 0.7 / (6.0 * th * w as f32 / h as f32), -1.6 / (6.0 * th));
                let (x, y) = ((nx * 0.5 + 0.5) * w as f32, (0.5 - ny * 0.5) * h as f32);
                (luma(x.clamp(0.0, w as f32 - 1.0) as u32, y.clamp(0.0, h as f32 - 1.0) as u32), lum)
            }).collect();
            let sky = luma(w / 2, h / 4);
            // Interpolate in log luminance between the two patches that bracket the sky's output value.
            let mut est = f32::NAN;
            for k in 0..ladder.len() - 1 {
                let ((a, la), (b, lb)) = (ladder[k], ladder[k + 1]);
                if sky >= a && sky <= b && b > a {
                    est = (la.ln() + (lb.ln() - la.ln()) * (sky - a) / (b - a)).exp();
                }
            }
            let sample_dir = (cam.rot * Vec3::new(0.0, (20f32.to_radians() * 0.5).tan(), -1.0)).normalize();
            let dome = luminance(dome_radiance(&l, sample_dir, dome_scale(&l)));
            println!("{hour:4.1} {name} | {est:8.2} | {dome:8.2} | {:5.2}   (sky pixel {sky:.0}, ladder {:?})", est / dome, ladder.iter().map(|x| x.0 as i32).collect::<Vec<_>>());
        }
    }
    // Integrate the drawn sky over the dome: light it delivers to flat ground (klx), and its mean colour.
    println!("hour sun_el | drawn sky: light on the ground klx, zenith-ish knit, horizon knit | lighting.rs sky light klx | ratio");
    for hour in [6.5f32, 7.0, 8.0, 10.0, 13.0, 16.0, 17.3, 18.0] {
        let l = SkyLight::at_time(hour);
        let sun_az = l.sun_dir.z.atan2(l.sun_dir.x);
        let (mut e, mut zen, mut hor) = (0.0f32, 0.0f32, 0.0f32);
        let els = [5.0f32, 15.0, 30.0, 50.0, 75.0];
        // Solid-angle bands between these boundaries (degrees of elevation).
        let bounds = [0.0f32, 10.0, 22.0, 40.0, 62.0, 90.0];
        for (k, el) in els.iter().enumerate() {
            let mut ring = 0.0;
            for a in 0..8 {
                let az = sun_az + a as f32 * std::f32::consts::TAU / 8.0 + 0.2;
                let (se, ce) = el.to_radians().sin_cos();
                let dir = Vec3::new(ce * az.cos(), se, ce * az.sin());
                let mut env = Environment::at_time(hour);
                env.cloud_coverage = 0.0;
                let eye = Vec3::new(0.0, 50.0, 0.0);
                let cam = Camera::look_at(eye, eye + dir, 12f32.to_radians());
                let (right, up) = (cam.rot * Vec3::X, cam.rot * Vec3::Y);
                let inst: Vec<MeshInstance> = LADDER.iter().enumerate().map(|(i, &lum)| {
                    let p = eye + dir * 30.0 + right * ((i as f32 - 4.0) * 1.0) - up * 0.8;
                    let mut m = MeshInstance::new(mesh, mat, Mat4::from_scale_rotation_translation(Vec3::splat(0.9), cam.rot, p));
                    m.flags = InstanceFlags::UNLIT;
                    m.emissive = lum;
                    m
                }).collect();
                let frame = RenderFrame { camera: cam, time: 0.0, dt: 1.0 / 60.0, env, instances: &inst, lights: &[], particles: &[], decals: &[], lines: &[], ui: &ui, water: &[], grass: None, impostors: &[] };
                let mut px = Vec::new();
                for _ in 0..3 {
                    px = r.render_to_rgba8(&frame);
                }
                let luma = |x: u32, y: u32| { let p = &px[((y * w + x) * 4) as usize..]; 0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32 };
                let th = (cam.fov_y * 0.5).tan();
                let ladder: Vec<(f32, f32)> = LADDER.iter().enumerate().map(|(i, &lum)| {
                    let (nx, ny) = ((i as f32 - 4.0) * 1.0 / (30.0 * th * w as f32 / h as f32), -0.8 / (30.0 * th));
                    (luma(((nx * 0.5 + 0.5) * w as f32) as u32, ((0.5 - ny * 0.5) * h as f32) as u32), lum)
                }).collect();
                let sky = luma(w / 2, h / 2);
                let mut est = if sky <= ladder[0].0 { LADDER[0] * 0.5 } else { *LADDER.last().unwrap() };
                for j in 0..ladder.len() - 1 {
                    let ((a0, la), (b0, lb)) = (ladder[j], ladder[j + 1]);
                    if sky >= a0 && sky <= b0 && b0 > a0 {
                        est = (la.ln() + (lb.ln() - la.ln()) * (sky - a0) / (b0 - a0)).exp();
                    }
                }
                ring += est / 8.0;
            }
            // Irradiance from a band of constant radiance L between elevations e0..e1: pi * L * (sin^2 e1 - sin^2 e0).
            let (s0, s1) = (bounds[k].to_radians().sin(), bounds[k + 1].to_radians().sin());
            e += std::f32::consts::PI * ring * (s1 * s1 - s0 * s0);
            if k == 4 { zen = ring; }
            if k == 0 { hor = ring; }
        }
        let model = luminance(l.sky_illuminance);
        println!("{hour:4.1} {:6.1} | {e:6.2} {zen:6.2} {hor:6.2} | {model:6.2} | {:5.2}", l.sun_dir.y.asin().to_degrees(), e / model);
    }
    println!("gpu errors {}", gpu.errors());
}
