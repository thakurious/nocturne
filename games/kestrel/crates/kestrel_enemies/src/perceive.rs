//! Shared perception wiring on top of `nocturne_ai::perception`: every machine owns one `Perceiver` tracking
//! a single target id (the player). Sight uses `EnemyHost::line_clear` as its line-of-sight closure;
//! hearing drains `EnemyHost::noises()` each tick. Tuning numbers (ranges, FOVs, rise/decay times) come
//! from `docs/references/gameplay-ai-feel-level.md` section 4.2 (S13/S14), reconciled with
//! `docs/WAVE3.md`'s machine health values; see `docs/guide-notes/wave3-machines.md`.

use kestrel_proto::{EnemyHost, PlayerTarget, Vec3};
use nocturne_ai::perception::{AwarenessConfig, AwarenessState, HearingConfig, NoiseEvent, NoiseKind, Observer, Perceiver, SightConfig, SightTarget};

/// The only tracked id: every machine perceives exactly one target (the player).
pub const PLAYER_ID: u32 = 1;

pub fn awareness_cfg(rise_unaware_s: f32, rise_alert_s: f32, decay_per_s: f32, memory_s: f32) -> AwarenessConfig {
    AwarenessConfig {
        seconds_to_full: rise_unaware_s,
        suspicious_at: 0.25,
        alert_at: 0.55,
        combat_at: 0.9,
        hysteresis: 0.1,
        decay_per_s,
        grace_low: 0.5,
        grace_high: rise_alert_s.max(1.0),
        memory_time: memory_s,
    }
}

pub fn hearing_cfg(radius_mult: f32) -> HearingConfig {
    HearingConfig { radius_mult, error_per_m: 0.08, min_error: 0.4, awareness_gain: 1.0 }
}

/// `half_fov_h`/`half_fov_v` in radians. Vision cone narrows with distance per the reference doc
/// (S14): callers also shrink `range` by `PlayerTarget::visibility` each tick (see `perceive`).
pub fn sight_cfg(range: f32, half_fov_h: f32, half_fov_v: f32) -> SightConfig {
    SightConfig { range, half_fov_h, half_fov_v, ..SightConfig::default() }
}

/// One tick of perception: evaluate sight of the player (if `passive` is false) and drain audible
/// noises, then advance the awareness meter. Returns the sight sample's gain (0 if passive/unseen).
pub fn perceive(perceiver: &mut Perceiver, host: &dyn EnemyHost, eye: Vec3, forward: Vec3, base_range: f32, dt: f32, passive: bool) -> f32 {
    let target = host.player();
    let mut gain = 0.0;
    if !passive && target.alive {
        // `PlayerTarget::visibility` scales sight range per kestrel_proto's doc comment.
        perceiver.sight.range = base_range * target.visibility.clamp(0.15, 1.0).sqrt();
        let obs = Observer { eye, forward };
        let samples = [chest(&target), target.eye];
        let t = SightTarget { pos: chest(&target), velocity: target.vel, crouching: target.crouched, light: target.visibility, sample_points: &samples };
        let mut los = |a: Vec3, b: Vec3| host.line_clear(a, b);
        let s = perceiver.see(PLAYER_ID, &obs, &t, &mut los);
        gain = s.gain;
    }
    if !passive {
        for n in host.noises() {
            let ev = NoiseEvent { pos: n.pos, loudness: n.loudness, kind: if n.by_player { NoiseKind::Gunshot } else { NoiseKind::Machine }, time: host.time() - n.age };
            let src = if n.by_player { Some(PLAYER_ID) } else { None };
            perceiver.hear(eye, &ev, src, None);
        }
    }
    perceiver.tick(dt);
    gain
}

pub fn state(perceiver: &Perceiver) -> AwarenessState {
    perceiver.state()
}

/// Best point to look toward when not directly seeing the target: last known (sight/hearing) or the
/// most interesting recent stimulus.
pub fn search_point(perceiver: &Perceiver) -> Option<Vec3> {
    if let Some(aw) = perceiver.awareness(PLAYER_ID) {
        if let Some(lk) = aw.last_known() {
            return Some(lk.predicted(2.5));
        }
    }
    perceiver.investigate_point()
}

/// `PlayerTarget` shorthand used by several machines for their own geometry (chest/eye offset).
pub fn chest(t: &PlayerTarget) -> Vec3 {
    t.pos + Vec3::Y * 0.4
}
