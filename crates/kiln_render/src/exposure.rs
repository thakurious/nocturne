//! Exposure control: turns the lighting model's target EV (plus an optional measurement of the rendered image)
//! into the pre-exposure multiplier every HDR-writing pass applies. OWNER: lighting. Contract: docs/WAVE2.md section 4.

use crate::lighting::multiplier_from_ev100;

/// Mid-grey the auto-exposure steers the average pre-exposed scene luminance toward.
pub const KEY_VALUE: f32 = 0.115;
/// How far (in stops) auto-exposure may wander from the lighting model's target.
pub const AUTO_RANGE_EV: f32 = 1.25;

#[derive(Clone, Copy, Debug)]
pub struct ExposureController {
    current: f32,
    previous: f32,
    /// Auto-exposure offset from the target, in stops (positive = brighter image).
    offset_ev: f32,
    initialised: bool,
}

impl Default for ExposureController {
    fn default() -> Self {
        Self { current: 1.0, previous: 1.0, offset_ev: 0.0, initialised: false }
    }
}

impl ExposureController {
    /// Advance one frame.
    /// `target_ev100`: what the lighting model wants. `bias_ev`: user/environment compensation in stops.
    /// `measured_log2`: average log2 luminance of a recent PRE-EXPOSED HDR frame, if auto-exposure is on and the
    /// post pass has a reading. Returns `(current, previous)` multipliers for the globals.
    pub fn update(&mut self, target_ev100: f32, bias_ev: f32, measured_log2: Option<f32>, auto: bool, dt: f32) -> (f32, f32) {
        if auto {
            if let Some(m) = measured_log2.filter(|m| m.is_finite()) {
                // The measurement was taken with (roughly) the current offset applied; steer the offset so the
                // average lands on the key value. Eyes adapt faster to brighter scenes than to darker ones.
                let error_ev = KEY_VALUE.log2() - m;
                let rate = if error_ev < 0.0 { 3.0 } else { 1.2 };
                let step = error_ev * (1.0 - (-rate * dt.clamp(0.0, 0.25)).exp());
                self.offset_ev = (self.offset_ev + step).clamp(-AUTO_RANGE_EV, AUTO_RANGE_EV);
            }
        } else {
            self.offset_ev = 0.0;
        }
        let next = multiplier_from_ev100(target_ev100 - bias_ev - self.offset_ev);
        if self.initialised {
            self.previous = self.current;
        } else {
            self.previous = next;
            self.initialised = true;
        }
        self.current = next;
        (self.current, self.previous)
    }

    /// After a camera cut or a capture reset: no history, so previous = current next frame.
    pub fn reset(&mut self) {
        self.initialised = false;
        self.offset_ev = 0.0;
    }

    pub fn current(&self) -> f32 {
        self.current
    }
    pub fn offset_ev(&self) -> f32 {
        self.offset_ev
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_mode_follows_target_exactly() {
        let mut c = ExposureController::default();
        let (cur, prev) = c.update(13.0, 0.0, None, false, 1.0 / 60.0);
        assert_eq!(cur, prev);
        assert!((cur - multiplier_from_ev100(13.0)).abs() < 1e-9);
        let (cur2, prev2) = c.update(12.0, 0.0, None, false, 1.0 / 60.0);
        assert_eq!(prev2, cur);
        assert!(cur2 > cur, "lower EV means a brighter multiplier");
        let (b, _) = c.update(12.0, 1.0, None, false, 1.0 / 60.0);
        assert!((b / cur2 - 2.0).abs() < 1e-4, "+1 stop bias doubles exposure");
    }

    #[test]
    fn auto_converges_and_stays_in_range() {
        let mut c = ExposureController::default();
        // A scene that renders 2 stops too dark at zero offset: measured = key - 2 + offset.
        let mut offset = 0.0;
        for _ in 0..600 {
            let measured = KEY_VALUE.log2() - 2.0 + offset;
            c.update(10.0, 0.0, Some(measured), true, 1.0 / 60.0);
            offset = c.offset_ev();
        }
        assert!((offset - AUTO_RANGE_EV).abs() < 1e-3, "clamped at the range limit, got {offset}");
        // A scene 0.5 stops too bright converges to -0.5 without overshoot.
        let mut c = ExposureController::default();
        let mut offset: f32 = 0.0;
        let mut min_seen: f32 = 0.0;
        for _ in 0..600 {
            let measured = KEY_VALUE.log2() + 0.5 + offset;
            c.update(10.0, 0.0, Some(measured), true, 1.0 / 60.0);
            offset = c.offset_ev();
            min_seen = min_seen.min(offset);
        }
        assert!((offset + 0.5).abs() < 0.01, "converged to {offset}");
        assert!(min_seen > -0.51, "no overshoot: {min_seen}");
    }
}
