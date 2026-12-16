//! Fused & batched multi-garment NVIDIA NeDO WGSL solver (`ClothBackend::NeDoHero`).

use crate::body::BodyCollider;
use crate::model::{ClothConfig, ClothModel, InitMode, PhysicsParams};
use crate::weights::{History, NeDoWeights, INITIAL_SCALE};
use crate::wind::WindField;
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use std::sync::mpsc;

const NN_REDUCE_WGSL: &str = include_str!("shaders/nedo_nn_reduce.wgsl");
const NN_BLOCK_WGSL: &str = include_str!("shaders/nedo_nn_block.wgsl");
const NN_MLP_WGSL: &str = include_str!("shaders/nedo_nn_mlp.wgsl");
const ENERGY_WGSL: &str = include_str!("shaders/nedo_energy.wgsl");
const COLLIDER_CAP_BATCH: usize = 1024;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct NnParams {
    n: u32,
    g: u32,
    m: u32,
    mask_update: u32,
    apply_positions: u32,
    max_log_scale: f32,
    pad0: u32,
    pad1: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct EnergyParams {
    n: u32,
    g: u32,
    f_count: u32,
    h_count: u32,
    e_count: u32,
    init_mode: u32,
    stretch_sweeps: u32,
    color_count: u32,
    off_vertex_mass: u32,
    off_garment_mat: u32,
    off_face_area: u32,
    off_dm: u32,
    off_bend_w: u32,
    off_edge_len: u32,
    off_vgar: u32,
    off_vf_row: u32,
    off_vf_faces: u32,
    off_vf_local: u32,
    off_vh_row: u32,
    off_vh_hinges: u32,
    off_vh_local: u32,
    off_faces: u32,
    off_hinges: u32,
    off_edges: u32,
    off_color_offsets: u32,
    off_edge_order: u32,
    off_pinned: u32,
    pad0: u32,
    dt: f32,
    time: f32,
    gravity: f32,
    damping_rate: f32,
    aero_rho: f32,
    body_radius: f32,
    body_stiffness: f32,
    friction_eps: f32,
    margin: f32,
    stretch_lo: f32,
    stretch_hi: f32,
    wind_gust: f32,
    wind_base_x: f32,
    wind_base_y: f32,
    wind_base_z: f32,
    wind_freq: f32,
    wind_swirl: f32,
    wind_phase: f32,
    margin_final: f32,
    pad_f1: f32,
}

/// Per-garment initializer for a batched `NeDoHero` GPU solve.
#[derive(Clone, Debug)]
pub struct GpuGarmentInit {
    pub model: ClothModel,
    pub config: ClothConfig,
    pub positions: Vec<Vec3>,
    pub velocity: Vec<Vec3>,
    pub pin_targets: Vec<Vec3>,
}

/// Per-frame garment controls passed to `NeDoHeroGpu::begin_frame`.
pub struct GpuFrameGarment<'a> {
    pub pin_targets: &'a [Vec3],
    pub colliders: &'a [BodyCollider],
    pub prev_colliders: &'a [BodyCollider],
}

/// Output of one batched GPU step (positions / velocities per garment).
#[derive(Clone, Debug)]
pub struct GarmentFrameOut {
    pub positions: Vec<Vec3>,
    pub velocity: Vec<Vec3>,
}

/// Output of a single raw WGSL LearnedOptimizer forward (PyTorch parity mode).
#[derive(Clone, Debug)]
pub struct OptimizerFrameOut {
    pub update: Vec<[f32; 3]>,
    pub raw_gradient: Vec<[f32; 3]>,
    pub log_scale: [f32; 3],
}

/// GPU submission telemetry for the last frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct BatchStepStats {
    pub submits: u32,
    pub passes: u32,
    pub passes_per_iteration: u32,
    pub iterations: u32,
    pub readbacks: u32,
    pub readbacks_between_iterations: u32,
    pub garments: u32,
    pub vertices: u32,
}

struct GpuStatic {
    n: usize,
    g: usize,
    m: usize,
    weights: Vec<f32>,
    ints: Vec<u32>,
    model_f32: Vec<f32>,
    model_u32: Vec<u32>,
    state_init: Vec<f32>,
    small_init: Vec<f32>,
    garment_n: Vec<usize>,
    garment_seg: Vec<u32>,
    garment_pin_global: Vec<Vec<u32>>,
    iterations: u32,
    config: ClothConfig,
    max_log_scale: f32,
    collider_cap: usize,
    off_vgar: u32,
    off_vf_row: u32,
    off_vf_faces: u32,
    off_vf_local: u32,
    off_vh_row: u32,
    off_vh_hinges: u32,
    off_vh_local: u32,
    off_faces: u32,
    off_hinges: u32,
    off_edges: u32,
    off_color_offsets: u32,
    off_edge_order: u32,
    off_pinned: u32,
    off_vertex_mass: u32,
    off_garment_mat: u32,
    off_face_area: u32,
    off_dm: u32,
    off_bend_w: u32,
    off_edge_len: u32,
    color_count: u32,
    e_count: u32,
    h_count: u32,
    f_count: u32,
    init_mode: u32,
}

