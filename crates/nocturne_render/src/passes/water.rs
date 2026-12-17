//! Water surfaces: waves, reflection, refraction, absorption, foam. OWNER: wave 4 water task (docs/wave4/W1-water.md).
//!
//! Frame position [7b]: after the opaque forward pass, before sky + fog. `record` is only called on frames where
//! `frame.water` is not empty.
//!
//! What the renderer hands this pass:
//!   * `ctx.targets.hdr[0]`      scene colour so far (opaque geometry, no sky yet). Colour attachment, LOAD.
//!   * `ctx.targets.velocity`    screen-space velocity. Second colour attachment, LOAD.
//!   * `ctx.targets.depth`       depth, reverse-Z (near = 1, far/sky = 0). Depth attachment, LOAD, compare Greater, WRITE ON.
//!   * `ctx.targets.scene_copy`  copy destination for hdr[0]: what is seen through the water (sample this for refraction).
//!   * `ctx.targets.depth_copy`  copy destination for depth: where the bed is.
//!   * `water_lighting_bg`       group 1 with binding 10 (`prepass_depth`) pointing at `depth_copy`. Use THIS as group 1,
//!                               never `ctx.lighting_bg` (that one samples the live depth target, which this pass writes).
//!
//! Step 0 of `record` must be the two copies (`enc.copy_texture_to_texture`, whole texture), then the render pass.

use super::*;
use crate::settings::Level;
use crate::targets::{DEPTH_FORMAT, HDR_FORMAT, VELOCITY_FORMAT};
use crate::water::noise::build_foam_noise;
use crate::water::shader as water_shader;
use crate::water::{BandTiles, WaveSet};
use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3};

