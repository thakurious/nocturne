//! `--bench`: scripted route WITH the simulation running a scripted firefight; prints ONE JSON object on stdout.
//! Guide: `scripted-flight-benchmark--noniv-atlantis` (route evaluated by route time, warm-up excluded, percentiles as
//! sorted-copy index min(n-1, floor(p n)), fps from summed wall intervals, GPU samples kept apart from CPU samples and
//! reported as unavailable rather than zero). Route time = simulated time, so every run renders the same camera poses.
//!
//! The first second of the route is the player's own camera (weapon raised, the firefight in front of it: this is where
//! particles, decals, machines and the viewmodel cost shows); then the camera flies the level route, still with the
//! sim running, the viewmodel drawn and the effects alive.

use crate::cli::{apply_list, Cli};
use crate::game::Game;
use crate::script;
use crate::scene::route_camera;
use nocturne_render::*;
use std::collections::BTreeMap;
use std::time::Instant;

pub const WARMUP_FRAMES: usize = 30;
/// Frames the player's own camera is used at the start of the route.
pub const PLAYER_VIEW_FRAMES: usize = 60;

#[derive(Default)]
pub struct Recorder {
    pub frame_ms: Vec<f32>,
    pub cpu_ms: Vec<f32>,
    pub gpu_frame_ms: Vec<f32>,
    pub sim_ms: Vec<f32>,
    pub scale: Vec<f32>,
    pass_cpu: BTreeMap<&'static str, (f64, u32)>,
    pass_gpu: BTreeMap<&'static str, (f64, u32)>,
    gpu_total: (f64, u32),
    pub draw_calls: u64,
    pub triangles: u64,
    pub drawn: u64,
    pub culled: u64,
    pub lights: u64,
    counted: u64,
    pub seen: usize,
}

impl Recorder {
    pub fn push(&mut self, frame_ms: f32, sim_ms: f32, scale: f32, s: &FrameStats) {
        self.seen += 1;
        if self.seen <= WARMUP_FRAMES {
            return;
        }
        self.frame_ms.push(frame_ms);
        self.cpu_ms.push(s.cpu_ms);
        if s.gpu_timing_available {
            self.gpu_frame_ms.push(s.gpu_ms);
        }
        self.sim_ms.push(sim_ms);
        self.scale.push(scale);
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
        self.drawn += s.instances_drawn as u64;
        self.culled += s.instances_culled as u64;
        self.lights += s.lights as u64;
        self.counted += 1;
    }

