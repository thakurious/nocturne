//! `--bench`: scripted camera route, simulated-time driven, prints ONE JSON object on stdout.
//! Guide: `scripted-flight-benchmark--noniv-atlantis` (spline route evaluated by route time, warm-up excluded,
//! percentiles as sorted-copy index min(n-1, floor(0.99 n)), fps from summed wall intervals, GPU samples kept apart
//! from CPU samples and reported as unavailable rather than zero).
//! Route time = simulated time (frame k is always at k / 60 s), so every run renders identical camera poses.
//! Recording and GPU frame pacing come from `nocturne_app::bench`.

use crate::cli::Cli;
use crate::scene::Scene;
use glam::Vec3;
use nocturne_app::bench::{BenchRecorder, PacingController, MAX_IN_FLIGHT};
use nocturne_core::time::FixedStep;
use nocturne_render::*;
use std::time::Instant;

pub const WARMUP_FRAMES: usize = nocturne_app::bench::DEFAULT_WARMUP_FRAMES;

/// (eye, target) keyframes of the closed route.
const ROUTE: &[(Vec3, Vec3)] = &[
    (Vec3::new(0.0, 4.5, 14.0), Vec3::new(2.0, 1.0, -6.0)),
    (Vec3::new(-6.0, 2.5, 2.0), Vec3::new(0.0, 0.5, -8.0)),
    (Vec3::new(0.0, 3.0, -2.0), Vec3::new(0.0, 0.5, -10.0)),
    (Vec3::new(8.0, 2.5, -4.0), Vec3::new(20.0, 1.5, -16.0)),
    (Vec3::new(14.0, 3.5, -22.0), Vec3::new(18.0, 1.0, -14.0)),
    (Vec3::new(-10.0, 2.0, -26.0), Vec3::new(-45.0, 0.0, -45.0)),
    (Vec3::new(-30.0, 3.0, -16.0), Vec3::new(-50.0, 0.0, -50.0)),
    (Vec3::new(-14.0, 2.0, 0.0), Vec3::new(3.0, 5.0, -18.0)),
];

