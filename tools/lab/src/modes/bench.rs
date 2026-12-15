//! `--bench`: scripted camera route, simulated-time driven, prints ONE JSON object on stdout.
//! Guide: `scripted-flight-benchmark--noniv-atlantis` (spline route evaluated by route time, warm-up excluded,
//! percentiles as sorted-copy index min(n-1, floor(0.99 n)), fps from summed wall intervals, GPU samples kept apart
//! from CPU samples and reported as unavailable rather than zero).
//! Route time = simulated time (frame k is always at k / 60 s), so every run renders identical camera poses.

use crate::cli::Cli;
use crate::scene::Scene;
use glam::Vec3;
use nocturne_core::time::FixedStep;
use nocturne_render::*;
use std::collections::BTreeMap;
use std::time::Instant;

pub const WARMUP_FRAMES: usize = 30;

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

#[derive(Default)]
pub struct Recorder {
    pub frame_ms: Vec<f32>,
    pub cpu_ms: Vec<f32>,
    pass_cpu: BTreeMap<&'static str, (f64, u32)>,
    pass_gpu: BTreeMap<&'static str, (f64, u32)>,
    gpu_total: (f64, u32),
    pub draw_calls: u64,
    pub triangles: u64,
    pub tris_main: u64,
    pub lod_switches: u64,
    pub lod_switch_max: u32,
    pub drawn: u64,
    pub culled: u64,
    pub batches: u64,
    pub lights: u64,
    counted: u64,
    pub seen: usize,
}

impl Recorder {
    pub fn push(&mut self, frame_ms: f32, s: &FrameStats) {
        self.seen += 1;
        if self.seen <= WARMUP_FRAMES {
            return;
        }
        self.frame_ms.push(frame_ms);
        self.cpu_ms.push(s.cpu_ms);
        for p in &s.passes {
            let e = self.pass_cpu.entry(p.name).or_default();
            e.0 += p.cpu_ms as f64;
            e.1 += 1;
            if let Some(g) = p.gpu_ms {
                let e = self.pass_gpu.entry(p.name).or_default();
                e.0 += g as f64;
                e.1 += 1;
            }
        }
        if s.gpu_timing_available {
            self.gpu_total.0 += s.gpu_ms as f64;
            self.gpu_total.1 += 1;
        }
        self.draw_calls += s.draw_calls as u64;
        self.triangles += s.triangles;
        self.tris_main += s.triangles_main_view;
        self.lod_switches += s.lod_switches as u64;
        self.lod_switch_max = self.lod_switch_max.max(s.lod_switches);
        self.drawn += s.instances_drawn as u64;
        self.culled += s.instances_culled as u64;
        self.batches += s.batches as u64;
        self.lights += s.lights as u64;
        self.counted += 1;
    }


    /// Standard JSON object plus extra `"key": value` fields (already JSON-formatted) inserted before the closing brace.
    pub fn json_with_extra(&self, adapter: &str, settings: &RenderSettings, size: (u32, u32), render_size: (u32, u32), seconds: f32, windowed: bool, extra_fields: &str) -> String {
        let base = self.json(adapter, settings, size, render_size, seconds, windowed);
        let trimmed = base.strip_suffix('}').unwrap_or(&base);
        format!("{trimmed}, {extra_fields}}}")
    }

    pub fn json(&self, adapter: &str, settings: &RenderSettings, size: (u32, u32), render_size: (u32, u32), seconds: f32, windowed: bool) -> String {
        let n = self.frame_ms.len().max(1);
        let mut sorted = self.frame_ms.clone();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let pct = |p: f32| sorted.get(((p * n as f32) as usize).min(n - 1)).copied().unwrap_or(0.0);
        let sum: f32 = self.frame_ms.iter().sum();
        let avg = sum / n as f32;
        let fps = if sum > 0.0 { n as f32 / (sum / 1000.0) } else { 0.0 };
        let c = self.counted.max(1) as f64;
        let avg_of = |m: &BTreeMap<&'static str, (f64, u32)>| {
            m.iter().map(|(k, (s, c))| format!("\"{k}\": {:.4}", s / (*c).max(1) as f64)).collect::<Vec<_>>().join(", ")
        };
        let cpu_avg = self.cpu_ms.iter().sum::<f32>() / n as f32;
        let gpu_total = if self.gpu_total.1 > 0 { format!("{:.4}", self.gpu_total.0 / self.gpu_total.1 as f64) } else { "null".into() };
        format!(
            "{{\"frames\": {}, \"warmup_discarded\": {}, \"seconds_requested\": {}, \"windowed\": {}, \"adapter\": \"{}\", \"output_size\": [{}, {}], \"render_size\": [{}, {}], \
\"frame_ms\": {{\"avg\": {:.4}, \"p50\": {:.4}, \"p95\": {:.4}, \"p99\": {:.4}, \"max\": {:.4}}}, \"avg_fps\": {:.2}, \
\"render_cpu_ms_avg\": {:.4}, \"gpu_ms_avg\": {}, \"pass_cpu_ms\": {{{}}}, \"pass_gpu_ms\": {{{}}}, \
\"draw_calls_avg\": {:.1}, \"triangles_avg\": {:.0}, \"triangles_main_view_avg\": {:.0}, \"lod_switches_avg\": {:.2}, \"lod_switches_max\": {}, \"instances_drawn_avg\": {:.1}, \"instances_culled_avg\": {:.1}, \"batches_avg\": {:.1}, \"lights_avg\": {:.1}, \
\"settings\": {{\"render_scale\": {}, \"shadow_size\": {}, \"shadow_cascades\": {}, \"gtao\": {}, \"taa\": {}, \"lod_bias\": {}, \"parallax\": {}, \"anisotropy\": {}, \"texture_detail\": {}, \"max_lights\": {}, \"debug_view\": \"{}\"}}}}",
            n, WARMUP_FRAMES, seconds, windowed, adapter, size.0, size.1, render_size.0, render_size.1,
            avg, pct(0.50), pct(0.95), pct(0.99), sorted.last().copied().unwrap_or(0.0), fps,
            cpu_avg, gpu_total, avg_of(&self.pass_cpu), avg_of(&self.pass_gpu),
            self.draw_calls as f64 / c, self.triangles as f64 / c, self.tris_main as f64 / c, self.lod_switches as f64 / c, self.lod_switch_max, self.drawn as f64 / c, self.culled as f64 / c, self.batches as f64 / c, self.lights as f64 / c,
            settings.render_scale, settings.shadows.size, settings.shadows.cascades, settings.gtao_quality as u32, settings.taa, settings.lod_bias,
            settings.parallax_quality, settings.anisotropy, settings.texture_detail as u32, settings.max_lights, settings.debug_view.name(),
        )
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
    renderer.set_sync_timings(true);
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
        renderer.wait_idle();
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        render_size = stats.render_size;
        if arm_b {
            rec_b.seen = WARMUP_FRAMES + 1; // arm B has no warm-up of its own
            rec_b.push(ms, &stats);
        } else {
            rec.push(ms, &stats);
        }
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
        let mut r = Recorder::default();
        for ms in [10.0f32, 12.0, 16.7, 33.0] {
            r.frame_ms.push(ms);
        }
        let j = r.json("x", &RenderSettings::default(), (1, 1), (1, 1), 1.0, false);
        assert!(j.contains("\"p99\": 33.0000"), "{j}");
    }
}