    pub fn json(&self, adapter: &str, settings: &RenderSettings, size: (u32, u32), seconds: f32, windowed: bool, extra: &str) -> String {
        let n = self.frame_ms.len().max(1);
        let pct = |v: &[f32], p: f32| {
            let mut s = v.to_vec();
            s.sort_by(|a, b| a.total_cmp(b));
            s.get(((p * n as f32) as usize).min(n.saturating_sub(1))).copied().unwrap_or(0.0)
        };
        let sum: f32 = self.frame_ms.iter().sum();
        let avg = sum / n as f32;
        let fps = if sum > 0.0 { n as f32 / (sum / 1000.0) } else { 0.0 };
        let c = self.counted.max(1) as f64;
        let avg_of = |m: &BTreeMap<&'static str, (f64, u32)>| m.iter().map(|(k, (s, c))| format!("\"{k}\": {:.4}", s / (*c).max(1) as f64)).collect::<Vec<_>>().join(", ");
        let cpu_avg = self.cpu_ms.iter().sum::<f32>() / n as f32;
        let sim_avg = self.sim_ms.iter().sum::<f32>() / n as f32;
        let gpu_total = if self.gpu_total.1 > 0 { format!("{:.4}", self.gpu_total.0 / self.gpu_total.1 as f64) } else { "null".into() };
        let gpu_over = self.frame_ms.iter().filter(|&&m| m > 16.67).count();
        let scale_avg = self.scale.iter().sum::<f32>() / n as f32;
        let scale_min = self.scale.iter().copied().fold(1.0f32, f32::min);
        format!(
            "{{\"frames\": {}, \"warmup_discarded\": {}, \"seconds_requested\": {}, \"windowed\": {}, \"adapter\": \"{}\", \"output_size\": [{}, {}], \
\"frame_ms\": {{\"avg\": {:.4}, \"p50\": {:.4}, \"p95\": {:.4}, \"p99\": {:.4}, \"max\": {:.4}}}, \"frames_over_16_7_ms\": {}, \"avg_fps\": {:.2}, \
\"gpu_ms_avg\": {}, \"gpu_ms_p95\": {:.4}, \"render_cpu_ms_avg\": {:.4}, \"sim_ms\": {{\"avg\": {:.4}, \"p95\": {:.4}, \"max\": {:.4}}}, \
\"render_scale\": {{\"avg\": {:.3}, \"min\": {:.3}}}, \"pass_cpu_ms\": {{{}}}, \"pass_gpu_ms\": {{{}}}, \
\"draw_calls_avg\": {:.1}, \"triangles_avg\": {:.0}, \"instances_drawn_avg\": {:.1}, \"instances_culled_avg\": {:.1}, \"lights_avg\": {:.1}, {}\
\"settings\": {{\"preset_render_scale\": {}, \"dynamic_resolution\": {}, \"drs_target_ms\": {}, \"shadow_size\": {}, \"shadow_cascades\": {}, \"gtao\": {}, \"taa\": {}, \"lod_bias\": {}, \"parallax\": {}, \"anisotropy\": {}, \"max_lights\": {}}}}}",
            n, WARMUP_FRAMES, seconds, windowed, adapter, size.0, size.1,
            avg, pct(&self.frame_ms, 0.50), pct(&self.frame_ms, 0.95), pct(&self.frame_ms, 0.99), self.frame_ms.iter().copied().fold(0.0, f32::max), gpu_over, fps,
            gpu_total, { let mut g = self.gpu_frame_ms.clone(); g.sort_by(|a, b| a.total_cmp(b)); g.get(((0.95 * g.len() as f32) as usize).min(g.len().saturating_sub(1))).copied().unwrap_or(0.0) }, cpu_avg, sim_avg, pct(&self.sim_ms, 0.95), self.sim_ms.iter().copied().fold(0.0, f32::max),
            scale_avg, scale_min, avg_of(&self.pass_cpu), avg_of(&self.pass_gpu),
            self.draw_calls as f64 / c, self.triangles as f64 / c, self.drawn as f64 / c, self.culled as f64 / c, self.lights as f64 / c, extra,
            settings.render_scale, settings.dynamic_resolution, settings.drs_target_ms, settings.shadows.size, settings.shadows.cascades, settings.gtao_quality as u32, settings.taa, settings.lod_bias,
            settings.parallax_quality, settings.anisotropy, settings.max_lights,
        )
    }
}

