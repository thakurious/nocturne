//! Automated GPU shader-math QA for the verified WGSL stdlib (`shaders/lib/*`) and the
//! half-resolution volumetric sun light-shafts pass (`passes/shafts.rs`).
//!
//! Modeled on shader-skills/tests/properties.py: SDF exactness / Eikonal gradient bounds, smooth
//! boolean ordering, integer hash distribution + analytic noise derivatives vs finite differences,
//! sRGB / Oklab round-trips, phase + height-fog invariants, and shaft quality-tier stability.

use glam::{Mat4, Quat, Vec3};
use nocturne_core::{MeshData, TextureData, TextureKind};
use nocturne_render::*;
use std::sync::{mpsc, Mutex};

static GPU_LOCK: Mutex<()> = Mutex::new(());

fn stdlib_source(kernel: &str) -> String {
    format!(
        "{}\n{}\n{}\n{}",
        include_str!("../src/shaders/lib/hash_noise.wgsl"),
        include_str!("../src/shaders/lib/sdf.wgsl"),
        include_str!("../src/shaders/lib/color_fog.wgsl"),
        kernel
    )
}

fn run_kernel(gpu: &Gpu, wgsl: &str, input: &[[f32; 4]]) -> Vec<[f32; 4]> {
    let device = &gpu.device;
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("stdlib test kernel"),
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("stdlib test bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: false }, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            },
        ],
    });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("stdlib test pl"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("stdlib test pipeline"),
        layout: Some(&pl),
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    use wgpu::util::DeviceExt;
    let input_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("stdlib test input"),
        contents: bytemuck::cast_slice(input),
        usage: wgpu::BufferUsages::STORAGE,
    });
    let bytes = (input.len().max(1) * 16) as u64;
    let output_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("stdlib test output"),
        size: bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("stdlib test staging"),
        size: bytes,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("stdlib test bg"),
        layout: &layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: input_buf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: output_buf.as_entire_binding() },
        ],
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("stdlib test encoder") });
    {
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("stdlib test compute"), timestamp_writes: None });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups(((input.len() as u32).max(1)).div_ceil(64), 1, 1);
    }
    enc.copy_buffer_to_buffer(&output_buf, 0, &staging, 0, bytes);
    gpu.queue.submit([enc.finish()]);

    let slice = staging.slice(..);
    let (tx, rx) = mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().expect("map callback").expect("map readback");
    let data = slice.get_mapped_range().expect("readback range");
    let out = (0..input.len())
        .map(|i| {
            let c = &data[i * 16..i * 16 + 16];
            let r = |o: usize| f32::from_le_bytes([c[o], c[o + 1], c[o + 2], c[o + 3]]);
            [r(0), r(4), r(8), r(12)]
        })
        .collect();
    drop(data);
    out
}

struct Lcg(u64);
impl Lcg {
    fn next_f32(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 40) as u32 as f32) / ((1u32 << 24) as f32)
    }
    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next_f32()
    }
}

fn device() -> Option<(std::sync::MutexGuard<'static, ()>, Gpu)> {
    let guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    match create_device(None) {
        Ok(gpu) => Some((guard, gpu)),
        Err(e) => {
            eprintln!("SKIP (no GPU): {e}");
            None
        }
    }
}

const SDF_KERNEL: &str = r#"
@group(0) @binding(0) var<storage, read> inp: array<vec4f>;
@group(0) @binding(1) var<storage, read_write> out: array<vec4f>;

