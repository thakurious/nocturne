//! Prepass: depth (reverse-Z, clear 0) + world geometric normal/roughness + screen-space velocity, at render resolution.
//! OWNER: render foundation. Shader: shaders/prepass.wgsl (group 0 only: no textures, cheap).
//! Velocity uses current/previous UNJITTERED view-projection and current/previous object transforms.

use super::*;
use crate::culling::{batches_for_variant, MaterialVariant};
use crate::shader;
use crate::skinning::skinned_vertex_buffers;
use crate::targets::{DEPTH_FORMAT, NORMAL_FORMAT, VELOCITY_FORMAT};

pub struct PrepassPass {
    /// Indexed by `MaterialVariant`: opaque, cut-out, two-sided, cut-out two-sided.
    pipelines: [wgpu::RenderPipeline; 4],
    /// W7-1A: SKINNED pipeline variants (opaque, cut-out, two-sided, cut-out two-sided).
    skinned_pipelines: [wgpu::RenderPipeline; 4],
}

fn make_prepass_pipeline(
    device: &wgpu::Device,
    layouts: &BindLayouts,
    module: &wgpu::ShaderModule,
    label: &str,
    cull_back: bool,
    with_material: bool,
) -> wgpu::RenderPipeline {
    let layout = layouts.pipeline_layout(device, label, true, false, with_material, None);
    let bufs = mesh_vertex_buffers();
    let targets = [color_target(NORMAL_FORMAT, None), color_target(VELOCITY_FORMAT, None)];
    let mut primitive = scene_primitive();
    if !cull_back {
        primitive.cull_mode = None;
    }
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: mesh_vertex_state(module, &bufs),
        primitive,
        depth_stencil: Some(depth_state(DEPTH_FORMAT, true, wgpu::CompareFunction::Greater)),
        multisample: Default::default(),
        fragment: Some(fragment_state(module, "fs_main", &targets)),
        multiview_mask: None,
        cache: None,
    })
}

fn make_skinned_prepass_pipeline(
    device: &wgpu::Device,
    layouts: &BindLayouts,
    skin_layout: &wgpu::BindGroupLayout,
    module: &wgpu::ShaderModule,
    label: &str,
    cull_back: bool,
    with_material: bool,
) -> wgpu::RenderPipeline {
    let layout = layouts.pipeline_layout(device, label, true, false, with_material, Some(skin_layout));
    let bufs = skinned_vertex_buffers();
    let targets = [color_target(NORMAL_FORMAT, None), color_target(VELOCITY_FORMAT, None)];
    let mut primitive = scene_primitive();
    if !cull_back {
        primitive.cull_mode = None;
    }
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: mesh_vertex_state(module, &bufs),
        primitive,
        depth_stencil: Some(depth_state(DEPTH_FORMAT, true, wgpu::CompareFunction::Greater)),
        multisample: Default::default(),
        fragment: Some(fragment_state(module, "fs_main", &targets)),
        multiview_mask: None,
        cache: None,
    })
}

impl PrepassPass {
    pub fn new(device: &wgpu::Device, layouts: &BindLayouts, skin_layout: &wgpu::BindGroupLayout) -> Self {
        let opaque = shader::module(device, "prepass.wgsl", shader::NO_DEFINES);
        let cutout = shader::module(device, "prepass.wgsl", &[("CUTOUT", "1")]);
        let pipelines = [
            make_prepass_pipeline(device, layouts, &opaque, "prepass", true, false),
            make_prepass_pipeline(device, layouts, &cutout, "prepass cutout", true, true),
            make_prepass_pipeline(device, layouts, &opaque, "prepass two-sided", false, false),
            make_prepass_pipeline(device, layouts, &cutout, "prepass cutout two-sided", false, true),
        ];
        let skinned_opaque = shader::module(device, "prepass.wgsl", &[("SKINNED", "1")]);
        let skinned_cutout = shader::module(device, "prepass.wgsl", &[("SKINNED", "1"), ("CUTOUT", "1")]);
        let skinned_pipelines = [
            make_skinned_prepass_pipeline(device, layouts, skin_layout, &skinned_opaque, "prepass skinned", true, false),
            make_skinned_prepass_pipeline(device, layouts, skin_layout, &skinned_cutout, "prepass skinned cutout", true, true),
            make_skinned_prepass_pipeline(device, layouts, skin_layout, &skinned_opaque, "prepass skinned two-sided", false, false),
            make_skinned_prepass_pipeline(device, layouts, skin_layout, &skinned_cutout, "prepass skinned cutout two-sided", false, true),
        ];
        Self { pipelines, skinned_pipelines }
    }

    pub fn record(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder) {
        let t = ctx.targets;
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("prepass"),
            color_attachments: &[
                Some(wgpu::RenderPassColorAttachment {
                    view: &t.normal_rough.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.0, g: 1.0, b: 0.0, a: 1.0 }), store: wgpu::StoreOp::Store },
                }),
                Some(wgpu::RenderPassColorAttachment {
                    view: &t.velocity.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                }),
            ],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &t.depth.view,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        for variant in MaterialVariant::ALL {
            let main = batches_for_variant(ctx.main_batches, variant);
            let vm = batches_for_variant(ctx.viewmodel_batches, variant);
            let has_regular = !main.is_empty() || !vm.is_empty();
            let has_skinned = ctx.skinning.active && ctx.skinning.has_variant(variant);
            if !has_regular && !has_skinned {
                continue;
            }
            pass.set_bind_group(0, ctx.frame_bg, &[]);
            if has_regular {
                pass.set_pipeline(&self.pipelines[variant as usize]);
                if variant.is_cutout() {
                    pass.set_bind_group(2, ctx.material_bg, &[]);
                }
                draw_batches(&mut pass, ctx.pool, main, &mut ctx.counters);
                draw_batches(&mut pass, ctx.pool, vm, &mut ctx.counters);
            }
            if has_skinned {
                if let Some(bg) = ctx.skinning.skin_bg.as_ref() {
                    pass.set_pipeline(&self.skinned_pipelines[variant as usize]);
                    pass.set_bind_group(3, bg, &[]);
                    if variant.is_cutout() {
                        pass.set_bind_group(2, ctx.material_bg, &[]);
                    }
                    draw_skinned(&mut pass, ctx.skinning, variant, false, &mut ctx.counters);
                }
            }
        }
    }
}