/// Offscreen benchmark (default).
pub fn run(cli: &Cli, seconds: f32) -> Result<(), String> {
    let (w, h) = cli.size.unwrap_or((1920, 1200));
    let mut settings = RenderSettings::preset(cli.preset.unwrap_or(QualityPreset::High));
    if let Some(d) = cli.debug_view {
        settings.debug_view = d;
    }
    crate::cli::shell_defaults(&mut settings);
    settings.dynamic_resolution = cli.drs.unwrap_or(true);
    apply_list(&cli.overrides, &mut settings);
    let gpu = create_device(None)?;
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, w, h, settings);
    renderer.set_sync_timings(!cli.pipelined); // pipelined: per-pass GPU ms arrive a few frames late, nothing waits
    let mut game: Game = crate::modes::make_game(&mut renderer, cli, None);
    game.set_manual_stepping();
    game.force_viewmodel = true;
    if let Some(t) = cli.time_of_day {
        game.request_time_of_day(t);
    }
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
    let spec = cli.script.clone().unwrap_or_else(|| "firefight:100000".into());
    let mut sc = script::parse(&spec)?;
    let total = (seconds * 60.0) as usize + WARMUP_FRAMES;
    let route = game.scene.route.clone();
    let mut rec = Recorder::default();
    let mut rec_b = Recorder::default();
    let settings_a = *renderer.settings();
    let mut settings_b = settings_a;
    apply_list(&cli.ab, &mut settings_b);
    let ab = !cli.ab.is_empty();
    let sim_start = game.stats.sim_ms_sum;
    let _ = sim_start;
    // Pipelined pacing: the game keeps up to MAX_IN_FLIGHT frames queued (CPU prepares N+1 while the GPU draws N). The frame time
    // is then the wall interval between frames, not CPU + GPU added together (docs/ENGINE_REVIEW.md section 1).
    const MAX_IN_FLIGHT: usize = 2;
    let pipelined = cli.pipelined;
    let done = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut submitted = 0usize;
    let mut last = Instant::now();
    for fi in 0..total {
        let arm_b = ab && fi >= WARMUP_FRAMES && ((fi - WARMUP_FRAMES) / 12) % 2 == 1;
        if ab && (fi == 0 || fi >= WARMUP_FRAMES && (fi - WARMUP_FRAMES) % 12 == 0) {
            renderer.set_settings(if arm_b { settings_b } else { settings_a });
        }
        let t0 = Instant::now();
        // one fixed tick per frame (60 Hz of simulated time), scripted input
        let (inp, cmds) = sc.step(&game.snap, &game.level, None);
        let evs = sc.inject(&game.snap, &game.level); // effects-review scripts inject presenter-only events
        game.presenter.on_events(&evs, &game.snap);
        let before = game.stats.sim_ms_sum;
        crate::modes::capture::step_tick(&mut game, inp, cmds);
        let sim_ms = (game.stats.sim_ms_sum - before) as f32;
        sc.observe(&game.events);
        let k = fi.saturating_sub(WARMUP_FRAMES);
        let cam = if k < PLAYER_VIEW_FRAMES { None } else { Some(route_camera(&route, (k - PLAYER_VIEW_FRAMES) as f32 / ((seconds * 60.0) - PLAYER_VIEW_FRAMES as f32).max(1.0), 75.0)) };
        let frame = game.frame(&renderer, 1.0, nocturne_core::SIM_DT, nocturne_core::SIM_DT, cam, (w, h));
        let stats = renderer.render(&frame, &view);
        let ms = if pipelined {
            submitted += 1;
            let d = done.clone();
            renderer.queue().on_submitted_work_done(move || {
                d.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            });
            while submitted - done.load(std::sync::atomic::Ordering::Acquire) > MAX_IN_FLIGHT {
                let _ = renderer.device().poll(wgpu::PollType::Poll);
                std::thread::sleep(std::time::Duration::from_micros(100));
            }
            let now = Instant::now();
            let ms = now.duration_since(last).as_secs_f32() * 1000.0;
            last = now;
            ms
        } else {
            renderer.wait_idle();
            t0.elapsed().as_secs_f32() * 1000.0
        };
        game.last_perf = Some(stats.clone());
        let scale = stats.render_size.0 as f32 / w as f32;
        if arm_b {
            rec_b.seen = WARMUP_FRAMES + 1;
            rec_b.push(ms, sim_ms, scale, &stats);
        } else {
            rec.push(ms, sim_ms, scale, &stats);
        }
    }
    let errs = gpu.errors();
    let extra = format!(
        "\"pacing\": \"{}\", \"script\": \"{}\", \"sim\": {{\"ticks\": {}, \"entities_last\": {}, \"machines_alive_last\": {}, \"kills_last\": {}, \"sim_reported_ms_avg\": {:.4}}}, \"muzzle_offset_m\": {{\"mean\": {:.4}, \"max\": {:.4}, \"shots\": {}, \"screen_px_mean\": {:.1}}}, ",
        if pipelined { "pipelined_2_in_flight" } else { "serialised_wait_idle" },
        spec,
        game.stats.ticks,
        game.snap.entities.len(),
        game.snap.hud.enemies_alive,
        game.snap.hud.kills,
        game.stats.sim_reported_ms_sum / game.stats.ticks.max(1) as f64,
        game.stats.muzzle_offset_sum / game.stats.muzzle_samples.max(1) as f64,
        game.stats.muzzle_offset_max,
        game.stats.muzzle_samples,
        game.stats.muzzle_px_sum / game.stats.muzzle_samples.max(1) as f64
    );
    println!("{}", rec.json(&gpu.info.name, &settings_a, (w, h), seconds, false, &extra));
    if ab {
        println!("{}", rec_b.json(&gpu.info.name, &settings_b, (w, h), seconds, false, &extra));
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
    fn percentile_index_matches_guide() {
        let mut r = Recorder::default();
        for ms in [10.0f32, 12.0, 16.7, 33.0] {
            r.frame_ms.push(ms);
            r.sim_ms.push(1.0);
            r.scale.push(1.0);
            r.cpu_ms.push(1.0);
        }
        let j = r.json("x", &RenderSettings::default(), (1, 1), 1.0, false, "");
        assert!(j.contains("\"p99\": 33.0000"), "{j}");
        assert!(j.contains("\"frames_over_16_7_ms\": 2"), "{j}");
    }
}