fn eval_sdf(id: u32, p: vec3f) -> f32 {
    switch id {
        case 0u: { return sd_circle(p.xy, 0.75); }
        case 1u: { return sd_box2(p.xy, vec2f(0.8, 0.5)); }
        case 2u: { return sd_round_box2(p.xy, vec2f(0.8, 0.5), vec4f(0.15, 0.05, 0.2, 0.1)); }
        case 3u: { return sd_segment2(p.xy, vec2f(-0.6, -0.2), vec2f(0.7, 0.4)); }
        case 4u: { return sd_sphere(p, 0.75); }
        case 5u: { return sd_box(p, vec3f(0.7, 0.5, 0.3)); }
        case 6u: { return sd_round_box(p, vec3f(0.7, 0.5, 0.3), 0.1); }
        case 7u: { return sd_plane(p, vec3f(0.3, 1.0, 0.2), 0.4); }
        case 8u: { return sd_capsule(p, vec3f(-0.5, 0.0, 0.0), vec3f(0.5, 0.2, 0.0), 0.25); }
        case 9u: { return sd_cylinder(p, 0.6, 0.4); }
        case 10u: { return sd_torus(p, vec2f(0.7, 0.25)); }
        case 11u: { return sd_capped_cone(p, 0.6, 0.45, 0.2); }
        case 12u: { return sd_octahedron(p, 0.8); }
        case 13u: { return sd_ellipsoid(p, vec3f(1.0, 0.8, 0.65)); }
        case 14u: {
            let a = sd_sphere(p - vec3f(-0.35, 0.0, 0.0), 0.55);
            let b = sd_sphere(p - vec3f(0.35, 0.0, 0.0), 0.55);
            return op_smooth_union(a, b, 0.25);
        }
        case 15u: {
            let a = sd_sphere(p - vec3f(-0.35, 0.0, 0.0), 0.55);
            let b = sd_sphere(p - vec3f(0.35, 0.0, 0.0), 0.55);
            return op_smooth_intersection(a, b, 0.25);
        }
        case 16u: {
            let a = sd_sphere(p - vec3f(-0.35, 0.0, 0.0), 0.55);
            let b = sd_sphere(p - vec3f(0.35, 0.0, 0.0), 0.55);
            return op_smooth_subtraction(a, b, 0.25);
        }
        default: { return 0.0; }
    }
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    let i = gid.x;
    if (i >= arrayLength(&inp)) { return; }
    let v = inp[i];
    let id = u32(v.w);
    let p = v.xyz;
    let d = eval_sdf(id, p);
    let e = 1e-3;
    let dx = (eval_sdf(id, p + vec3f(e, 0.0, 0.0)) - eval_sdf(id, p - vec3f(e, 0.0, 0.0))) / (2.0 * e);
    let dy = (eval_sdf(id, p + vec3f(0.0, e, 0.0)) - eval_sdf(id, p - vec3f(0.0, e, 0.0))) / (2.0 * e);
    let dz = (eval_sdf(id, p + vec3f(0.0, 0.0, e)) - eval_sdf(id, p - vec3f(0.0, 0.0, e))) / (2.0 * e);
    let g = length(vec3f(dx, dy, dz));
    out[i] = vec4f(d, g, 0.0, 0.0);
}
"#;

const SDF_OPS_KERNEL: &str = r#"
@group(0) @binding(0) var<storage, read> inp: array<vec4f>;
@group(0) @binding(1) var<storage, read_write> out: array<vec4f>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    let i = gid.x;
    if (i >= arrayLength(&inp)) { return; }
    let v = inp[i];
    let a = v.x;
    let b = v.y;
    let k = v.z;
    out[i] = vec4f(op_smooth_union(a, b, k), op_smooth_intersection(a, b, k), op_smooth_subtraction(a, b, k), min(a, b));
}
"#;

