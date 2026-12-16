//! W7-1A: additive / alpha blade and claw ribbon trails into the HDR scene buffer before TAA/bloom.
//! Depth-tested against the prepass depth with no depth writes, so glowing slash arcs bloom naturally and
//! never occlude or z-fight with opaque geometry.

use super::*;
use crate::shader;
use crate::skinning::{TrailRibbon, TrailVertex};
use crate::targets::{DEPTH_FORMAT, HDR_FORMAT};

struct TrailBatch {
    first_index: u32,
    index_count: u32,
    base_vertex: i32,
    additive: bool,
}

pub struct TrailPass {
    additive: wgpu::RenderPipeline,
    alpha: wgpu::RenderPipeline,
    vbuf: wgpu::Buffer,
    ibuf: wgpu::Buffer,
    vcap: u64,
    icap: u64,
    batches: Vec<TrailBatch>,
}

const TRAIL_STRIDE: u64 = std::mem::size_of::<TrailVertex>() as u64;

fn make_pipeline(device: &wgpu::Device, layouts: &BindLayouts, module: &wgpu::ShaderModule, label: &str, fs: &str, blend: wgpu::BlendState) -> wgpu::RenderPipeline {
    const ATTRS: [wgpu::VertexAttribute; 3] = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4, 2 => Float32x2];
    let bufs = [Some(wgpu::VertexBufferLayout { array_stride: TRAIL_STRIDE, step_mode: wgpu::VertexStepMode::Vertex, attributes: &ATTRS })];
    let layout = layouts.pipeline_layout(device, label, true, false, false, None);
    let targets = [color_target(HDR_FORMAT, Some(blend))];
    let primitive = wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, front_face: wgpu::FrontFace::Ccw, cull_mode: None, ..Default::default() };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: mesh_vertex_state(module, &bufs),
        primitive,
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(fragment_state(module, fs, &targets)),
        multiview_mask: None,
        cache: None,
    })
}

impl TrailPass {
    pub fn new(device: &wgpu::Device, layouts: &BindLayouts) -> Self {
        let module = shader::module(device, "trail.wgsl", shader::NO_DEFINES);
        let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
        let alpha_blend = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add };
        let additive = make_pipeline(device, layouts, &module, "trail additive", "fs_additive", wgpu::BlendState { color: add, alpha: add });
        let alpha = make_pipeline(device, layouts, &module, "trail alpha", "fs_alpha", wgpu::BlendState { color: alpha_blend, alpha: alpha_blend });
        let vcap = 256 * TRAIL_STRIDE;
        let icap = 512 * 4;
        let mk_v = |size: u64| device.create_buffer(&wgpu::BufferDescriptor { label: Some("trail vertices"), size, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let mk_i = |size: u64| device.create_buffer(&wgpu::BufferDescriptor { label: Some("trail indices"), size, usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        Self { additive, alpha, vbuf: mk_v(vcap), ibuf: mk_i(icap), vcap, icap, batches: Vec::new() }
    }

    pub fn is_empty(&self) -> bool {
        self.batches.is_empty()
    }

    /// Upload all ribbon vertices/indices for this frame (combined buffers, one draw per ribbon).
    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, ribbons: &[TrailRibbon]) {
        self.batches.clear();
        let mut verts: Vec<TrailVertex> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();
        for r in ribbons {
            if r.vertices.is_empty() || r.indices.is_empty() {
                continue;
            }
            let base_vertex = verts.len() as i32;
            let n = r.vertices.len() as u32;
            let valid: Vec<u32> = r.indices.iter().copied().filter(|&i| i < n).collect();
            if valid.is_empty() {
                continue;
            }
            let first_index = indices.len() as u32;
            verts.extend_from_slice(&r.vertices);
            indices.extend_from_slice(&valid);
            self.batches.push(TrailBatch { first_index, index_count: valid.len() as u32, base_vertex, additive: r.additive });
        }
        if verts.is_empty() {
            return;
        }
        let vneed = verts.len() as u64 * TRAIL_STRIDE;
        let ineed = indices.len() as u64 * 4;
        if vneed > self.vcap {
            let mut next = self.vcap.max(256 * TRAIL_STRIDE);
            while next < vneed {
                next *= 2;
            }
            self.vcap = next;
            self.vbuf = device.create_buffer(&wgpu::BufferDescriptor { label: Some("trail vertices"), size: next, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        }
        if ineed > self.icap {
            let mut next = self.icap.max(512 * 4);
            while next < ineed {
                next *= 2;
            }
            self.icap = next;
            self.ibuf = device.create_buffer(&wgpu::BufferDescriptor { label: Some("trail indices"), size: next, usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        }
        queue.write_buffer(&self.vbuf, 0, bytemuck::cast_slice(&verts));
        queue.write_buffer(&self.ibuf, 0, bytemuck::cast_slice(&indices));
    }

    pub fn record(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder) {
        if self.batches.is_empty() {
            return;
        }
        let t = ctx.targets;
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("trails"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &t.scene_color().view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &t.depth.view,
                depth_ops: None, // read-only depth test
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, ctx.frame_bg, &[]);
        pass.set_vertex_buffer(0, self.vbuf.slice(..));
        pass.set_index_buffer(self.ibuf.slice(..), wgpu::IndexFormat::Uint32);
        for b in &self.batches {
            pass.set_pipeline(if b.additive { &self.additive } else { &self.alpha });
            pass.draw_indexed(b.first_index..b.first_index + b.index_count, b.base_vertex, 0..1);
            ctx.counters.draw_calls += 1;
            ctx.counters.triangles += (b.index_count / 3) as u64;
            ctx.counters.instances += 1;
        }
    }
}
