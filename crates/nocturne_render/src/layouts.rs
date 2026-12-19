//! Bind group layouts shared by every pass. Group numbers are a frozen contract (see README):
//!   group 0 = frame (globals, instances, materials)     group 1 = lighting resources
//!   group 2 = material texture arrays                   group 3 = pass-private (each pass defines its own)

use wgpu::*;

pub struct BindLayouts {
    pub frame: BindGroupLayout,
    pub lighting: BindGroupLayout,
    pub material: BindGroupLayout,
}

fn buf(binding: u32, vis: ShaderStages, ty: BufferBindingType) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    }
}
fn tex(binding: u32, vis: ShaderStages, sample: TextureSampleType, dim: TextureViewDimension) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: BindingType::Texture { sample_type: sample, view_dimension: dim, multisampled: false },
        count: None,
    }
}
fn samp(binding: u32, vis: ShaderStages, ty: SamplerBindingType) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry { binding, visibility: vis, ty: BindingType::Sampler(ty), count: None }
}
pub fn float_tex(binding: u32, vis: ShaderStages, dim: TextureViewDimension) -> BindGroupLayoutEntry {
    tex(binding, vis, TextureSampleType::Float { filterable: true }, dim)
}
pub fn depth_tex(binding: u32, vis: ShaderStages, dim: TextureViewDimension) -> BindGroupLayoutEntry {
    tex(binding, vis, TextureSampleType::Depth, dim)
}
pub fn filtering_sampler(binding: u32, vis: ShaderStages) -> BindGroupLayoutEntry {
    samp(binding, vis, SamplerBindingType::Filtering)
}

impl BindLayouts {
    pub fn new(device: &Device) -> Self {
        let vf = ShaderStages::VERTEX | ShaderStages::FRAGMENT;
        let f = ShaderStages::FRAGMENT;
        let ro = BufferBindingType::Storage { read_only: true };
        let frame = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("bgl frame (group 0)"),
            entries: &[buf(0, vf, BufferBindingType::Uniform), buf(1, vf, ro), buf(2, vf, ro)],
        });
        let lighting = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("bgl lighting (group 1)"),
            entries: &[
                depth_tex(0, f, TextureViewDimension::D2Array),
                samp(1, f, SamplerBindingType::Comparison),
                buf(2, f, BufferBindingType::Uniform),
                buf(3, f, ro),
                buf(4, f, ro),
                float_tex(5, f, TextureViewDimension::D2),
                samp(6, f, SamplerBindingType::Filtering),
                // Sky-view LUT array (layer 0 = sun, layer 1 = moon): one sampled slot frees binding 13
                // for the reflection-probe cubemap while staying at 16 sampled textures/stage.
                float_tex(7, f, TextureViewDimension::D2Array),
                float_tex(9, f, TextureViewDimension::D3),
                depth_tex(10, f, TextureViewDimension::D2), // scene depth (prepass), for contact shadows
                float_tex(11, f, TextureViewDimension::D3), // probe irradiance (gi.rs)
                depth_tex(12, f, TextureViewDimension::D2), // local shadow atlas (4x4 tiles)
                float_tex(13, f, TextureViewDimension::Cube), // reflection probe / environment fallback
                buf(14, f, BufferBindingType::Uniform), // reflection probe params/center/extents
            ],
        });
        let material = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("bgl material textures (group 2)"),
            entries: &[
                float_tex(0, f, TextureViewDimension::D2Array),
                float_tex(1, f, TextureViewDimension::D2Array),
                float_tex(2, f, TextureViewDimension::D2Array),
                filtering_sampler(3, f),
                buf(4, f, BufferBindingType::Uniform), // material quality knobs (resources.rs MatKnobsGpu)
                float_tex(5, f, TextureViewDimension::D2), // world grunge atlas
                float_tex(6, f, TextureViewDimension::D2Array), // hero (imported texture) arrays: albedo, normal, ORM
                float_tex(7, f, TextureViewDimension::D2Array),
                float_tex(8, f, TextureViewDimension::D2Array),
                float_tex(9, f, TextureViewDimension::D2), // toroidal ground-track height/rim map (R=depth, G=rim)
            ],
        });
        Self { frame, lighting, material }
    }

    /// Pipeline layout from optional groups 0..=3. Pass `None` for groups a pipeline does not use.
    pub fn pipeline_layout(
        &self,
        device: &Device,
        label: &str,
        g0: bool,
        g1: bool,
        g2: bool,
        private: Option<&BindGroupLayout>,
    ) -> PipelineLayout {
        let groups = [g0.then_some(&self.frame), g1.then_some(&self.lighting), g2.then_some(&self.material), private];
        device.create_pipeline_layout(&PipelineLayoutDescriptor { label: Some(label), bind_group_layouts: &groups, immediate_size: 0 })
    }
}