#[test]
fn stdlib_sdf_exactness_and_eikonal() {
    let Some((_guard, gpu)) = device() else { return };

    // Known interior / surface / exterior points for every @exact primitive.
    let cases: &[(u32, [f32; 3], f32)] = &[
        (0, [0.0, 0.0, 0.0], -0.75),
        (0, [0.75, 0.0, 0.0], 0.0),
        (0, [1.0, 2.0, 0.0], 1.48606798),
        (0, [-2.0, -3.0, 0.0], 2.85555128),
        (1, [0.0, 0.0, 0.0], -0.5),
        (1, [0.8, 0.0, 0.0], 0.0),
        (1, [1.0, 0.7, 0.0], 0.28284271),
        (1, [-1.0, -0.9, 0.0], 0.44721360),
        (2, [0.0, 0.0, 0.0], -0.5),
        (2, [0.8, 0.0, 0.0], 0.0),
        (2, [1.0, 0.7, 0.0], 0.34497475),
        (2, [-1.0, -0.9, 0.0], 0.48309519),
        (3, [-0.6, -0.2, 0.0], 0.0),
        (3, [0.05, 0.1, 0.0], 0.0),
        (3, [0.0, 1.0, 0.0], 0.83811635),
        (3, [2.0, 2.0, 0.0], 2.06155281),
        (4, [0.0, 0.0, 0.0], -0.75),
        (4, [0.75, 0.0, 0.0], 0.0),
        (4, [2.0, 1.0, 2.0], 2.25),
        (4, [-1.0, -1.0, -1.0], 0.98205081),
        (5, [0.0, 0.0, 0.0], -0.3),
        (5, [0.7, 0.0, 0.0], 0.0),
        (5, [1.0, 0.8, 0.5], 0.46904158),
        (5, [-1.0, -0.7, -0.5], 0.41231056),
        (6, [0.0, 0.0, 0.0], -0.3),
        (6, [0.7, 0.0, 0.0], 0.0),
        (6, [1.0, 0.8, 0.5], 0.54031242),
        (6, [-1.0, -0.7, -0.5], 0.48309519),
        (7, [0.0, 0.0, 0.0], 0.4),
        (7, [0.3, 1.0, 0.2], 1.46301458),
        (7, [-0.3, -1.0, -0.2], -0.66301458),
        (7, [1.0, 2.0, 3.0], 3.12809052),
        (8, [0.0, 0.0, 0.0], -0.15194193),
        (8, [-0.75, 0.0, 0.0], 0.0),
        (8, [1.0, 0.0, 0.0], 0.28851648),
        (8, [0.0, 1.0, 0.0], 0.63252261),
        (9, [0.0, 0.0, 0.0], -0.4),
        (9, [0.4, 0.0, 0.0], 0.0),
        (9, [0.4, 0.6, 0.0], 0.0),
        (9, [0.5, 0.7, 0.0], 0.14142136),
        (10, [0.0, 0.0, 0.0], 0.45),
        (10, [0.7, 0.0, 0.0], -0.25),
        (10, [1.0, 0.0, 0.0], 0.05),
        (10, [0.7, 0.25, 0.0], 0.0),
        (11, [0.0, 0.0, 0.0], -0.31816864),
        (11, [0.0, 0.6, 0.0], 0.0),
        (11, [0.45, 0.0, 0.0], 0.12237255),
        (11, [0.2, 0.6, 0.0], 0.0),
        (11, [1.0, 0.0, 0.0], 0.66081178),
    ];
    let src = stdlib_source(SDF_KERNEL);
    let inputs: Vec<[f32; 4]> = cases.iter().map(|(id, p, _)| [p[0], p[1], p[2], *id as f32]).collect();
    let out = run_kernel(&gpu, &src, &inputs);
    for ((id, p, want), got) in cases.iter().zip(&out) {
        assert!(got[0].is_finite(), "id {id} p {p:?} returned non-finite");
        assert!((got[0] - *want).abs() < 1e-4, "id {id} p {p:?}: got {}, want {want}", got[0]);
    }

    // Eikonal gradient bounds. Exact primitives: ||grad| - 1| < 0.03 at 64 off-surface points each.
    let mut rng = Lcg(0x5EED_1234_ABCD_9876);
    for id in 0..=11u32 {
        let mut tried = Vec::with_capacity(512);
        for _ in 0..512 {
            let z = if id <= 3 { 0.0 } else { rng.range(-3.0, 3.0) };
            tried.push([rng.range(-3.0, 3.0), rng.range(-3.0, 3.0), z, id as f32]);
        }
        let out = run_kernel(&gpu, &src, &tried);
        let accepted: Vec<([f32; 4], [f32; 4])> = tried.into_iter().zip(out).filter(|(_, o)| o[0].is_finite() && o[0].abs() >= 0.2).collect();
        assert!(accepted.len() >= 64, "id {id}: only {} off-surface points", accepted.len());
        for (p, o) in accepted.iter().take(64) {
            assert!(o[1].is_finite(), "id {id} p {p:?} non-finite gradient");
            assert!((o[1] - 1.0).abs() < 0.03, "id {id} p {p:?}: |grad| = {} (want 1)", o[1]);
        }
    }

    // @bound SDFs: exterior gradient <= 1.05 at 64 off-surface points each.
    for id in 12..=13u32 {
        let mut tried = Vec::with_capacity(1024);
        for _ in 0..1024 {
            tried.push([rng.range(-4.0, 4.0), rng.range(-4.0, 4.0), rng.range(-4.0, 4.0), id as f32]);
        }
        let out = run_kernel(&gpu, &src, &tried);
        let accepted: Vec<([f32; 4], [f32; 4])> = tried.into_iter().zip(out).filter(|(_, o)| o[0].is_finite() && o[0] > 0.2).collect();
        assert!(accepted.len() >= 64, "bound id {id}: only {} exterior points", accepted.len());
        for (p, o) in accepted.iter().take(64) {
            assert!(o[1].is_finite() && o[1] <= 1.05, "bound id {id} p {p:?}: |grad| = {}", o[1]);
        }
    }

    // Smooth boolean operators: Lipschitz gradient <= 1.05 at 64 off-surface points each.
    for id in 14..=16u32 {
        let mut tried = Vec::with_capacity(512);
        for _ in 0..512 {
            tried.push([rng.range(-2.5, 2.5), rng.range(-2.5, 2.5), rng.range(-2.5, 2.5), id as f32]);
        }
        let out = run_kernel(&gpu, &src, &tried);
        let accepted: Vec<([f32; 4], [f32; 4])> = tried.into_iter().zip(out).filter(|(_, o)| o[0].is_finite() && o[0].abs() > 0.15).collect();
        assert!(accepted.len() >= 64);
        for (p, o) in accepted.iter().take(64) {
            assert!(o[1].is_finite() && o[1] <= 1.05, "op id {id} p {p:?}: |grad| = {}", o[1]);
        }
    }

    // Smooth boolean ordering + exact k = 0 degeneracy.
    let ops_src = stdlib_source(SDF_OPS_KERNEL);
    let mut ops_in = Vec::new();
    for _ in 0..64 {
        let a = rng.range(-2.0, 2.0);
        let b = rng.range(-2.0, 2.0);
        ops_in.push([a, b, rng.range(0.05, 0.5), 0.0]);
    }
    let out = run_kernel(&gpu, &ops_src, &ops_in);
    for (v, o) in ops_in.iter().zip(&out) {
        let (a, b) = (v[0], v[1]);
        let mn = a.min(b);
        let mx = a.max(b);
        assert!(o[0] <= mn + 1e-5, "smooth union {} > min {}", o[0], mn);
        assert!(o[1] >= mx - 1e-5, "smooth intersection {} < max {}", o[1], mx);
        assert!(o[2] >= b.max(-a) - 1e-5, "smooth subtraction {} < max(b,-a) {}", o[2], b.max(-a));
    }
    let zero_in: Vec<[f32; 4]> = (0..32).map(|_| [rng.range(-2.0, 2.0), rng.range(-2.0, 2.0), 0.0, 0.0]).collect();
    let zero_out = run_kernel(&gpu, &ops_src, &zero_in);
    for (v, o) in zero_in.iter().zip(&zero_out) {
        let (a, b) = (v[0], v[1]);
        assert!((o[0] - a.min(b)).abs() < 1e-6, "k=0 union: {} vs {}", o[0], a.min(b));
        assert!((o[1] - a.max(b)).abs() < 1e-6, "k=0 intersection: {} vs {}", o[1], a.max(b));
        assert!((o[2] - b.max(-a)).abs() < 1e-6, "k=0 subtraction: {} vs {}", o[2], b.max(-a));
    }
    assert_eq!(gpu.errors(), 0);
}

