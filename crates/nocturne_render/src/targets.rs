//! Render-resolution targets, rebuilt on resize / render_scale change.
//! Render resolution = output * render_scale. Formats are part of the contract (README).

use wgpu::*;

pub const DEPTH_FORMAT: TextureFormat = TextureFormat::Depth32Float; // reverse-Z: clear 0.0, compare Greater
pub const NORMAL_FORMAT: TextureFormat = TextureFormat::Rgba16Float; // xyz world geometric normal, w roughness
pub const VELOCITY_FORMAT: TextureFormat = TextureFormat::Rg16Float; // uv(current) - uv(previous), unjittered
pub const HDR_FORMAT: TextureFormat = TextureFormat::Rgba16Float; // scene-linear radiance
/// W8-4A SSR geometry attachment from the forward pass: rgb = world normal * 0.5 + 0.5, a = final roughness.
pub const SSR_NORMAL_FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;

pub struct Target {
    pub texture: Texture,
    pub view: TextureView,
}

fn make(device: &Device, label: &str, size: (u32, u32), format: TextureFormat, usage: TextureUsages) -> Target {
    let texture = device.create_texture(&TextureDescriptor {
        label: Some(label),
        size: Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&TextureViewDescriptor::default());
    Target { texture, view }
}

pub struct Targets {
    pub render_size: (u32, u32),
    pub output_size: (u32, u32),
    pub depth: Target,
    pub normal_rough: Target,
    pub velocity: Target,
    /// Two HDR buffers: [0] is the scene colour the forward pass writes. [1] is for the TAA resolve / history.
    pub hdr: [Target; 2],
    /// Copies taken by the water pass before it draws (wave 4): the opaque scene colour (what is seen THROUGH the
    /// water) and the opaque depth (how far the bed is). Only written on frames that have water.
    pub scene_copy: Target,
    pub depth_copy: Target,
    /// W8-4A: forward-pass MRT attachment for SSR (world normal + final roughness after wetness/puddles).
    pub ssr_normal_rough: Target,
    /// W8-4A: pre-SSR copy of scene colour for screen-space reflection ray lookups.
    pub ssr_src: Target,
}

pub fn render_size_for(output: (u32, u32), scale: f32) -> (u32, u32) {
    let s = scale.clamp(0.25, 1.0);
    (((output.0 as f32 * s).round() as u32).max(1), ((output.1 as f32 * s).round() as u32).max(1))
}

impl Targets {
    pub fn new(device: &Device, output: (u32, u32), scale: f32) -> Self {
        let rs = render_size_for((output.0.max(1), output.1.max(1)), scale);
        let rt = TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;
        Self {
            render_size: rs,
            output_size: output,
            depth: make(device, "depth", rs, DEPTH_FORMAT, rt | TextureUsages::COPY_SRC),
            normal_rough: make(device, "normal+roughness", rs, NORMAL_FORMAT, rt),
            velocity: make(device, "velocity", rs, VELOCITY_FORMAT, rt),
            hdr: [
                make(device, "hdr0", rs, HDR_FORMAT, rt | TextureUsages::COPY_SRC),
                make(device, "hdr1", rs, HDR_FORMAT, rt | TextureUsages::COPY_SRC | TextureUsages::COPY_DST),
            ],
            scene_copy: make(device, "scene colour copy (water)", rs, HDR_FORMAT, TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST),
            depth_copy: make(device, "depth copy (water)", rs, DEPTH_FORMAT, TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST),
            ssr_normal_rough: make(device, "ssr normal+roughness", rs, SSR_NORMAL_FORMAT, rt),
            ssr_src: make(device, "ssr scene copy", rs, HDR_FORMAT, TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST),
        }
    }
    pub fn scene_color(&self) -> &Target {
        &self.hdr[0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scale_math() {
        assert_eq!(render_size_for((1920, 1200), 1.0), (1920, 1200));
        assert_eq!(render_size_for((1920, 1200), 0.5), (960, 600));
        assert_eq!(render_size_for((1, 1), 0.3), (1, 1));
    }
}
