//! Fixed-step simulation loop with frame-delta clamping, bounded catch-up ticks and interpolation alpha.

/// Loop timing configuration. `fixed_dt` is the simulation step (default 1/60 s), `max_frame_dt` is the
/// longest raw frame delta that may be fed into the accumulator (default 0.10 s) and
/// `max_ticks_per_frame` bounds catch-up ticks so a stalled frame cannot spiral into an endless loop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoopConfig {
    pub fixed_dt: f32,
    pub max_frame_dt: f32,
    pub max_ticks_per_frame: u32,
}

impl Default for LoopConfig {
    fn default() -> Self {
        Self { fixed_dt: 1.0 / 60.0, max_frame_dt: 0.10, max_ticks_per_frame: 5 }
    }
}

/// Result of advancing the fixed loop by one frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameStep {
    /// Raw delta after rejecting non-finite/negative values and clamping to `max_frame_dt`.
    pub clamped_dt: f32,
    pub ticks: u32,
    /// Fraction of a fixed step left over, always in `[0, 1)`.
    pub alpha: f32,
}

/// Fixed-step accumulator loop. Call `advance(raw_dt)` once per rendered frame, run `ticks` simulation
/// steps, and interpolate rendering with `alpha`.
#[derive(Clone, Debug)]
pub struct FixedLoop {
    cfg: LoopConfig,
    fixed_dt: f32,
    max_frame_dt: f32,
    max_ticks: u32,
    accumulator: f32,
}

impl Default for FixedLoop {
    fn default() -> Self {
        Self::new(LoopConfig::default())
    }
}

impl FixedLoop {
    pub fn new(cfg: LoopConfig) -> Self {
        let fixed_dt = if cfg.fixed_dt.is_finite() && cfg.fixed_dt > 0.0 { cfg.fixed_dt } else { 1.0 / 60.0 };
        let max_frame_dt = if cfg.max_frame_dt.is_finite() && cfg.max_frame_dt > 0.0 { cfg.max_frame_dt } else { 0.0 };
        let cfg = LoopConfig { fixed_dt, max_frame_dt, max_ticks_per_frame: cfg.max_ticks_per_frame };
        Self { cfg, fixed_dt, max_frame_dt, max_ticks: cfg.max_ticks_per_frame, accumulator: 0.0 }
    }

    pub fn config(&self) -> LoopConfig {
        self.cfg
    }

    /// Advance by `raw_dt` seconds (accepts any finite/unusual input safely) and return the clamped delta,
    /// number of fixed ticks to run and leftover interpolation alpha in `[0, 1)`.
    pub fn advance(&mut self, raw_dt: f32) -> FrameStep {
        let clamped_dt = if raw_dt.is_finite() && raw_dt > 0.0 { raw_dt.min(self.max_frame_dt) } else { 0.0 };
        self.accumulator += clamped_dt;
        if !self.accumulator.is_finite() || self.accumulator < 0.0 {
            self.accumulator = 0.0;
        }
        let desired = (self.accumulator / self.fixed_dt).floor();
        let desired = if desired.is_finite() && desired > 0.0 { desired } else { 0.0 };
        let capped = desired > self.max_ticks as f32;
        let ticks = if capped { self.max_ticks } else { desired as u32 };
        self.accumulator -= ticks as f32 * self.fixed_dt;
        // When the tick cap is hit (giant stall) or rounding leaves a full step, drop the backlog instead of
        // letting it carry into the next frame (spiral-of-death protection).
        if capped || !self.accumulator.is_finite() || self.accumulator < 0.0 || self.accumulator >= self.fixed_dt {
            self.accumulator = 0.0;
        }
        let mut alpha = (self.accumulator / self.fixed_dt).clamp(0.0, 1.0);
        if alpha >= 1.0 {
            alpha = 1.0 - f32::EPSILON;
        }
        FrameStep { clamped_dt, ticks, alpha }
    }

    /// Clear the accumulator (e.g. after a loading screen or a deliberate teleport).
    pub fn reset(&mut self) {
        self.accumulator = 0.0;
    }
}

/// Report from `run_synthetic_selftest`: lets a game verify its loop pacing without opening a window.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SelftestReport {
    pub frames: usize,
    pub total_ticks: u64,
    pub max_ticks_in_one_frame: u32,
    pub alpha_in_bounds: bool,
}