fn catmull(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, t: f32) -> Vec3 {
    let (t2, t3) = (t * t, t * t * t);
    0.5 * ((2.0 * p1) + (-p0 + p2) * t + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2 + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

/// Camera at normalised route parameter `u` in [0,1) (closed loop).
pub fn route_camera(u: f32) -> Camera {
    let n = ROUTE.len();
    let x = u.rem_euclid(1.0) * n as f32;
    let i = x.floor() as usize % n;
    let t = x - x.floor();
    let at = |k: isize| ROUTE[(i as isize + k).rem_euclid(n as isize) as usize];
    let eye = catmull(at(-1).0, at(0).0, at(1).0, at(2).0, t);
    let target = catmull(at(-1).1, at(0).1, at(1).1, at(2).1, t);
    Camera::look_at(eye, target, 70f32.to_radians())
}

/// Lab-facing recorder wrapper over the engine `BenchRecorder`; keeps the two-argument `push` used by the
/// lab's other scenes and the existing `run`/windowed call sites.
pub struct Recorder {
    inner: BenchRecorder,
}

impl Default for Recorder {
    fn default() -> Self {
        Self { inner: BenchRecorder::new(WARMUP_FRAMES) }
    }
}

impl Recorder {
    pub fn push(&mut self, frame_ms: f32, s: &FrameStats) {
        let scale = if s.output_size.0 > 0 { s.render_size.0 as f32 / s.output_size.0 as f32 } else { 1.0 };
        self.inner.push(frame_ms, 0.0, scale, s);
    }

    /// Mark the warm-up as already done (used by the A/B arm B recorder, which runs without warm-up frames).
    pub fn skip_warmup(&mut self) {
        self.inner.seen = self.inner.warmup_frames;
    }

    /// Standard JSON object plus extra `"key": value` fields (already JSON-formatted) inserted before the closing brace.
    pub fn json_with_extra(&self, adapter: &str, settings: &RenderSettings, size: (u32, u32), render_size: (u32, u32), seconds: f32, windowed: bool, extra_fields: &str) -> String {
        self.inner.to_json(adapter, settings, size, render_size, seconds, windowed, extra_fields)
    }

    pub fn json(&self, adapter: &str, settings: &RenderSettings, size: (u32, u32), render_size: (u32, u32), seconds: f32, windowed: bool) -> String {
        self.inner.to_json(adapter, settings, size, render_size, seconds, windowed, "")
    }
}

/// Offscreen benchmark (default).
pub fn run(cli: &Cli, seconds: f32) -> Result<(), String> {
    if crate::waterscene::is_water_scene(cli) { return crate::waterscene::run_bench(cli, seconds); } // W4-W1
    if crate::terrainscene::is_terrain_scene(cli) { return crate::terrainscene::run_bench(cli, seconds); } // W5-3c
    let (w, h) = cli.size.unwrap_or((1920, 1200));
    let mut settings = RenderSettings::preset(cli.preset.unwrap_or(QualityPreset::High));
    if let Some(d) = cli.debug_view {
        settings.debug_view = d;
    }
    cli.apply_overrides(&mut settings);
    let gpu = create_device(None)?;
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, settings);
    let pipelined = cli.pipelined;
    renderer.set_sync_timings(!pipelined);
    let mut pacing = PacingController::new(pipelined, MAX_IN_FLIGHT);
    let mut scene = Scene::new(&mut renderer, cli);
    // Offscreen colour target (no readback in the timed loop).
    let target = renderer.device().create_texture(&wgpu::TextureDescriptor {
        label: Some("bench target"),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = target.create_view(&Default::default());
    let total = (seconds * 60.0) as usize + WARMUP_FRAMES;
    let mut step = FixedStep::manual(1);
    let mut rec = Recorder::default();
    let mut rec_b = Recorder::default();
    let settings_a = *renderer.settings();
    let mut settings_b = settings_a;
    Cli::apply_list(&cli.ab, &mut settings_b);
    let ab = !cli.ab.is_empty();
    let mut render_size = (0, 0);
    for fi in 0..total {
        // A/B mode: alternate arms every 12 frames (the 30 warm-up frames run on A).
        let arm_b = ab && fi >= WARMUP_FRAMES && ((fi - WARMUP_FRAMES) / 12) % 2 == 1;
        if ab && (fi == 0 || fi >= WARMUP_FRAMES && (fi - WARMUP_FRAMES) % 12 == 0) {
            renderer.set_settings(if arm_b { settings_b } else { settings_a });
        }
        let t0 = Instant::now();
        let r = step.advance(0.0);
        for _ in 0..r.ticks {
            scene.tick();
        }
        let sim_t = step.sim_time() as f32;
        let cam = scene.route_camera(sim_t / seconds);
        let frame = scene.frame(cam, 1.0, sim_t, step.dt());
        let stats = renderer.render(&frame, &view);
        let ms = pacing.finish_frame(&renderer, t0);
        render_size = stats.render_size;
        if arm_b {
            rec_b.skip_warmup(); // arm B has no warm-up of its own
            rec_b.push(ms, &stats);
        } else {
            rec.push(ms, &stats);
        }
    }
    if pipelined {
        renderer.wait_idle();
    }
    let errs = gpu.errors();
    println!("{}", rec.json(&gpu.info.name, &settings_a, (w, h), render_size, seconds, false));
    if ab {
        println!("{}", rec_b.json(&gpu.info.name, &settings_b, (w, h), render_size, seconds, false));
    }
    if errs > 0 {
        return Err(format!("{errs} wgpu errors during bench"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn route_is_continuous_and_closed() {
        let a = route_camera(0.0);
        let b = route_camera(1.0);
        assert!((a.pos - b.pos).length() < 1e-3);
        let mut prev = route_camera(0.0).pos;
        for k in 1..=2000 {
            let p = route_camera(k as f32 / 2000.0).pos;
            assert!((p - prev).length() < 0.5, "jump at {k}");
            prev = p;
        }
    }
    #[test]
    fn percentile_index_matches_guide() {
        let mut r = BenchRecorder::new(0);
        for ms in [10.0f32, 12.0, 16.7, 33.0] {
            r.push(ms, 0.0, 1.0, &FrameStats::default());
        }
        let j = r.to_json("x", &RenderSettings::default(), (1, 1), (1, 1), 1.0, false, "");
        assert!(j.contains("\"p99\": 33.0000"), "{j}");
    }
    #[test]
    fn recoder_wrapper_skips_warmup_for_arm_b() {
        let mut r = Recorder::default();
        for _ in 0..WARMUP_FRAMES {
            r.push(1.0, &FrameStats::default());
        }
        r.skip_warmup();
        r.push(12.5, &FrameStats::default());
        let j = r.json("x", &RenderSettings::default(), (2, 2), (2, 2), 1.0, false);
        assert!(j.contains("\"frames\": 1"), "{j}");
        assert!(j.contains("\"p99\": 12.5000"), "{j}");
    }
}
