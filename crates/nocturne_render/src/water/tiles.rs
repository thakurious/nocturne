//! GPU band tiles: bakes each band of a `WaveSet` into two 256 x 256 x 4 Rgba16Float texture arrays
//! (displacement + derivatives) once per frame with four fullscreen fragment passes. Also exposed for the GPU
//! agreement test (docs/wave4/W1-water.md criterion 8).

use super::shader;
use super::wave::{WaveSet, BAND_TILES};
use bytemuck::{Pod, Zeroable};

pub const TILE_SIZE: u32 = 256;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BandParams {
    time_chop: [f32; 4],
    tiles: [f32; 4],
    offsets: [u32; 4],
    counts: [u32; 4],
    info: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct WaveGpu {
    a: [f32; 4], // kx, kz, amplitude, omega
    b: [f32; 4], // phase
}

pub struct BandTiles {
    disp_tex: wgpu::Texture,
    _deriv_tex: wgpu::Texture,
    disp_array_view: wgpu::TextureView,
    deriv_array_view: wgpu::TextureView,
    disp_layers: [wgpu::TextureView; 4],
    deriv_layers: [wgpu::TextureView; 4],
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    params_bufs: [wgpu::Buffer; 4],
    waves_buf: wgpu::Buffer,
    waves_cap: usize,
    bind_groups: [wgpu::BindGroup; 4],
    waves_gpu: Vec<WaveGpu>,
    waves_dirty: bool,
    last_chop_bits: u32,
}

fn make_array_texture(device: &wgpu::Device, label: &str) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: TILE_SIZE, height: TILE_SIZE, depth_or_array_layers: 4 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

impl BandTiles {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let disp_tex = make_array_texture(device, "water band displacement");
        let deriv_tex = make_array_texture(device, "water band derivatives");
        let array_view = |t: &wgpu::Texture| {
            t.create_view(&wgpu::TextureViewDescriptor {
                label: Some("water band array view"),
                format: Some(wgpu::TextureFormat::Rgba16Float),
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                usage: Some(wgpu::TextureUsages::TEXTURE_BINDING),
                base_array_layer: 0,
                array_layer_count: Some(4),
                ..Default::default()
            })
        };
        let layer_view = |t: &wgpu::Texture, layer: u32| {
            t.create_view(&wgpu::TextureViewDescriptor {
                label: Some("water band layer view"),
                format: Some(wgpu::TextureFormat::Rgba16Float),
                dimension: Some(wgpu::TextureViewDimension::D2),
                usage: Some(wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC),
                base_array_layer: layer,
                array_layer_count: Some(1),
                ..Default::default()
            })
        };
        let disp_array_view = array_view(&disp_tex);
        let deriv_array_view = array_view(&deriv_tex);
        let disp_layers = [0, 1, 2, 3].map(|k| layer_view(&disp_tex, k));
        let deriv_layers = [0, 1, 2, 3].map(|k| layer_view(&deriv_tex, k));

        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water bands layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("water bands pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let module = shader::module(device, "water_bands.wgsl", &[]);
        let targets = [
            Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba16Float, blend: None, write_mask: wgpu::ColorWrites::ALL }),
            Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba16Float, blend: None, write_mask: wgpu::ColorWrites::ALL }),
        ];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("water bands"),
            layout: Some(&pl),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs_main"), compilation_options: Default::default(), targets: &targets }),
            multiview_mask: None,
            cache: None,
        });

        let mk_buf = |label: &str, size: u64| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let params_bufs = [0, 1, 2, 3].map(|_| mk_buf("water band params", std::mem::size_of::<BandParams>() as u64));
        let waves_cap = 256usize;
        let waves_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("water waves"),
            size: (waves_cap * std::mem::size_of::<WaveGpu>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_groups = [0, 1, 2, 3].map(|b| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("water bands"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: params_bufs[b].as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: waves_buf.as_entire_binding() },
                ],
            })
        });
        // Initialize the params so the buffers are valid before the first render.
        for b in 0..4 {
            let p = BandParams {
                time_chop: [0.0, 0.8, 0.0, 0.0],
                tiles: BAND_TILES,
                offsets: [0; 4],
                counts: [0; 4],
                info: [b as u32, 0, 0, 0],
            };
            queue.write_buffer(&params_bufs[b], 0, bytemuck::bytes_of(&p));
        }
        Self {
            disp_tex,
            _deriv_tex: deriv_tex,
            disp_array_view,
            deriv_array_view,
            disp_layers,
            deriv_layers,
            pipeline,
            layout,
            params_bufs,
            waves_buf,
            waves_cap,
            bind_groups,
            waves_gpu: Vec::with_capacity(waves_cap),
            waves_dirty: true,
            last_chop_bits: 0,
        }
    }

    pub fn displacement_view(&self) -> &wgpu::TextureView {
        &self.disp_array_view
    }
    pub fn derivatives_view(&self) -> &wgpu::TextureView {
        &self.deriv_array_view
    }

    /// Update the wave list if it changed and encode the four band-tile passes.
    pub fn render(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, enc: &mut wgpu::CommandEncoder, set: &WaveSet, time: f32, waves_changed: bool) {
        let total: usize = set.bands.iter().map(|b| b.len()).sum();
        let mut offsets = [0u32; 4];
        let mut counts = [0u32; 4];
        let mut cursor = 0usize;
        for b in 0..4 {
            offsets[b] = cursor as u32;
            counts[b] = set.bands[b].len() as u32;
            cursor += set.bands[b].len();
        }
        if total > self.waves_cap {
            let mut cap = self.waves_cap.max(1);
            while cap < total {
                cap *= 2;
            }
            self.waves_cap = cap;
            self.waves_buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("water waves"),
                size: (cap * std::mem::size_of::<WaveGpu>()) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let waves_buf = &self.waves_buf;
            self.bind_groups = [0, 1, 2, 3].map(|b| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("water bands"),
                    layout: &self.layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: self.params_bufs[b].as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 1, resource: waves_buf.as_entire_binding() },
                    ],
                })
            });
            self.waves_dirty = true;
        }
        if self.waves_gpu.capacity() < total {
            self.waves_gpu.reserve(total - self.waves_gpu.capacity());
        }
        if waves_changed || self.waves_dirty || self.last_chop_bits != set.chop.to_bits() {
            self.waves_gpu.clear();
            for band in &set.bands {
                for w in band {
                    let k_abs = w.k.length().max(1e-8);
                    self.waves_gpu.push(WaveGpu {
                        a: [w.k.x, w.k.y, w.amplitude, w.omega],
                        b: [w.phase, w.k.x / k_abs, w.k.y / k_abs, w.amplitude / k_abs],
                    });
                }
            }
            if !self.waves_gpu.is_empty() {
                queue.write_buffer(&self.waves_buf, 0, bytemuck::cast_slice(&self.waves_gpu));
            }
            self.waves_dirty = false;
            self.last_chop_bits = set.chop.to_bits();
        }
        let p = BandParams {
            time_chop: [time, set.chop, 0.0, 0.0],
            tiles: BAND_TILES,
            offsets,
            counts,
            info: [0; 4],
        };
        for b in 0..4 {
            let mut pb = p;
            pb.info = [b as u32, 0, 0, 0];
            queue.write_buffer(&self.params_bufs[b], 0, bytemuck::bytes_of(&pb));
        }
        for b in 0..4 {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("water band tiles"),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment {
                        view: &self.disp_layers[b],
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                    }),
                    Some(wgpu::RenderPassColorAttachment {
                        view: &self.deriv_layers[b],
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                    }),
                ],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_groups[b], &[]);
            pass.draw(0..3, 0..1);
        }
    }

    /// Read back one band's displacement layer as `[Dx, Dy, Dz, dDx/dz]` for all 256 x 256 texels, row-major
    /// (row = y texel). For tests and debugging; waits for the GPU.
    pub fn read_displacement(&self, device: &wgpu::Device, queue: &wgpu::Queue, band: usize) -> Vec<[f32; 4]> {
        let band = band.min(3) as u32;
        let bpr = TILE_SIZE * 8; // Rgba16Float = 8 bytes per texel, already a multiple of 256
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("water band readback"),
            size: (bpr * TILE_SIZE) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("water band readback") });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.disp_tex,
                mip_level: 0,
                origin: wgpu::Origin3d { x: 0, y: 0, z: band },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bpr), rows_per_image: Some(TILE_SIZE) } },
            wgpu::Extent3d { width: TILE_SIZE, height: TILE_SIZE, depth_or_array_layers: 1 },
        );
        queue.submit([enc.finish()]);
        buf.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("water band readback map"));
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let data = buf.slice(..).get_mapped_range().expect("water band readback range");
        let half: &[u16] = bytemuck::cast_slice(&data);
        let mut out = Vec::with_capacity((TILE_SIZE * TILE_SIZE) as usize);
        for px in half.chunks_exact(4) {
            out.push([f16_to_f32(px[0]), f16_to_f32(px[1]), f16_to_f32(px[2]), f16_to_f32(px[3])]);
        }
        drop(data);
        buf.unmap();
        out
    }
}

/// Decode an IEEE 754 binary16 bit pattern to f32 (enough for test readback; no extra dependency).
pub fn f16_to_f32(h: u16) -> f32 {
    let sign = ((h >> 15) & 1) as u32;
    let exp = ((h >> 10) & 0x1f) as u32;
    let frac = (h & 0x3ff) as u32;
    let bits = if exp == 0 {
        if frac == 0 {
            sign << 31
        } else {
            // Subnormal: normalise.
            let mut m = frac;
            let mut e = 127 - 15 + 1;
            while (m & 0x400) == 0 {
                m <<= 1;
                e -= 1;
            }
            ((sign << 31) | ((e as u32) << 23) | ((m & 0x3ff) << 13)) as u32
        }
    } else if exp == 0x1f {
        (sign << 31) | 0x7f80_0000 | (frac << 13)
    } else {
        (sign << 31) | ((exp + 127 - 15) << 23) | (frac << 13)
    };
    f32::from_bits(bits)
}
