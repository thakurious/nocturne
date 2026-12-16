//! render_scene: headless GPU render of a sunlit floor and three objects, written to a PNG.

use glam::{Mat4, Quat, Vec3};
use nocturne_core::{MeshData, TextureData, TextureKind};
use nocturne_render::{
    create_device, Camera, Environment, FrameStats, Light, MaterialDesc, MeshInstance, QualityPreset, RenderFrame,
    RenderSettings, Renderer, UiDrawList, wgpu,
};

pub const DEFAULT_PNG: &str = "/data/kestrel-scratch/w4-W4/render_scene.png";

pub struct RenderSceneResult {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub png_bytes: usize,
    pub mean_luma: f32,
    pub stats: FrameStats,
    pub gpu_errors: u32,
    pub adapter: String,
}

/// Create a headless device and renderer, upload one bevel-box mesh and one material, render four frames, write a PNG.
pub fn run(path: &str) -> Result<RenderSceneResult, String> {
    let gpu = create_device(None).map_err(|e| format!("GPU device: {e}"))?;
    let (width, height) = (640u32, 400u32);
    let mut renderer = Renderer::new(
        &gpu,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        width,
        height,
        RenderSettings::preset(QualityPreset::High),
    );

    // One mesh (a 1 m bevel box centred on the origin) reused for the floor and the three objects.
    let mesh: MeshData = nocturne_procgen::meshkit::bevel_box(Vec3::splat(0.5), 0.04, 2);
    if !mesh.is_consistent() {
        return Err("bevel_box mesh is not consistent".into());
    }
    let mesh_id = renderer.upload_mesh(&mesh);

    let albedo = TextureData::solid(16, 16, TextureKind::Srgb, [190, 168, 132, 255]);
    let normal = TextureData::solid(16, 16, TextureKind::Linear, [128, 128, 255, 255]);
    // ORM: r = AO, g = roughness, b = metallic, a = height (0.5 = mean surface).
    let orm = TextureData::solid(16, 16, TextureKind::Linear, [255, 170, 20, 128]);
    let material_id = renderer.create_material(&MaterialDesc::standard(&albedo, &normal, &orm));

    let objects = [
        (Vec3::new(-1.5, 0.5, 0.0), Quat::from_rotation_y(0.35), Vec3::splat(1.0)),
        (Vec3::new(0.0, 0.5, 0.0), Quat::from_rotation_y(-0.4), Vec3::splat(1.0)),
        (Vec3::new(1.5, 0.5, 0.0), Quat::from_rotation_y(0.6), Vec3::new(1.0, 1.0, 1.0)),
    ];
    let mut instances = vec![MeshInstance::new(
        mesh_id,
        material_id,
        Mat4::from_scale_rotation_translation(Vec3::new(12.0, 0.1, 12.0), Quat::IDENTITY, Vec3::new(0.0, -0.05, 0.0)),
    )];
    for (pos, rot, scale) in objects {
        instances.push(MeshInstance::new(
            mesh_id,
            material_id,
            Mat4::from_scale_rotation_translation(scale, rot, pos),
        ));
    }

    let camera = Camera::look_at(Vec3::new(0.0, 2.1, 5.2), Vec3::new(0.0, 0.55, 0.0), 55f32.to_radians());
    let env = Environment::at_time(17.5);
    let lights = [Light::point(Vec3::new(-2.0, 3.0, 2.5), [1.0, 0.85, 0.7], 4.0, 8.0)];
    let ui = UiDrawList::default();

    let mut pixels = Vec::new();
    let mut last_stats = FrameStats::default();
    let frames = 4u32;
    for i in 0..frames {
        let frame = RenderFrame {
            camera,
            time: i as f32 / 60.0,
            dt: 1.0 / 60.0,
            env,
            instances: &instances,
            lights: &lights,
            particles: &[],
            decals: &[],
            lines: &[],
            ui: &ui,
            water: &[],
            grass: None,
            impostors: &[],
        };
        let (px, stats) = renderer.render_to_rgba8_with_stats(&frame);
        pixels = px;
        last_stats = stats;
    }
    if pixels.len() != (width * height * 4) as usize {
        return Err(format!("render returned {} bytes, expected {}", pixels.len(), width * height * 4));
    }
    let mean_luma = crate::mean_luma(&pixels);
    if mean_luma < 1.0 {
        return Err(format!("rendered image is black (mean luminance {mean_luma:.3})"));
    }
    let gpu_errors = gpu.errors();
    if gpu_errors > 0 {
        return Err(format!("{gpu_errors} wgpu validation error(s)"));
    }
    let png_bytes = crate::write_png(path, width, height, &pixels)?;
    Ok(RenderSceneResult {
        path: path.to_string(),
        width,
        height,
        frames,
        png_bytes,
        mean_luma,
        stats: last_stats,
        gpu_errors,
        adapter: gpu.info.name.clone(),
    })
}

impl RenderSceneResult {
    pub fn to_json(&self) -> String {
        format!(
            "{{\"sample\":\"render_scene\",\"path\":\"{}\",\"width\":{},\"height\":{},\"frames\":{},\"png_bytes\":{},\"mean_luma\":{:.2},\"draw_calls\":{},\"triangles\":{},\"instances_drawn\":{},\"instances_culled\":{},\"cpu_ms\":{:.3},\"gpu_ms\":{:.3},\"gpu_errors\":{},\"adapter\":\"{}\"}}",
            crate::json_escape(&self.path),
            self.width,
            self.height,
            self.frames,
            self.png_bytes,
            self.mean_luma,
            self.stats.draw_calls,
            self.stats.triangles,
            self.stats.instances_drawn,
            self.stats.instances_culled,
            self.stats.cpu_ms,
            self.stats.gpu_ms,
            self.gpu_errors,
            crate::json_escape(&self.adapter)
        )
    }
}
