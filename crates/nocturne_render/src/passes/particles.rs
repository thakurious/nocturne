//! Transparents, part 1: debug lines and particle sprites. Decals live in `passes/decals.rs` (drawn first, since
//! they modify the look of the opaque surfaces underneath). OWNER: particles/FX engineer.
//!
//! Step 9 used to run before TAA; wave 3 moves it to run AFTER the TAA resolve (docs/WAVE3.md section 7: still
//! HDR, pre-exposed, depth-tested against the prepass depth). Two consequences, both handled here and explained
//! in `shaders/particles.wgsl`'s header:
//!  - Sprites are positioned with the UNJITTERED `view_proj_nj` (the TAA output they draw into is the resolved,
//!    unjittered image); using the jittered matrix would offset every sprite by the sub-pixel jitter each frame
//!    and shimmer at its edges.
//!  - The prepass depth they test against WAS rendered with the jittered projection, and (under dynamic
//!    resolution / temporal upscaling) can be a different size than the buffer we are compositing into. Both are
//!    reconciled with a SOFT depth comparison in view-space linear distance (jitter does not move depth, only
//!    screen x/y, by sub-pixel amounts far smaller than the softness fade) plus a per-frame `FX.depth_scale` that
//!    maps a target pixel onto a prepass-depth texel regardless of the two buffers' relative size.
//!
//! Particles are vertex-pulled (no vertex/index buffer): a per-particle storage buffer plus `@builtin(vertex_index)`
//! build the quad in `particles.wgsl`. Three families, each depth-sorted back-to-front on the CPU before upload:
//!  1. SOFT LAYER (kind `Smoke`, shape 0: smoke, dust, fire body): volumetric sphere impostors drawn into a
//!     HALF-RESOLUTION premultiplied target, then composited onto the frame with a depth-aware upsample (the
//!     overlapping large puffs are where all the fill-rate goes; half resolution is 4x cheaper and they are low
//!     frequency by construction).
//!  2. Solid debris chips (kind `Smoke`, other shapes), premultiplied alpha, full resolution.
//!  3. Additive glow / flash / ring / spark / tracer (kinds `Additive`, `Stretched`), full resolution.

use super::*;
use crate::shader;
use crate::targets::HDR_FORMAT;
use crate::types::{ParticleKind, ParticleSprite};
use bytemuck::{Pod, Zeroable};
use glam::Vec3;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LineVertex {
    pos: [f32; 3],
    _pad: f32,
    color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ParticleGpu {
    pos_size: [f32; 4],
    color: [f32; 4],
    axis_len: [f32; 4],
    rot_soft_kind_shape: [f32; 4],
    seed_misc: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FxParams {
    target_size: [f32; 4],
    depth_scale: [f32; 4],
    soft_size: [f32; 4],
    soft_depth_scale: [f32; 4],
    /// The strongest nearby point lights, shaded onto smoke directly (not through the cluster grid, whose 60 px tiles
    /// and shared index lists showed up as blocks on bright puffs): `lights[2 i]` = xyz position, w radius;
    /// `lights[2 i + 1]` = rgb colour * intensity. `soft_depth_scale.w` holds the count.
    lights: [[f32; 4]; 2 * FX_LIGHTS],
}
const FX_LIGHTS: usize = 8;

/// Soft layer (half resolution) render target.
struct SoftTarget {
    size: (u32, u32),
    view: wgpu::TextureView,
    _tex: wgpu::Texture,
}

/// Soft-layer pixels shaded per frame (overdraw included) the pass aims at; beyond it the layer drops resolution.
const SOFT_FILL_BUDGET: f32 = 0.55e6;
const NOISE_N: usize = 64;
const GRAD_K: f32 = 3.0;

pub struct ParticlesPass {
    line_pipeline: wgpu::RenderPipeline,
    line_buf: wgpu::Buffer,
    line_cap: u64,
    scratch_lines: Vec<LineVertex>,

    sprite_layout: wgpu::BindGroupLayout,
    soft_pipeline: wgpu::RenderPipeline,
    composite_pipeline: wgpu::RenderPipeline,
    alpha_pipeline: wgpu::RenderPipeline,
    additive_pipeline: wgpu::RenderPipeline,
    fx_params: wgpu::Buffer,
    particle_buf: wgpu::Buffer,
    particle_cap: u64,
    sprite_bg: Option<wgpu::BindGroup>,
    /// Same bindings with a 1x1 stand-in at binding 4: the soft layer cannot sample the target it renders into.
    soft_pass_bg: Option<wgpu::BindGroup>,
    dummy_view: wgpu::TextureView,
    _dummy_tex: wgpu::Texture,
    noise_tex: wgpu::Texture,
    noise_view: wgpu::TextureView,
    noise_sampler: wgpu::Sampler,
    noise_uploaded: bool,
    soft: Option<SoftTarget>,
    /// Last frame's estimate (soft-layer fill in full-resolution pixels, chosen divisor) for tools / benches.
    pub last_soft_fill: f32,
    pub last_soft_scale: u32,
    scratch_soft: Vec<(f32, ParticleGpu)>,
    scratch_alpha: Vec<(f32, ParticleGpu)>,
    scratch_additive: Vec<(f32, ParticleGpu)>,
    upload: Vec<ParticleGpu>,
}

fn storage_entry(binding: u32, vis: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: vis, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None }, count: None }
}
fn uniform_entry(binding: u32, vis: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: vis, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None }
}