fn pack_body_collider(c: &BodyCollider) -> [f32; 12] {
    match *c {
        BodyCollider::GroundPlane { y } => [0.0, 0.0, 0.0, 0.0, y, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        BodyCollider::Sphere { c, r } => [1.0, r, 0.0, 0.0, c.x, c.y, c.z, 0.0, 0.0, 0.0, 0.0, 0.0],
        BodyCollider::Capsule { a, b, r } => {
            [2.0, r, 0.0, 0.0, a.x, a.y, a.z, 0.0, b.x, b.y, b.z, 0.0]
        }
    }
}

fn build_batch_static(weights: &NeDoWeights, inits: &[GpuGarmentInit]) -> Result<GpuStatic, String> {
    if inits.is_empty() {
        return Err("NeDoHeroGpu batch requires at least one garment".into());
    }
    let g_count = inits.len();
    let mut total_n = 0usize;
    for (gi, init) in inits.iter().enumerate() {
        let n = init.model.rest.len();
        if init.positions.len() != n || init.velocity.len() != n {
            return Err(format!("garment {gi} position/velocity length mismatch"));
        }
        if init.pin_targets.len() != init.model.pin_vertices.len() {
            return Err(format!(
                "garment {gi} pin_targets {} != pinned {}",
                init.pin_targets.len(),
                init.model.pin_vertices.len()
            ));
        }
        if init.config.substeps != 1 {
            // NeDoHero runs one frame-substep per GPU submit; document and accept any value.
        }
        total_n += n;
    }

    let mut neighbors: Vec<u32> = Vec::new();
    let mut row_ptr: Vec<u32> = vec![0u32; total_n + 1];
    let mut pinned: Vec<u32> = Vec::new();
    let mut seg_off: Vec<u32> = vec![0];
    let mut vgar: Vec<u32> = Vec::new();
    let mut vf_row: Vec<u32> = vec![0u32; total_n + 1];
    let mut vf_faces: Vec<u32> = Vec::new();
    let mut vf_local: Vec<u32> = Vec::new();
    let mut vh_row: Vec<u32> = vec![0u32; total_n + 1];
    let mut vh_hinges: Vec<u32> = Vec::new();
    let mut vh_local: Vec<u32> = Vec::new();
    let mut faces: Vec<u32> = Vec::new();
    let mut hinges: Vec<u32> = Vec::new();
    let mut edges: Vec<u32> = Vec::new();
    let mut pinned_global: Vec<u32> = Vec::new();

    let mut vertex_mass: Vec<f32> = Vec::with_capacity(total_n);
    let mut garment_mat: Vec<f32> = Vec::with_capacity(g_count * 8);
    let mut face_area: Vec<f32> = Vec::new();
    let mut dm_inv: Vec<f32> = Vec::new();
    let mut bend_w: Vec<f32> = Vec::new();
    let mut edge_len: Vec<f32> = Vec::new();

    let mut garment_n: Vec<usize> = Vec::with_capacity(g_count);
    let mut garment_seg: Vec<u32> = Vec::with_capacity(g_count);
    let mut garment_pin_global: Vec<Vec<u32>> = Vec::with_capacity(g_count);
    let mut garment_color_lists: Vec<Vec<Vec<u32>>> = Vec::with_capacity(g_count);
    let mut state_init: Vec<f32> = vec![0.0; 18 * total_n];

    let mut base_v = 0usize;
    for (gi, init) in inits.iter().enumerate() {
        let model = &init.model;
        let n = model.rest.len();
        let base_f = faces.len() / 3;
        let base_h = hinges.len() / 4;
        let base_e = edges.len() / 2;
        garment_n.push(n);
        garment_seg.push(base_v as u32);
        seg_off.push((base_v + n) as u32);

        let nb_off = neighbors.len();
        for &nb in &model.graph.neighbors {
            neighbors.push(nb + base_v as u32);
        }
        for vi in 0..n {
            row_ptr[base_v + vi] = nb_off as u32 + model.graph.row_ptr[vi];
        }
        for &p in &model.pinned {
            pinned.push(if p { 1 } else { 0 });
        }
        for _ in 0..n {
            vgar.push(gi as u32);
        }
        // CSR vertex -> faces (global compact N+1 row table)
        let vf_off = vf_faces.len();
        for vi in 0..n {
            vf_row[base_v + vi] = vf_off as u32 + model.vf_row[vi];
        }
        for &f in &model.vf_faces {
            vf_faces.push(f + base_f as u32);
        }
        for &l in &model.vf_local {
            vf_local.push(l as u32);
        }
        // CSR vertex -> hinges (global compact N+1 row table)
        let vh_off = vh_hinges.len();
        for vi in 0..n {
            vh_row[base_v + vi] = vh_off as u32 + model.vh_row[vi];
        }
        for &h in &model.vh_hinges {
            vh_hinges.push(h + base_h as u32);
        }
        for &l in &model.vh_local {
            vh_local.push(l as u32);
        }
        for f in &model.faces {
            faces.extend_from_slice(&[f[0] + base_v as u32, f[1] + base_v as u32, f[2] + base_v as u32]);
        }
        for h in &model.bending_indices {
            hinges.extend_from_slice(&[
                h[0] + base_v as u32,
                h[1] + base_v as u32,
                h[2] + base_v as u32,
                h[3] + base_v as u32,
            ]);
        }
        for e in &model.edges {
            edges.extend_from_slice(&[e[0] + base_v as u32, e[1] + base_v as u32]);
        }
        for &p in &model.pinned {
            pinned_global.push(if p { 1 } else { 0 });
        }
        // Color lists (global edge ids)
        let nc = model.edge_color_offsets.len().saturating_sub(1);
        let mut colors: Vec<Vec<u32>> = Vec::with_capacity(nc);
        for c in 0..nc {
            let s = model.edge_color_offsets[c] as usize;
            let e = model.edge_color_offsets[c + 1] as usize;
            colors.push(
                model.edge_color_order[s..e]
                    .iter()
                    .map(|&le| le + base_e as u32)
                    .collect(),
            );
        }
        garment_color_lists.push(colors);

        vertex_mass.extend_from_slice(&model.vertex_mass);
        let mat = model.material;
        garment_mat.extend_from_slice(&[
            mat.stretch_stiffness,
            mat.bulk(),
            mat.slope(),
            mat.drag,
            mat.lift,
            mat.friction,
            0.0,
            0.0,
        ]);
        face_area.extend_from_slice(&model.face_area);
        for dm in &model.dm_inverse {
            dm_inv.extend_from_slice(dm);
        }
        bend_w.extend_from_slice(&model.bending_weight);
        edge_len.extend_from_slice(&model.rest_edge_length);

        // Pins global vertex ids (matching model.pin_vertices order)
        let pins: Vec<u32> = model.pin_vertices.iter().map(|&v| v + base_v as u32).collect();
        garment_pin_global.push(pins);

        // Initial state for this garment
        let mut pin_idx = 0usize;
        for vi in 0..n {
            let gv = base_v + vi;
            let p = init.positions[vi];
            let v = init.velocity[vi];
            for c in 0..3 {
                state_init[gv * 3 + c] = [p.x, p.y, p.z][c];
                state_init[(3 * total_n) + gv * 3 + c] = [p.x, p.y, p.z][c];
                state_init[(6 * total_n) + gv * 3 + c] = [p.x, p.y, p.z][c];
                state_init[(9 * total_n) + gv * 3 + c] = [v.x, v.y, v.z][c];
                state_init[(12 * total_n) + gv * 3 + c] = [v.x, v.y, v.z][c];
                state_init[(15 * total_n) + gv * 3 + c] = 0.0;
            }
            if model.pinned[vi] {
                let pt = init.pin_targets[pin_idx];
                pin_idx += 1;
                for c in 0..3 {
                    state_init[(15 * total_n) + gv * 3 + c] = [pt.x, pt.y, pt.z][c];
                }
            }
        }
        base_v += n;
    }

    row_ptr[total_n] = neighbors.len() as u32;
    vf_row[total_n] = vf_faces.len() as u32;
    vh_row[total_n] = vh_hinges.len() as u32;
    // Per-garment edge-color order: each garment has its own (max_colors+1)
    // index table into a garment-major edge_order so one workgroup per garment
    // can run the strain-limiter sweeps in parallel.
    let max_colors = garment_color_lists.iter().map(|v| v.len()).max().unwrap_or(0);
    let mut color_offsets: Vec<u32> = Vec::with_capacity(g_count * (max_colors + 1));
    let mut edge_order: Vec<u32> = Vec::with_capacity(edges.len() / 2);
    for colors in &garment_color_lists {
        color_offsets.push(edge_order.len() as u32);
        for c in 0..max_colors {
            if let Some(list) = colors.get(c) {
                edge_order.extend_from_slice(list);
            }
            color_offsets.push(edge_order.len() as u32);
        }
    }

    // Assemble model_f32
    let n_total = total_n;
    let f_count = faces.len() / 3;
    let h_count = hinges.len() / 4;
    let e_count = edges.len() / 2;
    let off_vertex_mass = 0u32;
    let off_garment_mat = n_total as u32;
    let off_face_area = off_garment_mat + garment_mat.len() as u32;
    let off_dm = off_face_area + face_area.len() as u32;
    let off_bend_w = off_dm + dm_inv.len() as u32;
    let off_edge_len = off_bend_w + bend_w.len() as u32;
    let mut model_f32: Vec<f32> = Vec::new();
    model_f32.extend_from_slice(&vertex_mass);
    model_f32.extend_from_slice(&garment_mat);
    model_f32.extend_from_slice(&face_area);
    model_f32.extend_from_slice(&dm_inv);
    model_f32.extend_from_slice(&bend_w);
    model_f32.extend_from_slice(&edge_len);

    // Assemble model_u32
    let off_vgar = 0u32;
    let off_vf_row = off_vgar + vgar.len() as u32;
    let off_vf_faces = off_vf_row + vf_row.len() as u32;
    let off_vf_local = off_vf_faces + vf_faces.len() as u32;
    let off_vh_row = off_vf_local + vf_local.len() as u32;
    let off_vh_hinges = off_vh_row + vh_row.len() as u32;
    let off_vh_local = off_vh_hinges + vh_hinges.len() as u32;
    let off_faces = off_vh_local + vh_local.len() as u32;
    let off_hinges = off_faces + faces.len() as u32;
    let off_edges = off_hinges + hinges.len() as u32;
    let off_color_offsets = off_edges + edges.len() as u32;
    let off_edge_order = off_color_offsets + color_offsets.len() as u32;
    let off_pinned = off_edge_order + edge_order.len() as u32;
    let mut model_u32: Vec<u32> = Vec::new();
    model_u32.extend_from_slice(&vgar);
    model_u32.extend_from_slice(&vf_row);
    model_u32.extend_from_slice(&vf_faces);
    model_u32.extend_from_slice(&vf_local);
    model_u32.extend_from_slice(&vh_row);
    model_u32.extend_from_slice(&vh_hinges);
    model_u32.extend_from_slice(&vh_local);
    model_u32.extend_from_slice(&faces);
    model_u32.extend_from_slice(&hinges);
    model_u32.extend_from_slice(&edges);
    model_u32.extend_from_slice(&color_offsets);
    model_u32.extend_from_slice(&edge_order);
    model_u32.extend_from_slice(&pinned_global);

    // NN ints layout: neighbors | row_ptr | pinned | seg_off | vgar
    let m = neighbors.len();
    let mut ints: Vec<u32> = Vec::new();
    ints.extend_from_slice(&neighbors);
    ints.extend_from_slice(&row_ptr);
    ints.extend_from_slice(&pinned);
    ints.extend_from_slice(&seg_off);
    ints.extend_from_slice(&vgar);
    let _ = m;

    let mut small_init: Vec<f32> = vec![0.0; (100 * g_count + 4).max(16)];
    let lsc = INITIAL_SCALE.ln();
    for g in 0..g_count {
        for c in 0..3 {
            small_init[97 * g_count + g * 3 + c] = lsc;
        }
    }

    let cfg = inits[0].config;
    // NeDoHero runs one fused frame-substep; honor the optimizer iteration count.
    let iterations = inits
        .iter()
        .map(|i| i.config.iterations.max(1))
        .max()
        .unwrap_or(1);
    let max_log_scale = inits
        .iter()
        .map(|i| i.config.max_log_scale)
        .fold(f32::INFINITY, f32::min);
    let init_mode = match cfg.initialization {
        InitMode::Inertial => 0,
        InitMode::Gravity => 1,
        InitMode::Adaptive => 2,
    };

    Ok(GpuStatic {
        n: n_total,
        g: g_count,
        m: neighbors.len(),
        weights: weights.flat.clone(),
        ints,
        model_f32,
        model_u32,
        state_init,
        small_init,
        garment_n,
        garment_seg,
        garment_pin_global,
        iterations,
        config: cfg,
        max_log_scale,
        collider_cap: COLLIDER_CAP_BATCH,
        off_vgar,
        off_vf_row,
        off_vf_faces,
        off_vf_local,
        off_vh_row,
        off_vh_hinges,
        off_vh_local,
        off_faces,
        off_hinges,
        off_edges,
        off_color_offsets,
        off_edge_order,
        off_pinned,
        off_vertex_mass,
        off_garment_mat,
        off_face_area,
        off_dm,
        off_bend_w,
        off_edge_len,
        color_count: max_colors as u32,
        e_count: e_count as u32,
        h_count: h_count as u32,
        f_count: f_count as u32,
        init_mode,
    })
}

fn build_fixture_static(
    weights: &NeDoWeights,
    n: usize,
    neighbors: &[u32],
    row_ptr: &[u32],
    pinned: &[bool],
) -> Result<GpuStatic, String> {
    if n == 0 || row_ptr.len() != n + 1 || pinned.len() != n {
        return Err("invalid optimizer fixture dimensions".into());
    }
    let mut ints: Vec<u32> = Vec::new();
    ints.extend_from_slice(neighbors);
    ints.extend_from_slice(row_ptr);
    ints.extend(pinned.iter().map(|&p| if p { 1u32 } else { 0u32 }));
    ints.push(0);
    ints.push(n as u32);
    ints.extend(std::iter::repeat(0u32).take(n));
    let mut small_init: Vec<f32> = vec![0.0; 104];
    let lsc = INITIAL_SCALE.ln();
    for c in 0..3 {
        small_init[97 + c] = lsc;
    }
    let cfg = ClothConfig::default();
    Ok(GpuStatic {
        n,
        g: 1,
        m: neighbors.len(),
        weights: weights.flat.clone(),
        ints,
        model_f32: vec![0.0; 4],
        model_u32: vec![0u32; 4],
        state_init: vec![0.0; 18 * n],
        small_init,
        garment_n: vec![n],
        garment_seg: vec![0],
        garment_pin_global: vec![pinned
            .iter()
            .enumerate()
            .filter_map(|(i, &p)| if p { Some(i as u32) } else { None })
            .collect()],
        iterations: 1,
        config: cfg,
        max_log_scale: 1.0e30,
        collider_cap: 8,
        off_vgar: 0,
        off_vf_row: 0,
        off_vf_faces: 0,
        off_vf_local: 0,
        off_vh_row: 0,
        off_vh_hinges: 0,
        off_vh_local: 0,
        off_faces: 0,
        off_hinges: 0,
        off_edges: 0,
        off_color_offsets: 0,
        off_edge_order: 0,
        off_pinned: 0,
        off_vertex_mass: 0,
        off_garment_mat: 0,
        off_face_area: 0,
        off_dm: 0,
        off_bend_w: 0,
        off_edge_len: 0,
        color_count: 0,
        e_count: 0,
        h_count: 0,
        f_count: 0,
        init_mode: 2,
    })
}

pub struct NeDoHeroGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    _nn_bgl: wgpu::BindGroupLayout,
    _energy_bgl: wgpu::BindGroupLayout,
    nn_bg: wgpu::BindGroup,
    energy_bg: wgpu::BindGroup,
    nn_pipelines: [wgpu::ComputePipeline; 7],
    energy_pipelines: [wgpu::ComputePipeline; 6],
    _weights_buf: wgpu::Buffer,
    _ints_buf: wgpu::Buffer,
    grad_buf: wgpu::Buffer,
    _act_buf: wgpu::Buffer,
    small_buf: wgpu::Buffer,
    state_buf: wgpu::Buffer,
    _model_f32_buf: wgpu::Buffer,
    _model_u32_buf: wgpu::Buffer,
    colliders_buf: wgpu::Buffer,
    nn_params_buf: wgpu::Buffer,
    energy_params_buf: wgpu::Buffer,
    staging_buf: wgpu::Buffer,
    n: usize,
    g: usize,
    m: usize,
    iterations: u32,
    config: ClothConfig,
    max_log_scale: f32,
    garment_n: Vec<usize>,
    garment_seg: Vec<u32>,
    garment_pin_global: Vec<Vec<u32>>,
    collider_cap: usize,
    el: StaticEnergyLayout,
    pending: bool,
    last_stats: BatchStepStats,
}

