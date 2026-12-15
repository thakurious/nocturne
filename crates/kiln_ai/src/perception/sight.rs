//! Sight: per-observer vision cones and per-target visibility factors. Produces a scalar `gain`
//! (0..1) that feeds the awareness meter. Line of sight is a caller closure so physics stays external.
//!
//! The grid shadowcasting guide (libtcod) and Hauberk's `(illumination)*(1 - d/V)` sight term informed
//! the factor model; the cone/peripheral/near-radius structure is our own for a 3D FPS.

use glam::Vec3;

#[derive(Clone, Debug)]
pub struct SightConfig {
    /// Maximum sight distance.
    pub range: f32,
    /// Half angle of the focus cone (horizontal / vertical), radians.
    pub half_fov_h: f32,
    pub half_fov_v: f32,
    /// Targets closer than this are noticed regardless of facing (still need line of sight).
    pub near_radius: f32,
    /// Wider horizontal half angle of the peripheral cone, and the gain multiplier inside it.
    pub peripheral_half_fov_h: f32,
    pub peripheral_gain: f32,
    /// Distance falloff exponent: `(1 - d/range)^exp`.
    pub falloff_exp: f32,
    /// Target speed (m/s) at which the movement factor saturates at 1.
    pub speed_ref: f32,
    /// Visibility multiplier of a motionless target.
    pub still_mult: f32,
    pub crouch_mult: f32,
    /// Multiplier at light level 0 (fully unlit); light 1 gives 1.
    pub unlit_mult: f32,
}

impl Default for SightConfig {
    fn default() -> Self {
        Self {
            range: 45.0,
            half_fov_h: 55f32.to_radians(),
            half_fov_v: 40f32.to_radians(),
            near_radius: 3.0,
            peripheral_half_fov_h: 95f32.to_radians(),
            peripheral_gain: 0.35,
            falloff_exp: 1.0,
            speed_ref: 4.0,
            still_mult: 0.6,
            crouch_mult: 0.55,
            unlit_mult: 0.35,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Observer {
    pub eye: Vec3,
    /// Facing direction (need not be normalised; includes pitch for vertical FOV).
    pub forward: Vec3,
}

#[derive(Clone, Copy, Debug)]
pub struct SightTarget<'a> {
    /// Reference position (usually chest); reported as last-known position.
    pub pos: Vec3,
    pub velocity: Vec3,
    pub crouching: bool,
    /// 0 = dark, 1 = fully lit.
    pub light: f32,
    /// Points on the body to test (head, chest, feet...). Empty => just `pos`. The visible fraction
    /// scales the gain: peeking around cover is only partially visible.
    pub sample_points: &'a [Vec3],
}

impl<'a> SightTarget<'a> {
    pub fn at(pos: Vec3) -> Self {
        Self { pos, velocity: Vec3::ZERO, crouching: false, light: 1.0, sample_points: &[] }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cone {
    Outside,
    Near,
    Focus,
    Peripheral,
}

#[derive(Clone, Copy, Debug)]
pub struct SightSample {
    /// Visibility gain 0..1 (0 = not seen at all).
    pub gain: f32,
    pub cone: Cone,
    pub distance: f32,
    /// Fraction of sample points with clear line of sight.
    pub los_fraction: f32,
    /// True if any sample point was visible and inside a cone (record last-known even if gain is tiny).
    pub seen: bool,
}

impl SightSample {
    const NONE: SightSample = SightSample { gain: 0.0, cone: Cone::Outside, distance: 0.0, los_fraction: 0.0, seen: false };
}

/// Evaluate how visible `target` is to `obs`. `los(from, to)` returns true when the segment is clear.
pub fn evaluate_sight(cfg: &SightConfig, obs: &Observer, target: &SightTarget, los: &mut dyn FnMut(Vec3, Vec3) -> bool) -> SightSample {
    let delta = target.pos - obs.eye;
    let d = delta.length();
    let mut out = SightSample { distance: d, ..SightSample::NONE };
    if d > cfg.range {
        return out;
    }
    let fwd = obs.forward.normalize_or_zero();
    let cone = if d <= cfg.near_radius {
        Cone::Near
    } else if d < 1e-4 || fwd == Vec3::ZERO {
        Cone::Focus
    } else {
        let dir = delta / d;
        let h = angle_h(fwd, dir);
        let v = (dir.y.asin() - fwd.y.asin()).abs();
        if h <= cfg.half_fov_h && v <= cfg.half_fov_v {
            Cone::Focus
        } else if h <= cfg.peripheral_half_fov_h && v <= cfg.half_fov_v * 1.5 {
            Cone::Peripheral
        } else {
            Cone::Outside
        }
    };
    out.cone = cone;
    let cone_gain = match cone {
        Cone::Outside => return out,
        Cone::Peripheral => cfg.peripheral_gain,
        _ => 1.0,
    };
    // line of sight over the sample points
    let single = [target.pos];
    let pts: &[Vec3] = if target.sample_points.is_empty() { &single } else { target.sample_points };
    let visible = pts.iter().filter(|p| los(obs.eye, **p)).count();
    out.los_fraction = visible as f32 / pts.len() as f32;
    if visible == 0 {
        return out;
    }
    out.seen = true;
    let dist_f = if cone == Cone::Near { 1.0 } else { (1.0 - d / cfg.range).max(0.0).powf(cfg.falloff_exp) };
    let speed = Vec3::new(target.velocity.x, 0.0, target.velocity.z).length();
    let move_f = cfg.still_mult + (1.0 - cfg.still_mult) * (speed / cfg.speed_ref).clamp(0.0, 1.0);
    let crouch_f = if target.crouching { cfg.crouch_mult } else { 1.0 };
    let light_f = cfg.unlit_mult + (1.0 - cfg.unlit_mult) * target.light.clamp(0.0, 1.0);
    out.gain = (cone_gain * dist_f * move_f * crouch_f * light_f * out.los_fraction).clamp(0.0, 1.0);
    out
}

fn angle_h(fwd: Vec3, dir: Vec3) -> f32 {
    let f = glam::Vec2::new(fwd.x, fwd.z);
    let d = glam::Vec2::new(dir.x, dir.z);
    if f.length_squared() < 1e-8 || d.length_squared() < 1e-8 {
        return 0.0;
    }
    f.normalize().dot(d.normalize()).clamp(-1.0, 1.0).acos()
}