const NOISE_KERNEL: &str = r#"
@group(0) @binding(0) var<storage, read> inp: array<vec4f>;
@group(0) @binding(1) var<storage, read_write> out: array<vec4f>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    let i = gid.x;
    if (i >= arrayLength(&inp)) { return; }
    let v = inp[i];
    let p = v.xyz;
    let mode = u32(v.w);
    var r = vec4f(0.0);
    switch mode {
        case 0u: { r = vec4f(std_hash11(p.x), 0.0, 0.0, 0.0); }
        case 1u: { r = vec4f(std_hash12(p.xy), 0.0, 0.0, 0.0); }
        case 2u: { r = vec4f(std_hash13(p), 0.0, 0.0, 0.0); }
        case 3u: { let h = std_hash22(p.xy); r = vec4f(h.x, h.y, 0.0, 0.0); }
        case 4u: { let h = std_hash23(p.xy); r = vec4f(h.x, h.y, h.z, 0.0); }
        case 5u: { let h = std_hash33(p); r = vec4f(h.x, h.y, h.z, 0.0); }
        case 6u: { r = vec4f(std_ign(p.xy, p.z), 0.0, 0.0, 0.0); }
        case 7u: { r = vec4f(std_r2_dither(p.xy), 0.0, 0.0, 0.0); }
        case 8u: { r = vec4f(std_value_noise2_d(p.xy), 0.0); }
        case 9u: { r = vec4f(std_value_noise2(p.xy), 0.0, 0.0, 0.0); }
        case 10u: { r = vec4f(std_value_noise3(p), 0.0, 0.0, 0.0); }
        case 11u: { r = vec4f(std_grad_noise2_d(p.xy), 0.0); }
        case 12u: { r = vec4f(std_grad_noise2(p.xy), 0.0, 0.0, 0.0); }
        case 13u: { r = vec4f(std_grad_noise3(p), 0.0, 0.0, 0.0); }
        case 14u: { r = vec4f(std_fbm2(p.xy, 4, 2.0, 0.5), 0.0, 0.0, 0.0); }
        case 15u: { r = vec4f(std_fbm3(p, 4, 2.0, 0.5), 0.0, 0.0, 0.0); }
        case 16u: { r = vec4f(std_ridged_fbm2(p.xy, 4), 0.0, 0.0, 0.0); }
        case 17u: { r = vec4f(std_billow_fbm2(p.xy, 4), 0.0, 0.0, 0.0); }
        case 18u: { r = vec4f(std_warped_fbm2(p.xy, 1.5, 4), 0.0, 0.0, 0.0); }
        case 19u: { r = std_voronoi2(p.xy, 0.9); }
        case 20u: { let v3 = std_voronoi_border2(p.xy, 0.9); r = vec4f(v3, 0.0); }
        case 21u: { let v2 = std_curl_noise2(p.xy); r = vec4f(v2.x, v2.y, 0.0, 0.0); }
        default: { r = vec4f(0.0); }
    }
    out[i] = r;
}
"#;

const NOISE_DIFF_KERNEL: &str = r#"
@group(0) @binding(0) var<storage, read> inp: array<vec4f>;
@group(0) @binding(1) var<storage, read_write> out: array<vec4f>;

fn f_value(p: vec2f) -> f32 { return std_value_noise2_d(p).x; }
fn f_grad(p: vec2f) -> f32 { return std_grad_noise2_d(p).x; }

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    let i = gid.x;
    if (i >= arrayLength(&inp)) { return; }
    let v = inp[i];
    let p = v.xy;
    let mode = u32(v.z);
    let e = 1e-3;
    var a = vec2f(0.0);
    var fx = 0.0;
    var fy = 0.0;
    if (mode == 0u) {
        let n = std_value_noise2_d(p);
        a = n.yz;
        fx = (f_value(p + vec2f(e, 0.0)) - f_value(p - vec2f(e, 0.0))) / (2.0 * e);
        fy = (f_value(p + vec2f(0.0, e)) - f_value(p - vec2f(0.0, e))) / (2.0 * e);
    } else {
        let n = std_grad_noise2_d(p);
        a = n.yz;
        fx = (f_grad(p + vec2f(e, 0.0)) - f_grad(p - vec2f(e, 0.0))) / (2.0 * e);
        fy = (f_grad(p + vec2f(0.0, e)) - f_grad(p - vec2f(0.0, e))) / (2.0 * e);
    }
    out[i] = vec4f(a.x, a.y, fx, fy);
}
"#;

