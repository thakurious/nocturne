//! Unified benchmark recorder and serialised/pipelined GPU frame pacing controller.
//!
//! Percentiles use a sorted copy indexed by `min(n - 1, floor(p * n))`, average FPS comes from the summed
//! wall intervals, warm-up frames are discarded before any sample is counted, and GPU samples are kept apart
//! from CPU samples and reported as `null` when timing is unavailable rather than as zero.

use nocturne_render::{FrameStats, RenderSettings, Renderer};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

/// Frames discarded at the start of a benchmark so shader caches, pipelines and clocks settle.
pub const DEFAULT_WARMUP_FRAMES: usize = 30;

/// Default number of frames kept in flight by pipelined pacing (matches a double-buffered window).
pub const MAX_IN_FLIGHT: usize = 2;

/// Records per-frame benchmark samples, discards warm-up frames and formats the standard JSON object.
#[derive(Clone, Debug)]
pub struct BenchRecorder {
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
    pub triangles_main: u64,
    pub lod_switches: u64,
    pub lod_switches_max: u32,
    pub drawn: u64,
    pub culled: u64,
    pub batches: u64,
    pub lights: u64,
    pub seen: usize,
    pub warmup_frames: usize,
    counted: u64,
}

impl Default for BenchRecorder {
    fn default() -> Self {
        Self::new(DEFAULT_WARMUP_FRAMES)
    }
}

fn percentile_sorted(sorted: &[f32], p: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    let n = sorted.len();
    let idx = ((p * n as f32) as usize).min(n - 1);
    sorted[idx]
}

/// Structured summary of a benchmark run.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BenchSummary {
    pub frames: usize,
    pub avg_fps: f32,
    pub frame_ms_avg: f32,
    pub p50: f32,
    pub p95: f32,
    pub p99: f32,
    pub max: f32,
    pub frames_over_16_7_ms: usize,
    /// Mean GPU frame time when GPU timestamp samples arrived; `None` when timing is unavailable.
    pub gpu_ms_avg: Option<f32>,
    pub cpu_ms_avg: f32,
    pub sim_ms_avg: f32,
}

impl BenchRecorder {
    pub fn new(warmup_frames: usize) -> Self {
        Self {
            frame_ms: Vec::new(),
            cpu_ms: Vec::new(),
            gpu_frame_ms: Vec::new(),
            sim_ms: Vec::new(),
            scale: Vec::new(),
            pass_cpu: BTreeMap::new(),
            pass_gpu: BTreeMap::new(),
            gpu_total: (0.0, 0),
            draw_calls: 0,
            triangles: 0,
            triangles_main: 0,
            lod_switches: 0,
            lod_switches_max: 0,
            drawn: 0,
            culled: 0,
            batches: 0,
            lights: 0,
            seen: 0,
            warmup_frames,
            counted: 0,
        }
    }

    /// Record one rendered frame. Frames up to and including `warmup_frames` are counted in `seen` and dropped.
    pub fn push(&mut self, frame_ms: f32, sim_ms: f32, render_scale: f32, stats: &FrameStats) {
        self.seen += 1;
        if self.seen <= self.warmup_frames {
            return;
        }
        self.frame_ms.push(frame_ms);
        self.cpu_ms.push(stats.cpu_ms);
        if stats.gpu_timing_available {
            self.gpu_frame_ms.push(stats.gpu_ms);
            self.gpu_total.0 += stats.gpu_ms as f64;
            self.gpu_total.1 += 1;
        }
        self.sim_ms.push(sim_ms);
        self.scale.push(render_scale);
        for p in &stats.passes {
            let e = self.pass_cpu.entry(p.name).or_default();
            e.0 += p.cpu_ms as f64;
            e.1 += 1;
            if let Some(g) = p.gpu_ms {
                let e = self.pass_gpu.entry(p.name).or_default();
                e.0 += g as f64;
                e.1 += 1;
            }
        }
        self.draw_calls += stats.draw_calls as u64;
        self.triangles += stats.triangles;
        self.triangles_main += stats.triangles_main_view;
        self.lod_switches += stats.lod_switches as u64;
        self.lod_switches_max = self.lod_switches_max.max(stats.lod_switches);
        self.drawn += stats.instances_drawn as u64;
        self.culled += stats.instances_culled as u64;
        self.batches += stats.batches as u64;
        self.lights += stats.lights as u64;
        self.counted += 1;
    }

