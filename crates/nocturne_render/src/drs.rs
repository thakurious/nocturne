//! Dynamic resolution controller: holds a GPU frame-time target by moving the render scale between a per-preset minimum and the
//! configured maximum. Pure logic (no GPU, no clock): `update` is called once per rendered frame with the latest GPU timing, so it is
//! unit-tested with synthetic traces (see the tests below) and behaves identically in captures of a recorded trace.
//! OWNER: AO/temporal/post engineer. Design from docs/references/temporal-post-performance.md 3.3 and the Blueprint Bin
//! adaptive-render-quality guide (separate pixel-bound cost from fixed cost before lowering resolution).
//!
//! Model: frame GPU time t(s) = F + P * s^2, P = measured time of the passes whose cost scales with render pixels (prepass, AO,
//! forward, sky/fog/clouds, transparents), F = everything else. A down step solves the model for the target and is clamped to
//! [one step, 0.10]; an up step is one quantum and only taken when the model predicts staying under the target.
//! Latency: GPU timings arrive 2 to 4 frames late, so after every change the controller ignores `LATENCY_FRAMES` frames and restarts its
//! averages. Hysteresis: dead band (act down above T, up only below 0.80 T for a sustained window), minimum spacing between steps, no up
//! step shortly after a down step, and a scale that failed once (up step followed by a down step) is blocked for ~10 s.

/// Frames ignored after a change (timing readback latency) and after reset (shader compiles, loading).
const LATENCY_FRAMES: u32 = 5;
const WARMUP_FRAMES: u32 = 60;
/// Minimum frames between two down steps / between two up steps / up step after a down step.
const DOWN_SPACING: u32 = 12;
const EMERGENCY_SPACING: u32 = 6;
const UP_SPACING: u32 = 90;
const UP_AFTER_DOWN: u32 = 180;
/// Frames the average must stay under `UP_BAND * target` before an up step is considered.
const UP_WINDOW: u32 = 45;
const UP_BAND: f32 = 0.80;
/// How long a scale that just failed is blocked (frames).
const BLOCK_FRAMES: u32 = 600;
const EMA_ALPHA: f32 = 0.2;
/// Largest single down move.
const MAX_DOWN: f32 = 0.10;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrsConfig {
    pub target_ms: f32,
    pub min_scale: f32,
    pub max_scale: f32,
    /// Quantisation of the scale (render targets are rebuilt on every change, so keep it coarse).
    pub step: f32,
}

impl Default for DrsConfig {
    fn default() -> Self {
        Self { target_ms: 14.6, min_scale: 0.75, max_scale: 1.0, step: 0.05 }
    }
}

/// Latest GPU timing: whole frame and the pixel-bound part of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrsSample {
    pub gpu_ms: f32,
    pub pixel_ms: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrsReason {
    Warmup,
    Holding,
    StepDown,
    StepDownEmergency,
    StepUp,
    AtMinimum,
    NoTiming,
}

#[derive(Clone, Debug)]
pub struct Drs {
    cfg: DrsConfig,
    scale: f32,
    frame: u32,
    settle: u32, // frames still to ignore
    ema: f32,
    ema_pixel: f32,
    have_ema: bool,
    over_ring: [bool; 8],
    ring_pos: usize,
    under_frames: u32,
    last_down: u32,
    last_up: u32,
    last_change: u32,
    blocked_scale: Option<(f32, u32)>, // (scale that failed, frame until which it stays blocked)
    last_up_scale: Option<(f32, u32)>, // (scale we stepped up to, frame it happened)
    pub reason: DrsReason,
}

fn quantise_down(s: f32, step: f32) -> f32 {
    ((s / step) + 1e-4).floor() * step
}

impl Drs {
    pub fn new(cfg: DrsConfig) -> Self {
        let mut d = Self {
            cfg,
            scale: cfg.max_scale,
            frame: 0,
            settle: WARMUP_FRAMES,
            ema: 0.0,
            ema_pixel: 0.0,
            have_ema: false,
            over_ring: [false; 8],
            ring_pos: 0,
            under_frames: 0,
            last_down: 0,
            last_up: 0,
            last_change: 0,
            blocked_scale: None,
            last_up_scale: None,
            reason: DrsReason::Warmup,
        };
        d.scale = d.clamp(cfg.max_scale);
        d
    }