/// Drive a fresh `FixedLoop` with the given synthetic frame deltas and collect pacing invariants.
pub fn run_synthetic_selftest(frame_dts: &[f32], cfg: LoopConfig) -> SelftestReport {
    let mut lp = FixedLoop::new(cfg);
    let mut total_ticks = 0u64;
    let mut max_ticks = 0u32;
    let mut alpha_in_bounds = true;
    for &dt in frame_dts {
        let step = lp.advance(dt);
        total_ticks += step.ticks as u64;
        max_ticks = max_ticks.max(step.ticks);
        if !(step.alpha.is_finite() && step.alpha >= 0.0 && step.alpha < 1.0) {
            alpha_in_bounds = false;
        }
    }
    SelftestReport { frames: frame_dts.len(), total_ticks, max_ticks_in_one_frame: max_ticks, alpha_in_bounds }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steady_60hz_is_one_tick_per_frame() {
        let mut lp = FixedLoop::default();
        for frame in 0..120 {
            let s = lp.advance(1.0 / 60.0);
            assert_eq!(s.ticks, 1, "frame {frame}");
            assert!(s.alpha >= 0.0 && s.alpha < 1.0);
            assert!((s.alpha).abs() < 1e-5, "alpha {}", s.alpha);
            assert!((s.clamped_dt - 1.0 / 60.0).abs() < 1e-7);
        }
    }

    #[test]
    fn steady_120hz_alternates_zero_and_one_tick() {
        let mut lp = FixedLoop::default();
        let mut total = 0u64;
        for frame in 0..240 {
            let s = lp.advance(1.0 / 120.0);
            assert!(s.ticks <= 1, "frame {frame}: {} ticks", s.ticks);
            assert!(s.alpha >= 0.0 && s.alpha < 1.0, "alpha {}", s.alpha);
            total += s.ticks as u64;
        }
        // 240 frames at 120 Hz = 2 s = 120 simulated ticks.
        assert_eq!(total, 120);
    }

    #[test]
    fn giant_stall_is_clamped_and_bounded() {
        let cfg = LoopConfig { fixed_dt: 1.0 / 60.0, max_frame_dt: 0.10, max_ticks_per_frame: 5 };
        let mut lp = FixedLoop::new(cfg);
        let s = lp.advance(5.0);
        assert!((s.clamped_dt - 0.10).abs() < 1e-6, "clamped {}", s.clamped_dt);
        assert_eq!(s.ticks, 5);
        assert!(s.alpha >= 0.0 && s.alpha < 1.0);
        // Backlog is dropped: the next tiny frame does not run extra catch-up ticks.
        let next = lp.advance(0.001);
        assert!(next.ticks <= 1);
        assert!(next.alpha >= 0.0 && next.alpha < 1.0);
        // Repeated stalls stay bounded too.
        for _ in 0..100 {
            let s = lp.advance(5.0);
            assert_eq!(s.ticks, 5);
            assert!(s.alpha >= 0.0 && s.alpha < 1.0);
        }
    }

    #[test]
    fn negative_nan_and_zero_dt_are_safe() {
        let mut lp = FixedLoop::default();
        for bad in [-1.0f32, -0.0, f32::NAN, f32::NEG_INFINITY, f32::INFINITY, 0.0] {
            let s = lp.advance(bad);
            assert_eq!(s.clamped_dt, 0.0, "raw {bad}");
            assert_eq!(s.ticks, 0);
            assert!(s.alpha >= 0.0 && s.alpha < 1.0);
        }
        // A normal frame after bad input still behaves normally.
        let s = lp.advance(1.0 / 60.0);
        assert_eq!(s.ticks, 1);
    }

    #[test]
    fn frame_rate_independence_over_one_second() {
        for fps in [144.0f32, 90.0, 60.0, 30.0] {
            let mut lp = FixedLoop::default();
            let frames = fps as usize;
            let dt = 1.0 / fps;
            let mut ticks = 0u64;
            for _ in 0..frames {
                ticks += lp.advance(dt).ticks as u64;
            }
            assert!((ticks as i64 - 60).abs() <= 1, "{fps} fps produced {ticks} ticks in 1 s");
        }
    }

    #[test]
    fn reset_clears_accumulator() {
        let mut lp = FixedLoop::default();
        let half = 1.0 / 120.0;
        let s = lp.advance(half);
        assert_eq!(s.ticks, 0);
        assert!(s.alpha > 0.4);
        lp.reset();
        let s = lp.advance(half);
        assert_eq!(s.ticks, 0);
        assert!((s.alpha - 0.5).abs() < 1e-4, "alpha {}", s.alpha);
    }

    #[test]
    fn invalid_config_falls_back_safely() {
        let mut lp = FixedLoop::new(LoopConfig { fixed_dt: 0.0, max_frame_dt: f32::NAN, max_ticks_per_frame: 0 });
        let s = lp.advance(1.0 / 60.0);
        assert_eq!(s.clamped_dt, 0.0);
        assert_eq!(s.ticks, 0);
        assert!(s.alpha >= 0.0 && s.alpha < 1.0);
    }

    #[test]
    fn synthetic_selftest_reports_ticks_and_bounds() {
        let cfg = LoopConfig::default();
        let report = run_synthetic_selftest(&[1.0 / 60.0; 60], cfg);
        assert_eq!(report.frames, 60);
        assert_eq!(report.total_ticks, 60);
        assert_eq!(report.max_ticks_in_one_frame, 1);
        assert!(report.alpha_in_bounds);

        let mut jittery = Vec::new();
        let mut x = 0x1234_5678u32;
        for _ in 0..180 {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            let fps = 40.0 + 50.0 * ((x >> 8) as f32 / 16777216.0);
            jittery.push(1.0 / fps);
        }
        let report = run_synthetic_selftest(&jittery, cfg);
        assert_eq!(report.frames, 180);
        assert!(report.total_ticks > 100);
        assert!(report.max_ticks_in_one_frame <= cfg.max_ticks_per_frame);
        assert!(report.alpha_in_bounds);

        let stall = run_synthetic_selftest(&[5.0, 5.0, -1.0, f32::NAN], cfg);
        assert_eq!(stall.total_ticks, 10);
        assert_eq!(stall.max_ticks_in_one_frame, 5);
        assert!(stall.alpha_in_bounds);
    }
}
