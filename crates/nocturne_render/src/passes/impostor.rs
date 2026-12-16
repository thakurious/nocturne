//! GPU hemisphere octahedral impostor baker + runtime instanced pass (wave 5 W5-9a).
//!
//! Follows the Blueprint Bin guide `tree-impostor-capture--samg-coder-procthreetree`:
//! - `bake` renders every view cell of a `grid x grid` orthographic hemisphere atlas from uploaded mesh/material
//!   parts into lighting-independent albedo+alpha (sRGB) and object-space normal+AO atlases, then runs a cell-safe
//!   5x5 edge-bleed pass strictly clamped to each tile before publishing persistent textures + bind group.
//! - `record` frustum-culls runtime `ImpostorInstance`s, groups survivors by `ImpostorId` (stable order), uploads
//!   one growable instance buffer and issues one instanced draw call per active `ImpostorId`.
//!
//! The bake never touches renderer frame state (targets, history, globals, shared instance buffer or active pass
//! state); it only reads the mesh pool, material table and frame bind group and submits its own command encoder.

use super::*;
use crate::culling::Frustum;
use crate::impostor::*;
use crate::resources::MaterialTable;
use crate::shader;
use crate::targets::{DEPTH_FORMAT, HDR_FORMAT, VELOCITY_FORMAT};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;

const INSTANCE_STRIDE: u64 = 48;
const INSTANCE_ATTRS: [wgpu::VertexAttribute; 3] = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4];
const ALBEDO_ATLAS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const NORMAL_ATLAS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
struct ImpostorInstanceGpu {
    /// xyz origin, w scale.
    position: [f32; 4],
    /// xyz previous origin, w yaw.
    prev_position: [f32; 4],
    /// rgb linear tint, w fade.
    tint: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
struct ImpostorMetaUniform {
    /// xyz object-space centre, w padded radius.
    center_radius: [f32; 4],
    /// x grid, y tile_size, z yaw_rad, w alpha_cutoff.
    params: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BakePartGpu {
    rows: [[f32; 4]; 3],
    material: u32,
    cell: u32,
    flags: u32,
    alpha_cutoff: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BakeCellGpu {
    /// Column-major, matching WGSL `mat4x4f`.
    view_proj: [[f32; 4]; 4],
}

struct PartDraw {
    first_index: u32,
    index_count: u32,
    base_vertex: i32,
    double_sided: bool,
}

struct ImpostorGpu {
    meta: ImpostorMeta,
    _albedo_tex: wgpu::Texture,
    _normal_tex: wgpu::Texture,
    _meta_buf: wgpu::Buffer,
    bg: wgpu::BindGroup,
}

pub struct ImpostorPass {
    runtime_pipeline: wgpu::RenderPipeline,
    runtime_bgl: wgpu::BindGroupLayout,
    runtime_sampler: wgpu::Sampler,
    instance_buf: Option<wgpu::Buffer>,
    instance_cap: u32,
    bake_single: wgpu::RenderPipeline,
    bake_double: wgpu::RenderPipeline,
    bake_bgl: wgpu::BindGroupLayout,
    dilate_pipeline: wgpu::RenderPipeline,
    bake_sampler: wgpu::Sampler,
    impostors: Vec<Option<ImpostorGpu>>,
    cpu_instances: Vec<ImpostorInstanceGpu>,
    scratch: Vec<(usize, ImpostorInstanceGpu)>,
    frame_groups: Vec<(usize, u32, u32)>,
    /// Diagnostics (used by tests): draw calls recorded and instances drawn on the last frame.
    pub draws: u64,
    pub last_instances: u32,
}

fn rows3(m: &Mat4) -> [[f32; 4]; 3] {
    [m.row(0).to_array(), m.row(1).to_array(), m.row(2).to_array()]
}

fn make_bake_bgl(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let vf = wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT;
    let f = wgpu::ShaderStages::FRAGMENT;
    let buf = |binding, visibility| wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    };
    let tex = |binding, visibility| wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("bgl impostor bake (group 3)"),
        entries: &[
            buf(0, vf),
            buf(1, vf),
            tex(2, f),
            tex(3, f),
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: f,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 5,
                visibility: f,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    })
}

fn make_runtime_bgl(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let vf = wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT;
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("bgl impostor runtime (group 3)"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: vf,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    })
}

fn make_clamp_sampler(device: &wgpu::Device, label: &str, filter: wgpu::FilterMode) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some(label),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        mag_filter: filter,
        min_filter: filter,
        ..Default::default()
    })
}