    fn clamp(&self, s: f32) -> f32 {
        s.clamp(self.cfg.min_scale.min(self.cfg.max_scale), self.cfg.max_scale)
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }
    pub fn config(&self) -> DrsConfig {
        self.cfg
    }
    /// Smoothed GPU frame time the controller is acting on (for an overlay).
    pub fn smoothed_ms(&self) -> f32 {
        self.ema
    }

    /// Apply a changed configuration (preset switch, new target). Keeps the current scale where it is still legal.
    pub fn set_config(&mut self, cfg: DrsConfig) {
        if cfg != self.cfg {
            self.cfg = cfg;
            self.scale = self.clamp(self.scale);
            self.restart(WARMUP_FRAMES / 2);
        }
    }

    /// Forget the averages (preset change, loading, resize): ignores the next frames, keeps the scale.
    pub fn reset(&mut self) {
        self.restart(WARMUP_FRAMES);
    }

    fn restart(&mut self, settle: u32) {
        self.settle = settle;
        self.have_ema = false;
        self.over_ring = [false; 8];
        self.under_frames = 0;
    }

    /// One call per rendered frame. `sample` is the newest GPU timing available (None = timestamps unsupported or no result yet).
    /// Returns the render scale to use for the next frame.
    pub fn update(&mut self, sample: Option<DrsSample>) -> f32 {
        self.frame = self.frame.wrapping_add(1);
        let Some(s) = sample.filter(|s| s.gpu_ms.is_finite() && s.gpu_ms > 0.0) else {
            self.reason = DrsReason::NoTiming;
            return self.scale;
        };
        if self.settle > 0 {
            self.settle -= 1;
            self.reason = DrsReason::Warmup;
            return self.scale;
        }
        let t = self.cfg.target_ms;
        let pix = s.pixel_ms.clamp(0.0, s.gpu_ms);
        if !self.have_ema {
            self.ema = s.gpu_ms;
            self.ema_pixel = pix;
            self.have_ema = true;
        } else {
            self.ema += (s.gpu_ms - self.ema) * EMA_ALPHA;
            self.ema_pixel += (pix - self.ema_pixel) * EMA_ALPHA;
        }
        self.over_ring[self.ring_pos] = s.gpu_ms > t;
        self.ring_pos = (self.ring_pos + 1) % self.over_ring.len();
        if self.ema < UP_BAND * t {
            self.under_frames += 1;
        } else {
            self.under_frames = 0;
        }
        self.reason = DrsReason::Holding;

        let since = |f: u32| self.frame.wrapping_sub(f);
        // A scale we stepped up to that is already failing: block it for a while.
        if let Some((up_to, at)) = self.last_up_scale {
            if since(at) > 3 * 60 {
                self.last_up_scale = None;
            } else if self.ema > t && (self.scale - up_to).abs() < 1e-4 {
                self.blocked_scale = Some((up_to, self.frame.wrapping_add(BLOCK_FRAMES)));
                self.last_up_scale = None;
            }
        }

        // ---- down
        let over_count = self.over_ring.iter().filter(|&&o| o).count();
        let emergency = self.ema > 1.35 * t;
        let spacing = if emergency { EMERGENCY_SPACING } else { DOWN_SPACING };
        if self.ema > t && over_count >= 5 && since(self.last_change) >= spacing + LATENCY_FRAMES {
            if self.scale <= self.cfg.min_scale + 1e-4 {
                self.reason = DrsReason::AtMinimum;
                return self.scale;
            }
            let p = self.ema_pixel.max(0.2);
            let f = (self.ema - p).max(0.0);
            let want_pixel = (t - f).max(0.5 * p);
            let ratio = (want_pixel / p).sqrt();
            let mut target = (self.scale * ratio).clamp(self.scale - MAX_DOWN, self.scale - self.cfg.step);
            target = quantise_down(target, self.cfg.step);
            let new = self.clamp(target.min(self.scale - self.cfg.step));
            if new < self.scale - 1e-4 {
                self.change(new);
                self.last_down = self.frame;
                self.reason = if emergency { DrsReason::StepDownEmergency } else { DrsReason::StepDown };
                return self.scale;
            }
        }

        // ---- up
        if self.under_frames >= UP_WINDOW && since(self.last_up) >= UP_SPACING && since(self.last_down) >= UP_AFTER_DOWN && since(self.last_change) >= LATENCY_FRAMES {
            let cand = self.clamp(self.scale + self.cfg.step);
            if cand > self.scale + 1e-4 {
                let blocked = self.blocked_scale.map_or(false, |(b, until)| cand >= b - 1e-4 && since(until) > u32::MAX / 2);
                let p = self.ema_pixel;
                let predicted = (self.ema - p) + p * (cand / self.scale).powi(2);
                if !blocked && predicted <= 0.95 * t {
                    self.change(cand);
                    self.last_up = self.frame;
                    self.last_up_scale = Some((cand, self.frame));
                    self.reason = DrsReason::StepUp;
                }
            }
        }
        self.scale
    }

