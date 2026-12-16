//! GPU toroidal ground deformation / track map (`512x512` displacement buffer covering `64x64 m`).
//!
//! OWNER: wave 6 W6-4. The map is centred on the camera/focus and scrolls cleanly as the view moves:
//! queued [`GroundTrackStamp`](crate::weather::GroundTrackStamp) footprints are rasterized by a compute shader
//! into R (depression depth) and G (displaced rim height); scrolling shifts retained content by an integer
//! texel delta (zero-filling only the newly exposed strip) and optional snow infill decays tracks slowly.
//!
//! Core wgpu storage textures do not include `Rg16Float`, so compute kernels ping-pong between two
//! `Rgba16Float` working textures (R/G hold the exact two-channel layout) and a tiny fullscreen blit copies the
//! active R/G pair into the sampled `Rg16Float` map bound to the material pass (group 2, binding 9).

use super::*;
use crate::shader;
use crate::weather::GroundTrackStamp;
use bytemuck::{Pod, Zeroable};

/// Map edge length in texels.
pub const TRACK_MAP_SIZE: u32 = 512;
/// World metres covered by the map window.
pub const TRACK_SPAN_M: f32 = 64.0;
/// World size of one texel (metres).
pub const TRACK_TEXEL_M: f32 = TRACK_SPAN_M / TRACK_MAP_SIZE as f32;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ScrollUniform {
    scroll: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct StampGpu {
    pos_depth: [f32; 4],
    rim_dir: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct StampUniformGpu {
    origin: [f32; 4],
    params: [f32; 4],
    count: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DecayUniform {
    factor: [f32; 4],
}

fn compute_uniform(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    }
}

fn compute_stamp_storage(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    }
}

fn storage_rgba16f_write(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: wgpu::TextureFormat::Rgba16Float,
            view_dimension: wgpu::TextureViewDimension::D2,
        },
        count: None,
    }
}

fn make_work_texture(device: &wgpu::Device, label: &str) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: TRACK_MAP_SIZE, height: TRACK_MAP_SIZE, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = tex.create_view(&Default::default());
    (tex, view)
}

fn make_out_texture(device: &wgpu::Device) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("ground tracks map (Rg16Float)"),
        size: wgpu::Extent3d { width: TRACK_MAP_SIZE, height: TRACK_MAP_SIZE, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rg16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = tex.create_view(&Default::default());
    (tex, view)
}

pub struct TracksPass {
    work_tex: [wgpu::Texture; 2],
    work_view: [wgpu::TextureView; 2],
    cur: usize,
    _out_tex: wgpu::Texture,
    out_view: wgpu::TextureView,

    scroll_layout: wgpu::BindGroupLayout,
    stamp_layout: wgpu::BindGroupLayout,
    decay_layout: wgpu::BindGroupLayout,
    blit_layout: wgpu::BindGroupLayout,
    scroll_pipeline: wgpu::ComputePipeline,
    stamp_pipeline: wgpu::ComputePipeline,
    decay_pipeline: wgpu::ComputePipeline,
    blit_pipeline: wgpu::RenderPipeline,

    scroll_buf: wgpu::Buffer,
    stamp_uniform_buf: wgpu::Buffer,
    decay_buf: wgpu::Buffer,
    stamp_buf: wgpu::Buffer,
    stamp_cap: u64,
    stamp_bind: Option<[wgpu::BindGroup; 2]>,

    scroll_bgs: [wgpu::BindGroup; 2],
    decay_bgs: [wgpu::BindGroup; 2],
    blit_bgs: [wgpu::BindGroup; 2],

    origin: glam::Vec2,
    origin_valid: bool,
    active: bool,
    clear_pending: bool,
    needs_scroll: bool,
    scroll_delta: (i32, i32),
    decay_pending: bool,
    decay_factor: f32,
    pending_stamps: Vec<GroundTrackStamp>,
    upload: Vec<StampGpu>,
    /// Diagnostics for tests/debugging.
    pub uploads: u64,
    pub scrolls: u64,
    pub blits: u64,
}