impl ImpostorPass {
    pub fn new(device: &wgpu::Device, layouts: &BindLayouts) -> Self {
        // ---- runtime pipeline (groups 0 frame, 1 lighting, 3 private) ----
        let runtime_module = shader::module(device, "impostor.wgsl", shader::NO_DEFINES);
        let runtime_bgl = make_runtime_bgl(device);
        let runtime_layout = layouts.pipeline_layout(device, "impostor", true, true, false, Some(&runtime_bgl));
        let instance_vbuf = [Some(wgpu::VertexBufferLayout {
            array_stride: INSTANCE_STRIDE,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &INSTANCE_ATTRS,
        })];
        let runtime_targets = [color_target(HDR_FORMAT, None), color_target(VELOCITY_FORMAT, None)];
        let runtime_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("impostor"),
            layout: Some(&runtime_layout),
            vertex: wgpu::VertexState { module: &runtime_module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &instance_vbuf },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(depth_state(DEPTH_FORMAT, true, wgpu::CompareFunction::Greater)),
            multisample: Default::default(),
            fragment: Some(fragment_state(&runtime_module, "fs_main", &runtime_targets)),
            multiview_mask: None,
            cache: None,
        });
        let runtime_sampler = make_clamp_sampler(device, "impostor atlas sampler", wgpu::FilterMode::Linear);

        // ---- bake + dilation pipelines (group 0 frame, 2 material, 3 private) ----
        let bake_module = shader::module(device, "impostor_bake.wgsl", shader::NO_DEFINES);
        let bake_bgl = make_bake_bgl(device);
        let bake_layout = layouts.pipeline_layout(device, "impostor bake", true, false, true, Some(&bake_bgl));
        let mesh_bufs = mesh_vertex_buffers();
        let bake_targets = [color_target(ALBEDO_ATLAS_FORMAT, None), color_target(NORMAL_ATLAS_FORMAT, None)];
        let make_bake_pipeline = |label: &str, cull: Option<wgpu::Face>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&bake_layout),
                vertex: mesh_vertex_state(&bake_module, &mesh_bufs),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: cull,
                    ..Default::default()
                },
                depth_stencil: Some(depth_state(wgpu::TextureFormat::Depth32Float, true, wgpu::CompareFunction::Less)),
                multisample: Default::default(),
                fragment: Some(fragment_state(&bake_module, "fs_main", &bake_targets)),
                multiview_mask: None,
                cache: None,
            })
        };
        let bake_single = make_bake_pipeline("impostor bake single-sided", Some(wgpu::Face::Back));
        let bake_double = make_bake_pipeline("impostor bake double-sided", None);
        let dilate_layout = layouts.pipeline_layout(device, "impostor dilate", false, false, false, Some(&bake_bgl));
        let dilate_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("impostor dilate"),
            layout: Some(&dilate_layout),
            vertex: wgpu::VertexState { module: &bake_module, entry_point: Some("vs_dilate"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(fragment_state(&bake_module, "fs_dilate", &bake_targets)),
            multiview_mask: None,
            cache: None,
        });
        let bake_sampler = make_clamp_sampler(device, "impostor dilate sampler", wgpu::FilterMode::Linear);

        Self {
            runtime_pipeline,
            runtime_bgl,
            runtime_sampler,
            instance_buf: None,
            instance_cap: 0,
            bake_single,
            bake_double,
            bake_bgl,
            dilate_pipeline,
            bake_sampler,
            impostors: Vec::new(),
            cpu_instances: Vec::new(),
            scratch: Vec::new(),
            frame_groups: Vec::new(),
            draws: 0,
            last_instances: 0,
        }
    }

    pub fn meta(&self, id: ImpostorId) -> Option<ImpostorMeta> {
        self.impostors.get(id.0 as usize).and_then(|o| o.as_ref()).map(|g| g.meta)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn bake(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        pool: &MeshPool,
        materials: &MaterialTable,
        frame_bg: &wgpu::BindGroup,
        parts: &[ImpostorBakePart],
        desc: &ImpostorDesc,
    ) -> Result<ImpostorId, String> {
        if parts.is_empty() {
            return Err("bake_impostor: at least one ImpostorBakePart is required".into());
        }
        let d = desc.clamped();
        let grid = d.grid;
        let tile = d.tile_size;
        let atlas_dim = grid * tile;

        let mut aabb_min = Vec3::splat(f32::INFINITY);
        let mut aabb_max = Vec3::splat(f32::NEG_INFINITY);
        let mut draws = Vec::with_capacity(parts.len());
        let mut part_rows = Vec::with_capacity(parts.len());
        let mut part_materials = Vec::with_capacity(parts.len());
        let mut part_cutoffs = Vec::with_capacity(parts.len());
        let mut part_double = Vec::with_capacity(parts.len());
        for (idx, p) in parts.iter().enumerate() {
            let rec = pool.get(p.mesh).ok_or_else(|| format!("bake_impostor: invalid MeshId({}) in part {idx}", p.mesh.0))?;
            if p.material.0 >= materials.count {
                return Err(format!("bake_impostor: invalid MaterialId({}) in part {idx}", p.material.0));
            }
            if !p.local.is_finite() {
                return Err(format!("bake_impostor: non-finite local transform in part {idx}"));
            }
            let b = rec.bounds.transformed(&p.local);
            if !b.is_valid() {
                return Err(format!("bake_impostor: part {idx} has invalid bounds"));
            }
            aabb_min = aabb_min.min(b.min);
            aabb_max = aabb_max.max(b.max);
            let style = pool.material_style(p.material.0);
            let lod = &rec.lods[0];
            draws.push(PartDraw { first_index: lod.first_index, index_count: lod.index_count, base_vertex: lod.base_vertex, double_sided: style.double_sided });
            part_rows.push(rows3(&p.local));
            part_materials.push(p.material.0);
            part_cutoffs.push(style.alpha_cutoff.unwrap_or(d.alpha_cutoff));
            part_double.push(style.double_sided);
        }
        if !aabb_min.is_finite() || !aabb_max.is_finite() {
            return Err("bake_impostor: parts have no finite bounds".into());
        }
        let center = 0.5 * (aabb_min + aabb_max);
        let radius = (0.5 * (aabb_max - aabb_min)).length() * 1.04;
        let radius = if radius.is_finite() { radius.max(1e-3) } else { 1.0 };

        let n_cells = (grid * grid) as usize;
        let n_parts = parts.len();
        let mut cells_gpu: Vec<BakeCellGpu> = Vec::with_capacity(n_cells);
        for j in 0..grid {
            for i in 0..grid {
                let dir = hemisphere_capture_dir(i, j, grid, d.yaw_rad);
                let (_right, up) = capture_basis(dir);
                let eye = center + dir * (2.0 * radius);
                let view = crate::math::look_at_rh(eye, center, up);
                let proj = crate::math::orthographic_rh(-radius, radius, -radius, radius, 0.0, 4.0 * radius);
                let vp = proj * view;
                cells_gpu.push(BakeCellGpu { view_proj: vp.to_cols_array_2d() });
            }
        }
        let mut parts_gpu: Vec<BakePartGpu> = Vec::with_capacity(n_cells * n_parts);
        for cell in 0..n_cells {
            for p in 0..n_parts {
                parts_gpu.push(BakePartGpu {
                    rows: part_rows[p],
                    material: part_materials[p],
                    cell: cell as u32,
                    flags: part_double[p] as u32,
                    alpha_cutoff: part_cutoffs[p],
                });
            }
        }

        let make_tex = |label: &str, format: wgpu::TextureFormat, usage: wgpu::TextureUsages| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: atlas_dim, height: atlas_dim, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let bake_usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let final_usage = bake_usage | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST;
        let bake_albedo = make_tex("impostor bake albedo", ALBEDO_ATLAS_FORMAT, bake_usage);
        let bake_normal = make_tex("impostor bake normal", NORMAL_ATLAS_FORMAT, bake_usage);
        let bake_depth = make_tex("impostor bake depth", wgpu::TextureFormat::Depth32Float, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let final_albedo = make_tex("impostor albedo atlas", ALBEDO_ATLAS_FORMAT, final_usage);
        let final_normal = make_tex("impostor normal atlas", NORMAL_ATLAS_FORMAT, final_usage);
        let bake_albedo_view = bake_albedo.create_view(&Default::default());
        let bake_normal_view = bake_normal.create_view(&Default::default());
        let bake_depth_view = bake_depth.create_view(&Default::default());
        let final_albedo_view = final_albedo.create_view(&Default::default());
        let final_normal_view = final_normal.create_view(&Default::default());

        let cells_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("impostor bake cells"),
            contents: bytemuck::cast_slice(&cells_gpu),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let parts_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("impostor bake parts"),
            contents: bytemuck::cast_slice(&parts_gpu),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let dilate_params: [u32; 4] = [grid, tile, atlas_dim, 0];
        let dilate_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("impostor dilate params"),
            contents: bytemuck::cast_slice(&dilate_params),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        // Keep the bake pass and the dilation pass in separate group-3 bind groups: the bake pass renders INTO
        // `bake_albedo`/`bake_normal`, so those textures must not appear as sampled bindings in the same pass.
        let dummy_albedo = super::simple_2d_texture(device, "impostor dummy albedo", (1, 1), ALBEDO_ATLAS_FORMAT, wgpu::TextureUsages::TEXTURE_BINDING);
        let dummy_normal = super::simple_2d_texture(device, "impostor dummy normal", (1, 1), NORMAL_ATLAS_FORMAT, wgpu::TextureUsages::TEXTURE_BINDING);
        let dummy_albedo_view = dummy_albedo.create_view(&Default::default());
        let dummy_normal_view = dummy_normal.create_view(&Default::default());
        let bake_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("impostor bake (group 3)"),
            layout: &self.bake_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: parts_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: cells_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&dummy_albedo_view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&dummy_normal_view) },
                wgpu::BindGroupEntry { binding: 4, resource: dilate_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::Sampler(&self.bake_sampler) },
            ],
        });
        let dilate_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("impostor dilate (group 3)"),
            layout: &self.bake_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: parts_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: cells_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&bake_albedo_view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&bake_normal_view) },
                wgpu::BindGroupEntry { binding: 4, resource: dilate_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::Sampler(&self.bake_sampler) },
            ],
        });

        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("impostor bake") });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("impostor bake"),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment {
                        view: &bake_albedo_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }), store: wgpu::StoreOp::Store },
                    }),
                    Some(wgpu::RenderPassColorAttachment {
                        view: &bake_normal_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.5, g: 1.0, b: 0.5, a: 1.0 }), store: wgpu::StoreOp::Store },
                    }),
                ],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &bake_depth_view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, frame_bg, &[]);
            pass.set_bind_group(2, &materials.bind_group, &[]);
            pass.set_bind_group(3, &bake_bg, &[]);
            pass.set_vertex_buffer(0, pool.vbuf.slice(..));
            pass.set_index_buffer(pool.ibuf.slice(..), wgpu::IndexFormat::Uint32);
            let mut current_pipeline: Option<bool> = None;
            for j in 0..grid {
                for i in 0..grid {
                    let cell = (j * grid + i) as usize;
                    pass.set_viewport((i * tile) as f32, (j * tile) as f32, tile as f32, tile as f32, 0.0, 1.0);
                    pass.set_scissor_rect(i * tile, j * tile, tile, tile);
                    for (p_idx, pd) in draws.iter().enumerate() {
                        if pd.index_count == 0 {
                            continue;
                        }
                        if current_pipeline != Some(pd.double_sided) {
                            pass.set_pipeline(if pd.double_sided { &self.bake_double } else { &self.bake_single });
                            current_pipeline = Some(pd.double_sided);
                        }
                        let inst = (cell * n_parts + p_idx) as u32;
                        pass.draw_indexed(pd.first_index..pd.first_index + pd.index_count, pd.base_vertex, inst..inst + 1);
                    }
                }
            }
        }
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("impostor dilate"),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment {
                        view: &final_albedo_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }), store: wgpu::StoreOp::Store },
                    }),
                    Some(wgpu::RenderPassColorAttachment {
                        view: &final_normal_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.5, g: 1.0, b: 0.5, a: 1.0 }), store: wgpu::StoreOp::Store },
                    }),
                ],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.dilate_pipeline);
            pass.set_bind_group(3, &dilate_bg, &[]);
            pass.draw(0..3, 0..1);
        }
        queue.submit([enc.finish()]);

        let meta = ImpostorMeta {
            center,
            radius,
            grid,
            tile_size: tile,
            yaw_rad: d.yaw_rad,
            alpha_cutoff: d.alpha_cutoff,
            vram_bytes: 2 * (atlas_dim as u64) * (atlas_dim as u64) * 4,
        };
        let meta_gpu = ImpostorMetaUniform {
            center_radius: [center.x, center.y, center.z, radius],
            params: [grid as f32, tile as f32, d.yaw_rad, d.alpha_cutoff],
        };
        let meta_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("impostor meta"),
            contents: bytemuck::bytes_of(&meta_gpu),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("impostor runtime (group 3)"),
            layout: &self.runtime_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: meta_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&final_albedo_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&final_normal_view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.runtime_sampler) },
            ],
        });
        self.impostors.push(Some(ImpostorGpu { meta, _albedo_tex: final_albedo, _normal_tex: final_normal, _meta_buf: meta_buf, bg }));
        Ok(ImpostorId((self.impostors.len() - 1) as u32))
    }

    /// Draw all surviving impostors. `lighting_bg` is group 1 with binding 10 (`prepass_depth`) pointing at
    /// `targets.depth_copy`, because this pass writes `targets.depth.view`.
    pub fn record(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder, lighting_bg: &wgpu::BindGroup) {
        self.frame_groups.clear();
        self.cpu_instances.clear();
        self.last_instances = 0;
        if ctx.frame.impostors.is_empty() {
            return;
        }
        let frustum = Frustum::from_view_proj(&ctx.globals.view_proj);
        self.scratch.clear();
        for inst in ctx.frame.impostors {
            if !inst.fade.is_finite() || inst.fade.abs() <= 0.001 {
                continue;
            }
            if !inst.position.is_finite() || !inst.prev_position.is_finite() || !inst.scale.is_finite() || inst.scale <= 0.0 || !inst.yaw.is_finite() {
                continue;
            }
            let Some(Some(gpu)) = self.impostors.get(inst.impostor.0 as usize) else { continue };
            let meta = gpu.meta;
            let (s, c) = inst.yaw.sin_cos();
            let rotated = Vec3::new(meta.center.x * c + meta.center.z * s, meta.center.y, -meta.center.x * s + meta.center.z * c) * inst.scale;
            let center = inst.position + rotated;
            if !frustum.sphere_visible(center, meta.radius * inst.scale) {
                continue;
            }
            self.scratch.push((
                inst.impostor.0 as usize,
                ImpostorInstanceGpu {
                    position: [inst.position.x, inst.position.y, inst.position.z, inst.scale],
                    prev_position: [inst.prev_position.x, inst.prev_position.y, inst.prev_position.z, inst.yaw],
                    tint: [inst.tint[0], inst.tint[1], inst.tint[2], inst.fade],
                },
            ));
        }
        if self.scratch.is_empty() {
            return;
        }
        let mut group_ids: Vec<usize> = Vec::new();
        for (idx, _) in &self.scratch {
            if !group_ids.contains(idx) {
                group_ids.push(*idx);
            }
        }
        for id in group_ids {
            let first = self.cpu_instances.len() as u32;
            for (idx, rec) in &self.scratch {
                if *idx == id {
                    self.cpu_instances.push(*rec);
                }
            }
            let count = self.cpu_instances.len() as u32 - first;
            self.frame_groups.push((id, first, count));
        }
        if self.frame_groups.is_empty() {
            return;
        }

        let need = self.cpu_instances.len() as u32;
        if self.instance_buf.is_none() || self.instance_cap < need {
            let mut cap = self.instance_cap.max(64);
            while cap < need {
                cap = cap.saturating_mul(2).max(need);
            }
            self.instance_buf = Some(ctx.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("impostor instances"),
                size: cap as u64 * INSTANCE_STRIDE,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.instance_cap = cap;
        }
        let instances_buf = self.instance_buf.as_ref().expect("impostor instance buffer allocated above");
        ctx.queue.write_buffer(instances_buf, 0, bytemuck::cast_slice(&self.cpu_instances));

        // Refresh depth_copy so group 1's prepass_depth binding is legal while this pass writes live depth.
        let rs = ctx.targets.render_size;
        enc.copy_texture_to_texture(
            ctx.targets.depth.texture.as_image_copy(),
            ctx.targets.depth_copy.texture.as_image_copy(),
            wgpu::Extent3d { width: rs.0, height: rs.1, depth_or_array_layers: 1 },
        );

        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("impostors"),
            color_attachments: &[
                Some(wgpu::RenderPassColorAttachment {
                    view: &ctx.targets.hdr[0].view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                }),
                Some(wgpu::RenderPassColorAttachment {
                    view: &ctx.targets.velocity.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                }),
            ],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &ctx.targets.depth.view,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.runtime_pipeline);
        pass.set_bind_group(0, ctx.frame_bg, &[]);
        pass.set_bind_group(1, lighting_bg, &[]);
        pass.set_vertex_buffer(0, instances_buf.slice(..));
        let mut groups_drawn = 0u64;
        let mut instances_drawn = 0u32;
        for &(id, first, count) in &self.frame_groups {
            let Some(Some(gpu)) = self.impostors.get(id) else { continue };
            pass.set_bind_group(3, &gpu.bg, &[]);
            pass.draw(0..6, first..first + count);
            ctx.counters.draw_calls += 1;
            ctx.counters.triangles += 2 * count as u64;
            ctx.counters.instances += count as u64;
            groups_drawn += 1;
            instances_drawn += count;
        }
        drop(pass);
        self.draws += groups_drawn;
        self.last_instances = instances_drawn;
    }
}