#[derive(Clone, Copy)]
struct StaticEnergyLayout {
    off_vgar: u32,
    off_vf_row: u32,
    off_vf_faces: u32,
    off_vf_local: u32,
    off_vh_row: u32,
    off_vh_hinges: u32,
    off_vh_local: u32,
    off_faces: u32,
    off_hinges: u32,
    off_edges: u32,
    off_color_offsets: u32,
    off_edge_order: u32,
    off_pinned: u32,
    off_vertex_mass: u32,
    off_garment_mat: u32,
    off_face_area: u32,
    off_dm: u32,
    off_bend_w: u32,
    off_edge_len: u32,
    color_count: u32,
    e_count: u32,
    h_count: u32,
    f_count: u32,
    init_mode: u32,
}

fn storage_entry(binding: u32, read_only: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn uniform_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn compute_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    entry: &str,
) -> wgpu::ComputePipeline {
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(entry),
        layout: Some(layout),
        module,
        entry_point: Some(entry),
        compilation_options: Default::default(),
        cache: None,
    })
}

fn encode_pass(
    enc: &mut wgpu::CommandEncoder,
    pipeline: &wgpu::ComputePipeline,
    bg: &wgpu::BindGroup,
    gx: u32,
    gy: u32,
    count: &mut u32,
) {
    let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some("nedo pass"),
        timestamp_writes: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bg, &[]);
    pass.dispatch_workgroups(gx, gy, 1);
    drop(pass);
    *count += 1;
}