impl ParticlesPass {
    pub fn new(device: &wgpu::Device, layouts: &BindLayouts) -> Self {
        let module = shader::module(device, "lines.wgsl", shader::NO_DEFINES);
        let layout = layouts.pipeline_layout(device, "lines layout", true, false, false, None);
        let attrs = [
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 0 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 16, shader_location: 1 },
        ];
        let bufs = [Some(wgpu::VertexBufferLayout { array_stride: 32, step_mode: wgpu::VertexStepMode::Vertex, attributes: &attrs })];
        let line_targets = [color_target(HDR_FORMAT, None)];
        let line_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("debug lines"),
            layout: Some(&layout),
            vertex: mesh_vertex_state(&module, &bufs),
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::LineList, ..Default::default() },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(fragment_state(&module, "fs_main", &line_targets)),
            multiview_mask: None,
            cache: None,
        });
        let line_cap = 4096;
        let line_buf = Self::make_line_buf(device, line_cap);

        let vf = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let fr = wgpu::ShaderStages::FRAGMENT;
        let sprite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("particles private (group 3)"),
            entries: &[
                uniform_entry(0, vf),
                storage_entry(1, vf),
                crate::layouts::float_tex(2, fr, wgpu::TextureViewDimension::D3),
                wgpu::BindGroupLayoutEntry { binding: 3, visibility: fr, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
                crate::layouts::float_tex(4, fr, wgpu::TextureViewDimension::D2),
            ],
        });
        let sprite_module = shader::module(device, "particles.wgsl", shader::NO_DEFINES);
        let sprite_pl = layouts.pipeline_layout(device, "particles layout", true, true, false, Some(&sprite_layout));
        let premult = wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add },
        };
        let additive_blend = wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
        };
        let mk = |label: &str, vs: &str, fs: &str, blend: wgpu::BlendState| {
            let targets = [color_target(HDR_FORMAT, Some(blend))];
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&sprite_pl),
                vertex: wgpu::VertexState { module: &sprite_module, entry_point: Some(vs), compilation_options: Default::default(), buffers: &[] },
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(fragment_state(&sprite_module, fs, &targets)),
                multiview_mask: None,
                cache: None,
            })
        };
        let soft_pipeline = mk("particle soft layer (half res)", "vs_main", "fs_volume", premult);
        let composite_pipeline = mk("particle soft composite", "vs_full", "fs_composite", premult);
        let alpha_pipeline = mk("particle chips (premultiplied)", "vs_main", "fs_main", premult);
        let additive_pipeline = mk("particle sprites (additive)", "vs_main", "fs_main", additive_blend);
        let fx_params = device.create_buffer(&wgpu::BufferDescriptor { label: Some("particles fx params"), size: std::mem::size_of::<FxParams>() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let particle_cap = 4096u64;
        let particle_buf = Self::make_particle_buf(device, particle_cap);
        let noise_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("particle noise volume"),
            size: wgpu::Extent3d { width: NOISE_N as u32, height: NOISE_N as u32, depth_or_array_layers: NOISE_N as u32 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let noise_view = noise_tex.create_view(&Default::default());
        let dummy_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("particle soft dummy"),
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HDR_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let dummy_view = dummy_tex.create_view(&Default::default());
        let noise_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("particle noise sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            line_pipeline,
            line_buf,
            line_cap,
            scratch_lines: Vec::new(),
            sprite_layout,
            soft_pipeline,
            composite_pipeline,
            alpha_pipeline,
            additive_pipeline,
            fx_params,
            particle_buf,
            particle_cap,
            sprite_bg: None,
            soft_pass_bg: None,
            dummy_view,
            _dummy_tex: dummy_tex,
            noise_tex,
            noise_view,
            noise_sampler,
            noise_uploaded: false,
            soft: None,
            last_soft_fill: 0.0,
            last_soft_scale: 2,
            scratch_soft: Vec::new(),
            scratch_alpha: Vec::new(),
            scratch_additive: Vec::new(),
            upload: Vec::new(),
        }
    }

    fn make_line_buf(device: &wgpu::Device, verts: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor { label: Some("debug line vertices"), size: verts * 32, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })
    }
    fn make_particle_buf(device: &wgpu::Device, n: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor { label: Some("particle instances"), size: n * std::mem::size_of::<ParticleGpu>() as u64, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })
    }

    fn to_gpu(p: &ParticleSprite) -> ParticleGpu {
        let shape_lit = (p.shape & 0x7F) | if p.lit { 0x80 } else { 0 };
        ParticleGpu {
            pos_size: [p.pos.x, p.pos.y, p.pos.z, p.size.max(0.001)],
            color: p.color,
            axis_len: [p.axis.x, p.axis.y, p.axis.z, p.length],
            rot_soft_kind_shape: [p.rotation, p.softness, p.kind as u8 as f32, shape_lit as f32],
            seed_misc: [(p.seed & 0x00FF_FFFF) as f32, p.age.clamp(0.0, 1.0), p.heat, p.density],
        }
    }

    /// The `FX_LIGHTS` most relevant point lights for shading smoke: highest intensity relative to distance from the camera.
    fn pick_lights(ctx: &PassCtx, camera_pos: Vec3, out: &mut [[f32; 4]; 2 * FX_LIGHTS]) -> usize {
        let mut cand: Vec<(f32, &crate::types::Light)> = Vec::new();
        for l in ctx.frame.lights {
            if matches!(l.kind, crate::types::LightKind::Point) && l.radius > 0.0 && l.intensity > 0.5 {
                let d = (l.pos - camera_pos).length().max(3.0);
                if d < l.radius + 40.0 {
                    cand.push((l.intensity / (d * d), l));
                }
            }
        }
        cand.sort_by(|a, b| b.0.total_cmp(&a.0));
        let n = cand.len().min(FX_LIGHTS);
        for (i, (_, l)) in cand.iter().take(n).enumerate() {
            out[2 * i] = [l.pos.x, l.pos.y, l.pos.z, l.radius];
            out[2 * i + 1] = [l.color[0] * l.intensity, l.color[1] * l.intensity, l.color[2] * l.intensity, 0.0];
        }
        n
    }

    /// Resolution divisor for this frame's soft layer: 2 (half), 3 or 4, so that the estimated number of soft-layer
    /// pixels shaded (sum of the puffs' projected areas, overdraw included) stays within `SOFT_FILL_BUDGET`.
    fn pick_soft_scale(&mut self, ctx: &PassCtx, target_size: (u32, u32), camera_pos: Vec3, camera_fwd: Vec3) -> u32 {
        let tan_y = (ctx.frame.camera.fov_y * 0.5).tan().max(0.05);
        let px_per_m = target_size.1 as f32 / (2.0 * tan_y);
        let mut fill = 0.0f32;
        for p in ctx.frame.particles {
            if p.kind == ParticleKind::Smoke && p.shape == 0 {
                let d = (p.pos - camera_pos).dot(camera_fwd).max(0.4);
                let diam = (p.size * px_per_m / d).min(target_size.1 as f32 * 1.6);
                fill += 0.55 * diam * diam;
            }
        }
        self.last_soft_fill = fill;
        let mut scale = 2u32;
        while scale < 4 && fill / (scale * scale) as f32 > SOFT_FILL_BUDGET {
            scale += 1;
        }
        self.last_soft_scale = scale;
        if std::env::var_os("NOCTURNE_FX_LOG").is_some() {
            eprintln!("[fx] soft layer: fill {:.2} M px (full res), divisor {}", fill / 1e6, scale);
        }
        scale
    }

    /// Worst case guard: when even the quarter-resolution layer would shade more than the budget, drop the puffs that
    /// buy the least opacity per pixel (thin, old, huge dust) until it fits.
    fn cull_soft(&mut self, ctx: &PassCtx, target_size: (u32, u32), scale: u32) {
        if scale < 4 {
            return;
        }
        let tan_y = (ctx.frame.camera.fov_y * 0.5).tan().max(0.05);
        let px_per_m = target_size.1 as f32 / (2.0 * tan_y);
        let cap = SOFT_FILL_BUDGET * 16.0;
        let cost = |d: f32, g: &ParticleGpu| {
            let diam = (g.pos_size[3] * px_per_m / d.max(0.4)).min(target_size.1 as f32 * 1.6);
            0.55 * diam * diam
        };
        let total: f32 = self.scratch_soft.iter().map(|(d, g)| cost(*d, g)).sum();
        if total <= cap {
            return;
        }
        // importance = opacity * density per unit cost; drop the lowest first
        let mut order: Vec<(f32, usize)> = self.scratch_soft.iter().enumerate().map(|(i, (d, g))| ((g.color[3] * g.seed_misc[3] + 0.05 * g.seed_misc[2]) / cost(*d, g).max(1.0), i)).collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut drop = vec![false; self.scratch_soft.len()];
        let mut left = total;
        for (_, i) in order {
            if left <= cap {
                break;
            }
            left -= cost(self.scratch_soft[i].0, &self.scratch_soft[i].1);
            drop[i] = true;
        }
        let mut k = 0;
        self.scratch_soft.retain(|_| {
            k += 1;
            !drop[k - 1]
        });
    }

    /// Step 9a (after decals): debug lines, then particle sprites. `target`/`target_size` is the post-TAA buffer.
    pub fn record(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, target_size: (u32, u32), camera_pos: Vec3, camera_fwd: Vec3) {
        let render_size = ctx.targets.render_size;
        // The soft layer is allocated at half resolution; when the puffs on screen would cover a lot of it, the frame
        // renders into a smaller region of the same texture (third or quarter resolution). Smoke is low frequency;
        // the depth-aware composite keeps the silhouettes against solid objects.
        let soft_alloc = ((target_size.0 + 1) / 2, (target_size.1 + 1) / 2);
        let scale = self.pick_soft_scale(ctx, target_size, camera_pos, camera_fwd);
        let soft_size = (((target_size.0 + scale - 1) / scale).max(1), ((target_size.1 + scale - 1) / scale).max(1));
        let fx = FxParams {
            target_size: [target_size.0 as f32, target_size.1 as f32, 1.0 / target_size.0.max(1) as f32, 1.0 / target_size.1.max(1) as f32],
            depth_scale: [render_size.0 as f32 / target_size.0.max(1) as f32, render_size.1 as f32 / target_size.1.max(1) as f32, 0.0, 0.0],
            soft_size: [soft_size.0 as f32, soft_size.1 as f32, 1.0 / soft_size.0.max(1) as f32, 1.0 / soft_size.1.max(1) as f32],
            soft_depth_scale: [render_size.0 as f32 / soft_size.0.max(1) as f32, render_size.1 as f32 / soft_size.1.max(1) as f32, 0.0, 0.0],
            lights: [[0.0; 4]; 2 * FX_LIGHTS],
        };
        let mut fx = fx;
        let n_lights = Self::pick_lights(ctx, camera_pos, &mut fx.lights);
        fx.soft_depth_scale[3] = n_lights as f32;
        ctx.queue.write_buffer(&self.fx_params, 0, bytemuck::bytes_of(&fx));
        if !self.noise_uploaded {
            let data = build_noise();
            ctx.queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &self.noise_tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                &data,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(NOISE_N as u32 * 4), rows_per_image: Some(NOISE_N as u32) },
                wgpu::Extent3d { width: NOISE_N as u32, height: NOISE_N as u32, depth_or_array_layers: NOISE_N as u32 },
            );
            self.noise_uploaded = true;
        }

        self.scratch_soft.clear();
        self.scratch_alpha.clear();
        self.scratch_additive.clear();
        for p in ctx.frame.particles {
            let d = (p.pos - camera_pos).dot(camera_fwd);
            let g = Self::to_gpu(p);
            match p.kind {
                ParticleKind::Smoke if p.shape == 0 => self.scratch_soft.push((d, g)),
                ParticleKind::Smoke => self.scratch_alpha.push((d, g)),
                ParticleKind::Additive | ParticleKind::Stretched => self.scratch_additive.push((d, g)),
            }
        }
        // Back-to-front within each family (farthest first) so alpha/additive blending is correct.
        self.cull_soft(ctx, target_size, scale);
        self.scratch_soft.sort_by(|a, b| b.0.total_cmp(&a.0));
        self.scratch_alpha.sort_by(|a, b| b.0.total_cmp(&a.0));
        self.scratch_additive.sort_by(|a, b| b.0.total_cmp(&a.0));
        self.upload.clear();
        self.upload.extend(self.scratch_soft.iter().map(|(_, g)| *g));
        let soft_count = self.upload.len() as u32;
        self.upload.extend(self.scratch_alpha.iter().map(|(_, g)| *g));
        let alpha_count = self.upload.len() as u32 - soft_count;
        self.upload.extend(self.scratch_additive.iter().map(|(_, g)| *g));
        let additive_count = self.upload.len() as u32 - soft_count - alpha_count;

        let mut rebuild_bg = self.sprite_bg.is_none();
        let need = self.upload.len().max(1) as u64;
        if need > self.particle_cap {
            while self.particle_cap < need {
                self.particle_cap *= 2;
            }
            self.particle_buf = Self::make_particle_buf(ctx.device, self.particle_cap);
            rebuild_bg = true;
        }
        if !self.upload.is_empty() {
            ctx.queue.write_buffer(&self.particle_buf, 0, bytemuck::cast_slice(&self.upload));
        }
        if self.soft.as_ref().map(|s| s.size) != Some(soft_alloc) {
            let tex = ctx.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("particle soft layer"),
                size: wgpu::Extent3d { width: soft_alloc.0.max(1), height: soft_alloc.1.max(1), depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: HDR_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let view = tex.create_view(&Default::default());
            self.soft = Some(SoftTarget { size: soft_alloc, view, _tex: tex });
            rebuild_bg = true;
        }
        if rebuild_bg {
            let mk = |soft_view: &wgpu::TextureView| {
                ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("particles private"),
                    layout: &self.sprite_layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: self.fx_params.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 1, resource: self.particle_buf.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&self.noise_view) },
                        wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.noise_sampler) },
                        wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(soft_view) },
                    ],
                })
            };
            self.sprite_bg = Some(mk(&self.soft.as_ref().unwrap().view));
            self.soft_pass_bg = Some(mk(&self.dummy_view));
        }

        // Lines (dev overlay semantics: always on top, positioned with the unjittered matrix so they track the
        // resolved image rather than shimmering with the jitter).
        self.scratch_lines.clear();
        for l in ctx.frame.lines {
            self.scratch_lines.push(LineVertex { pos: l.a.to_array(), _pad: 0.0, color: l.color });
            self.scratch_lines.push(LineVertex { pos: l.b.to_array(), _pad: 0.0, color: l.color });
        }
        let line_need = self.scratch_lines.len() as u64;
        if line_need > self.line_cap {
            while self.line_cap < line_need {
                self.line_cap *= 2;
            }
            self.line_buf = Self::make_line_buf(ctx.device, self.line_cap);
        }
        if line_need > 0 {
            ctx.queue.write_buffer(&self.line_buf, 0, bytemuck::cast_slice(&self.scratch_lines));
        }

        if line_need == 0 && self.upload.is_empty() {
            return;
        }
        let sprite_bg = self.sprite_bg.as_ref().unwrap();

        // Pass 1: the half-resolution soft layer (premultiplied, cleared to nothing).
        if soft_count > 0 {
            let soft = self.soft.as_ref().unwrap();
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("transparents: soft layer (half res)"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &soft.view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_viewport(0.0, 0.0, soft_size.0 as f32, soft_size.1 as f32, 0.0, 1.0);
            pass.set_scissor_rect(0, 0, soft_size.0.min(soft_alloc.0), soft_size.1.min(soft_alloc.1));
            pass.set_pipeline(&self.soft_pipeline);
            pass.set_bind_group(0, ctx.frame_bg, &[]);
            pass.set_bind_group(1, ctx.lighting_bg, &[]);
            pass.set_bind_group(3, self.soft_pass_bg.as_ref().unwrap(), &[]);
            pass.draw(0..6, 0..soft_count);
            ctx.counters.draw_calls += 1;
            ctx.counters.triangles += soft_count as u64 * 2;
        }

        // Pass 2: onto the frame: lines, soft-layer composite, chips, additive family.
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("transparents: lines + sprites"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: target, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if line_need > 0 {
            pass.set_pipeline(&self.line_pipeline);
            pass.set_bind_group(0, ctx.frame_bg, &[]);
            pass.set_vertex_buffer(0, self.line_buf.slice(..line_need * 32));
            pass.draw(0..line_need as u32, 0..1);
            ctx.counters.draw_calls += 1;
        }
        if soft_count > 0 {
            pass.set_pipeline(&self.composite_pipeline);
            pass.set_bind_group(0, ctx.frame_bg, &[]);
            pass.set_bind_group(1, ctx.lighting_bg, &[]);
            pass.set_bind_group(3, sprite_bg, &[]);
            pass.draw(0..3, 0..1);
            ctx.counters.draw_calls += 1;
        }
        if alpha_count > 0 {
            pass.set_pipeline(&self.alpha_pipeline);
            pass.set_bind_group(0, ctx.frame_bg, &[]);
            pass.set_bind_group(1, ctx.lighting_bg, &[]);
            pass.set_bind_group(3, sprite_bg, &[]);
            pass.draw(0..6, soft_count..soft_count + alpha_count);
            ctx.counters.draw_calls += 1;
            ctx.counters.triangles += alpha_count as u64 * 2;
        }
        if additive_count > 0 {
            pass.set_pipeline(&self.additive_pipeline);
            pass.set_bind_group(0, ctx.frame_bg, &[]);
            pass.set_bind_group(1, ctx.lighting_bg, &[]);
            pass.set_bind_group(3, sprite_bg, &[]);
            pass.draw(0..6, soft_count + alpha_count..soft_count + alpha_count + additive_count);
            ctx.counters.draw_calls += 1;
            ctx.counters.triangles += additive_count as u64 * 2;
        }
    }
}