#[test]
fn stdlib_hash_noise_and_derivatives() {
    let Some((_guard, gpu)) = device() else { return };

    const MODES: usize = 22;
    const SAMPLES: usize = 512;
    let mut rng = Lcg(0xC0FF_EE12_3456_789A);
    let mut pts: Vec<[f32; 3]> = vec![
        [0.0, 0.0, 0.0],
        [-0.0, -0.0, -0.0],
        [0.25, -0.75, 0.5],
        [-3.5, 7.25, -11.125],
        [10000.0, -10000.0, 10000.0],
        [-10000.0, 10000.0, -10000.0],
        [9999.75, -9999.25, 1234.5],
        [-9999.5, 10000.0, -0.125],
    ];
    while pts.len() < SAMPLES {
        pts.push([rng.range(-10000.0, 10000.0), rng.range(-10000.0, 10000.0), rng.range(-10000.0, 10000.0)]);
    }
    let mut inputs = Vec::with_capacity(MODES * SAMPLES);
    for mode in 0..MODES {
        for p in &pts {
            inputs.push([p[0], p[1], p[2], mode as f32]);
        }
    }
    let src = stdlib_source(NOISE_KERNEL);
    let out = run_kernel(&gpu, &src, &inputs);
    assert_eq!(out.len(), MODES * SAMPLES);

    for (idx, r) in out.iter().enumerate() {
        let mode = idx / SAMPLES;
        for &x in r {
            assert!(x.is_finite(), "mode {mode} produced NaN/Inf: {r:?}");
        }
    }

    // Integer hashes: every value in [0,1), mean in [0.42, 0.58].
    for mode in 0..=5usize {
        let comps = if mode <= 2 { 1 } else if mode == 3 { 2 } else { 3 };
        let mut sum = 0.0f64;
        let mut n = 0usize;
        for s in 0..SAMPLES {
            let r = out[mode * SAMPLES + s];
            for c in 0..comps {
                let x = r[c];
                assert!((0.0..1.0).contains(&x), "hash mode {mode} out of [0,1): {x}");
                sum += x as f64;
                n += 1;
            }
        }
        let mean = sum / n as f64;
        assert!((0.42..=0.58).contains(&mean), "hash mode {mode} mean {mean}");
    }
    // Dithered screen-space functions are also in [0,1).
    for mode in [6usize, 7] {
        for s in 0..SAMPLES {
            let x = out[mode * SAMPLES + s][0];
            assert!((0.0..1.0).contains(&x), "dither mode {mode} out of range: {x}");
        }
    }
    // Value noise stays in [0,1]; Voronoi distances are non-negative.
    for mode in [8usize, 9, 10] {
        for s in 0..SAMPLES {
            let x = out[mode * SAMPLES + s][0];
            assert!((-1e-4..=1.0 + 1e-4).contains(&x), "value noise mode {mode} out of range: {x}");
        }
    }
    for s in 0..SAMPLES {
        let v = out[19 * SAMPLES + s];
        assert!(v[0] >= 0.0 && v[1] >= v[0] - 1e-4, "voronoi f1/f2 invalid: {v:?}");
        let b = out[20 * SAMPLES + s];
        assert!(b[0] >= 0.0, "voronoi border distance negative: {b:?}");
    }

    // Analytic derivatives match central finite differences within 0.02 across 32 points.
    let diff_src = stdlib_source(NOISE_DIFF_KERNEL);
    let mut diff_in = Vec::new();
    let mut drng = Lcg(0xD1FF_0001_2345_6789);
    for _ in 0..32 {
        for mode in 0..2 {
            diff_in.push([drng.range(-8.0, 8.0), drng.range(-8.0, 8.0), mode as f32, 0.0]);
        }
    }
    let diff_out = run_kernel(&gpu, &diff_src, &diff_in);
    for (i, o) in diff_out.iter().enumerate() {
        let p = diff_in[i];
        assert!(o.iter().all(|v| v.is_finite()), "derivative non-finite at {p:?}: {o:?}");
        let ex = (o[0] - o[2]).abs();
        let ey = (o[1] - o[3]).abs();
        assert!(ex < 0.02 && ey < 0.02, "derivative mismatch at {p:?}: analytic ({}, {}), fd ({}, {})", o[0], o[1], o[2], o[3]);
    }
    assert_eq!(gpu.errors(), 0);
}