const GRID_POINTS: usize = 257; // 256 x 256 quads = 131,072 triangles (<= 150,000)
const GRID_HALF_STEPS: usize = 128;
const GRID_FINEST: f32 = 0.0625; // metres; coarsest band 3 (0.25 m) needs 4 samples per wavelength
const GRID_REACH: f32 = 16000.0; // metres from the camera to the mesh edge (>= 8 km required)
const NOISE_SIZE: u32 = 256;
const WAVE_SEED: u64 = 0x5EED_4A11;
const WAVE_DEPTH: f32 = 200.0;
const HISTORY_SIZE: u32 = 256;
const HISTORY_TAU: f32 = 1.5; // seconds; crest foam persistence (fades over about 3 to 4.5 s)

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct HistoryParamsGpu {
    params: [f32; 4], // x time, y dt, z tau, w reset
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GridVert {
    x: f32,
    z: f32,
    cell: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct WaterBodyGpu {
    level_scale: [f32; 4],  // level, wave_scale, snap_x, snap_z
    center_extent: [f32; 4], // center xz, half extent xz
    absorption: [f32; 4],   // rgb, w debug mode
    extinction: [f32; 4],   // absorption + scattering (xyz)
    scatter_ratio: [f32; 4], // scattering / (absorption + scattering) (xyz)
    slope_var: [f32; 4],    // per-band slope variance * wave_scale^2
    base_alpha_sq: [f32; 4], // x GGX alpha^2 from missing slope variance
}

pub struct WaterPass {
    band_tiles: BandTiles,
    grid_vbuf: wgpu::Buffer,
    grid_ibuf: wgpu::Buffer,
    grid_index_count: u32,
    pipeline_ocean: wgpu::RenderPipeline,
    pipeline_bounded: wgpu::RenderPipeline,
    group3_layout: wgpu::BindGroupLayout,
    body_buf: wgpu::Buffer,
    body_cap: usize,
    body_stride: u32,
    surface_bg: [Option<wgpu::BindGroup>; 2],
    surface_bg_size: (u32, u32),
    _noise_tex: wgpu::Texture,
    noise_view: wgpu::TextureView,
    band_sampler: wgpu::Sampler,
    _history_tex: [wgpu::Texture; 2],
    history_views: [wgpu::TextureView; 2],
    history_pipeline: wgpu::RenderPipeline,
    history_bg: [wgpu::BindGroup; 2],
    history_params_buf: wgpu::Buffer,
    history_write: usize,
    history_valid: bool,
    wave_set: Option<WaveSet>,
    wave_wind: Vec2,
    wave_quality: Option<Level>,
    debug_mode: u32,
    hdr_probe: Option<HdrProbe>,
    hdr_dump: Option<DumpProbe>,
    depth_dump: Option<DumpProbe>,
}

/// Opt-in test readback (NOCTURNE_WATER_HDR_DUMP / NOCTURNE_WATER_DEPTH_DUMP): copies the water pass's HDR or depth target
/// after drawing and writes `{prefix}_{frame}.raw` with a width/height header (u32 LE) and tightly packed pixels.
struct DumpProbe {
    prefix: String,
    depth: bool,
    buf: Option<wgpu::Buffer>,
    size: (u32, u32),
    bpr: u32,
    pending: bool,
    frame: u32,
}

/// Debug path for the HDR sanity test (criterion 12): copies hdr[0] after the water pass into a mapped buffer
/// and checks every texel on the next frame for NaN/Inf/negative values.
struct HdrProbe {
    buf: wgpu::Buffer,
    size: (u32, u32),
    bytes_per_row: u32,
    pending: bool,
}

fn align_up(v: usize, a: usize) -> usize {
    let a = a.max(1);
    (v + a - 1) / a * a
}

impl WaterPass {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, layouts: &BindLayouts) -> Self {
        let band_tiles = BandTiles::new(device, queue);
        let (verts, indices) = build_grid();
        let vbuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("water grid vertices"),
            size: (verts.len() * std::mem::size_of::<GridVert>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&vbuf, 0, bytemuck::cast_slice(&verts));
        let ibuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("water grid indices"),
            size: (indices.len() * std::mem::size_of::<u32>()) as u64,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&ibuf, 0, bytemuck::cast_slice(&indices));

        let group3_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water private (group 3)"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: true, min_binding_size: None },
                    count: None,
                },
                crate::layouts::float_tex(1, wgpu::ShaderStages::FRAGMENT, wgpu::TextureViewDimension::D2),
                crate::layouts::depth_tex(2, wgpu::ShaderStages::FRAGMENT, wgpu::TextureViewDimension::D2),
                crate::layouts::float_tex(3, wgpu::ShaderStages::VERTEX_FRAGMENT, wgpu::TextureViewDimension::D2Array),
                crate::layouts::float_tex(4, wgpu::ShaderStages::VERTEX_FRAGMENT, wgpu::TextureViewDimension::D2Array),
                crate::layouts::float_tex(5, wgpu::ShaderStages::FRAGMENT, wgpu::TextureViewDimension::D2),
                crate::layouts::filtering_sampler(6, wgpu::ShaderStages::VERTEX_FRAGMENT),
                crate::layouts::float_tex(7, wgpu::ShaderStages::FRAGMENT, wgpu::TextureViewDimension::D2),
            ],
        });
        let pl = layouts.pipeline_layout(device, "water layout", true, true, false, Some(&group3_layout));
        let module_ocean = water_shader::module(device, "water.wgsl", &[]);
        let module_bounded = water_shader::module(device, "water.wgsl", &[("BOUNDED", "")]);
        let vbuf_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<GridVert>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[
                wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 0, shader_location: 0 },
                wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32, offset: 8, shader_location: 1 },
            ],
        };
        let targets = [color_target(HDR_FORMAT, None), color_target(VELOCITY_FORMAT, None)];
        let make_pipeline = |label: &str, module: &wgpu::ShaderModule| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[Some(vbuf_layout.clone())] },
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
                depth_stencil: Some(depth_state(DEPTH_FORMAT, true, wgpu::CompareFunction::Greater)),
                multisample: Default::default(),
                fragment: Some(fragment_state(module, "fs_main", &targets)),
                multiview_mask: None,
                cache: None,
            })
        };
        let pipeline_ocean = make_pipeline("water surface", &module_ocean);
        let pipeline_bounded = make_pipeline("water surface (bounded)", &module_bounded);

        let body_align = (device.limits().min_uniform_buffer_offset_alignment as usize).max(16);
        let body_stride = align_up(std::mem::size_of::<WaterBodyGpu>(), body_align) as u32;
        let body_cap = 16usize;
        let body_buf = Self::make_body_buf(device, body_cap, body_stride);

        let noise_tex = passes_simple_noise_texture(device);
        queue.write_texture(
            noise_tex.as_image_copy(),
            &build_foam_noise(NOISE_SIZE, 0xF0A3),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(NOISE_SIZE * 4), rows_per_image: Some(NOISE_SIZE) },
            wgpu::Extent3d { width: NOISE_SIZE, height: NOISE_SIZE, depth_or_array_layers: 1 },
        );
        let noise_view = noise_tex.create_view(&Default::default());
        let band_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("water band repeat sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        // Crest-foam persistence: two 256 x 256 ping-pong history textures, updated by a small fullscreen pass
        // before the surface is drawn each frame.
        let make_history_tex = |k: usize| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(if k == 0 { "water foam history 0" } else { "water foam history 1" }),
                size: wgpu::Extent3d { width: HISTORY_SIZE, height: HISTORY_SIZE, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                // Float history keeps the exponential decay precise; 8-bit unorm rounds tiny values back up and
                // leaves a permanent foam floor.
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let history_tex = [make_history_tex(0), make_history_tex(1)];
        let history_views = [history_tex[0].create_view(&Default::default()), history_tex[1].create_view(&Default::default())];
        {
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("water history clear") });
            for view in &history_views {
                let _pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("water history clear"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
            }
            queue.submit([enc.finish()]);
        }
        let history_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water history layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                crate::layouts::float_tex(1, wgpu::ShaderStages::FRAGMENT, wgpu::TextureViewDimension::D2Array),
                crate::layouts::float_tex(2, wgpu::ShaderStages::FRAGMENT, wgpu::TextureViewDimension::D2Array),
                crate::layouts::filtering_sampler(3, wgpu::ShaderStages::FRAGMENT),
                crate::layouts::float_tex(4, wgpu::ShaderStages::FRAGMENT, wgpu::TextureViewDimension::D2),
            ],
        });
        let history_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("water history pipeline layout"),
            bind_group_layouts: &[Some(&history_layout)],
            immediate_size: 0,
        });
        let history_module = water_shader::module(device, "water_history.wgsl", &[]);
        let history_targets = [color_target(wgpu::TextureFormat::Rgba16Float, None)];
        let history_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("water foam history"),
            layout: Some(&history_pl),
            vertex: wgpu::VertexState { module: &history_module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(fragment_state(&history_module, "fs_main", &history_targets)),
            multiview_mask: None,
            cache: None,
        });
        let history_params_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("water history params"),
            size: std::mem::size_of::<HistoryParamsGpu>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let history_bg = [0usize, 1].map(|read| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("water history"),
                layout: &history_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: history_params_buf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(band_tiles.derivatives_view()) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(band_tiles.displacement_view()) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&band_sampler) },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&history_views[read]) },
                ],
            })
        });
        let debug_mode: u32 = std::env::var("NOCTURNE_WATER_DEBUG_FOAM").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        let probe_on = std::env::var("NOCTURNE_WATER_HDR_PROBE").map(|v| v == "1").unwrap_or(false);
        let make_dump = |var: &str, depth: bool| -> Option<DumpProbe> {
            std::env::var(var).ok().filter(|s| !s.is_empty()).map(|prefix| DumpProbe {
                prefix,
                depth,
                buf: None,
                size: (0, 0),
                bpr: 0,
                pending: false,
                frame: 0,
            })
        };
        let hdr_dump = make_dump("NOCTURNE_WATER_HDR_DUMP", false);
        let depth_dump = make_dump("NOCTURNE_WATER_DEPTH_DUMP", true);
        Self {
            band_tiles,
            grid_vbuf: vbuf,
            grid_ibuf: ibuf,
            grid_index_count: indices.len() as u32,
            pipeline_ocean,
            pipeline_bounded,
            group3_layout,
            body_buf,
            body_cap,
            body_stride,
            surface_bg: [None, None],
            surface_bg_size: (0, 0),
            _noise_tex: noise_tex,
            noise_view,
            band_sampler,
            _history_tex: history_tex,
            history_views,
            history_pipeline,
            history_bg,
            history_params_buf,
            history_write: 0,
            history_valid: false,
            wave_set: None,
            wave_wind: Vec2::ZERO,
            wave_quality: None,
            debug_mode,
            hdr_probe: if probe_on { Some(HdrProbe { buf: Self::make_probe_buf(device, wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 }, 256), size: (0, 0), bytes_per_row: 256, pending: false }) } else { None },
            hdr_dump,
            depth_dump,
        }
    }

    fn flush_dump(&mut self, device: &wgpu::Device) {
        for dump in [self.hdr_dump.as_mut(), self.depth_dump.as_mut()].into_iter().flatten() {
            if !dump.pending {
                continue;
            }
            let Some(buf) = dump.buf.as_ref() else {
                dump.pending = false;
                continue;
            };
            buf.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("water dump map"));
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            let (w, h) = dump.size;
            let bpr = dump.bpr as usize;
            let row_bytes = if dump.depth { w as usize * 4 } else { w as usize * 8 };
            let mut out = Vec::with_capacity(8 + row_bytes * h as usize);
            out.extend_from_slice(&w.to_le_bytes());
            out.extend_from_slice(&h.to_le_bytes());
            {
                let data = buf.slice(..).get_mapped_range().expect("water dump range");
                for y in 0..h as usize {
                    out.extend_from_slice(&data[y * bpr..y * bpr + row_bytes]);
                }
            }
            let path = format!("{}_{:04}.raw", dump.prefix, dump.frame);
            let _ = std::fs::write(&path, &out);
            dump.frame += 1;
            buf.unmap();
            dump.pending = false;
        }
    }

    fn schedule_dump(dump: &mut DumpProbe, device: &wgpu::Device, queue: &wgpu::Queue, enc: &mut wgpu::CommandEncoder, src: &wgpu::Texture, size: (u32, u32)) {
        let bytes_pp = if dump.depth { 4u32 } else { 8u32 };
        let bpr = align_up((size.0 * bytes_pp) as usize, 256) as u32;
        let need_new = dump.size != size || dump.buf.is_none();
        if need_new {
            dump.size = size;
            dump.bpr = bpr;
            dump.buf = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("water dump"),
                size: bpr as u64 * size.1 as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }));
        }
        let buf = dump.buf.as_ref().expect("water dump buffer");
        enc.copy_texture_to_buffer(
            src.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bpr), rows_per_image: Some(size.1) } },
            wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        );
        dump.pending = true;
        let _ = queue;
    }

    fn make_probe_buf(device: &wgpu::Device, size: wgpu::Extent3d, bpr: u32) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("water hdr probe"),
            size: bpr as u64 * size.height as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        })
    }

    fn make_body_buf(device: &wgpu::Device, cap: usize, stride: u32) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("water bodies"),
            size: (cap as u64) * stride as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn make_surface_bg(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        body_buf: &wgpu::Buffer,
        scene_view: &wgpu::TextureView,
        depth_view: &wgpu::TextureView,
        disp_view: &wgpu::TextureView,
        deriv_view: &wgpu::TextureView,
        noise_view: &wgpu::TextureView,
        history_view: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("water private"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: body_buf, offset: 0, size: wgpu::BufferSize::new(std::mem::size_of::<WaterBodyGpu>() as u64) }) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(scene_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(depth_view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(disp_view) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(deriv_view) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(noise_view) },
                wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::Sampler(sampler) },
                wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(history_view) },
            ],
        })
    }

    /// Draw every body in `ctx.frame.water`. Not called when that slice is empty.
    pub fn record(&mut self, ctx: &mut PassCtx, enc: &mut wgpu::CommandEncoder, water_lighting_bg: &wgpu::BindGroup) {
        if ctx.frame.water.is_empty() {
            return;
        }
        let quality = ctx.settings.water_quality;
        let waves_per_band = match quality {
            Level::Off => return,
            Level::Low => 12,
            Level::Medium => 24,
            Level::High | Level::Ultra => 32,
        };

        let rs = ctx.targets.render_size;
        self.flush_dump(ctx.device);
        if let Some(probe) = self.hdr_probe.as_mut() {
            if probe.pending {
                probe.buf.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("water hdr probe map"));
                let _ = ctx.device.poll(wgpu::PollType::wait_indefinitely());
                let (w, h) = probe.size;
                let bpr = probe.bytes_per_row as usize;
                {
                    let data = probe.buf.slice(..).get_mapped_range().expect("water hdr probe range");
                    let mut bad = 0usize;
                    let mut first = (0i32, 0i32, 0u32, 0.0f32);
                    for y in 0..h as usize {
                        let row = &data[y * bpr..y * bpr + w as usize * 8];
                        let half: &[u16] = bytemuck::cast_slice(row);
                        for (x, px) in half.chunks_exact(4).enumerate() {
                            for c in 0..4 {
                                let v = crate::water::tiles::f16_to_f32(px[c]);
                                if !v.is_finite() || v < 0.0 {
                                    if bad == 0 {
                                        first = (x as i32, y as i32, c as u32, v);
                                    }
                                    bad += 1;
                                }
                            }
                        }
                    }
                    if bad > 0 {
                        panic!("water HDR probe: {bad} invalid channel values, first at (x,y,c)={:?} value={}", (first.0, first.1, first.2), first.3);
                    }
                }
                probe.buf.unmap();
                probe.pending = false;
            }
            if probe.size != rs {
                let row_bytes = rs.0 * 8;
                let bpr = align_up(row_bytes as usize, 256) as u32;
                probe.buf = Self::make_probe_buf(ctx.device, wgpu::Extent3d { width: rs.0, height: rs.1, depth_or_array_layers: 1 }, bpr);
                probe.size = rs;
                probe.bytes_per_row = bpr;
            }
        }

        // Step 0: copy opaque colour and depth for refraction / absorption / foam.
        let extent = wgpu::Extent3d { width: rs.0, height: rs.1, depth_or_array_layers: 1 };
        enc.copy_texture_to_texture(ctx.targets.hdr[0].texture.as_image_copy(), ctx.targets.scene_copy.texture.as_image_copy(), extent);
        enc.copy_texture_to_texture(ctx.targets.depth.texture.as_image_copy(), ctx.targets.depth_copy.texture.as_image_copy(), extent);

        // Rebuild the shared wave set only when wind or quality changes by more than 2 percent.
        let wind = if ctx.frame.env.wind.is_finite() { ctx.frame.env.wind } else { Vec2::ZERO };
        let rebuild = match (&self.wave_set, self.wave_quality) {
            (None, _) => true,
            (Some(_), None) => true,
            (Some(_), Some(q)) => {
                if q != quality {
                    true
                } else {
                    let scale = self.wave_wind.length().max(wind.length()).max(1e-4);
                    (wind - self.wave_wind).length() > 0.02 * scale
                }
            }
        };
        if rebuild {
            self.wave_set = Some(WaveSet::new(wind, WAVE_DEPTH, 1.0, waves_per_band, WAVE_SEED));
            self.wave_wind = wind;
            self.wave_quality = Some(quality);
        }
        let wave_set = self.wave_set.as_ref().expect("wave set built above");

        // Band tiles (4 fullscreen fragment passes into the two texture arrays).
        self.band_tiles.render(ctx.device, ctx.queue, enc, wave_set, ctx.frame.time, rebuild);

        // Crest-foam persistence: advance the 256 x 256 history texture from the current derivatives and the
        // previous history, decaying old foam with a 1.7 s time constant.
        let reset_history = rebuild || !self.history_valid;
        let hp = HistoryParamsGpu {
            params: [ctx.frame.time, ctx.frame.dt.clamp(0.0, 0.25), HISTORY_TAU, if reset_history { 1.0 } else { 0.0 }],
        };
        ctx.queue.write_buffer(&self.history_params_buf, 0, bytemuck::bytes_of(&hp));
        let read_idx = self.history_write;
        let write_idx = 1 - read_idx;
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("water foam history"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.history_views[write_idx],
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.history_pipeline);
            pass.set_bind_group(0, &self.history_bg[read_idx], &[]);
            pass.draw(0..3, 0..1);
        }
        self.history_write = write_idx;
        self.history_valid = true;

        // Grow the dynamic body uniform buffer when needed.
        let n_bodies = ctx.frame.water.len();
        let mut grew = false;
        if n_bodies > self.body_cap {
            while self.body_cap < n_bodies {
                self.body_cap *= 2;
            }
            self.body_buf = Self::make_body_buf(ctx.device, self.body_cap, self.body_stride);
            grew = true;
        }
        if grew || self.surface_bg_size != rs || self.surface_bg[0].is_none() || self.surface_bg[1].is_none() {
            for i in 0..2 {
                self.surface_bg[i] = Some(Self::make_surface_bg(
                    ctx.device,
                    &self.group3_layout,
                    &self.body_buf,
                    &ctx.targets.scene_copy.view,
                    &ctx.targets.depth_copy.view,
                    self.band_tiles.displacement_view(),
                    self.band_tiles.derivatives_view(),
                    &self.noise_view,
                    &self.history_views[i],
                    &self.band_sampler,
                ));
            }
            self.surface_bg_size = rs;
        }

        let cam = ctx.frame.camera.pos;
        let snap_x = (cam.x / GRID_FINEST).round() * GRID_FINEST;
        let snap_z = (cam.z / GRID_FINEST).round() * GRID_FINEST;
        let slope = [0, 1, 2, 3].map(|b| wave_set.slope_variance(b));
        let mut visible = [false; 16];
        let mut visible_vec: Vec<bool> = Vec::new();
        if n_bodies > 16 {
            visible_vec.resize(n_bodies, false);
        }
        for (i, body) in ctx.frame.water.iter().enumerate() {
            let ws = if body.wave_scale.is_finite() { body.wave_scale.max(0.0) } else { 0.0 };
            let ext = Vec3::new(body.absorption.x + body.scattering.x, body.absorption.y + body.scattering.y, body.absorption.z + body.scattering.z);
            let ratio = Vec3::new(
                body.scattering.x / ext.x.max(1e-5),
                body.scattering.y / ext.y.max(1e-5),
                body.scattering.z / ext.z.max(1e-5),
            );
            let gpu = WaterBodyGpu {
                level_scale: [body.level, ws, snap_x, snap_z],
                center_extent: [body.center.x, body.center.y, body.half_extent.x, body.half_extent.y],
                absorption: [body.absorption.x, body.absorption.y, body.absorption.z, self.debug_mode as f32],
                extinction: [ext.x, ext.y, ext.z, 0.0],
                scatter_ratio: [ratio.x, ratio.y, ratio.z, 0.0],
                slope_var: [slope[0] * ws * ws, slope[1] * ws * ws, slope[2] * ws * ws, slope[3] * ws * ws],
                base_alpha_sq: [wave_set.base_alpha_sq(ws), 0.0, 0.0, 0.0],
            };
            ctx.queue.write_buffer(&self.body_buf, (i as u32 * self.body_stride) as u64, bytemuck::bytes_of(&gpu));
            let draw = cam.y >= body.level;
            if n_bodies > 16 {
                visible_vec[i] = draw;
            } else {
                visible[i] = draw;
            }
        }

        let bg = self.surface_bg[self.history_write].as_ref().expect("water bind group built above");
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("water surface"),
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
        pass.set_bind_group(0, ctx.frame_bg, &[]);
        pass.set_bind_group(1, water_lighting_bg, &[]);
        pass.set_vertex_buffer(0, self.grid_vbuf.slice(..));
        pass.set_index_buffer(self.grid_ibuf.slice(..), wgpu::IndexFormat::Uint32);
        for i in 0..n_bodies {
            let draw = if n_bodies > 16 { visible_vec[i] } else { visible[i] };
            if !draw {
                continue;
            }
            let ext = ctx.frame.water[i].half_extent;
            let bounded = ext.x.is_finite() && ext.y.is_finite();
            pass.set_pipeline(if bounded { &self.pipeline_bounded } else { &self.pipeline_ocean });
            pass.set_bind_group(3, bg, &[i as u32 * self.body_stride]);
            pass.draw_indexed(0..self.grid_index_count, 0, 0..1);
            ctx.counters.draw_calls += 1;
            ctx.counters.triangles += (self.grid_index_count / 3) as u64;
        }
        drop(pass);
        if let Some(dump) = self.hdr_dump.as_mut() {
            Self::schedule_dump(dump, ctx.device, ctx.queue, enc, &ctx.targets.hdr[0].texture, rs);
        }
        if let Some(dump) = self.depth_dump.as_mut() {
            Self::schedule_dump(dump, ctx.device, ctx.queue, enc, &ctx.targets.depth.texture, rs);
        }
        if let Some(probe) = self.hdr_probe.as_mut() {
            let bpr = probe.bytes_per_row;
            let rows = probe.size.1;
            let copy = ctx.targets.hdr[0].texture.as_image_copy();
            enc.copy_texture_to_buffer(
                copy,
                wgpu::TexelCopyBufferInfo { buffer: &probe.buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bpr), rows_per_image: Some(rows) } },
                wgpu::Extent3d { width: probe.size.0, height: probe.size.1, depth_or_array_layers: 1 },
            );
            probe.pending = true;
        }
    }
}

