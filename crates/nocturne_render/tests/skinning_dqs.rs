//! GPU integration tests for W7-1A: dual-quaternion skinning, skinned shadows, exact skinned TAA velocity,
//! additive blade ribbon trails and the GPU skinning performance budget. All GPU tests serialise on `GPU_LOCK`.

use glam::{Mat4, Quat, Vec3};
use nocturne_core::{MeshData, TextureData, TextureKind};
use nocturne_render::*;
use std::time::Instant;

static GPU_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn base_settings(view: DebugView) -> RenderSettings {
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
    s.clouds_quality = Level::Off;
    s.volumetric_fog_quality = Level::Off;
    s.shadows.cascades = 0;
    s.debug_view = view;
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

fn luma(p: &[u8]) -> f32 {
    0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32
}

fn coverage(px: &[u8], threshold: f32) -> usize {
    px.chunks_exact(4).filter(|p| luma(p) > threshold).count()
}

fn changed_over(a: &[u8], b: &[u8], thresh: i32) -> usize {
    a.chunks_exact(4)
        .zip(b.chunks_exact(4))
        .filter(|(x, y)| (0..3).any(|k| (x[k] as i32 - y[k] as i32).abs() > thresh))
        .count()
}


/// Horizontal quad in XZ at y=0, normal +Y (CCW seen from above).
fn floor_quad(half: f32) -> MeshData {
    let mut m = MeshData::default();
    for (p, uv) in [([-half, 0.0, -half], [0.0, 0.0]), ([half, 0.0, -half], [1.0, 0.0]), ([half, 0.0, half], [1.0, 1.0]), ([-half, 0.0, half], [0.0, 1.0])] {
        m.positions.push(p);
        m.normals.push([0.0, 1.0, 0.0]);
        m.tangents.push([1.0, 0.0, 0.0, 1.0]);
        m.uvs.push(uv);
        m.colors.push([1.0; 4]);
    }
    m.indices = vec![0, 2, 1, 0, 3, 2];
    m
}

/// A closed 2-bone cylinder along Y (radius 0.5, y in -1..1), weights varying linearly between joint 0 and joint 1.
fn skinned_cylinder(segments: usize) -> SkinnedMeshData {
    let ys = [-1.0f32, -0.5, 0.0, 0.5, 1.0];
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut tangents = Vec::new();
    let mut uvs = Vec::new();
    let mut joints = Vec::new();
    let mut weights = Vec::new();
    for &y in &ys {
        let t = (y + 1.0) * 0.5;
        for s in 0..segments {
            let a = s as f32 / segments as f32 * std::f32::consts::TAU;
            let (sn, cs) = a.sin_cos();
            positions.push([0.5 * cs, y, 0.5 * sn]);
            normals.push([cs, 0.0, sn]);
            tangents.push([-sn, 0.0, cs, 1.0]);
            uvs.push([s as f32 / segments as f32, (y + 1.0) * 0.5]);
            joints.push([0, 1, 0, 0]);
            weights.push([1.0 - t, t, 0.0, 0.0]);
        }
    }
    let mut indices = Vec::new();
    for r in 0..ys.len() - 1 {
        for s in 0..segments {
            let n = (s + 1) % segments;
            let (a, b) = ((r * segments + s) as u32, (r * segments + n) as u32);
            let (c, d) = (((r + 1) * segments + s) as u32, ((r + 1) * segments + n) as u32);
            indices.extend_from_slice(&[a, b, c, b, d, c]);
        }
    }
    let mut mesh = MeshData { positions, normals, tangents, uvs, colors: vec![[1.0; 4]; ys.len() * segments], indices };
    mesh.fill_missing();
    SkinnedMeshData { mesh, joints, weights }
}

fn quad_skinned(x0: f32, x1: f32, y0: f32, y1: f32, z: f32, joints: [u16; 4], weights: [f32; 4]) -> SkinnedMeshData {
    let mut mesh = MeshData::default();
    for (p, uv) in [([x0, y0, z], [0.0, 1.0]), ([x1, y0, z], [1.0, 1.0]), ([x1, y1, z], [1.0, 0.0]), ([x0, y1, z], [0.0, 0.0])] {
        mesh.positions.push(p);
        mesh.normals.push([0.0, 0.0, 1.0]);
        mesh.tangents.push([1.0, 0.0, 0.0, 1.0]);
        mesh.uvs.push(uv);
        mesh.colors.push([1.0; 4]);
    }
    mesh.indices = vec![0, 1, 2, 0, 2, 3];
    let joints = vec![joints; 4];
    let weights = vec![weights; 4];
    SkinnedMeshData { mesh, joints, weights }
}

#[test]
fn dqs_180_degree_twist_preserves_cylinder_volume() {
    let Some((_g, gpu, mut r)) = setup(384, 256, base_settings(DebugView::Albedo)) else { return };
    let mat = flat_material(&mut r, [220, 220, 220, 255], 230);
    let data = skinned_cylinder(24);
    let id = r.upload_skinned_mesh(&data);
    let cam = Camera::look_at(Vec3::new(0.0, 0.0, 4.0), Vec3::ZERO, 45f32.to_radians());
    let env = Environment::at_time(12.0);

    // Straight reference: both bones identity.
    let straight = SkinnedInstance {
        bones: vec![DualQuatGpu::IDENTITY, DualQuatGpu::IDENTITY],
        prev_bones: vec![DualQuatGpu::IDENTITY, DualQuatGpu::IDENTITY],
        ..SkinnedInstance::new(id, mat, Mat4::IDENTITY)
    };
    r.set_skinned_instances(&[straight]);
    let (px_straight, _) = render(&mut r, cam, env, 0.0, &[]);
    let cov_straight = coverage(&px_straight, 40.0);

    // 180-degree twist of the upper bone: 50/50 mid vertices blend to a 90-degree rotation and keep their radius.
    let twist = DualQuatGpu::from_trs(Vec3::ZERO, Quat::from_rotation_y(std::f32::consts::PI));
    let twisted = SkinnedInstance {
        bones: vec![DualQuatGpu::IDENTITY, twist],
        prev_bones: vec![DualQuatGpu::IDENTITY, twist],
        ..SkinnedInstance::new(id, mat, Mat4::IDENTITY)
    };
    r.set_skinned_instances(&[twisted]);
    let (px_twist, _) = render(&mut r, cam, env, 0.0, &[]);
    let cov_twist = coverage(&px_twist, 40.0);
    let ratio = cov_twist as f32 / cov_straight.max(1) as f32;
    eprintln!("DQS 180 twist: straight coverage {cov_straight} px, twisted {cov_twist} px, ratio {ratio:.3}");
    assert!(cov_straight > 2000, "straight cylinder must cover a healthy silhouette: {cov_straight}");
    assert!(ratio >= 0.90, "DQS 180-degree twist collapsed the silhouette: ratio {ratio:.3}");
    assert!(ratio <= 1.15, "twisted silhouette unexpectedly inflated: ratio {ratio:.3}");
    assert_eq!(gpu.errors(), 0);
}

#[test]
fn skinned_shadow_moves_with_animated_limb() {
    let mut s = base_settings(DebugView::SunShadow);
    s.shadows.cascades = 2;
    s.shadows.size = 1024;
    s.shadows.distance = 30.0;
    s.render_scale = 1.0;
    let Some((_g, gpu, mut r)) = setup(512, 384, s) else { return };
    let floor_mat = flat_material(&mut r, [230, 230, 230, 255], 240);
    let arm_mat = flat_material(&mut r, [180, 180, 180, 255], 230);
    let floor_mesh = r.upload_mesh(&floor_quad(7.0));
    let floor = [MeshInstance::new(floor_mesh, floor_mat, Mat4::IDENTITY)];

    // A flat long arm bar along +X, placed 1.8 m above the floor; a single bone rotates it around Y.
    let arm_data = quad_skinned(0.0, 2.0, -0.35, 0.35, 0.0, [0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]);
    let arm_id = r.upload_skinned_mesh(&arm_data);
    let lift = Mat4::from_translation(Vec3::new(0.0, 1.8, 0.0));
    let pose_a = DualQuatGpu::from_trs(Vec3::ZERO, Quat::from_rotation_y(0.0));
    let pose_b = DualQuatGpu::from_trs(Vec3::ZERO, Quat::from_rotation_y(1.35));
    let mut env = Environment::at_time(12.0);
    env.sun_dir = Vec3::new(0.28, 0.86, 0.42).normalize();
    env.sun_illuminance = Vec3::splat(6.0);
    env.cloud_coverage = 0.0;
    env.fog_density = 0.0;
    let cam = Camera::look_at(Vec3::new(0.0, 4.5, 7.5), Vec3::new(0.0, 0.4, 0.0), 50f32.to_radians());

    // Floor-only baseline mask, so the changed count measures floor shadow pixels rather than the sky/arm.
    r.clear_skinned_instances();
    let (px_floor, _) = render(&mut r, cam, env, 0.0, &floor);
    let floor_mask: Vec<bool> = px_floor.chunks_exact(4).map(|p| luma(p) > 100.0).collect();

    r.set_skinned_instances(&[SkinnedInstance {
        transform: lift,
        prev_transform: lift,
        bones: vec![pose_a],
        prev_bones: vec![pose_a],
        ..SkinnedInstance::new(arm_id, arm_mat, lift)
    }]);
    let (px_a, _) = render(&mut r, cam, env, 0.0, &floor);
    r.set_skinned_instances(&[SkinnedInstance {
        transform: lift,
        prev_transform: lift,
        bones: vec![pose_b],
        prev_bones: vec![pose_b],
        ..SkinnedInstance::new(arm_id, arm_mat, lift)
    }]);
    let (px_b, _) = render(&mut r, cam, env, 0.0, &floor);
    let floor_changed = px_a
        .chunks_exact(4)
        .zip(px_b.chunks_exact(4))
        .zip(floor_mask.iter())
        .filter(|((p, q), &on_floor)| on_floor && (0..3).any(|k| (p[k] as i32 - q[k] as i32).abs() > 12))
        .count();
    let all_changed = changed_over(&px_a, &px_b, 12);
    eprintln!("skinned shadow swing: floor-masked changed {floor_changed} px, full frame {all_changed} px");
    assert!(floor_changed > 500, "animated skinned arm must move >500 floor shadow pixels, got {floor_changed}");
    assert_eq!(gpu.errors(), 0);
}

#[test]
fn skinned_velocity_buffer_matches_bone_motion() {
    let Some((_g, gpu, mut r)) = setup(512, 384, base_settings(DebugView::Velocity)) else { return };
    let mat = flat_material(&mut r, [160, 160, 160, 255], 230);
    // Left quad bound to stationary root joint 0; right quad bound to moving joint 1.
    let mut mesh = MeshData::default();
    let mut joints = Vec::new();
    let mut weights = Vec::new();
    let mut push_quad = |x0: f32, x1: f32, j: u16| {
        let base = mesh.positions.len() as u32;
        for p in [[x0, -0.8, 0.0], [x1, -0.8, 0.0], [x1, 0.8, 0.0], [x0, 0.8, 0.0]] {
            mesh.positions.push(p);
            mesh.normals.push([0.0, 0.0, 1.0]);
            mesh.tangents.push([1.0, 0.0, 0.0, 1.0]);
            mesh.uvs.push([0.0, 0.0]);
            mesh.colors.push([1.0; 4]);
            joints.push([j, 0, 0, 0]);
            weights.push([1.0, 0.0, 0.0, 0.0]);
        }
        mesh.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    };
    push_quad(-1.3, -0.25, 0);
    push_quad(0.25, 1.3, 1);
    let data = SkinnedMeshData { mesh, joints, weights };
    let id = r.upload_skinned_mesh(&data);
    let cam = Camera::look_at(Vec3::new(0.0, 0.0, 4.0), Vec3::ZERO, 50f32.to_radians());
    let env = Environment::at_time(12.0);
    let moving = DualQuatGpu::from_trs(Vec3::new(0.22, 0.0, 0.0), Quat::IDENTITY);
    let inst = SkinnedInstance {
        bones: vec![DualQuatGpu::IDENTITY, moving],
        prev_bones: vec![DualQuatGpu::IDENTITY, DualQuatGpu::IDENTITY],
        ..SkinnedInstance::new(id, mat, Mat4::IDENTITY)
    };
    r.set_skinned_instances(&[inst]);
    // Two frames so history matrices are populated and identical (static camera).
    let _ = render(&mut r, cam, env, 0.0, &[]);
    let (px, _) = render(&mut r, cam, env, 1.0 / 60.0, &[]);
    let w = 512usize;
    let mut non_neutral_left = 0usize;
    let mut non_neutral_right = 0usize;
    let mut max_right_delta = 0i32;
    // Background velocity is 0: sample the neutral colour from the top-left background pixel.
    let bg = [px[0] as i32, px[1] as i32, px[2] as i32];
    for (i, p) in px.chunks_exact(4).enumerate() {
        let x = i % w;
        let d = (p[0] as i32 - bg[0]).abs().max((p[1] as i32 - bg[1]).abs()).max((p[2] as i32 - bg[2]).abs());
        if x < w / 2 {
            if d > 8 {
                non_neutral_left += 1;
            }
        } else if d > 8 {
            non_neutral_right += 1;
            max_right_delta = max_right_delta.max(d);
        }
    }
    eprintln!("skinned velocity: neutral bg {bg:?}, stationary root non-neutral {non_neutral_left} px, moving limb non-neutral {non_neutral_right} px (max delta {max_right_delta})");
    assert!(non_neutral_left == 0, "stationary root vertices must have zero velocity, got {non_neutral_left} non-neutral px");
    assert!(non_neutral_right > 1000, "moving limb must produce non-zero skinned velocity, got {non_neutral_right} px");
    assert!(max_right_delta > 20, "moving velocity should be clearly visible: max delta {max_right_delta}");
    assert_eq!(gpu.errors(), 0);
}

#[test]
fn blade_trail_ribbon_renders_hdr_emissive_arc() {
    let mut s = base_settings(DebugView::Lit);
    s.bloom = true;
    s.post.bloom_strength = 0.12;
    let Some((_g, gpu, mut r)) = setup(512, 384, s) else { return };
    let blade_mat = flat_material(&mut r, [26, 28, 38, 255], 120);
    // Dark skinned blade quad in front of the arc.
    let blade_data = quad_skinned(-0.22, 0.18, -1.1, 1.0, 0.0, [0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]);
    let blade_id = r.upload_skinned_mesh(&blade_data);
    let cam = Camera::look_at(Vec3::new(0.0, 0.0, 4.2), Vec3::ZERO, 45f32.to_radians());
    let mut env = Environment::at_time(1.5);
    env.cloud_coverage = 0.0;
    env.fog_density = 0.0;

    r.set_skinned_instances(&[SkinnedInstance {
        bones: vec![DualQuatGpu::IDENTITY],
        prev_bones: vec![DualQuatGpu::IDENTITY],
        ..SkinnedInstance::new(blade_id, blade_mat, Mat4::IDENTITY)
    }]);
    let (px_base, _) = render(&mut r, cam, env, 0.0, &[]);

    // Glowing additive arc ribbon slightly behind the blade (depth-tested, no depth write).
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let n = 32;
    for i in 0..=n {
        let t = i as f32 / n as f32;
        let a = -1.0 + 2.0 * t;
        let r_in = 0.65;
        let r_out = 1.18;
        let (sn, cs) = a.sin_cos();
        let z = -0.35;
        vertices.push(TrailVertex { pos: [r_in * cs, r_in * sn, z], color: [10.0, 4.5, 0.8, 1.0], uv: [t, 0.0] });
        vertices.push(TrailVertex { pos: [r_out * cs, r_out * sn, z], color: [10.0, 4.5, 0.8, 1.0], uv: [t, 1.0] });
        if i > 0 {
            let b = (i as u32 - 1) * 2;
            indices.extend_from_slice(&[b, b + 1, b + 2, b + 1, b + 3, b + 2]);
        }
    }
    r.set_trail_ribbons(&[TrailRibbon { vertices, indices, additive: true }]);
    let (px_arc, _) = render(&mut r, cam, env, 0.0, &[]);
    let changed = changed_over(&px_base, &px_arc, 8);
    let bright = coverage(&px_arc, 180.0);
    let max_luma = px_arc.chunks_exact(4).map(luma).fold(0.0f32, f32::max);
    eprintln!("blade trail ribbon: changed {changed} px, bright {bright} px, max luma {max_luma:.1}");
    assert!(changed > 500, "additive ribbon must visibly change the HDR scene: {changed} px");
    assert!(bright > 100, "ribbon must render bloom-eligible bright arc pixels: {bright}");
    assert!(max_luma > 210.0, "ribbon HDR emission should reach bright display values: {max_luma:.1}");
    // Clearing removes the ribbon again.
    r.clear_trail_ribbons();
    let (px_clear, _) = render(&mut r, cam, env, 0.0, &[]);
    assert!(changed_over(&px_base, &px_clear, 8) < 50, "clear_trail_ribbons must remove the ribbon");
    assert_eq!(gpu.errors(), 0);
}

fn torus_skinned_mesh(seg: usize, rings: usize, bone_count: usize) -> SkinnedMeshData {
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut tangents = Vec::new();
    let mut uvs = Vec::new();
    let mut joints = Vec::new();
    let mut weights = Vec::new();
    let (r_major, r_minor) = (0.75f32, 0.28f32);
    for i in 0..rings {
        let v = i as f32 / rings as f32 * std::f32::consts::TAU;
        for j in 0..seg {
            let u = j as f32 / seg as f32 * std::f32::consts::TAU;
            let (su, cu) = u.sin_cos();
            let (sv, cv) = v.sin_cos();
            positions.push([(r_major + r_minor * cv) * cu, r_minor * sv, (r_major + r_minor * cv) * su]);
            normals.push([cv * cu, sv, cv * su]);
            tangents.push([-su, 0.0, cu, 1.0]);
            uvs.push([j as f32 / seg as f32, i as f32 / rings as f32]);
            let b0 = (positions.len() - 1) % bone_count;
            let b1 = (b0 + 7) % bone_count;
            joints.push([b0 as u16, b1 as u16, 0, 0]);
            weights.push([0.72, 0.28, 0.0, 0.0]);
        }
    }
    let mut indices = Vec::with_capacity(seg * rings * 6);
    for i in 0..rings {
        let i1 = (i + 1) % rings;
        for j in 0..seg {
            let j1 = (j + 1) % seg;
            let (a, b) = ((i * seg + j) as u32, (i * seg + j1) as u32);
            let (c, d) = ((i1 * seg + j) as u32, (i1 * seg + j1) as u32);
            indices.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }
    let n = positions.len();
    let mut mesh = MeshData { positions, normals, tangents, uvs, colors: vec![[1.0; 4]; n], indices };
    mesh.fill_missing();
    SkinnedMeshData { mesh, joints, weights }
}

fn palette(bone_count: usize, phase: f32) -> Vec<DualQuatGpu> {
    (0..bone_count)
        .map(|b| {
            let a = (b as f32) * 0.07 + phase;
            DualQuatGpu::from_trs(Vec3::new(0.0, 0.03 * a.sin(), 0.0), Quat::from_rotation_y(a * 0.25))
        })
        .collect()
}

fn read_power_status() -> String {
    for path in ["/sys/class/power_supply/AC/online", "/sys/class/power_supply/ACAD/online", "/sys/class/power_supply/ADP1/online"] {
        if let Ok(s) = std::fs::read_to_string(path) {
            return match s.trim() {
                "1" => "AC".into(),
                "0" => "battery".into(),
                other => other.into(),
            };
        }
    }
    let mut status = None;
    if let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") {
        for e in entries.flatten() {
            let p = e.path().join("status");
            if let Ok(s) = std::fs::read_to_string(p) {
                if s.trim() == "Discharging" {
                    return "battery".into();
                }
                status = Some(s.trim().to_string());
            }
        }
    }
    status.unwrap_or_else(|| "unknown".into())
}

fn median(mut v: Vec<f32>) -> f32 {
    v.sort_by(|a, b| a.total_cmp(b));
    if v.is_empty() {
        0.0
    } else {
        v[v.len() / 2]
    }
}

fn pass_gpu_ms(stats: &FrameStats, names: &[&str]) -> f32 {
    stats
        .passes
        .iter()
        .filter(|p| names.contains(&p.name))
        .filter_map(|p| p.gpu_ms)
        .sum()
}

#[test]
fn skinned_perf_budget_2_heroes_plus_10_enemies() {
    // 2 x 30,000-tri / 64-bone heroes + 10 x 4,000-tri / 32-bone enemies at 1280x800 High.
    let hero = torus_skinned_mesh(100, 150, 64); // 2 * 100 * 150 = 30,000 tris
    let enemy = torus_skinned_mesh(50, 40, 32); // 2 * 50 * 40 = 4,000 tris
    assert_eq!(hero.mesh.triangle_count(), 30_000);
    assert_eq!(enemy.mesh.triangle_count(), 4_000);
    let hero_static = hero.mesh.clone();
    let enemy_static = enemy.mesh.clone();

    // Default acceptance resolution is 1280x800 High; NOCTURNE_SKINNED_PERF_SIZE=WxH overrides for extra measurements.
    let (perf_w, perf_h) = std::env::var("NOCTURNE_SKINNED_PERF_SIZE")
        .ok()
        .and_then(|s| s.split_once('x').and_then(|(a, b)| Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?))))
        .unwrap_or((1280, 800));
    let settings = RenderSettings::preset(QualityPreset::High);
    let Some((_g, gpu, mut r_skinned)) = setup(perf_w, perf_h, settings) else { return };
    let mut r_static = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, perf_w, perf_h, settings);
    let mat_s = flat_material(&mut r_skinned, [165, 155, 145, 255], 190);
    let mat_t = flat_material(&mut r_static, [165, 155, 145, 255], 190);
    let hero_id = r_skinned.upload_skinned_mesh(&hero);
    let enemy_id = r_skinned.upload_skinned_mesh(&enemy);
    let hero_mesh = r_static.upload_mesh(&hero_static);
    let enemy_mesh = r_static.upload_mesh(&enemy_static);

    let mut skinned_instances = Vec::new();
    let mut static_instances = Vec::new();
    let hero_bones_a = palette(64, 0.0);
    let hero_bones_b = palette(64, 0.25);
    let enemy_bones_a = palette(32, 0.4);
    let enemy_bones_b = palette(32, 0.6);
    for (i, x) in [-1.15f32, 1.15].into_iter().enumerate() {
        let xf = Mat4::from_scale_rotation_translation(Vec3::splat(1.05), Quat::from_rotation_y(0.2 * i as f32), Vec3::new(x, 0.2, 0.0));
        skinned_instances.push(SkinnedInstance {
            bones: if i == 0 { hero_bones_a.clone() } else { hero_bones_b.clone() },
            prev_bones: hero_bones_a.clone(),
            prev_transform: xf,
            ..SkinnedInstance::new(hero_id, mat_s, xf)
        });
        static_instances.push(MeshInstance::new(hero_mesh, mat_t, xf));
    }
    for i in 0..10 {
        let ang = -0.9 + i as f32 * 0.2;
        let xf = Mat4::from_scale_rotation_translation(Vec3::splat(0.55), Quat::from_rotation_y(ang), Vec3::new(ang * 3.6, -0.1, -2.2 - 0.3 * (i % 3) as f32));
        skinned_instances.push(SkinnedInstance {
            bones: if i % 2 == 0 { enemy_bones_a.clone() } else { enemy_bones_b.clone() },
            prev_bones: enemy_bones_a.clone(),
            prev_transform: xf,
            ..SkinnedInstance::new(enemy_id, mat_s, xf)
        });
        static_instances.push(MeshInstance::new(enemy_mesh, mat_t, xf));
    }
    let mut env = Environment::at_time(13.0);
    env.cloud_coverage = 0.1;
    let cam = Camera::look_at(Vec3::new(0.0, 1.5, 7.0), Vec3::new(0.0, 0.0, -0.8), 55f32.to_radians());

    r_skinned.set_sync_timings(true);
    r_static.set_sync_timings(true);
    r_skinned.set_skinned_instances(&skinned_instances);
    let names = [pass_names::SHADOWS, pass_names::PREPASS, pass_names::FORWARD];
    let (mut s_static, mut s_skinned) = (Vec::new(), Vec::new());
    let mut per_static: Vec<Vec<f32>> = vec![Vec::new(); names.len()];
    let mut per_skinned: Vec<Vec<f32>> = vec![Vec::new(); names.len()];
    // Warm up (shader/pipeline caches, shadow layers, bloom/meter state).
    for _ in 0..4 {
        let _ = render(&mut r_static, cam, env, 0.0, &static_instances);
        let _ = render(&mut r_skinned, cam, env, 0.0, &[]);
    }
    for f in 0..10 {
        let t = f as f32 / 60.0;
        let (_, st) = render(&mut r_static, cam, env, t, &static_instances);
        if st.gpu_timing_available {
            s_static.push(pass_gpu_ms(&st, &names));
            for (k, n) in names.iter().enumerate() {
                if let Some(p) = st.passes.iter().find(|p| p.name == *n) {
                    if let Some(g) = p.gpu_ms {
                        per_static[k].push(g);
                    }
                }
            }
        }
        let (_, sk) = render(&mut r_skinned, cam, env, t, &[]);
        if sk.gpu_timing_available {
            s_skinned.push(pass_gpu_ms(&sk, &names));
            for (k, n) in names.iter().enumerate() {
                if let Some(p) = sk.passes.iter().find(|p| p.name == *n) {
                    if let Some(g) = p.gpu_ms {
                        per_skinned[k].push(g);
                    }
                }
            }
        }
    }
    let power = read_power_status();
    if s_static.is_empty() || s_skinned.is_empty() {
        eprintln!("skinned perf: GPU timestamps unavailable (power source: {power}); logging CPU encode times instead");
        let t0 = Instant::now();
        for _ in 0..5 {
            let _ = render(&mut r_static, cam, env, 0.0, &static_instances);
        }
        let static_ms = t0.elapsed().as_secs_f32() * 1000.0 / 5.0;
        let t1 = Instant::now();
        for _ in 0..5 {
            let _ = render(&mut r_skinned, cam, env, 0.0, &[]);
        }
        let skinned_ms = t1.elapsed().as_secs_f32() * 1000.0 / 5.0;
        eprintln!("skinned perf (CPU encode fallback): static {static_ms:.2} ms, skinned {skinned_ms:.2} ms");
    } else {
        let med_static = median(s_static);
        let med_skinned = median(s_skinned);
        let overhead = med_skinned - med_static;
        for (k, n) in names.iter().enumerate() {
            let a = median(per_static[k].clone());
            let b = median(per_skinned[k].clone());
            eprintln!("  pass {n}: static {a:.3} ms -> skinned {b:.3} ms (delta {:.3} ms)", b - a);
        }
        eprintln!(
            "skinned perf {perf_w}x{perf_h} High (power source: {power}): static shadows+prepass+forward {med_static:.3} ms, skinned {med_skinned:.3} ms, skinning overhead {overhead:.3} ms (target < 0.6 ms, budget < 0.8 ms)"
        );
        assert!(overhead < 0.8, "skinned GPU overhead {overhead:.3} ms exceeds 0.8 ms budget");
    }
    assert_eq!(gpu.errors(), 0);
}
