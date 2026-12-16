//! GPU precipitation pass (wave 6 W6-4): wind-tilted rain streaks and tumbling 3D snowflakes.
//!
//! Runs right after TAA in the transparents stage, reading prepass depth and writing the HDR colour target
//! pre-exposed by `G.exposure.x`. Skipped completely (`0.00 ms`) when rain and snow intensities are zero.
//! All particle positions are generated from the instance index + time + wind in the vertex shader (toroidal
//! 24 x 16 x 24 m volume around the camera); shelter AABBs and scene depth occlude every particle.

use super::*;
use crate::shader;
use crate::targets::HDR_FORMAT;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct WeatherFx {
    target_size: [f32; 4],
    depth_scale: [f32; 4],
    rain_counts: [u32; 4],
    snow_counts: [u32; 4],
}

pub struct WeatherPass {
    layout: wgpu::BindGroupLayout,
    rain_pipeline: wgpu::RenderPipeline,
    snow_pipeline: wgpu::RenderPipeline,
    fx_buf: wgpu::Buffer,
    fx_bg: wgpu::BindGroup,
}

impl WeatherPass {
    pub fn new(device: &wgpu::Device, layouts: &BindLayouts) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("weather private (group 3)"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let pipeline_layout = layouts.pipeline_layout(device, "weather layout", true, true, false, Some(&layout));
        let module = shader::module(device, "weather.wgsl", shader::NO_DEFINES);
        let premult = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let targets = [color_target(HDR_FORMAT, Some(premult))];
        let mk = |label: &str, vs: &str, fs: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(fragment_state(&module, fs, &targets)),
                multiview_mask: None,
                cache: None,
            })
        };
        let rain_pipeline = mk("weather rain streaks", "vs_rain", "fs_rain");
        let snow_pipeline = mk("weather snowflakes", "vs_snow", "fs_snow");
        let fx_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("weather fx uniform"),
            size: std::mem::size_of::<WeatherFx>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let fx_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("weather private bg"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: fx_buf.as_entire_binding() }],
        });
        Self { layout, rain_pipeline, snow_pipeline, fx_buf, fx_bg }
    }

    /// Record the precipitation pass onto `target` (HDR, pre-exposed). Returns true if GPU work was recorded.
    pub fn record(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, target_size: (u32, u32)) -> bool {
        let rain = ctx.globals.weather.x.clamp(0.0, 1.0);
        let snow = ctx.globals.weather.y.clamp(0.0, 1.0);
        if rain <= 0.001 && snow <= 0.001 {
            return false;
        }
        let tw = target_size.0.max(1);
        let th = target_size.1.max(1);
        let rw = ctx.targets.render_size.0.max(1);
        let rh = ctx.targets.render_size.1.max(1);
        let wind_speed = (ctx.globals.wind.x * ctx.globals.wind.x + ctx.globals.wind.y * ctx.globals.wind.y).sqrt();
        // Multi-layer counts: near+far rain shells, distant drifting rain curtains (32 at moderate+ rain),
        // sweeping storm gust wisps and near+far snowflake shells.
        let rain_near = if rain > 0.001 { ((rain * 2560.0).ceil() as u32).clamp(1, 2560) } else { 0 };
        let rain_far = if rain > 0.001 { ((rain * 1280.0).ceil() as u32).clamp(1, 1280) } else { 0 };
        let curtains = if rain > 0.12 { ((rain * 32.0).ceil() as u32).clamp(1, 32) } else { 0 };
        let wisp_drive = rain.max(snow).max((wind_speed - 3.0) / 8.0);
        let wisps = if wisp_drive > 0.2 && wind_speed > 3.2 { ((wisp_drive * 32.0).ceil() as u32).clamp(1, 32) } else { 0 };
        let rain_count = rain_near + rain_far + curtains + wisps;
        let snow_near = if snow > 0.001 { ((snow * 4096.0).ceil() as u32).clamp(1, 4096) } else { 0 };
        let snow_far = if snow > 0.001 { ((snow * 2560.0).ceil() as u32).clamp(1, 2560) } else { 0 };
        let snow_count = snow_near + snow_far;
        let fx = WeatherFx {
            target_size: [tw as f32, th as f32, 1.0 / tw as f32, 1.0 / th as f32],
            depth_scale: [rw as f32 / tw as f32, rh as f32 / th as f32, 0.0, 0.0],
            rain_counts: [rain_near, rain_far, curtains, wisps],
            snow_counts: [snow_near, snow_far, 0, 0],
        };
        ctx.queue.write_buffer(&self.fx_buf, 0, bytemuck::bytes_of(&fx));

        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("weather precipitation"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if rain_count > 0 {
            pass.set_pipeline(&self.rain_pipeline);
            pass.set_bind_group(0, ctx.frame_bg, &[]);
            pass.set_bind_group(1, ctx.lighting_bg, &[]);
            pass.set_bind_group(3, &self.fx_bg, &[]);
            pass.draw(0..6, 0..rain_count);
            ctx.counters.draw_calls += 1;
            ctx.counters.triangles += rain_count as u64 * 2;
        }
        if snow_count > 0 {
            pass.set_pipeline(&self.snow_pipeline);
            pass.set_bind_group(0, ctx.frame_bg, &[]);
            pass.set_bind_group(1, ctx.lighting_bg, &[]);
            pass.set_bind_group(3, &self.fx_bg, &[]);
            pass.draw(0..6, 0..snow_count);
            ctx.counters.draw_calls += 1;
            ctx.counters.triangles += snow_count as u64 * 2;
        }
        let _ = &self.layout;
        true
    }
}
