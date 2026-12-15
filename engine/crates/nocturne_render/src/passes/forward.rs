//! Opaque forward PBR pass into the HDR target. Depth-EQUAL against the prepass (read-only depth).
//! OWNER: render foundation. Shader: shaders/forward.wgsl, which calls the hook functions living in
//! shadow_sampling.wgsl / local_lights.wgsl / ambient.wgsl. Feature owners change those files, not this one.

use super::*;
use crate::culling::{batches_for_variant, MaterialVariant};
use crate::shader;
use crate::targets::{DEPTH_FORMAT, HDR_FORMAT};

pub struct ForwardPass {
    /// Indexed by `MaterialVariant`: opaque, cut-out, two-sided, cut-out two-sided.
    pipelines: [wgpu::RenderPipeline; 4],
}

fn make_forward_pipeline(device: &wgpu::Device, layouts: &BindLayouts, module: &wgpu::ShaderModule, label: &str, cull_back: bool) -> wgpu::RenderPipeline {
    let layout = layouts.pipeline_layout(device, label, true, true, true, None);
    let bufs = mesh_vertex_buffers();
    let targets = [color_target(HDR_FORMAT, None)];
    let mut primitive = scene_primitive();
    if !cull_back {
        primitive.cull_mode = None;
    }
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: mesh_vertex_state(module, &bufs),
        primitive,
        depth_stencil: Some(depth_state(DEPTH_FORMAT, false, wgpu::CompareFunction::Equal)),
        multisample: Default::default(),
        fragment: Some(fragment_state(module, "fs_main", &targets)),
        multiview_mask: None,
        cache: None,
    })
}

impl ForwardPass {
    pub fn new(device: &wgpu::Device, layouts: &BindLayouts) -> Self {
        let opaque = shader::module(device, "forward.wgsl", shader::NO_DEFINES);
        let cutout = shader::module(device, "forward.wgsl", &[("FOLIAGE_CUTOUT", "1")]);
        let two_sided = shader::module(device, "forward.wgsl", &[("FOLIAGE_TWO_SIDED", "1")]);
        let cutout_two_sided = shader::module(device, "forward.wgsl", &[("FOLIAGE_CUTOUT", "1"), ("FOLIAGE_TWO_SIDED", "1")]);
        let pipelines = [
            make_forward_pipeline(device, layouts, &opaque, "forward", true),
            make_forward_pipeline(device, layouts, &cutout, "forward cutout", true),
            make_forward_pipeline(device, layouts, &two_sided, "forward two-sided", false),
            make_forward_pipeline(device, layouts, &cutout_two_sided, "forward cutout two-sided", false),
        ];
        Self { pipelines }
    }

    pub fn record(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder) {
        let t = ctx.targets;
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("forward"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &t.scene_color().view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &t.depth.view,
                depth_ops: None, // read-only
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, ctx.frame_bg, &[]);
        pass.set_bind_group(1, ctx.lighting_bg, &[]);
        pass.set_bind_group(2, ctx.material_bg, &[]);
        for variant in MaterialVariant::ALL {
            let main = batches_for_variant(ctx.main_batches, variant);
            let vm = batches_for_variant(ctx.viewmodel_batches, variant);
            if main.is_empty() && vm.is_empty() {
                continue;
            }
            pass.set_pipeline(&self.pipelines[variant as usize]);
            draw_batches(&mut pass, ctx.pool, main, &mut ctx.counters);
            draw_batches(&mut pass, ctx.pool, vm, &mut ctx.counters);
        }
    }
}
