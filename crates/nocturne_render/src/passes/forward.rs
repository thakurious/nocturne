//! Opaque forward PBR pass into the HDR target. Depth-EQUAL against the prepass (read-only depth).
//! OWNER: render foundation. Shader: shaders/forward.wgsl, which calls the hook functions living in
//! shadow_sampling.wgsl / local_lights.wgsl / ambient.wgsl. Feature owners change those files, not this one.

use super::*;
use crate::culling::{batches_for_variant, MaterialVariant};
use crate::shader;
use crate::skinning::skinned_vertex_buffers;
use crate::targets::{DEPTH_FORMAT, HDR_FORMAT, SSR_NORMAL_FORMAT};

pub struct ForwardPass {
    /// Indexed by `MaterialVariant`: opaque, cut-out, two-sided, cut-out two-sided.
    pipelines: [wgpu::RenderPipeline; 4],
    /// W7-1A: SKINNED pipeline variants (opaque, cut-out, two-sided, cut-out two-sided).
    skinned_pipelines: [wgpu::RenderPipeline; 4],
}

fn make_forward_pipeline(device: &wgpu::Device, layouts: &BindLayouts, module: &wgpu::ShaderModule, label: &str, cull_back: bool) -> wgpu::RenderPipeline {
    let layout = layouts.pipeline_layout(device, label, true, true, true, None);
    let bufs = mesh_vertex_buffers();
    let targets = [color_target(HDR_FORMAT, None), color_target(SSR_NORMAL_FORMAT, None)];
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

fn make_skinned_forward_pipeline(device: &wgpu::Device, layouts: &BindLayouts, skin_layout: &wgpu::BindGroupLayout, module: &wgpu::ShaderModule, label: &str, cull_back: bool) -> wgpu::RenderPipeline {
    let layout = layouts.pipeline_layout(device, label, true, true, true, Some(skin_layout));
    let bufs = skinned_vertex_buffers();
    let targets = [color_target(HDR_FORMAT, None), color_target(SSR_NORMAL_FORMAT, None)];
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
    pub fn new(device: &wgpu::Device, layouts: &BindLayouts, skin_layout: &wgpu::BindGroupLayout) -> Self {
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
        let sk_opaque = shader::module(device, "forward.wgsl", &[("SKINNED", "1")]);
        let sk_cutout = shader::module(device, "forward.wgsl", &[("SKINNED", "1"), ("FOLIAGE_CUTOUT", "1")]);
        let sk_two = shader::module(device, "forward.wgsl", &[("SKINNED", "1"), ("FOLIAGE_TWO_SIDED", "1")]);
        let sk_cut_two = shader::module(device, "forward.wgsl", &[("SKINNED", "1"), ("FOLIAGE_CUTOUT", "1"), ("FOLIAGE_TWO_SIDED", "1")]);
        let skinned_pipelines = [
            make_skinned_forward_pipeline(device, layouts, skin_layout, &sk_opaque, "forward skinned", true),
            make_skinned_forward_pipeline(device, layouts, skin_layout, &sk_cutout, "forward skinned cutout", true),
            make_skinned_forward_pipeline(device, layouts, skin_layout, &sk_two, "forward skinned two-sided", false),
            make_skinned_forward_pipeline(device, layouts, skin_layout, &sk_cut_two, "forward skinned cutout two-sided", false),
        ];
        Self { pipelines, skinned_pipelines }
    }

    pub fn record(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder) {
        let t = ctx.targets;
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("forward"),
            color_attachments: &[
                Some(wgpu::RenderPassColorAttachment {
                    view: &t.scene_color().view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                }),
                // MRT: world normal + final (post-wetness/puddle) roughness for the SSR pass. Cleared to
                // roughness 1 (alpha) so pixels not written by forward never trigger reflection marching.
                Some(wgpu::RenderPassColorAttachment {
                    view: &t.ssr_normal_rough.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.5, g: 0.5, b: 0.5, a: 1.0 }),
                        store: wgpu::StoreOp::Store,
                    },
                }),
            ],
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
            let has_regular = !main.is_empty() || !vm.is_empty();
            let has_skinned = ctx.skinning.active && ctx.skinning.has_variant(variant);
            if !has_regular && !has_skinned {
                continue;
            }
            if has_regular {
                pass.set_pipeline(&self.pipelines[variant as usize]);
                draw_batches(&mut pass, ctx.pool, main, &mut ctx.counters);
                draw_batches(&mut pass, ctx.pool, vm, &mut ctx.counters);
            }
            if has_skinned {
                if let Some(bg) = ctx.skinning.skin_bg.as_ref() {
                    pass.set_pipeline(&self.skinned_pipelines[variant as usize]);
                    pass.set_bind_group(3, bg, &[]);
                    draw_skinned(&mut pass, ctx.skinning, variant, false, &mut ctx.counters);
                }
            }
        }
    }
}