impl TracksPass {
    pub fn new(device: &wgpu::Device) -> Self {
        let (w0, v0) = make_work_texture(device, "ground tracks work A");
        let (w1, v1) = make_work_texture(device, "ground tracks work B");
        let (out_tex, out_view) = make_out_texture(device);

        let scroll_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tracks scroll cs bgl"),
            entries: &[
                crate::layouts::float_tex(0, wgpu::ShaderStages::COMPUTE, wgpu::TextureViewDimension::D2),
                storage_rgba16f_write(1),
                compute_uniform(2),
            ],
        });
        let stamp_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tracks stamp cs bgl"),
            entries: &[
                crate::layouts::float_tex(0, wgpu::ShaderStages::COMPUTE, wgpu::TextureViewDimension::D2),
                storage_rgba16f_write(1),
                compute_uniform(2),
                compute_stamp_storage(3),
            ],
        });
        let decay_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tracks decay cs bgl"),
            entries: &[
                crate::layouts::float_tex(0, wgpu::ShaderStages::COMPUTE, wgpu::TextureViewDimension::D2),
                storage_rgba16f_write(1),
                compute_uniform(2),
            ],
        });
        let blit_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tracks blit bgl"),
            entries: &[crate::layouts::float_tex(0, wgpu::ShaderStages::FRAGMENT, wgpu::TextureViewDimension::D2)],
        });

        let mk_compute = |label: &str, layout: &wgpu::BindGroupLayout, defines: &[(&str, &str)], entry: &str| {
            let pl_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            });
            let module = shader::module(device, "tracks.wgsl", defines);
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(&pl_layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let scroll_pipeline = mk_compute("tracks scroll cs", &scroll_layout, shader::KERNEL_TRACK_SCROLL, "cs_track_scroll");
        let stamp_pipeline = mk_compute("tracks stamp cs", &stamp_layout, shader::KERNEL_TRACK_STAMP, "cs_track_stamp");
        let decay_pipeline = mk_compute("tracks decay cs", &decay_layout, shader::KERNEL_TRACK_DECAY, "cs_track_decay");

        let blit_pl_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tracks blit layout"),
            bind_group_layouts: &[Some(&blit_layout)],
            immediate_size: 0,
        });
        let blit_module = shader::module(device, "tracks.wgsl", shader::KERNEL_TRACK_BLIT);
        let blit_targets = [color_target(wgpu::TextureFormat::Rg16Float, None)];
        let blit_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("tracks blit"),
            layout: Some(&blit_pl_layout),
            vertex: wgpu::VertexState {
                module: &blit_module,
                entry_point: Some("vs_track_blit"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(fragment_state(&blit_module, "fs_track_blit", &blit_targets)),
            multiview_mask: None,
            cache: None,
        });

        let uniform_buf = |label: &str, size: usize| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let scroll_buf = uniform_buf("tracks scroll uniform", std::mem::size_of::<ScrollUniform>());
        let stamp_uniform_buf = uniform_buf("tracks stamp uniform", std::mem::size_of::<StampUniformGpu>());
        let decay_buf = uniform_buf("tracks decay uniform", std::mem::size_of::<DecayUniform>());
        let stamp_cap = 64u64;
        let stamp_buf = Self::make_stamp_buf(device, stamp_cap);

        let scroll_bgs = [0usize, 1].map(|cur| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tracks scroll bg"),
                layout: &scroll_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(if cur == 0 { &v0 } else { &v1 }) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(if cur == 0 { &v1 } else { &v0 }) },
                    wgpu::BindGroupEntry { binding: 2, resource: scroll_buf.as_entire_binding() },
                ],
            })
        });
        let decay_bgs = [0usize, 1].map(|cur| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tracks decay bg"),
                layout: &decay_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(if cur == 0 { &v0 } else { &v1 }) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(if cur == 0 { &v1 } else { &v0 }) },
                    wgpu::BindGroupEntry { binding: 2, resource: decay_buf.as_entire_binding() },
                ],
            })
        });
        let blit_bgs = [0usize, 1].map(|cur| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tracks blit bg"),
                layout: &blit_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(if cur == 0 { &v0 } else { &v1 }),
                }],
            })
        });

        Self {
            work_tex: [w0, w1],
            work_view: [v0, v1],
            cur: 0,
            _out_tex: out_tex,
            out_view,
            scroll_layout,
            stamp_layout,
            decay_layout,
            blit_layout,
            scroll_pipeline,
            stamp_pipeline,
            decay_pipeline,
            blit_pipeline,
            scroll_buf,
            stamp_uniform_buf,
            decay_buf,
            stamp_buf,
            stamp_cap,
            stamp_bind: None,
            scroll_bgs,
            decay_bgs,
            blit_bgs,
            origin: glam::Vec2::ZERO,
            origin_valid: false,
            active: false,
            clear_pending: false,
            needs_scroll: false,
            scroll_delta: (0, 0),
            decay_pending: false,
            decay_factor: 1.0,
            pending_stamps: Vec::new(),
            upload: Vec::new(),
            uploads: 0,
            scrolls: 0,
            blits: 0,
        }
    }

    fn make_stamp_buf(device: &wgpu::Device, stamps: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tracks stamp storage"),
            size: stamps * std::mem::size_of::<StampGpu>() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn rebuild_stamp_bind(&mut self, device: &wgpu::Device) {
        let v0 = &self.work_view[0];
        let v1 = &self.work_view[1];
        self.stamp_bind = Some([0usize, 1].map(|cur| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tracks stamp bg"),
                layout: &self.stamp_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(if cur == 0 { v0 } else { v1 }) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(if cur == 0 { v1 } else { v0 }) },
                    wgpu::BindGroupEntry { binding: 2, resource: self.stamp_uniform_buf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: self.stamp_buf.as_entire_binding() },
                ],
            })
        }));
    }

    /// The sampled R/G track map view bound to the material pass (group 2, binding 9).
    pub fn track_view(&self) -> &wgpu::TextureView {
        &self.out_view
    }

    /// Queue one deformation stamp; rasterized on the next frame's tracks pass.
    pub fn push_stamp(&mut self, stamp: GroundTrackStamp) {
        let Some(s) = stamp.sanitized() else { return };
        if s.depth <= 1e-5 && s.rim_height <= 1e-5 {
            return;
        }
        self.pending_stamps.push(s);
        self.active = true;
    }

    /// Forget every track (cleared on the next frame's tracks pass).
    pub fn clear(&mut self) {
        self.pending_stamps.clear();
        self.active = false;
        self.origin_valid = false;
        self.needs_scroll = false;
        self.decay_pending = false;
        self.clear_pending = true;
    }

    /// Window centre in render space (XZ).
    pub fn origin(&self) -> glam::Vec2 {
        self.origin
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn strength(&self) -> f32 {
        if self.active { 1.0 } else { 0.0 }
    }

    /// Per-frame CPU prep: recenter the window on `focus_xz` (snapped to the texel grid), compute the scroll
    /// delta and schedule snow infill. Must run before globals are uploaded so terrain samples the new origin.
    pub fn prepare(&mut self, focus_xz: glam::Vec2, dt: f32, snow_intensity: f32) {
        let snapped = glam::Vec2::new(
            (focus_xz.x / TRACK_TEXEL_M).round() * TRACK_TEXEL_M,
            (focus_xz.y / TRACK_TEXEL_M).round() * TRACK_TEXEL_M,
        );
        if !self.origin_valid {
            self.origin = snapped;
            self.origin_valid = true;
            self.needs_scroll = false;
            self.scroll_delta = (0, 0);
        } else if self.active {
            let dx = ((snapped.x - self.origin.x) / TRACK_TEXEL_M).round() as i32;
            let dy = ((snapped.y - self.origin.y) / TRACK_TEXEL_M).round() as i32;
            if dx != 0 || dy != 0 {
                // Integrate the residual snap error so the window stays exactly on the new snapped centre.
                self.origin = glam::Vec2::new(
                    self.origin.x + dx as f32 * TRACK_TEXEL_M,
                    self.origin.y + dy as f32 * TRACK_TEXEL_M,
                );
                self.scroll_delta = (dx, dy);
                self.needs_scroll = true;
            } else {
                self.needs_scroll = false;
            }
        } else {
            self.origin = snapped;
            self.needs_scroll = false;
            self.scroll_delta = (0, 0);
        }
        let dt_ok = dt.is_finite() && dt > 0.0;
        let snow = snow_intensity.clamp(0.0, 1.0);
        self.decay_pending = self.active && dt_ok && snow > 0.001;
        if self.decay_pending {
            // Slow snow infill: ~1.8% per second at full blizzard strength.
            self.decay_factor = (-0.018 * snow * dt).exp().clamp(0.0, 1.0);
        } else {
            self.decay_factor = 1.0;
        }
    }

    pub fn wants_record(&self) -> bool {
        self.clear_pending || self.needs_scroll || !self.pending_stamps.is_empty() || (self.decay_pending && self.decay_factor < 0.999_999)
    }

    /// Record the GPU tracks update. Runs before the opaque forward pass so terrain shading sees fresh tracks.
    pub fn record(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder) {
        let mut mutated = false;
        let was_clear = self.clear_pending;

        if self.clear_pending {
            // Clear the active working texture via a clear render pass; other mutations ping-pong from it.
            let pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("tracks clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.work_view[self.cur],
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            drop(pass);
            self.clear_pending = false;
            mutated = true;
        }

        if self.active && self.needs_scroll {
            let u = ScrollUniform { scroll: [self.scroll_delta.0 as f32, self.scroll_delta.1 as f32, 0.0, 0.0] };
            ctx.queue.write_buffer(&self.scroll_buf, 0, bytemuck::bytes_of(&u));
            {
                let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("tracks scroll"), timestamp_writes: None });
                pass.set_pipeline(&self.scroll_pipeline);
                pass.set_bind_group(0, &self.scroll_bgs[self.cur], &[]);
                pass.dispatch_workgroups(TRACK_MAP_SIZE.div_ceil(8), TRACK_MAP_SIZE.div_ceil(8), 1);
            }
            self.cur ^= 1;
            self.scrolls += 1;
            mutated = true;
        }
        self.needs_scroll = false;
        self.scroll_delta = (0, 0);

        if !self.pending_stamps.is_empty() {
            self.upload.clear();
            for s in self.pending_stamps.drain(..) {
                self.upload.push(StampGpu {
                    pos_depth: [s.pos_xz.x, s.pos_xz.y, s.radius, s.depth],
                    rim_dir: [s.rim_height, s.dir_xz.x, s.dir_xz.y, 0.0],
                });
            }
            if (self.upload.len() as u64) > self.stamp_cap {
                while self.stamp_cap < self.upload.len() as u64 {
                    self.stamp_cap *= 2;
                }
                self.stamp_buf = Self::make_stamp_buf(ctx.device, self.stamp_cap);
                self.stamp_bind = None;
            }
            if self.stamp_bind.is_none() {
                self.rebuild_stamp_bind(ctx.device);
            }
            ctx.queue.write_buffer(&self.stamp_buf, 0, bytemuck::cast_slice(&self.upload));
            let u = StampUniformGpu {
                origin: [self.origin.x, self.origin.y, TRACK_SPAN_M, 1.0 / TRACK_SPAN_M],
                params: [TRACK_TEXEL_M, 0.0, 0.0, 0.0],
                count: [self.upload.len() as u32, 0, 0, 0],
            };
            ctx.queue.write_buffer(&self.stamp_uniform_buf, 0, bytemuck::bytes_of(&u));
            {
                let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("tracks stamp"), timestamp_writes: None });
                pass.set_pipeline(&self.stamp_pipeline);
                let bg = &self.stamp_bind.as_ref().unwrap()[self.cur];
                pass.set_bind_group(0, bg, &[]);
                pass.dispatch_workgroups(TRACK_MAP_SIZE.div_ceil(8), TRACK_MAP_SIZE.div_ceil(8), 1);
            }
            self.cur ^= 1;
            self.uploads += 1;
            mutated = true;
        }

        if self.active && self.decay_pending && self.decay_factor < 0.999_999 {
            let u = DecayUniform { factor: [self.decay_factor, 0.0, 0.0, 0.0] };
            ctx.queue.write_buffer(&self.decay_buf, 0, bytemuck::bytes_of(&u));
            {
                let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("tracks decay"), timestamp_writes: None });
                pass.set_pipeline(&self.decay_pipeline);
                pass.set_bind_group(0, &self.decay_bgs[self.cur], &[]);
                pass.dispatch_workgroups(TRACK_MAP_SIZE.div_ceil(8), TRACK_MAP_SIZE.div_ceil(8), 1);
            }
            self.cur ^= 1;
            mutated = true;
        }

        if mutated || was_clear {
            // Copy the active working texture's R/G into the sampled Rg16Float map.
            {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("tracks blit"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.out_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.blit_pipeline);
                pass.set_bind_group(0, &self.blit_bgs[self.cur], &[]);
                pass.draw(0..3, 0..1);
                ctx.counters.draw_calls += 1;
            }
            self.blits += 1;
        }
        // Touch unused field references so future edits do not warn.
        let _ = (&self.work_tex, &self.scroll_layout, &self.decay_layout, &self.blit_layout);
    }
}