    /// Compute average, percentile, tail-count and GPU/CPU/sim averages over the recorded frames.
    pub fn summary(&self) -> BenchSummary {
        let n = self.frame_ms.len();
        if n == 0 {
            return BenchSummary::default();
        }
        let mut sorted = self.frame_ms.clone();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let sum: f32 = self.frame_ms.iter().sum();
        let avg = sum / n as f32;
        let fps = if sum > 0.0 { n as f32 / (sum / 1000.0) } else { 0.0 };
        let cpu_avg = self.cpu_ms.iter().sum::<f32>() / n as f32;
        let sim_avg = self.sim_ms.iter().sum::<f32>() / n as f32;
        let frames_over = self.frame_ms.iter().filter(|&&ms| ms > 16.67).count();
        let gpu_avg = if self.gpu_total.1 > 0 {
            Some((self.gpu_total.0 / self.gpu_total.1 as f64) as f32)
        } else {
            None
        };
        BenchSummary {
            frames: n,
            avg_fps: fps,
            frame_ms_avg: avg,
            p50: percentile_sorted(&sorted, 0.50),
            p95: percentile_sorted(&sorted, 0.95),
            p99: percentile_sorted(&sorted, 0.99),
            max: sorted.last().copied().unwrap_or(0.0),
            frames_over_16_7_ms: frames_over,
            gpu_ms_avg: gpu_avg,
            cpu_ms_avg: cpu_avg,
            sim_ms_avg: sim_avg,
        }
    }

    fn base_json(
        &self,
        adapter: &str,
        settings: &RenderSettings,
        output_size: (u32, u32),
        render_size: (u32, u32),
        seconds: f32,
        windowed: bool,
    ) -> String {
        let s = self.summary();
        let n = s.frames.max(1);
        let mut sorted_sim = self.sim_ms.clone();
        sorted_sim.sort_by(|a, b| a.total_cmp(b));
        let sim_p95 = percentile_sorted(&sorted_sim, 0.95);
        let sim_max = sorted_sim.last().copied().unwrap_or(0.0);
        let mut sorted_gpu = self.gpu_frame_ms.clone();
        sorted_gpu.sort_by(|a, b| a.total_cmp(b));
        let gpu_p95 = percentile_sorted(&sorted_gpu, 0.95);
        let gpu_avg = match s.gpu_ms_avg {
            Some(v) => format!("{v:.4}"),
            None => "null".to_string(),
        };
        let c = self.counted.max(1) as f64;
        let avg_of = |m: &BTreeMap<&'static str, (f64, u32)>| {
            m.iter()
                .map(|(k, (sum, count))| format!("\"{k}\": {:.4}", sum / (*count).max(1) as f64))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let scale_avg = self.scale.iter().sum::<f32>() / n as f32;
        let scale_min = self.scale.iter().copied().fold(1.0f32, f32::min);
        format!(
            "{{\"frames\": {}, \"warmup_discarded\": {}, \"seconds_requested\": {}, \"windowed\": {}, \"adapter\": \"{}\", \"output_size\": [{}, {}], \"render_size\": [{}, {}], \
\"frame_ms\": {{\"avg\": {:.4}, \"p50\": {:.4}, \"p95\": {:.4}, \"p99\": {:.4}, \"max\": {:.4}}}, \"frames_over_16_7_ms\": {}, \"avg_fps\": {:.2}, \
\"gpu_ms_avg\": {}, \"gpu_ms_p95\": {:.4}, \"render_cpu_ms_avg\": {:.4}, \"sim_ms\": {{\"avg\": {:.4}, \"p95\": {:.4}, \"max\": {:.4}}}, \
\"render_scale\": {{\"avg\": {:.3}, \"min\": {:.3}}}, \"pass_cpu_ms\": {{{}}}, \"pass_gpu_ms\": {{{}}}, \
\"draw_calls_avg\": {:.1}, \"triangles_avg\": {:.0}, \"triangles_main_view_avg\": {:.0}, \"lod_switches_avg\": {:.2}, \"lod_switches_max\": {}, \"instances_drawn_avg\": {:.1}, \"instances_culled_avg\": {:.1}, \"batches_avg\": {:.1}, \"lights_avg\": {:.1}, \
\"settings\": {{\"render_scale\": {}, \"dynamic_resolution\": {}, \"drs_target_ms\": {}, \"shadow_size\": {}, \"shadow_cascades\": {}, \"gtao\": {}, \"taa\": {}, \"lod_bias\": {}, \"parallax\": {}, \"anisotropy\": {}, \"texture_detail\": {}, \"max_lights\": {}, \"debug_view\": \"{}\"}}}}",
            s.frames,
            self.warmup_frames,
            seconds,
            windowed,
            adapter,
            output_size.0,
            output_size.1,
            render_size.0,
            render_size.1,
            s.frame_ms_avg,
            s.p50,
            s.p95,
            s.p99,
            s.max,
            s.frames_over_16_7_ms,
            s.avg_fps,
            gpu_avg,
            gpu_p95,
            s.cpu_ms_avg,
            s.sim_ms_avg,
            sim_p95,
            sim_max,
            scale_avg,
            scale_min,
            avg_of(&self.pass_cpu),
            avg_of(&self.pass_gpu),
            self.draw_calls as f64 / c,
            self.triangles as f64 / c,
            self.triangles_main as f64 / c,
            self.lod_switches as f64 / c,
            self.lod_switches_max,
            self.drawn as f64 / c,
            self.culled as f64 / c,
            self.batches as f64 / c,
            self.lights as f64 / c,
            settings.render_scale,
            settings.dynamic_resolution,
            settings.drs_target_ms,
            settings.shadows.size,
            settings.shadows.cascades,
            settings.gtao_quality as u32,
            settings.taa,
            settings.lod_bias,
            settings.parallax_quality,
            settings.anisotropy,
            settings.texture_detail as u32,
            settings.max_lights,
            settings.debug_view.name(),
        )
    }