// ------------------------------------------------------------------------------------------------ noise volume

fn hash3(x: i32, y: i32, z: i32, seed: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ (z as u32).wrapping_mul(0xcb1a_b31f) ^ seed.wrapping_mul(0x9e37_79b9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^= h >> 15;
    h
}
fn rnd3(x: i32, y: i32, z: i32, seed: u32) -> f32 {
    (hash3(x, y, z, seed) >> 8) as f32 / 16_777_216.0
}

/// Tileable value noise with lattice period `period` (cells), p in lattice units.
fn value_noise(p: [f32; 3], period: i32, seed: u32) -> f32 {
    let (fx, fy, fz) = (p[0].floor(), p[1].floor(), p[2].floor());
    let (tx, ty, tz) = (p[0] - fx, p[1] - fy, p[2] - fz);
    let (ix, iy, iz) = (fx as i32, fy as i32, fz as i32);
    let sm = |t: f32| t * t * (3.0 - 2.0 * t);
    let (u, v, w) = (sm(tx), sm(ty), sm(tz));
    let r = |dx: i32, dy: i32, dz: i32| rnd3((ix + dx).rem_euclid(period), (iy + dy).rem_euclid(period), (iz + dz).rem_euclid(period), seed);
    let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let x00 = l(r(0, 0, 0), r(1, 0, 0), u);
    let x10 = l(r(0, 1, 0), r(1, 1, 0), u);
    let x01 = l(r(0, 0, 1), r(1, 0, 1), u);
    let x11 = l(r(0, 1, 1), r(1, 1, 1), u);
    l(l(x00, x10, v), l(x01, x11, v), w)
}

/// Tileable Worley F1 distance (0 at a feature point, ~1 far from one), p in lattice units.
fn worley(p: [f32; 3], period: i32, seed: u32) -> f32 {
    let (fx, fy, fz) = (p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32);
    let mut best = 4.0f32;
    for dz in -1..=1 {
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (cx, cy, cz) = (fx + dx, fy + dy, fz + dz);
                let (wx, wy, wz) = (cx.rem_euclid(period), cy.rem_euclid(period), cz.rem_euclid(period));
                let fp = [cx as f32 + rnd3(wx, wy, wz, seed), cy as f32 + rnd3(wx, wy, wz, seed ^ 0x55), cz as f32 + rnd3(wx, wy, wz, seed ^ 0xaa)];
                let d = (fp[0] - p[0]).powi(2) + (fp[1] - p[1]).powi(2) + (fp[2] - p[2]).powi(2);
                best = best.min(d);
            }
        }
    }
    best.sqrt().min(1.0)
}

