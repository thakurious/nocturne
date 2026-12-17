//! Reverse-Z hierarchical depth (Hi-Z) pyramid, shared by screen-space tracing and future occlusion,
//! volumetric fog or contact-shadow passes.
//!
//! `HiZPyramid` owns an `R32Float` mip chain built each frame from reverse-Z scene depth:
//!   - mip 0 is a full-resolution copy of the depth buffer (1 near, 0 far),
//!   - mips 1..N are conservative 2x2 MAX reductions (nearest occluder in each cell) handled with
//!     clamped border texels so odd/non-power-of-two render resolutions never lose an occluder.
//!
//! The pyramid is exposed through `passes::hiz::HiZPyramid`; call `record` with any depth view to build
//! it, then sample `view()` (full mip chain) with `textureLoad(view, coord, level)`.

use crate::shader;

const CS: wgpu::ShaderStages = wgpu::ShaderStages::COMPUTE;
const MAX_MIPS: usize = 8;

/// Compute the Hi-Z mip dimensions for `size`: level 0 is full resolution, then halve each axis with
/// floor division (matching hardware mip-chain dimensions) until both axes are at most 16 or `MAX_MIPS`
/// levels exist. Odd-dimension border texels are folded into the last coarse cell by `cs_hiz_down`.
pub fn mip_sizes_for(size: (u32, u32)) -> Vec<(u32, u32)> {
    let mut sizes = Vec::with_capacity(MAX_MIPS);
    let mut w = size.0.max(1);
    let mut h = size.1.max(1);
    sizes.push((w, h));
    while sizes.len() < MAX_MIPS && (w > 16 || h > 16) {
        w = (w / 2).max(1);
        h = (h / 2).max(1);
        sizes.push((w, h));
    }
    sizes
}

fn storage_write_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: CS,
        ty: wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: wgpu::TextureFormat::R32Float,
            view_dimension: wgpu::TextureViewDimension::D2,
        },
        count: None,
    }
}

pub struct HiZPyramid {
    depth_layout: wgpu::BindGroupLayout,
    down_layout: wgpu::BindGroupLayout,
    depth_pipeline: wgpu::ComputePipeline,
    down_pipeline: wgpu::ComputePipeline,
    size: (u32, u32),
    generation: u64,
    texture: Option<wgpu::Texture>,
    full_view: Option<wgpu::TextureView>,
    mip_views: Vec<wgpu::TextureView>,
    mip_sizes: Vec<(u32, u32)>,
    depth_bg_key: usize,
    depth_bg: Option<wgpu::BindGroup>,
    down_bgs: Vec<wgpu::BindGroup>,
}

