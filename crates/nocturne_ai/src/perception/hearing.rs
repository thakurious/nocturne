//! Hearing: noise events with an audible radius, per-listener multiplier, optional occlusion, and
//! positional uncertainty proportional to distance. (Hauberk guide: volume falls off with squared
//! normalised distance and path cost; we use straight-line distance shortened by a caller-supplied
//! occlusion factor instead of a sound flow field, because the world is open 3D terrain.)

use glam::Vec3;
use nocturne_core::Rng;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoiseKind {
    Gunshot,
    Explosion,
    Footstep,
    Impact,
    Voice,
    Machine,
    Custom(u16),
}

impl NoiseKind {
    /// How strongly this kind of noise alerts a listener (relative).
    pub fn alert_weight(self) -> f32 {
        match self {
            NoiseKind::Gunshot => 1.0,
            NoiseKind::Explosion => 1.2,
            NoiseKind::Footstep => 0.45,
            NoiseKind::Impact => 0.6,
            NoiseKind::Voice => 0.8,
            NoiseKind::Machine => 0.2,
            NoiseKind::Custom(_) => 0.7,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct NoiseEvent {
    pub pos: Vec3,
    /// Audible radius in metres (at multiplier 1).
    pub loudness: f32,
    pub kind: NoiseKind,
    pub time: f32,
}

#[derive(Clone, Debug)]
pub struct HearingConfig {
    /// Scales every noise's audible radius for this listener (sharp ears > 1, deaf machines < 1).
    pub radius_mult: f32,
    /// Position error per metre of distance (0.1 => 4 m error at 40 m).
    pub error_per_m: f32,
    pub min_error: f32,
    /// Meter increase from a point-blank noise of weight 1.
    pub awareness_gain: f32,
}

impl Default for HearingConfig {
    fn default() -> Self {
        Self { radius_mult: 1.0, error_per_m: 0.1, min_error: 0.5, awareness_gain: 1.0 }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Heard {
    /// Where the listener believes the noise came from (true position + error).
    pub pos: Vec3,
    /// Radius of the uncertainty disc around `pos` (true source is within it).
    pub uncertainty: f32,
    /// 0..1 loudness at the listener.
    pub intensity: f32,
    /// Awareness meter increase this noise causes.
    pub awareness: f32,
    pub distance: f32,
    pub kind: NoiseKind,
    pub time: f32,
}

/// Does `listener` hear `ev`? `occlusion(from, to)` returns a radius multiplier in (0,1] (1 = open air;
/// e.g. 0.5 per wall); None = no occlusion model.
pub fn hear(
    cfg: &HearingConfig,
    listener: Vec3,
    ev: &NoiseEvent,
    occlusion: Option<&mut dyn FnMut(Vec3, Vec3) -> f32>,
    rng: &mut Rng,
) -> Option<Heard> {
    let d = (ev.pos - listener).length();
    let base = ev.loudness * cfg.radius_mult;
    if d >= base {
        return None; // cheap reject before the occlusion query
    }
    let occ = occlusion.map_or(1.0, |f| f(ev.pos, listener).clamp(0.01, 1.0));
    let eff = base * occ;
    if d >= eff {
        return None;
    }
    let intensity = (1.0 - d / eff).powi(2);
    // muffled sounds are also harder to localise
    let unc = (d * cfg.error_per_m / occ).max(cfg.min_error);
    let off = rng.in_circle() * unc;
    Some(Heard {
        pos: ev.pos + Vec3::new(off.x, 0.0, off.y),
        uncertainty: unc,
        intensity,
        awareness: intensity * cfg.awareness_gain * ev.kind.alert_weight(),
        distance: d,
        kind: ev.kind,
        time: ev.time,
    })
}