    /// Standard JSON object plus extra `"key": value` fields (already JSON-formatted) inserted before the
    /// closing brace. An empty extra string leaves the object unchanged.
    pub fn to_json(
        &self,
        adapter: &str,
        settings: &RenderSettings,
        output_size: (u32, u32),
        render_size: (u32, u32),
        seconds: f32,
        windowed: bool,
        extra_fields: &str,
    ) -> String {
        let base = self.base_json(adapter, settings, output_size, render_size, seconds, windowed);
        let extra = extra_fields.trim().trim_end_matches(',').trim();
        if extra.is_empty() {
            return base;
        }
        let trimmed = base.strip_suffix('}').unwrap_or(&base);
        format!("{trimmed}, {extra}}}")
    }
}

/// GPU frame pacing for benchmarks: either serialised (`wait_idle` after every frame) or pipelined
/// (up to `max_in_flight` frames queued, frame time measured as the wall interval between submissions).
pub struct PacingController {
    pipelined: bool,
    max_in_flight: usize,
    submitted: usize,
    done: Arc<AtomicUsize>,
    last: Instant,
}

impl PacingController {
    pub fn new(pipelined: bool, max_in_flight: usize) -> Self {
        Self {
            pipelined,
            max_in_flight: max_in_flight.max(1),
            submitted: 0,
            done: Arc::new(AtomicUsize::new(0)),
            last: Instant::now(),
        }
    }

    pub fn is_pipelined(&self) -> bool {
        self.pipelined
    }