/// Builds the 64^3 RGBA8 noise volume: R = billowy Perlin-Worley (inverted Worley lumps at three scales blended with
/// value-noise fbm, normalised to 0..1), GBA = gradient of R per texel packed as `0.5 + d * GRAD_K`. Tileable.
/// Deterministic, about 100 ms in release.
pub fn build_noise() -> Vec<u8> {
    let n = NOISE_N;
    let mut r = vec![0f32; n * n * n];
    for z in 0..n {
        for y in 0..n {
            for x in 0..n {
                let u = [x as f32 / n as f32, y as f32 / n as f32, z as f32 / n as f32];
                let wl = |f: f32, seed: u32| {
                    let c = f as i32;
                    1.0 - worley([u[0] * f, u[1] * f, u[2] * f], c, seed)
                };
                let vn = |f: f32, seed: u32| value_noise([u[0] * f, u[1] * f, u[2] * f], f as i32, seed);
                let billow = wl(4.0, 11) * 0.52 + wl(8.0, 23) * 0.30 + wl(16.0, 37) * 0.18;
                let fbm = vn(4.0, 5) * 0.55 + vn(8.0, 7) * 0.3 + vn(16.0, 9) * 0.15;
                r[(z * n + y) * n + x] = billow * 0.62 + fbm * 0.38;
            }
        }
    }
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for &v in &r {
        lo = lo.min(v);
        hi = hi.max(v);
    }
    for v in r.iter_mut() {
        *v = (*v - lo) / (hi - lo).max(1e-6);
    }
    let at = |x: i32, y: i32, z: i32| r[((z.rem_euclid(n as i32) as usize) * n + y.rem_euclid(n as i32) as usize) * n + x.rem_euclid(n as i32) as usize];
    let mut out = vec![0u8; n * n * n * 4];
    for z in 0..n as i32 {
        for y in 0..n as i32 {
            for x in 0..n as i32 {
                let g = [(at(x + 1, y, z) - at(x - 1, y, z)) * 0.5, (at(x, y + 1, z) - at(x, y - 1, z)) * 0.5, (at(x, y, z + 1) - at(x, y, z - 1)) * 0.5];
                let i = (((z as usize) * n + y as usize) * n + x as usize) * 4;
                out[i] = (at(x, y, z) * 255.0 + 0.5) as u8;
                for k in 0..3 {
                    out[i + 1 + k] = ((0.5 + g[k] * GRAD_K).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn noise_volume_is_deterministic_and_spans_the_range() {
        let a = build_noise();
        let b = build_noise();
        assert_eq!(a, b);
        let (mut lo, mut hi) = (255u8, 0u8);
        for px in a.chunks(4) {
            lo = lo.min(px[0]);
            hi = hi.max(px[0]);
        }
        assert!(lo < 10 && hi > 245, "range {lo}..{hi}");
    }
}