    fn change(&mut self, new: f32) {
        self.scale = new;
        self.last_change = self.frame;
        // Timings of the next frames still belong to the old scale: ignore them, then average afresh.
        self.restart(LATENCY_FRAMES);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Synthetic GPU: t(s) = fixed + pixel * s^2, with a readback latency of `lag` frames.
    struct Sim {
        fixed: f32,
        pixel: f32,
        lag: usize,
        hist: std::collections::VecDeque<f32>, // scales used by the last frames
    }
    impl Sim {
        fn new(fixed: f32, pixel: f32, lag: usize) -> Self {
            Self { fixed, pixel, lag, hist: Default::default() }
        }
        fn frame(&mut self, scale_now: f32) -> DrsSample {
            self.hist.push_back(scale_now);
            while self.hist.len() > self.lag + 1 {
                self.hist.pop_front();
            }
            let s = *self.hist.front().unwrap(); // the frame whose timing is arriving now
            DrsSample { gpu_ms: self.fixed + self.pixel * s * s, pixel_ms: self.pixel * s * s }
        }
    }

    fn run(d: &mut Drs, sim: &mut Sim, frames: usize, changes: &mut Vec<(usize, f32)>, start: usize) {
        for i in 0..frames {
            let before = d.scale();
            let sample = sim.frame(d.scale());
            let after = d.update(Some(sample));
            if (after - before).abs() > 1e-6 {
                changes.push((start + i, after));
            }
        }
    }

    #[test]
    fn converges_under_target_and_holds() {
        let mut d = Drs::new(DrsConfig::default());
        d.set_config(DrsConfig { min_scale: 0.6, ..DrsConfig::default() });
        let mut sim = Sim::new(4.0, 14.0, 3); // 18 ms at s = 1 against a 14.6 ms target
        let mut ch = Vec::new();
        run(&mut d, &mut sim, 600, &mut ch, 0);
        let final_t = sim.fixed + sim.pixel * d.scale() * d.scale();
        assert!(final_t <= 14.6 * 1.02, "settled at {} ms (scale {})", final_t, d.scale());
        assert!(d.scale() >= 0.85, "did not over-shoot: {}", d.scale());
        // converged within 2 s after warm-up, then no more than one change in any 3 s window afterwards
        let last = ch.last().map(|c| c.0).unwrap_or(0);
        assert!(last < 60 + 120 + 30, "last change at frame {last}: {:?}", ch);
        let late: Vec<_> = ch.iter().filter(|c| c.0 > 300).collect();
        assert!(late.is_empty(), "steady load must not keep changing: {:?}", late);
    }

    #[test]
    fn light_load_stays_at_max() {
        let mut d = Drs::new(DrsConfig::default());
        let mut sim = Sim::new(3.0, 8.0, 3);
        let mut ch = Vec::new();
        run(&mut d, &mut sim, 1200, &mut ch, 0);
        assert_eq!(d.scale(), 1.0);
        assert!(ch.is_empty());
    }

    #[test]
    fn respects_the_preset_minimum() {
        let mut d = Drs::new(DrsConfig { min_scale: 0.75, ..DrsConfig::default() });
        let mut sim = Sim::new(8.0, 30.0, 3); // hopeless: even 0.75 is 24.9 ms
        let mut ch = Vec::new();
        run(&mut d, &mut sim, 900, &mut ch, 0);
        assert!((d.scale() - 0.75).abs() < 1e-5, "{}", d.scale());
        assert!(ch.iter().all(|c| c.1 >= 0.75 - 1e-5));
        assert_eq!(d.reason, DrsReason::AtMinimum);
    }

    #[test]
    fn single_spike_is_ignored() {
        let mut d = Drs::new(DrsConfig::default());
        let mut sim = Sim::new(3.0, 8.0, 3);
        let mut ch = Vec::new();
        run(&mut d, &mut sim, 200, &mut ch, 0);
        // one 40 ms hitch (shader compile, window move)
        for _ in 0..1 {
            d.update(Some(DrsSample { gpu_ms: 40.0, pixel_ms: 20.0 }));
        }
        run(&mut d, &mut sim, 200, &mut ch, 200);
        assert_eq!(d.scale(), 1.0, "a lone spike must not move the scale: {:?}", ch);
    }

    #[test]
    fn warmup_frames_are_ignored() {
        let mut d = Drs::new(DrsConfig::default());
        for _ in 0..(WARMUP_FRAMES - 1) {
            d.update(Some(DrsSample { gpu_ms: 80.0, pixel_ms: 60.0 })); // loading / shader compile
        }
        assert_eq!(d.scale(), 1.0);
    }

    #[test]
    fn near_the_knee_it_does_not_oscillate() {
        // Load slightly above target at s = 1, slightly below at 0.95: the classic flip-flop.
        let mut d = Drs::new(DrsConfig { min_scale: 0.6, ..DrsConfig::default() });
        let mut sim = Sim::new(5.0, 10.2, 3); // t(1.0) = 15.2, t(0.95) = 14.2, t(0.9) = 13.3
        let mut ch = Vec::new();
        run(&mut d, &mut sim, 60 * 40, &mut ch, 0); // 40 s
        let flips = ch.windows(2).filter(|w| (w[1].1 > w[0].1) != (w[0].1 > 1.0 - 1e-6 && false)).count();
        let _ = flips;
        // count direction reversals (down then up or up then down)
        let mut reversals = 0;
        let mut prev = 1.0;
        let mut dir = 0i32;
        for c in &ch {
            let nd = if c.1 > prev { 1 } else { -1 };
            if dir != 0 && nd != dir {
                reversals += 1;
            }
            dir = nd;
            prev = c.1;
        }
        // At most one reversal per 10 s over 40 s (the failed up step), and the final state is under target.
        assert!(reversals <= 4, "too many reversals: {reversals}: {:?}", ch);
        let t_final = sim.fixed + sim.pixel * d.scale() * d.scale();
        assert!(t_final <= 14.6 * 1.03, "{t_final}");
    }

    #[test]
    fn recovers_scale_when_the_load_drops() {
        let mut d = Drs::new(DrsConfig { min_scale: 0.6, ..DrsConfig::default() });
        let mut sim = Sim::new(4.0, 16.0, 3);
        let mut ch = Vec::new();
        run(&mut d, &mut sim, 600, &mut ch, 0);
        let low = d.scale();
        assert!(low < 0.95);
        sim.pixel = 8.0; // heavy room left behind
        run(&mut d, &mut sim, 60 * 20, &mut ch, 600);
        assert!(d.scale() > low + 0.04, "never climbed back: {} -> {}", low, d.scale());
        // climbs in single quanta, slowly
        let ups: Vec<_> = ch.iter().filter(|c| c.0 >= 600).collect();
        for w in ups.windows(2) {
            assert!(w[1].0 - w[0].0 >= UP_SPACING as usize - 1, "up steps too close: {:?}", w);
        }
    }

    #[test]
    fn steps_are_bounded_and_quantised() {
        let mut d = Drs::new(DrsConfig { min_scale: 0.5, ..DrsConfig::default() });
        let mut sim = Sim::new(2.0, 40.0, 3); // 42 ms: wants a big drop
        let mut ch = Vec::new();
        run(&mut d, &mut sim, 400, &mut ch, 0);
        let mut prev = 1.0;
        for c in &ch {
            assert!((prev - c.1).abs() <= MAX_DOWN + 1e-4 || c.1 > prev, "step too large: {prev} -> {}", c.1);
            let q = (c.1 / 0.05).round() * 0.05;
            assert!((c.1 - q).abs() < 1e-4, "not quantised: {}", c.1);
            prev = c.1;
        }
    }

    #[test]
    fn no_timing_means_no_change() {
        let mut d = Drs::new(DrsConfig::default());
        for _ in 0..1000 {
            assert_eq!(d.update(None), 1.0);
        }
        assert_eq!(d.reason, DrsReason::NoTiming);
    }
}