const COLOR_KERNEL: &str = r#"
@group(0) @binding(0) var<storage, read> inp: array<vec4f>;
@group(0) @binding(1) var<storage, read_write> out: array<vec4f>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    let i = gid.x;
    if (i >= arrayLength(&inp)) { return; }
    let v = inp[i];
    let mode = u32(v.w);
    var r = vec4f(0.0);
    switch mode {
        case 0u: { r = vec4f(std_srgb_to_linear(v.xyz), 0.0); }
        case 1u: { r = vec4f(std_linear_to_srgb(v.xyz), 0.0); }
        case 2u: { r = vec4f(std_luminance(v.xyz), 0.0, 0.0, 0.0); }
        case 3u: { r = vec4f(std_linear_to_oklab(v.xyz), 0.0); }
        case 4u: { r = vec4f(std_oklab_to_linear(v.xyz), 0.0); }
        case 5u: { r = vec4f(std_cosine_palette(v.x, vec3f(0.5), vec3f(0.5), vec3f(1.0, 1.0, 1.0), vec3f(0.0, 0.33, 0.67)), 0.0); }
        case 6u: { r = vec4f(std_dither_tpdf(v.xy, v.z), 0.0, 0.0, 0.0); }
        case 7u: { r = vec4f(std_hg_phase(v.x, v.y), 0.0, 0.0, 0.0); }
        case 8u: { r = vec4f(std_dual_lobe_phase(v.x, 0.75, -0.25, 0.35), 0.0, 0.0, 0.0); }
        case 9u: { r = vec4f(std_powder(v.x, v.y), 0.0, 0.0, 0.0); }
        case 10u: { r = vec4f(std_height_fog_optical_depth(v.x, v.y, v.z, 0.01, 0.1), 0.0, 0.0, 0.0); }
        default: { r = vec4f(0.0); }
    }
    out[i] = r;
}
"#;

#[test]
fn stdlib_color_and_fog_invariants() {
    let Some((_guard, gpu)) = device() else { return };
    let src = stdlib_source(COLOR_KERNEL);
    let mut rng = Lcg(0xA11C_E5ED_0001_0002);
    let colors: Vec<[f32; 3]> = (0..64)
        .map(|i| match i {
            0 => [0.0, 0.0, 0.0],
            1 => [1.0, 1.0, 1.0],
            2 => [0.001, 0.0031308, 0.04045],
            _ => [rng.range(0.0, 1.0), rng.range(0.0, 1.0), rng.range(0.0, 1.0)],
        })
        .collect();

    // sRGB encode -> decode round-trip error < 1e-4.
    let enc_in: Vec<[f32; 4]> = colors.iter().map(|c| [c[0], c[1], c[2], 1.0]).collect();
    let enc = run_kernel(&gpu, &src, &enc_in);
    let dec_in: Vec<[f32; 4]> = enc.iter().map(|c| [c[0], c[1], c[2], 0.0]).collect();
    let dec = run_kernel(&gpu, &src, &dec_in);
    for (c, d) in colors.iter().zip(&dec) {
        for k in 0..3 {
            let err = (c[k] - d[k]).abs();
            assert!(err < 1e-4, "sRGB round-trip {c:?}: got {d:?} err {err}");
        }
    }

    // Oklab -> linear round-trip error < 1e-3.
    let lab_in: Vec<[f32; 4]> = colors.iter().map(|c| [c[0], c[1], c[2], 3.0]).collect();
    let labs = run_kernel(&gpu, &src, &lab_in);
    let back_in: Vec<[f32; 4]> = labs.iter().map(|l| [l[0], l[1], l[2], 4.0]).collect();
    let back = run_kernel(&gpu, &src, &back_in);
    for (c, b) in colors.iter().zip(&back) {
        for k in 0..3 {
            let err = (c[k] - b[k]).abs();
            assert!(err < 1e-3, "Oklab round-trip {c:?}: got {b:?} err {err}");
        }
    }

    // Luminance of white is ~1.
    let lum = run_kernel(&gpu, &src, &[[1.0, 1.0, 1.0, 2.0]]);
    assert!((lum[0][0] - 1.0).abs() < 1e-5, "luminance white {}", lum[0][0]);

    // Henyey-Greenstein and dual-lobe phase positive & finite for g in [-0.8, 0.8].
    let mut hg_in = Vec::new();
    for gi in 0..=16 {
        let g = -0.8 + gi as f32 * (1.6 / 16.0);
        for ci in 0..=16 {
            let c = -1.0 + ci as f32 * (2.0 / 16.0);
            hg_in.push([g, c, 0.0, 7.0]);
        }
    }
    for ci in 0..=32 {
        let c = -1.0 + ci as f32 * (2.0 / 32.0);
        hg_in.push([c, 0.0, 0.0, 8.0]);
    }
    let hg_out = run_kernel(&gpu, &src, &hg_in);
    for (p, o) in hg_in.iter().zip(&hg_out) {
        assert!(o[0].is_finite() && o[0] > 0.0, "phase {p:?} -> {o:?}");
    }

    // Height fog optical depth finite and non-negative at horizontal / rising / falling rays.
    let mut fog_in = Vec::new();
    for y0 in [0.0f32, 5.0, 50.0, 500.0] {
        for dy in [0.0f32, 0.5, -0.5, 1e-7, -1e-7] {
            for dist in [0.0f32, 1.0, 50.0, 200.0, 2000.0] {
                fog_in.push([y0, dy, dist, 10.0]);
            }
        }
    }
    let fog_out = run_kernel(&gpu, &src, &fog_in);
    for (p, o) in fog_in.iter().zip(&fog_out) {
        assert!(o[0].is_finite(), "fog {p:?} non-finite: {o:?}");
        assert!(o[0] >= 0.0, "fog {p:?} negative: {o:?}");
    }
    // Horizontal analytic value: base * exp(-falloff*y0) * dist.
    let horiz = run_kernel(&gpu, &src, &[[2.0, 0.0, 100.0, 10.0]]);
    let want = 0.01 * (-0.1f32 * 2.0).exp() * 100.0;
    assert!((horiz[0][0] - want).abs() < 1e-4, "horizontal fog {} vs {want}", horiz[0][0]);

    // Triangular-PDF dither stays in [-1, 1]; cosine palette and powder are finite.
    let mut misc = Vec::new();
    for i in 0..256 {
        misc.push([i as f32, (i * 7) as f32, (i % 64) as f32, 6.0]);
    }
    for i in 0..32 {
        misc.push([i as f32 / 32.0, 0.0, 0.0, 5.0]);
        misc.push([i as f32 * 0.1, -1.0 + i as f32 / 16.0, 0.0, 9.0]);
    }
    let misc_out = run_kernel(&gpu, &src, &misc);
    for (p, o) in misc.iter().zip(&misc_out) {
        if p[3] == 6.0 {
            assert!(o[0].is_finite() && (-1.0..=1.0).contains(&o[0]), "tpdf {p:?} -> {o:?}");
        } else {
            assert!(o[0].is_finite(), "misc {p:?} non-finite: {o:?}");
        }
    }
    assert_eq!(gpu.errors(), 0);
}