impl HiZPyramid {
    pub fn new(device: &wgpu::Device) -> Self {
        let depth_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("hiz depth (group 0)"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: CS,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                storage_write_entry(1),
            ],
        });
        let down_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("hiz downsample (group 0)"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: CS,
                    ty: wgpu::BindingType::Texture {
                        // R32Float is not filterable; all reads are textureLoad.
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                storage_write_entry(1),
            ],
        });
        let depth_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("hiz depth layout"),
            bind_group_layouts: &[Some(&depth_layout)],
            immediate_size: 0,
        });
        let depth_module = shader::module(device, "hiz.wgsl", shader::KERNEL_HIZ_DEPTH);
        let depth_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("hiz depth copy"),
            layout: Some(&depth_pl),
            module: &depth_module,
            entry_point: Some("cs_hiz_depth"),
            compilation_options: Default::default(),
            cache: None,
        });
        let down_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("hiz downsample layout"),
            bind_group_layouts: &[Some(&down_layout)],
            immediate_size: 0,
        });
        let down_module = shader::module(device, "hiz.wgsl", shader::KERNEL_HIZ_DOWN);
        let down_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("hiz downsample"),
            layout: Some(&down_pl),
            module: &down_module,
            entry_point: Some("cs_hiz_down"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self {
            depth_layout,
            down_layout,
            depth_pipeline,
            down_pipeline,
            size: (0, 0),
            generation: 0,
            texture: None,
            full_view: None,
            mip_views: Vec::new(),
            mip_sizes: Vec::new(),
            depth_bg_key: 0,
            depth_bg: None,
            down_bgs: Vec::new(),
        }
    }

    /// Current mip dimensions (empty before the first `record`).
    pub fn mip_sizes(&self) -> &[(u32, u32)] {
        &self.mip_sizes
    }

    /// Number of mip levels currently allocated.
    pub fn mip_count(&self) -> usize {
        self.mip_sizes.len()
    }

    /// Full mip-chain view (sample with `textureLoad(tex, coord, level)`).
    pub fn view(&self) -> Option<&wgpu::TextureView> {
        self.full_view.as_ref()
    }

    /// Underlying mip-chain texture (includes `COPY_SRC` for tests/diagnostics).
    pub fn texture(&self) -> Option<&wgpu::Texture> {
        self.texture.as_ref()
    }

    /// Bumped whenever the pyramid is reallocated.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Drop cached depth bind group (call when the render targets are rebuilt).
    pub fn invalidate_targets(&mut self) {
        self.depth_bg = None;
        self.depth_bg_key = 0;
    }

    fn ensure_size(&mut self, device: &wgpu::Device, size: (u32, u32)) {
        let size = (size.0.max(1), size.1.max(1));
        if size == self.size && self.texture.is_some() {
            return;
        }
        self.size = size;
        self.mip_sizes = mip_sizes_for(size);
        let mip_count = self.mip_sizes.len() as u32;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hiz depth pyramid"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: mip_count,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let full_view = texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("hiz full chain"),
            base_mip_level: 0,
            mip_level_count: Some(mip_count),
            ..Default::default()
        });
        let mut mip_views = Vec::with_capacity(self.mip_sizes.len());
        for level in 0..self.mip_sizes.len() {
            let v = texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("hiz mip view"),
                base_mip_level: level as u32,
                mip_level_count: Some(1),
                ..Default::default()
            });
            mip_views.push(v);
        }
        let mut down_bgs = Vec::with_capacity(mip_views.len().saturating_sub(1));
        for level in 1..mip_views.len() {
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("hiz downsample bg"),
                layout: &self.down_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&mip_views[level - 1]) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&mip_views[level]) },
                ],
            });
            down_bgs.push(bg);
        }
        self.texture = Some(texture);
        self.full_view = Some(full_view);
        self.mip_views = mip_views;
        self.down_bgs = down_bgs;
        self.depth_bg = None;
        self.depth_bg_key = 0;
        self.generation = self.generation.wrapping_add(1);
    }

    /// Build the pyramid from a reverse-Z depth view. Dispatches the full-res copy then one 2x2 MAX
    /// compute pass per coarser mip.
    pub fn record(&mut self, device: &wgpu::Device, enc: &mut wgpu::CommandEncoder, depth_view: &wgpu::TextureView, depth_size: (u32, u32)) {
        self.ensure_size(device, depth_size);
        let depth_key = depth_view as *const wgpu::TextureView as usize;
        if self.depth_bg.is_none() || self.depth_bg_key != depth_key {
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("hiz depth bg"),
                layout: &self.depth_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(depth_view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&self.mip_views[0]) },
                ],
            });
            self.depth_bg = Some(bg);
            self.depth_bg_key = depth_key;
        }
        let depth_bg = self.depth_bg.as_ref().expect("depth bind group built above");
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("hiz depth copy"), timestamp_writes: None });
            pass.set_pipeline(&self.depth_pipeline);
            pass.set_bind_group(0, depth_bg, &[]);
            let dims = self.mip_sizes[0];
            pass.dispatch_workgroups(dims.0.div_ceil(8), dims.1.div_ceil(8), 1);
        }
        for (idx, bg) in self.down_bgs.iter().enumerate() {
            let dims = self.mip_sizes[idx + 1];
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("hiz downsample"), timestamp_writes: None });
            pass.set_pipeline(&self.down_pipeline);
            pass.set_bind_group(0, bg, &[]);
            pass.dispatch_workgroups(dims.0.div_ceil(8), dims.1.div_ceil(8), 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mip_sizes_cover_typical_and_odd_resolutions() {
        let std = mip_sizes_for((1920, 1200));
        assert_eq!(std.len(), 8);
        assert_eq!(std[0], (1920, 1200));
        assert_eq!(std[7], (15, 9));
        let odd = mip_sizes_for((321, 201));
        assert_eq!(odd[0], (321, 201));
        assert_eq!(odd[1], (160, 100));
        assert_eq!(odd[2], (80, 50));
        assert_eq!(odd[3], (40, 25));
        assert_eq!(odd[4], (20, 12));
        assert_eq!(odd[5], (10, 6));
        // Every level halves with floor (hardware mip dimension rule) and stops once both axes <= 16.
        for i in 1..odd.len() {
            assert_eq!(odd[i].0, (odd[i - 1].0 / 2).max(1));
            assert_eq!(odd[i].1, (odd[i - 1].1 / 2).max(1));
        }
        assert!(odd.last().unwrap().0 <= 16 && odd.last().unwrap().1 <= 16);
        assert_eq!(mip_sizes_for((1, 1)), vec![(1, 1)]);
    }
}
