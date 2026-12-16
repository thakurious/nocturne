//! mini_game: the smallest complete headless game loop. Fixed 60 Hz physics ticks, a kinematic player driven by
//! a scripted input, a Renderer, and one PNG every 60 ticks (3 images).

use glam::{Mat4, Quat, Vec3};
use nocturne_core::{Obb, SurfaceKind, TextureData, TextureKind, SIM_DT};
use nocturne_physics::{BodyDesc, CharacterController, CharacterState, PhysicsWorld, Shape};
use nocturne_render::{
    create_device, Camera, Environment, Light, MaterialDesc, MeshInstance, QualityPreset, RenderFrame,
    RenderSettings, Renderer, UiDrawList, wgpu,
};

pub const DEFAULT_OUT_DIR: &str = "/data/kestrel-scratch/w4-W4";
pub const TICKS: u32 = 180;
pub const IMAGE_EVERY: u32 = 60;

pub struct MiniGameResult {
    pub images: Vec<String>,
    pub ticks: u32,
    pub player_pos: [f32; 3],
    pub grounded: bool,
    pub crates_moved: usize,
    pub draw_calls: u32,
    pub triangles: u64,
    pub mean_luma: f32,
    pub gpu_errors: u32,
}

/// Run 180 fixed 60 Hz ticks, rendering and writing a PNG at ticks 60, 120 and 180.
pub fn run(out_dir: &str) -> Result<MiniGameResult, String> {
    let gpu = create_device(None).map_err(|e| format!("GPU device: {e}"))?;
    let (width, height) = (480u32, 300u32);
    let mut renderer = Renderer::new(
        &gpu,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        width,
        height,
        RenderSettings::preset(QualityPreset::High),
    );

    // One mesh (1 m bevel box) and one material for the floor and every crate.
    let mesh = nocturne_procgen::meshkit::bevel_box(Vec3::splat(0.5), 0.04, 2);
    let mesh_id = renderer.upload_mesh(&mesh);
    let albedo = TextureData::solid(16, 16, TextureKind::Srgb, [176, 148, 108, 255]);
    let normal = TextureData::solid(16, 16, TextureKind::Linear, [128, 128, 255, 255]);
    let orm = TextureData::solid(16, 16, TextureKind::Linear, [255, 195, 20, 128]);
    let material_id = renderer.create_material(&MaterialDesc::standard(&albedo, &normal, &orm));

    let mut world = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    world.add_static(
        Obb::axis_aligned(Vec3::new(0.0, -0.5, 0.0), Vec3::new(20.0, 0.5, 20.0)),
        SurfaceKind::Concrete,
        0,
    );

    let crate_starts = [
        Vec3::new(0.0, 0.3, 4.0),
        Vec3::new(0.6, 0.3, 3.0),
        Vec3::new(-0.6, 0.3, 2.0),
        Vec3::new(0.9, 0.3, 1.0),
        Vec3::new(-0.9, 0.3, 0.0),
        Vec3::new(1.2, 0.3, -1.0),
    ];
    let mut crate_handles = Vec::new();
    for p in crate_starts {
        let desc = BodyDesc::new(Shape::Box { half: Vec3::splat(0.3) }, p).with_surface(SurfaceKind::Wood);
        crate_handles.push(world.add_body(desc));
    }

    let controller = CharacterController::default();
    let mut player = CharacterState::new(Vec3::new(0.0, 0.95, 7.0));
    let mut yaw = 0.0f32;
    let mut vy = 0.0f32;
    let env = Environment::at_time(17.5);
    let lights = [Light::point(Vec3::new(2.0, 3.0, 5.0), [1.0, 0.85, 0.7], 6.0, 12.0)];
    let ui = UiDrawList::default();

    let mut images = Vec::new();
    let mut last_draw_calls = 0u32;
    let mut last_triangles = 0u64;
    let mut last_luma = 0.0f32;

    for tick in 1..=TICKS {
        // Scripted input: walk straight, turn left for 1 s, turn right for 1 s.
        let speed = if tick <= 120 { 3.0 } else { 2.5 };
        let forward = Vec3::new(yaw.sin(), 0.0, -yaw.cos());
        let desired_xz = forward * (speed * SIM_DT);
        vy -= 9.81 * SIM_DT;
        let desired = desired_xz + Vec3::Y * (vy * SIM_DT);
        controller.move_and_slide(&mut world, &mut player, desired, SIM_DT);
        if player.grounded && vy < 0.0 {
            vy = 0.0;
        }
        if (61..=120).contains(&tick) {
            yaw += 0.8 * SIM_DT;
        } else if tick > 120 {
            yaw -= 1.6 * SIM_DT;
        }
        world.step(SIM_DT);

        if tick % IMAGE_EVERY == 0 {
            let eye = player.pos + Vec3::new(0.0, 0.72, 0.0);
            let forward = Vec3::new(yaw.sin(), 0.0, -yaw.cos());
            let camera = Camera::look_at(eye, eye + forward * 6.0 + Vec3::new(0.0, -0.45, 0.0), 62f32.to_radians());

            let mut instances = vec![MeshInstance::new(
                mesh_id,
                material_id,
                Mat4::from_scale_rotation_translation(Vec3::new(24.0, 0.1, 24.0), Quat::IDENTITY, Vec3::new(0.0, -0.05, 0.0)),
            )];
            for h in &crate_handles {
                let b = world.body(*h).ok_or_else(|| format!("crate body {h:?} disappeared"))?;
                if !b.pos.is_finite() {
                    return Err(format!("non-finite crate position at tick {tick}: {:?}", b.pos));
                }
                instances.push(MeshInstance::new(
                    mesh_id,
                    material_id,
                    Mat4::from_scale_rotation_translation(Vec3::splat(0.6), b.rot, b.pos),
                ));
            }
            let frame = RenderFrame {
                camera,
                time: tick as f32 * SIM_DT,
                dt: SIM_DT,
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
            if px.len() != (width * height * 4) as usize {
                return Err(format!("render at tick {tick} returned {} bytes", px.len()));
            }
            last_luma = crate::mean_luma(&px);
            if last_luma < 1.0 {
                return Err(format!("frame at tick {tick} is black (mean luminance {last_luma:.3})"));
            }
            last_draw_calls = stats.draw_calls;
            last_triangles = stats.triangles;
            let path = format!("{}/mini_game_{:03}.png", out_dir.trim_end_matches('/'), tick);
            crate::write_png(&path, width, height, &px)?;
            images.push(path);
        }
    }

    let mut moved = 0usize;
    for (h, start) in crate_handles.iter().zip(crate_starts.iter()) {
        if let Some(b) = world.body(*h) {
            if (b.pos - *start).length() > 0.05 {
                moved += 1;
            }
        }
    }
    let error_count = gpu.errors();
    if error_count > 0 {
        return Err(format!("{error_count} wgpu validation error(s)"));
    }
    Ok(MiniGameResult {
        images,
        ticks: TICKS,
        player_pos: [player.pos.x, player.pos.y, player.pos.z],
        grounded: player.grounded,
        crates_moved: moved,
        draw_calls: last_draw_calls,
        triangles: last_triangles,
        mean_luma: last_luma,
        gpu_errors: error_count,
    })
}

impl MiniGameResult {
    pub fn to_json(&self) -> String {
        let images: Vec<String> = self.images.iter().map(|p| format!("\"{}\"", crate::json_escape(p))).collect();
        format!(
            "{{\"sample\":\"mini_game\",\"ticks\":{},\"images\":[{}],\"player_pos\":[{:.3},{:.3},{:.3}],\"grounded\":{},\"crates_moved\":{},\"draw_calls\":{},\"triangles\":{},\"mean_luma\":{:.2},\"gpu_errors\":{}}}",
            self.ticks,
            images.join(","),
            self.player_pos[0],
            self.player_pos[1],
            self.player_pos[2],
            self.grounded,
            self.crates_moved,
            self.draw_calls,
            self.triangles,
            self.mean_luma,
            self.gpu_errors
        )
    }
}