fn passes_simple_noise_texture(device: &wgpu::Device) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("water foam noise"),
        size: wgpu::Extent3d { width: NOISE_SIZE, height: NOISE_SIZE, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

/// Static camera-centred grid: tensor product of one geometric coordinate sequence per axis, so cells are small
/// near the centre, grow smoothly outward, and have no T-junctions anywhere.
fn build_grid() -> (Vec<GridVert>, Vec<u32>) {
    let n = GRID_POINTS;
    let half = GRID_HALF_STEPS;
    let s0 = GRID_FINEST as f64;
    let target = GRID_REACH as f64;
    // Three-part spacing: fine geometric growth from the camera, a 7 m plateau that keeps the 30 m band
    // tessellated (>=4 samples per wavelength) out to about 240 m, then geometric growth to the 16 km edge.
    const INNER_STEPS: usize = 45;
    const PLATEAU_STEPS: usize = 25;
    const PLATEAU_CELL: f64 = 7.0;
    let r_inner = (PLATEAU_CELL / s0).powf(1.0 / (INNER_STEPS - 1) as f64);
    let n_outer = half - INNER_STEPS - PLATEAU_STEPS;
    let outer_sum = |r: f64| -> f64 {
        // Outer cells start at PLATEAU_CELL * r (k + 1) and grow geometrically.
        PLATEAU_CELL * r * (r.powi(n_outer as i32) - 1.0) / (r - 1.0)
    };
    let inner_plateau_sum = {
        let mut s = 0.0;
        let mut step = s0;
        for k in 0..INNER_STEPS {
            s += step;
            if k + 1 < INNER_STEPS {
                step *= r_inner;
            }
        }
        s + PLATEAU_CELL * PLATEAU_STEPS as f64
    };
    let target_outer = (target - inner_plateau_sum).max(1.0);
    let (mut lo, mut hi) = (1.0001f64, 2.0f64);
    for _ in 0..80 {
        let mid = 0.5 * (lo + hi);
        if outer_sum(mid) < target_outer {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let r_outer = 0.5 * (lo + hi);
    let mut positive = vec![0.0f32; half + 1];
    let mut step = s0;
    let mut pos = 0.0f64;
    for k in 1..=half {
        if k <= INNER_STEPS {
            if k > 1 {
                step *= r_inner;
            }
        } else if k <= INNER_STEPS + PLATEAU_STEPS {
            step = PLATEAU_CELL;
        } else if k == INNER_STEPS + PLATEAU_STEPS + 1 {
            step = PLATEAU_CELL * r_outer;
        } else {
            step *= r_outer;
        }
        pos += step;
        positive[k] = pos as f32;
    }
    let mut coords = vec![0.0f32; n];
    for k in 0..=half {
        coords[half + k] = positive[k];
        coords[half - k] = -positive[k];
    }
    let mut cell = vec![0.0f32; n];
    for i in 0..n {
        let left = if i > 0 { coords[i] - coords[i - 1] } else { coords[1] - coords[0] };
        let right = if i + 1 < n { coords[i + 1] - coords[i] } else { coords[n - 1] - coords[n - 2] };
        cell[i] = left.max(right);
    }
    let mut verts = Vec::with_capacity(n * n);
    for iz in 0..n {
        for ix in 0..n {
            verts.push(GridVert { x: coords[ix], z: coords[iz], cell: cell[ix].max(cell[iz]) });
        }
    }
    let mut indices = Vec::with_capacity((n - 1) * (n - 1) * 6);
    let nn = n as u32;
    for iz in 0..(n - 1) {
        for ix in 0..(n - 1) {
            let a = iz as u32 * nn + ix as u32;
            let b = a + nn;
            let c = a + 1;
            let d = b + 1;
            indices.extend_from_slice(&[a, b, c, c, b, d]);
        }
    }
    (verts, indices)
}