// ---------------------------------------------------------------------------------------------
// Shafts pass: quality levels, consistency and visible radiance on a backlit pillar scene.

fn cube_mesh() -> MeshData {
    let mut m = MeshData::default();
    let faces: [([f32; 3], [[f32; 3]; 4]); 6] = [
        ([0.0, 0.0, 1.0], [[-0.5, -0.5, 0.5], [0.5, -0.5, 0.5], [0.5, 0.5, 0.5], [-0.5, 0.5, 0.5]]),
        ([0.0, 0.0, -1.0], [[0.5, -0.5, -0.5], [-0.5, -0.5, -0.5], [-0.5, 0.5, -0.5], [0.5, 0.5, -0.5]]),
        ([1.0, 0.0, 0.0], [[0.5, -0.5, 0.5], [0.5, -0.5, -0.5], [0.5, 0.5, -0.5], [0.5, 0.5, 0.5]]),
        ([-1.0, 0.0, 0.0], [[-0.5, -0.5, -0.5], [-0.5, -0.5, 0.5], [-0.5, 0.5, 0.5], [-0.5, 0.5, -0.5]]),
        ([0.0, 1.0, 0.0], [[-0.5, 0.5, 0.5], [0.5, 0.5, 0.5], [0.5, 0.5, -0.5], [-0.5, 0.5, -0.5]]),
        ([0.0, -1.0, 0.0], [[-0.5, -0.5, -0.5], [0.5, -0.5, -0.5], [0.5, -0.5, 0.5], [-0.5, -0.5, 0.5]]),
    ];
    for (n, verts) in faces {
        let base = m.positions.len() as u32;
        for (j, p) in verts.iter().enumerate() {
            m.positions.push(*p);
            m.normals.push(n);
            m.tangents.push([1.0, 0.0, 0.0, 1.0]);
            m.uvs.push([(j == 1 || j == 2) as u8 as f32, (j >= 2) as u8 as f32]);
            m.colors.push([1.0; 4]);
        }
        m.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    m
}

fn ground_quad() -> MeshData {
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

fn shafts_env() -> Environment {
    let elev = 12f32.to_radians();
    let sun = Vec3::new(0.0, elev.sin(), elev.cos()).normalize();
    let mut env = Environment::at_time(17.2);
    env.sun_dir = sun;
    env.celestial_sun_dir = sun;
    env.sun_illuminance = Vec3::new(55.0, 38.0, 20.0);
    env.cloud_coverage = 0.0;
    env.fog_density = 0.0012;
    env
}

fn shafts_render(gpu: &Gpu, level: Level, frames: u32) -> (Vec<u8>, FrameStats) {
    let mut settings = RenderSettings::preset(QualityPreset::High);
    settings.render_scale = 1.0;
    settings.volumetric_fog_quality = level;
    settings.taa = false;
    settings.auto_exposure = false;
    settings.bloom = false;
    settings.sharpen = 0.0;
    settings.post.grain = 0.0;
    settings.post.vignette = 0.0;
    settings.post.bloom_strength = 0.0;
    settings.post.contrast = 1.0;
    settings.post.saturation = 1.0;
    settings.post.tonemapper = Tonemapper::Neutral;
    settings.contact_shadows = Level::Off;
    settings.gtao_quality = Level::Off;
    settings.gi_quality = Level::Off;
    settings.clouds_quality = Level::Off;
    settings.fog_quality = Level::Off;
    settings.shadows = ShadowSettings { size: 1024, cascades: 3, distance: 60.0 };
    let gpu_ok = gpu.errors();
    let (w, h) = (320u32, 200u32);
    let mut r = Renderer::new(gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, settings);
    let albedo = TextureData::solid(8, 8, TextureKind::Srgb, [185, 180, 170, 255]);
    let normal = TextureData::solid(8, 8, TextureKind::Linear, [128, 128, 255, 255]);
    let orm = TextureData::solid(8, 8, TextureKind::Linear, [255, 200, 0, 128]);
    let mat = r.create_material(&MaterialDesc::standard(&albedo, &normal, &orm));
    let quad = r.upload_mesh(&ground_quad());
    let cube = r.upload_mesh(&cube_mesh());
    let ground_xf = Mat4::from_scale_rotation_translation(Vec3::new(120.0, 120.0, 1.0), Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2), Vec3::ZERO);
    let mut instances = vec![MeshInstance::new(quad, mat, ground_xf)];
    for x in [-1.8f32, 0.0, 1.8] {
        let xf = Mat4::from_scale_rotation_translation(Vec3::new(0.55, 6.0, 0.55), Quat::IDENTITY, Vec3::new(x, 3.0, 2.0));
        instances.push(MeshInstance::new(cube, mat, xf));
    }
    let camera = Camera::look_at(Vec3::new(0.0, 1.8, -10.0), Vec3::new(0.0, 2.6, 0.0), 60f32.to_radians());
    let env = shafts_env();
    let ui = UiDrawList::default();
    let mut px = Vec::new();
    let mut stats = FrameStats::default();
    for i in 0..frames {
        let frame = RenderFrame {
            camera,
            time: 0.5 + i as f32 / 60.0,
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
        let (p, s) = r.render_to_rgba8_with_stats(&frame);
        px = p;
        stats = s;
    }
    r.wait_idle();
    assert_eq!(gpu.errors(), gpu_ok, "wgpu validation errors during shafts {level:?}");
    (px, stats)
}

fn luma(px: &[u8], pixel: usize) -> f32 {
    let p = &px[pixel * 4..pixel * 4 + 3];
    0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32
}

#[test]
fn shafts_pass_levels_and_stability() {
    let Some((_guard, gpu)) = device() else { return };
    let levels = [Level::Off, Level::Low, Level::Medium, Level::High];
    let mut outputs = Vec::new();
    for level in levels {
        let (px, stats) = shafts_render(&gpu, level, 3);
        assert_eq!(px.len(), 320 * 200 * 4);
        assert!(px.iter().any(|&b| b > 8), "shafts {level:?} output is black");
        let has_scope = stats.passes.iter().any(|p| p.name == pass_names::SHAFTS);
        if level == Level::Off {
            assert!(!has_scope, "Off must skip the shafts pass");
        } else {
            assert!(has_scope, "{level:?} must time the shafts pass");
        }
        outputs.push(px);
    }
    // Off is deterministic / matches a fresh baseline renderer byte for byte.
    let (off_again, _) = shafts_render(&gpu, Level::Off, 3);
    assert_eq!(outputs[0], off_again, "Off baseline must be deterministic");

    let off = &outputs[0];
    let high = &outputs[3];
    let n = 320 * 200;
    let off_mean: f32 = (0..n).map(|i| luma(off, i)).sum::<f32>() / n as f32;
    let high_mean: f32 = (0..n).map(|i| luma(high, i)).sum::<f32>() / n as f32;
    let mut max_diff = 0.0f32;
    let mut brightened = 0usize;
    let mut beam_sum = 0.0f32;
    for i in 0..n {
        let d = luma(high, i) - luma(off, i);
        if d > 0.5 {
            brightened += 1;
        }
        if d > 0.05 {
            beam_sum += d;
        }
        max_diff = max_diff.max(d);
    }
    let beam_mean = if brightened > 0 { beam_sum / brightened as f32 } else { 0.0 };
    eprintln!("shafts levels: off_mean {off_mean:.3}, high_mean {high_mean:.3}, max_diff {max_diff:.3}, brightened {brightened}/{n}, beam_mean {beam_mean:.3}");
    assert!(high_mean > off_mean + 0.02, "High must add visible radiance over Off ({high_mean} vs {off_mean})");
    assert!(max_diff > 1.0, "High must brighten lit beam pixels (max diff {max_diff})");
    assert!(brightened > n / 50, "High must brighten a visible area ({brightened}/{n})");
    for level in 1..=3 {
        let px = &outputs[level];
        assert!(px.chunks_exact(4).all(|p| p[0] != 255 || p[1] != 255 || p[2] != 255 || p[3] != 255), "level {level} is blown out");
    }
    assert_eq!(gpu.errors(), 0);
}