impl NeDoHeroGpu {
    /// Build a fused/batched GPU NeDO solver for one or more garments.
    pub fn new_batch(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        weights: &NeDoWeights,
        inits: &[GpuGarmentInit],
    ) -> Result<Self, String> {
        let stat = build_batch_static(weights, inits)?;
        Ok(Self::create(device, queue, stat))
    }

    /// Build a single-segment optimizer fixture (PyTorch parity checks).
    pub fn new_optimizer_fixture(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        weights: &NeDoWeights,
        n: usize,
        neighbors: &[u32],
        row_ptr: &[u32],
        pinned: &[bool],
    ) -> Result<Self, String> {
        let stat = build_fixture_static(weights, n, neighbors, row_ptr, pinned)?;
        Ok(Self::create(device, queue, stat))
    }

    fn create(device: &wgpu::Device, queue: &wgpu::Queue, stat: GpuStatic) -> Self {
        use wgpu::util::DeviceExt;
        let n = stat.n;
        let g = stat.g;
        let mut static_pool: Vec<wgpu::Buffer> = Vec::new();
        static_pool.push(device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("nedo weights"),
            contents: bytemuck::cast_slice(&stat.weights),
            usage: wgpu::BufferUsages::STORAGE,
        }));
        static_pool.push(device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("nedo ints"),
            contents: bytemuck::cast_slice(&stat.ints),
            usage: wgpu::BufferUsages::STORAGE,
        }));
        let _weights_buf = static_pool.remove(0);
        let _ints_buf = static_pool.remove(0);

        let mf_len = stat.model_f32.len().max(4);
        let mu_len = stat.model_u32.len().max(4);
        let mut mf = stat.model_f32.clone();
        mf.resize(mf_len, 0.0);
        let mut mu = stat.model_u32.clone();
        mu.resize(mu_len, 0);
        let _model_f32_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("nedo model_f32"),
            contents: bytemuck::cast_slice(&mf),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let _model_u32_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("nedo model_u32"),
            contents: bytemuck::cast_slice(&mu),
            usage: wgpu::BufferUsages::STORAGE,
        });

        let grad_init = vec![0.0f32; (15 * n).max(4)];
        let grad_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("nedo grad"),
            contents: bytemuck::cast_slice(&grad_init),
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
        });
        let act_init = vec![0.0f32; (288 * n).max(4)];
        let _act_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("nedo act"),
            contents: bytemuck::cast_slice(&act_init),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let small_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("nedo small"),
            contents: bytemuck::cast_slice(&stat.small_init),
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
        });
        let state_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("nedo state"),
            contents: bytemuck::cast_slice(&stat.state_init),
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
        });
        let col_len = (2 * g + stat.collider_cap * 24).max(4);
        let col_init = vec![0.0f32; col_len];
        let colliders_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("nedo colliders"),
            contents: bytemuck::cast_slice(&col_init),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });
        let nn_params_init = NnParams {
            n: n as u32,
            g: g as u32,
            m: stat.m as u32,
            mask_update: 1,
            apply_positions: 1,
            max_log_scale: stat.max_log_scale,
            pad0: 0,
            pad1: 0,
        };
        let nn_params_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("nedo nn params"),
            contents: bytemuck::bytes_of(&nn_params_init),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let ep_init = EnergyParams::zeroed();
        let energy_params_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("nedo energy params"),
            contents: bytemuck::bytes_of(&ep_init),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let staging_bytes = ((6 * n + 3) * 4).max(16) as u64;
        let staging_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("nedo staging"),
            size: staging_bytes,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        // Bind group layouts
        let nn_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("nedo nn bgl"),
            entries: &[
                storage_entry(0, true),
                uniform_entry(1),
                storage_entry(2, true),
                storage_entry(3, false),
                storage_entry(4, false),
                storage_entry(5, false),
                storage_entry(6, false),
            ],
        });
        let nn_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nedo nn pipeline layout"),
            bind_group_layouts: &[Some(&nn_bgl)],
            immediate_size: 0,
        });
        // Separate shader modules per shared-memory footprint keep occupancy high.
        let nn_reduce_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("nedo nn reduce wgsl"),
            source: wgpu::ShaderSource::Wgsl(NN_REDUCE_WGSL.into()),
        });
        let nn_block_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("nedo nn block wgsl"),
            source: wgpu::ShaderSource::Wgsl(NN_BLOCK_WGSL.into()),
        });
        let nn_mlp_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("nedo nn mlp wgsl"),
            source: wgpu::ShaderSource::Wgsl(NN_MLP_WGSL.into()),
        });
        let nn_pipelines: [wgpu::ComputePipeline; 7] = [
            compute_pipeline(device, &nn_pl, &nn_reduce_module, "cs_reduce"),
            compute_pipeline(device, &nn_pl, &nn_block_module, "cs_encode_norm1"),
            compute_pipeline(device, &nn_pl, &nn_block_module, "cs_mean_proj_norm2"),
            compute_pipeline(device, &nn_pl, &nn_mlp_module, "cs_mlp_outnorm"),
            compute_pipeline(device, &nn_pl, &nn_block_module, "cs_dir"),
            compute_pipeline(device, &nn_pl, &nn_reduce_module, "cs_pool_scale"),
            compute_pipeline(device, &nn_pl, &nn_reduce_module, "cs_update"),
        ];

        let energy_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("nedo energy bgl"),
            entries: &[
                uniform_entry(0),
                storage_entry(1, false),
                storage_entry(2, true),
                storage_entry(3, true),
                storage_entry(4, false),
                storage_entry(5, false),
            ],
        });
        let energy_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nedo energy pipeline layout"),
            bind_group_layouts: &[Some(&energy_bgl)],
            immediate_size: 0,
        });
        let energy_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("nedo energy wgsl"),
            source: wgpu::ShaderSource::Wgsl(ENERGY_WGSL.into()),
        });
        let energy_entries = [
            "cs_predict",
            "cs_energy",
            "cs_clearance",
            "cs_clamp_stretch",
            "cs_finish",
            "cs_clearance_hard",
        ];
        let energy_vec: Vec<wgpu::ComputePipeline> = energy_entries
            .iter()
            .map(|e| compute_pipeline(device, &energy_pl, &energy_module, e))
            .collect();
        let energy_pipelines: [wgpu::ComputePipeline; 6] =
            energy_vec.try_into().ok().expect("6 energy pipelines");

        let nn_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nedo nn bg"),
            layout: &nn_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: _weights_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: nn_params_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: _ints_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: grad_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: _act_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 5, resource: small_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 6, resource: state_buf.as_entire_binding() },
            ],
        });
        let energy_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nedo energy bg"),
            layout: &energy_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: energy_params_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: state_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: _model_f32_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: _model_u32_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: colliders_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 5, resource: grad_buf.as_entire_binding() },
            ],
        });

        let el = StaticEnergyLayout {
            off_vgar: stat.off_vgar,
            off_vf_row: stat.off_vf_row,
            off_vf_faces: stat.off_vf_faces,
            off_vf_local: stat.off_vf_local,
            off_vh_row: stat.off_vh_row,
            off_vh_hinges: stat.off_vh_hinges,
            off_vh_local: stat.off_vh_local,
            off_faces: stat.off_faces,
            off_hinges: stat.off_hinges,
            off_edges: stat.off_edges,
            off_color_offsets: stat.off_color_offsets,
            off_edge_order: stat.off_edge_order,
            off_pinned: stat.off_pinned,
            off_vertex_mass: stat.off_vertex_mass,
            off_garment_mat: stat.off_garment_mat,
            off_face_area: stat.off_face_area,
            off_dm: stat.off_dm,
            off_bend_w: stat.off_bend_w,
            off_edge_len: stat.off_edge_len,
            color_count: stat.color_count,
            e_count: stat.e_count,
            h_count: stat.h_count,
            f_count: stat.f_count,
            init_mode: stat.init_mode,
        };

        let last_stats = BatchStepStats {
            submits: 0,
            passes: 0,
            passes_per_iteration: 8,
            iterations: 0,
            readbacks: 0,
            readbacks_between_iterations: 0,
            garments: g as u32,
            vertices: n as u32,
        };
        Self {
            device: device.clone(),
            queue: queue.clone(),
            _nn_bgl: nn_bgl,
            _energy_bgl: energy_bgl,
            nn_bg,
            energy_bg,
            nn_pipelines,
            energy_pipelines,
            _weights_buf,
            _ints_buf,
            grad_buf,
            _act_buf,
            small_buf,
            state_buf,
            _model_f32_buf,
            _model_u32_buf,
            colliders_buf,
            nn_params_buf,
            energy_params_buf,
            staging_buf,
            n,
            g,
            m: stat.m,
            iterations: stat.iterations,
            config: stat.config,
            max_log_scale: stat.max_log_scale,
            garment_n: stat.garment_n,
            garment_seg: stat.garment_seg,
            garment_pin_global: stat.garment_pin_global,
            collider_cap: stat.collider_cap,
            el,
            pending: false,
            last_stats,
        }
    }

    pub fn garment_count(&self) -> usize {
        self.g
    }

    pub fn vertex_count(&self) -> usize {
        self.n
    }

    pub fn iterations(&self) -> u32 {
        self.iterations
    }

    pub fn last_stats(&self) -> BatchStepStats {
        self.last_stats
    }

    /// Upload controls and submit the entire fused iteration chain in ONE command buffer.
    pub fn begin_frame(
        &mut self,
        garments: &[GpuFrameGarment],
        dt: f32,
        time: f32,
        wind: &WindField,
        physics: &PhysicsParams,
    ) -> Result<(), String> {
        if self.pending {
            return Err("NeDoHeroGpu::begin_frame called before end_frame".into());
        }
        if garments.len() != self.g {
            return Err(format!("garment count {} != batch {}", garments.len(), self.g));
        }
        if dt <= 0.0 || !dt.is_finite() {
            return Err(format!("invalid dt {dt}"));
        }
        let n = self.n;
        // Pin targets upload
        let mut pin_t = vec![0.0f32; 3 * n];
        for g in 0..self.g {
            let pins = garments[g].pin_targets;
            let pin_vs = &self.garment_pin_global[g];
            if pins.len() != pin_vs.len() {
                return Err(format!(
                    "garment {g} pin targets {} != pinned {}",
                    pins.len(),
                    pin_vs.len()
                ));
            }
            for (k, &gv) in pin_vs.iter().enumerate() {
                let p = pins[k];
                if !p.is_finite() {
                    return Err("non-finite pin target".into());
                }
                pin_t[gv as usize * 3] = p.x;
                pin_t[gv as usize * 3 + 1] = p.y;
                pin_t[gv as usize * 3 + 2] = p.z;
            }
        }
        self.queue.write_buffer(
            &self.state_buf,
            (15 * n * 4) as u64,
            bytemuck::cast_slice(&pin_t),
        );

        // Colliders upload
        let mut header = vec![0.0f32; 2 * self.g];
        let mut records: Vec<f32> = Vec::new();
        let mut total_records = 0usize;
        for g in 0..self.g {
            let cur = garments[g].colliders;
            let prev = garments[g].prev_colliders;
            header[2 * g] = (2 * self.g + records.len()) as f32;
            header[2 * g + 1] = cur.len() as f32;
            total_records += cur.len();
            for (ci, c) in cur.iter().enumerate() {
                let p = prev.get(ci).unwrap_or(c);
                records.extend_from_slice(&pack_body_collider(c));
                records.extend_from_slice(&pack_body_collider(p));
            }
        }
        if total_records > self.collider_cap {
            return Err(format!(
                "collider count {total_records} > capacity {}",
                self.collider_cap
            ));
        }
        let mut col_data = header;
        col_data.extend_from_slice(&records);
        self.queue
            .write_buffer(&self.colliders_buf, 0, bytemuck::cast_slice(&col_data));

        // Uniform updates
        let ep = self.build_energy_params(dt, time, wind, physics);
        self.queue
            .write_buffer(&self.energy_params_buf, 0, bytemuck::bytes_of(&ep));
        let nnp = NnParams {
            n: self.n as u32,
            g: self.g as u32,
            m: self.m as u32,
            mask_update: 1,
            apply_positions: 1,
            max_log_scale: self.max_log_scale,
            pad0: 0,
            pad1: 0,
        };
        self.queue
            .write_buffer(&self.nn_params_buf, 0, bytemuck::bytes_of(&nnp));

        let n_u = self.n as u32;
        let g_u = self.g as u32;
        let wg64 = n_u.div_ceil(64);
        let wg8 = n_u.div_ceil(8);
        let mut passes = 0u32;
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("nedo hero frame"),
        });
        // 1. predict
        encode_pass(&mut enc, &self.energy_pipelines[0], &self.energy_bg, wg64, 1, &mut passes);
        // 2. iterations: energy + 7 fused NN passes (8 passes/iter)
        for _ in 0..self.iterations {
            encode_pass(&mut enc, &self.energy_pipelines[1], &self.energy_bg, wg64, 1, &mut passes);
            encode_pass(&mut enc, &self.nn_pipelines[0], &self.nn_bg, 1, g_u, &mut passes); // reduce
            encode_pass(&mut enc, &self.nn_pipelines[1], &self.nn_bg, wg8, 1, &mut passes); // encode+norm1
            encode_pass(&mut enc, &self.nn_pipelines[2], &self.nn_bg, wg8, 1, &mut passes); // mean+proj+norm2
            encode_pass(&mut enc, &self.nn_pipelines[3], &self.nn_bg, wg8, 1, &mut passes); // mlp+outnorm
            encode_pass(&mut enc, &self.nn_pipelines[4], &self.nn_bg, wg8, 1, &mut passes); // dir
            encode_pass(&mut enc, &self.nn_pipelines[5], &self.nn_bg, 1, g_u, &mut passes); // pool+scale
            encode_pass(&mut enc, &self.nn_pipelines[6], &self.nn_bg, wg64, 1, &mut passes); // update
        }
        // 3. clearance + optional strain limiter + clearance
        encode_pass(&mut enc, &self.energy_pipelines[2], &self.energy_bg, wg64, 1, &mut passes);
        if self.config.enforce_stretch_clamp {
            encode_pass(&mut enc, &self.energy_pipelines[3], &self.energy_bg, g_u, 1, &mut passes);
            encode_pass(&mut enc, &self.energy_pipelines[5], &self.energy_bg, wg64, 1, &mut passes);
        }
        // 4. finish
        encode_pass(&mut enc, &self.energy_pipelines[4], &self.energy_bg, wg64, 1, &mut passes);

        // 5. stage positions + velocities for single end-of-frame readback
        let f3 = (3 * n * 4) as u64;
        enc.copy_buffer_to_buffer(&self.state_buf, 0, &self.staging_buf, 0, f3);
        enc.copy_buffer_to_buffer(&self.state_buf, (9 * n * 4) as u64, &self.staging_buf, f3, f3);
        self.queue.submit([enc.finish()]);
        self.pending = true;
        self.last_stats = BatchStepStats {
            submits: 1,
            passes,
            passes_per_iteration: 8,
            iterations: self.iterations,
            readbacks: 0,
            readbacks_between_iterations: 0,
            garments: g_u,
            vertices: n_u,
        };
        Ok(())
    }

    /// Wait for the frame's single submission, read back positions/velocities once.
    pub fn end_frame(&mut self) -> Result<Vec<GarmentFrameOut>, String> {
        if !self.pending {
            return Err("NeDoHeroGpu::end_frame called without begin_frame".into());
        }
        let data = self.map_staging(self.n * 6)?;
        self.pending = false;
        self.last_stats.readbacks = 1;
        self.last_stats.readbacks_between_iterations = 0;
        let n = self.n;
        let read_vec = |base: usize, count: usize| -> Vec<Vec3> {
            (0..count)
                .map(|i| {
                    Vec3::new(
                        data[base + i * 3],
                        data[base + i * 3 + 1],
                        data[base + i * 3 + 2],
                    )
                })
                .collect()
        };
        let positions = read_vec(0, n);
        let velocity = read_vec(3 * n, n);
        let mut out = Vec::with_capacity(self.g);
        for g in 0..self.g {
            let start = self.garment_seg[g] as usize;
            let gn = self.garment_n[g];
            out.push(GarmentFrameOut {
                positions: positions[start..start + gn].to_vec(),
                velocity: velocity[start..start + gn].to_vec(),
            });
        }
        Ok(out)
    }

    /// Convenience begin+end frame.
    pub fn step_frame(
        &mut self,
        garments: &[GpuFrameGarment],
        dt: f32,
        time: f32,
        wind: &WindField,
        physics: &PhysicsParams,
    ) -> Result<Vec<GarmentFrameOut>, String> {
        self.begin_frame(garments, dt, time, wind, physics)?;
        self.end_frame()
    }

    fn build_energy_params(
        &self,
        dt: f32,
        time: f32,
        wind: &WindField,
        physics: &PhysicsParams,
    ) -> EnergyParams {
        EnergyParams {
            n: self.n as u32,
            g: self.g as u32,
            f_count: self.el.f_count,
            h_count: self.el.h_count,
            e_count: self.el.e_count,
            init_mode: self.el.init_mode,
            stretch_sweeps: self.config.stretch_sweeps.max(1),
            color_count: self.el.color_count,
            off_vertex_mass: self.el.off_vertex_mass,
            off_garment_mat: self.el.off_garment_mat,
            off_face_area: self.el.off_face_area,
            off_dm: self.el.off_dm,
            off_bend_w: self.el.off_bend_w,
            off_edge_len: self.el.off_edge_len,
            off_vgar: self.el.off_vgar,
            off_vf_row: self.el.off_vf_row,
            off_vf_faces: self.el.off_vf_faces,
            off_vf_local: self.el.off_vf_local,
            off_vh_row: self.el.off_vh_row,
            off_vh_hinges: self.el.off_vh_hinges,
            off_vh_local: self.el.off_vh_local,
            off_faces: self.el.off_faces,
            off_hinges: self.el.off_hinges,
            off_edges: self.el.off_edges,
            off_color_offsets: self.el.off_color_offsets,
            off_edge_order: self.el.off_edge_order,
            off_pinned: self.el.off_pinned,
            pad0: 0,
            dt,
            time,
            gravity: physics.gravity,
            damping_rate: physics.damping_rate,
            aero_rho: physics.aero_rho,
            body_radius: physics.body_contact_radius,
            body_stiffness: physics.body_contact_stiffness,
            friction_eps: physics.friction_eps,
            margin: self.config.clearance_margin,
            stretch_lo: self.config.stretch_lo,
            stretch_hi: self.config.stretch_hi,
            wind_gust: wind.gust,
            wind_base_x: wind.base.x,
            wind_base_y: wind.base.y,
            wind_base_z: wind.base.z,
            wind_freq: wind.freq,
            wind_swirl: wind.swirl,
            wind_phase: wind.phase,
            margin_final: 0.0002,
            pad_f1: 0.0,
        }
    }

    fn map_staging(&self, float_count: usize) -> Result<Vec<f32>, String> {
        let slice = self.staging_buf.slice(..);
        let (tx, rx) = mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv()
            .map_err(|e| format!("map channel: {e}"))?
            .map_err(|e| format!("map error: {e:?}"))?;
        let data = slice
            .get_mapped_range()
            .map_err(|e| format!("mapped range: {e}"))?;
        let floats: Vec<f32> = data
            .chunks_exact(4)
            .take(float_count)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        drop(data);
        self.staging_buf.unmap();
        Ok(floats)
    }

    /// Run one raw LearnedOptimizer forward on the fixture graph (PyTorch parity path).
    pub fn optimizer_forward(
        &mut self,
        gradient: &[[f32; 3]],
        history: &History,
        log_scale: [f32; 3],
        mask_update: u32,
    ) -> Result<OptimizerFrameOut, String> {
        let n = self.n;
        if gradient.len() != n
            || history.last_gradient.len() != n
            || history.last_update.len() != n
        {
            return Err("optimizer_forward input length mismatch".into());
        }
        // Write gradient/history into grad_data
        let mut gd = vec![0.0f32; 15 * n];
        for v in 0..n {
            for c in 0..3 {
                gd[v * 3 + c] = gradient[v][c];
                gd[(6 * n) + v * 3 + c] = history.last_gradient[v][c];
                gd[(9 * n) + v * 3 + c] = history.last_update[v][c];
            }
        }
        self.queue
            .write_buffer(&self.grad_buf, 0, bytemuck::cast_slice(&gd));
        // Write log_scale into small at off_ls = 97 * g
        let ls_base = 97 * self.g;
        let mut small_vals = [0.0f32; 3];
        small_vals.copy_from_slice(&log_scale);
        self.queue.write_buffer(
            &self.small_buf,
            (ls_base * 4) as u64,
            bytemuck::cast_slice(&small_vals),
        );
        let nnp = NnParams {
            n: self.n as u32,
            g: self.g as u32,
            m: self.m as u32,
            mask_update,
            apply_positions: 0,
            max_log_scale: self.max_log_scale,
            pad0: 0,
            pad1: 0,
        };
        self.queue
            .write_buffer(&self.nn_params_buf, 0, bytemuck::bytes_of(&nnp));

        let n_u = self.n as u32;
        let g_u = self.g as u32;
        let wg64 = n_u.div_ceil(64);
        let wg8 = n_u.div_ceil(8);
        let mut passes = 0u32;
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("nedo optimizer parity"),
        });
        encode_pass(&mut enc, &self.nn_pipelines[0], &self.nn_bg, 1, g_u, &mut passes);
        encode_pass(&mut enc, &self.nn_pipelines[1], &self.nn_bg, wg8, 1, &mut passes);
        encode_pass(&mut enc, &self.nn_pipelines[2], &self.nn_bg, wg8, 1, &mut passes);
        encode_pass(&mut enc, &self.nn_pipelines[3], &self.nn_bg, wg8, 1, &mut passes);
        encode_pass(&mut enc, &self.nn_pipelines[4], &self.nn_bg, wg8, 1, &mut passes);
        encode_pass(&mut enc, &self.nn_pipelines[5], &self.nn_bg, 1, g_u, &mut passes);
        encode_pass(&mut enc, &self.nn_pipelines[6], &self.nn_bg, wg64, 1, &mut passes);
        // stage hist_lu (update), hist_lg (raw), log_scale
        let f3 = (3 * n * 4) as u64;
        enc.copy_buffer_to_buffer(&self.grad_buf, (9 * n * 4) as u64, &self.staging_buf, 0, f3);
        enc.copy_buffer_to_buffer(&self.grad_buf, (6 * n * 4) as u64, &self.staging_buf, f3, f3);
        enc.copy_buffer_to_buffer(
            &self.small_buf,
            (ls_base * 4) as u64,
            &self.staging_buf,
            (6 * n * 4) as u64,
            12,
        );
        self.queue.submit([enc.finish()]);
        self.last_stats = BatchStepStats {
            submits: 1,
            passes,
            passes_per_iteration: passes,
            iterations: 1,
            readbacks: 1,
            readbacks_between_iterations: 0,
            garments: g_u,
            vertices: n_u,
        };
        let data = self.map_staging(6 * n + 3)?;
        let read3 = |base: usize| -> Vec<[f32; 3]> {
            (0..n)
                .map(|v| [data[base + v * 3], data[base + v * 3 + 1], data[base + v * 3 + 2]])
                .collect()
        };
        let update = read3(0);
        let raw_gradient = read3(3 * n);
        let new_ls = [data[6 * n], data[6 * n + 1], data[6 * n + 2]];
        Ok(OptimizerFrameOut { update, raw_gradient, log_scale: new_ls })
    }
}


