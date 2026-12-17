//! Render passes. Every pass is one file here (`<name>.rs`) with a struct, `new`, and the methods the renderer
//! calls each frame, plus (usually) a matching WGSL file in `shaders/`. Feature owners replace the BODY of their
//! pass file and WGSL file and nothing else; the shared contexts below are the only things passes see.

pub mod clouds;
pub mod clusters;
pub mod decals;
pub mod forward;
pub mod grass;
pub mod gtao;
pub mod hiz;
pub mod impostor;
pub mod particles;
pub mod post;
pub mod prepass;
pub mod shadows;
pub mod shafts;
pub mod volumetric_fog;
pub mod sky;
pub mod ssr;
pub mod taa;
pub mod ui;
pub mod water;
pub mod weather;
pub mod tracks;
pub mod trails;

use crate::culling::{CullContext, DrawBatch, MaterialVariant};
use crate::globals::GlobalsGpu;
use crate::layouts::BindLayouts;
use crate::resources::{vertex_layout, MeshPool};
use crate::settings::RenderSettings;
use crate::targets::Targets;
use crate::types::RenderFrame;

/// Draw statistics accumulated by passes through [`draw_batches`] (or by hand for non-batched draws).
#[derive(Clone, Copy, Debug, Default)]
pub struct Counters {
    pub draw_calls: u32,
    pub triangles: u64,
    pub instances: u64,
}

/// Everything a pass can read while recording. Built once per frame by the renderer.
pub struct PassCtx<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub frame: &'a RenderFrame<'a>,
    pub settings: &'a RenderSettings,
    pub targets: &'a Targets,
    pub layouts: &'a BindLayouts,
    pub pool: &'a MeshPool,
    /// Group 0: globals + instance buffer + material table.
    pub frame_bg: &'a wgpu::BindGroup,
    /// Group 1: lighting resources (shadows, lights, clusters, AO, sky LUTs).
    pub lighting_bg: &'a wgpu::BindGroup,
    /// Group 2: material texture arrays.
    pub material_bg: &'a wgpu::BindGroup,
    /// Opaque instanced draws for the main camera (frustum culled, sorted), indexing the shared instance buffer.
    pub main_batches: &'a [DrawBatch],
    /// First-person weapon draws (not culled).
    pub viewmodel_batches: &'a [DrawBatch],
    pub globals: &'a GlobalsGpu,
    /// W7-1A: skinned instance + bone palette GPU resources for the current frame.
    pub skinning: &'a crate::skinning::SkinnedGpu,
    pub counters: Counters,
}

/// Everything a pass can use in its `prepare` step (before the instance buffer is uploaded).
/// Shadow passes append their cascade batches to `cull.arena` here.
pub struct PrepareCtx<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub frame: &'a RenderFrame<'a>,
    pub settings: &'a RenderSettings,
    pub pool: &'a MeshPool,
    pub globals: &'a GlobalsGpu,
    pub cull: &'a mut CullContext,
    /// W7-1A: skinned instances prepared for this frame (used by shadow refresh decisions).
    pub skinning: &'a crate::skinning::SkinnedGpu,
}

/// Issue one `draw_indexed` per batch. Vertex/index buffers come from the shared mesh pool.
pub fn draw_batches(pass: &mut wgpu::RenderPass<'_>, pool: &MeshPool, batches: &[DrawBatch], c: &mut Counters) {
    if batches.is_empty() {
        return;
    }
    pass.set_vertex_buffer(0, pool.vbuf.slice(..));
    pass.set_index_buffer(pool.ibuf.slice(..), wgpu::IndexFormat::Uint32);
    for b in batches {
        let Some(rec) = pool.get(b.mesh) else { continue };
        let m = &rec.lods[(b.lod as usize).min(rec.lod_count.saturating_sub(1) as usize)];
        pass.draw_indexed(m.first_index..m.first_index + m.index_count, m.base_vertex, b.first_instance..b.first_instance + b.instance_count);
        c.draw_calls += 1;
        c.triangles += (m.index_count / 3) as u64 * b.instance_count as u64;
        c.instances += b.instance_count as u64;
    }
}

/// Issue skinned draws for one pipeline variant (W7-1A). `cast_shadow_only` filters to instances with flag bit 0
/// set and excludes viewmodel instances (bit 1). Each skinned instance is one indexed draw with its own buffers.
pub fn draw_skinned(pass: &mut wgpu::RenderPass<'_>, skin: &crate::skinning::SkinnedGpu, variant: MaterialVariant, cast_shadow_only: bool, c: &mut Counters) {
    if !skin.active {
        return;
    }
    for d in &skin.draws {
        if d.variant != variant {
            continue;
        }
        if cast_shadow_only && (d.flags & 1 == 0 || d.flags & 2 != 0) {
            continue;
        }
        if !cast_shadow_only && d.tint_alpha <= 0.001 {
            continue;
        }
        let Some(rec) = skin.mesh(d.mesh) else { continue };
        if rec.index_count == 0 {
            continue;
        }
        pass.set_vertex_buffer(0, rec.vbuf.slice(..));
        pass.set_vertex_buffer(1, rec.skin_vbuf.slice(..));
        pass.set_index_buffer(rec.ibuf.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..rec.index_count, 0, d.instance_index..d.instance_index + 1);
        c.draw_calls += 1;
        c.triangles += (rec.index_count / 3) as u64;
        c.instances += 1;
    }
}

/// Scene-geometry pipeline helper: the shared vertex layout, CCW front faces, back-face culling.
pub fn scene_primitive() -> wgpu::PrimitiveState {
    wgpu::PrimitiveState {
        topology: wgpu::PrimitiveTopology::TriangleList,
        front_face: wgpu::FrontFace::Ccw,
        cull_mode: Some(wgpu::Face::Back),
        ..Default::default()
    }
}

pub fn mesh_vertex_state<'a>(module: &'a wgpu::ShaderModule, buffers: &'a [Option<wgpu::VertexBufferLayout<'a>>]) -> wgpu::VertexState<'a> {
    wgpu::VertexState { module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers }
}

pub fn mesh_vertex_buffers() -> [Option<wgpu::VertexBufferLayout<'static>>; 1] {
    [Some(vertex_layout())]
}

pub fn depth_state(format: wgpu::TextureFormat, write: bool, compare: wgpu::CompareFunction) -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format,
        depth_write_enabled: Some(write),
        depth_compare: Some(compare),
        stencil: Default::default(),
        bias: Default::default(),
    }
}

pub fn color_target(format: wgpu::TextureFormat, blend: Option<wgpu::BlendState>) -> Option<wgpu::ColorTargetState> {
    Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })
}

pub fn fragment_state<'a>(module: &'a wgpu::ShaderModule, entry: &'a str, targets: &'a [Option<wgpu::ColorTargetState>]) -> wgpu::FragmentState<'a> {
    wgpu::FragmentState { module, entry_point: Some(entry), compilation_options: Default::default(), targets }
}

pub fn simple_2d_texture(device: &wgpu::Device, label: &str, size: (u32, u32), format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}