    /// Finish a frame after `renderer.render(...)` and return its time in milliseconds.
    /// Serialised mode waits for the GPU and returns `frame_start.elapsed()`. Pipelined mode queues a
    /// completion counter, waits only when more than `max_in_flight` frames are outstanding, and returns the
    /// wall interval since the previous frame.
    pub fn finish_frame(&mut self, renderer: &Renderer, frame_start: Instant) -> f32 {
        if !self.pipelined {
            renderer.wait_idle();
            return frame_start.elapsed().as_secs_f32() * 1000.0;
        }
        self.submitted += 1;
        let done = self.done.clone();
        renderer.queue().on_submitted_work_done(move || {
            done.fetch_add(1, Ordering::AcqRel);
        });
        while self.submitted.saturating_sub(self.done.load(Ordering::Acquire)) > self.max_in_flight {
            let _ = renderer.device().poll(wgpu::PollType::Poll);
            std::thread::sleep(std::time::Duration::from_micros(100));
        }
        let now = Instant::now();
        let ms = now.duration_since(self.last).as_secs_f32() * 1000.0;
        self.last = now;
        ms
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nocturne_render::PassStat;

    fn stats(cpu: f32, gpu: Option<f32>, draw_calls: u32, triangles: u64) -> FrameStats {
        FrameStats {
            cpu_ms: cpu,
            gpu_ms: gpu.unwrap_or(0.0),
            gpu_timing_available: gpu.is_some(),
            passes: vec![
                PassStat { name: "forward", cpu_ms: cpu * 0.5, gpu_ms: gpu.map(|g| g * 0.5) },
                PassStat { name: "post", cpu_ms: cpu * 0.25, gpu_ms: gpu.map(|g| g * 0.1) },
            ],
            draw_calls,
            triangles,
            triangles_main_view: triangles / 2,
            lod_switches: 2,
            instances_drawn: 100,
            instances_culled: 10,
            batches: 5,
            lights: 3,
            render_size: (640, 400),
            output_size: (640, 400),
        }
    }

    #[test]
    fn warmup_frames_are_discarded() {
        let mut r = BenchRecorder::new(2);
        for i in 0..5 {
            r.push(100.0 + i as f32, 1.0, 1.0, &stats(1.0, Some(2.0), 4, 100));
        }
        assert_eq!(r.seen, 5);
        assert_eq!(r.frame_ms.len(), 3);
        assert_eq!(r.frame_ms, vec![102.0, 103.0, 104.0]);
        assert_eq!(r.summary().frames, 3);
    }

    #[test]
    fn default_warmup_is_thirty_frames() {
        let mut r = BenchRecorder::default();
        assert_eq!(r.warmup_frames, DEFAULT_WARMUP_FRAMES);
        assert_eq!(DEFAULT_WARMUP_FRAMES, 30);
        for _ in 0..30 {
            r.push(50.0, 0.0, 1.0, &stats(1.0, None, 1, 10));
        }
        assert!(r.frame_ms.is_empty());
        assert_eq!(r.summary().frames, 0);
        r.push(50.0, 0.0, 1.0, &stats(1.0, None, 1, 10));
        assert_eq!(r.frame_ms.len(), 1);
    }

    #[test]
    fn percentiles_and_max_match_sorted_index() {
        let mut r = BenchRecorder::new(0);
        for ms in [10.0f32, 12.0, 16.7, 33.0] {
            r.push(ms, 0.5, 0.75, &stats(1.5, None, 4, 1000));
        }
        let s = r.summary();
        assert_eq!(s.frames, 4);
        assert_eq!(s.p50, 16.7);
        assert_eq!(s.p95, 33.0);
        assert_eq!(s.p99, 33.0);
        assert_eq!(s.max, 33.0);
        assert!((s.frame_ms_avg - 17.925).abs() < 1e-4);
        assert!((s.cpu_ms_avg - 1.5).abs() < 1e-6);
        assert!((s.sim_ms_avg - 0.5).abs() < 1e-6);
        assert_eq!(s.frames_over_16_7_ms, 2); // 16.7 > 16.67 and 33.0 > 16.67
        assert_eq!(s.gpu_ms_avg, None);
    }

    #[test]
    fn gpu_average_only_when_timing_available() {
        let mut r = BenchRecorder::new(0);
        r.push(10.0, 0.0, 1.0, &stats(1.0, Some(4.0), 1, 10));
        r.push(11.0, 0.0, 1.0, &stats(1.0, Some(6.0), 1, 10));
        r.push(12.0, 0.0, 1.0, &stats(1.0, None, 1, 10));
        let s = r.summary();
        assert_eq!(s.gpu_ms_avg, Some(5.0));
        assert_eq!(r.gpu_frame_ms.len(), 2);
        assert_eq!(r.pass_gpu["forward"], (5.0, 2));
        assert_eq!(r.pass_cpu["post"], (0.75, 3));
    }

    #[test]
    fn summary_counts_geometry_and_scale() {
        let mut r = BenchRecorder::new(0);
        r.push(10.0, 0.0, 0.5, &stats(1.0, None, 7, 1000));
        r.push(10.0, 0.0, 0.8, &stats(1.0, None, 7, 1000));
        let s = r.summary();
        assert_eq!(s.frames, 2);
        // avg_fps from summed wall intervals: 2 frames / 0.020 s = 100 fps.
        assert!((s.avg_fps - 100.0).abs() < 1e-3, "{}", s.avg_fps);
        assert_eq!(r.draw_calls, 14);
        assert_eq!(r.triangles, 2000);
        assert_eq!(r.triangles_main, 1000);
        assert_eq!(r.lod_switches, 4);
        assert_eq!(r.lod_switches_max, 2);
        assert_eq!(r.drawn, 200);
        assert_eq!(r.culled, 20);
        assert_eq!(r.batches, 10);
        assert_eq!(r.lights, 6);
    }

    #[test]
    fn json_is_valid_and_contains_extra_fields() {
        let mut r = BenchRecorder::new(0);
        r.push(10.0, 0.25, 0.8, &stats(1.0, Some(4.0), 12, 3000));
        r.push(20.0, 0.5, 0.8, &stats(1.0, Some(6.0), 12, 3000));
        let j = r.to_json(
            "Test Adapter",
            &RenderSettings::default(),
            (640, 400),
            (512, 320),
            2.0,
            false,
            "\"custom\": 42, \"nested\": {\"ok\": true},",
        );
        assert!(j.starts_with('{') && j.ends_with('}'));
        assert!(j.contains("\"adapter\": \"Test Adapter\""), "{j}");
        assert!(j.contains("\"output_size\": [640, 400]"), "{j}");
        assert!(j.contains("\"render_size\": [512, 320]"), "{j}");
        assert!(j.contains("\"p99\": 20.0000"), "{j}");
        assert!(j.contains("\"frames_over_16_7_ms\": 1"), "{j}");
        assert!(j.contains("\"gpu_ms_avg\": 5.0000"), "{j}");
        assert!(j.contains("\"custom\": 42"), "{j}");
        assert!(j.contains("\"nested\": {\"ok\": true}"), "{j}");
        assert!(j.contains("\"settings\":"), "{j}");
        assert!(!j.contains("NaN") && !j.contains("inf"), "{j}");
        // Brace/bracket balance outside quoted strings.
        let mut depth = 0i32;
        let mut in_str = false;
        let mut escape = false;
        for ch in j.chars() {
            if in_str {
                if escape {
                    escape = false;
                } else if ch == '\\' {
                    escape = true;
                } else if ch == '"' {
                    in_str = false;
                }
                continue;
            }
            match ch {
                '"' => in_str = true,
                '{' | '[' => depth += 1,
                '}' | ']' => depth -= 1,
                _ => {}
            }
            assert!(depth >= 0, "unbalanced JSON: {j}");
        }
        assert_eq!(depth, 0);
        assert!(!in_str);
    }

    #[test]
    fn json_without_extra_has_no_trailing_comma() {
        let mut r = BenchRecorder::new(0);
        r.push(10.0, 0.0, 1.0, &stats(1.0, None, 1, 10));
        let j = r.to_json("a", &RenderSettings::default(), (1, 1), (1, 1), 1.0, false, "");
        assert!(j.ends_with("\"debug_view\": \"lit\"}}"), "{j}");
        assert!(j.contains("\"gpu_ms_avg\": null"), "{j}");
    }

    #[test]
    fn empty_recorder_summary_is_safe() {
        let r = BenchRecorder::new(0);
        let s = r.summary();
        assert_eq!(s.frames, 0);
        assert_eq!(s.avg_fps, 0.0);
        assert_eq!(s.max, 0.0);
        assert_eq!(s.gpu_ms_avg, None);
        let j = r.to_json("a", &RenderSettings::default(), (1, 1), (1, 1), 1.0, false, "");
        assert!(j.contains("\"frames\": 0"), "{j}");
    }
}
