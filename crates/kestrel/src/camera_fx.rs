//! Camera feel the simulation does not own: trauma-driven shake, FOV effects (sprint, slide, aim, explosion punch),
//! strafe/slide roll, and the landing dip. Everything is stepped per 60 Hz tick (so it is frame-rate independent and
//! follows slow motion through `dt * time_scale`) and interpolated for rendering; every channel is multiplied by a
//! user setting so "reduced motion" gives exactly zero.
//!
//! Guides: Blueprint Bin `camera-shake--unity-technologies-com-unity-cinemachine` (adopted: sample from a clock that
//! follows game time, sum several signals, combine with a cap; NOT used: its propagating spatial impulses, far more
//! machinery than one local player needs) and `docs/references/gameplay-ai-feel-level.md` Brief 3.3 (Eiserloh's trauma:
//! shake = trauma^2, linear decay, rotation only in 3D; constants from there).

use crate::interp::wrap_pi;
use crate::spring::Spring;
use glam::Vec3;
use kestrel_proto::{GameEvent, PlayerView, WeaponKind};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FxSettings {
    /// 0..1 intensity sliders; 0 turns the channel off.
    pub shake: f32,
    pub bob: f32,
    pub sway: f32,
    pub fov_effects: f32,
    pub tilt: f32,
    /// Vertical field of view of the world camera, degrees.
    pub base_fov_deg: f32,
}
impl Default for FxSettings {
    fn default() -> Self {
        Self { shake: 1.0, bob: 1.0, sway: 1.0, fov_effects: 1.0, tilt: 1.0, base_fov_deg: 75.0 }
    }
}
impl FxSettings {
    /// Every motion channel off ("reduced motion" preset). FOV stays at the base value.
    pub fn reduced_motion(base_fov_deg: f32) -> Self {
        Self { shake: 0.0, bob: 0.0, sway: 0.0, fov_effects: 0.0, tilt: 0.0, base_fov_deg }
    }
}

/// Zoom factor while aiming down sights (FOV is divided by this).
pub fn ads_zoom(w: WeaponKind) -> f32 {
    match w {
        WeaponKind::PulseRifle => 1.3,
        WeaponKind::Scattergun => 1.12,
        WeaponKind::Launcher => 1.2,
        _ => 1.0,
    }
}

const MAX_SHAKE_YAW: f32 = 0.040; // radians at full shake (2.3 degrees)
const MAX_SHAKE_PITCH: f32 = 0.040;
const MAX_SHAKE_ROLL: f32 = 0.032;
const TRAUMA_DECAY: f32 = 1.0; // per second
const SHAKE_HZ: f32 = 7.0;
/// Hard cap on the summed angular shake (a property test holds the shell to it).
pub const SHAKE_ANGLE_CAP: f32 = 0.07;

fn hash(i: i32, seed: u32) -> f32 {
    let mut h = (i as u32).wrapping_mul(0x9e3779b1) ^ seed.wrapping_mul(0x85ebca6b);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a2d39);
    h ^= h >> 15;
    (h & 0xffff) as f32 / 32767.5 - 1.0
}

/// Smooth 1D value noise in [-1, 1] (quintic interpolation, so it is C2 continuous).
pub fn noise1(t: f32, seed: u32) -> f32 {
    let i = t.floor();
    let f = t - i;
    let s = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let a = hash(i as i32, seed);
    let b = hash(i as i32 + 1, seed);
    a + (b - a) * s
}

fn fbm(t: f32, seed: u32) -> f32 {
    0.7 * noise1(t, seed) + 0.3 * noise1(t * 2.3 + 11.0, seed ^ 0x55)
}

/// What the camera adds on top of the simulation's view: angles in radians, FOV in degrees, a vertical offset in metres.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CamOffsets {
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
    pub fov_deg: f32,
    pub y: f32,
}

impl CamOffsets {
    pub fn lerp(self, o: CamOffsets, t: f32) -> CamOffsets {
        let l = |a: f32, b: f32| a + (b - a) * t;
        CamOffsets { yaw: l(self.yaw, o.yaw), pitch: l(self.pitch, o.pitch), roll: l(self.roll, o.roll), fov_deg: l(self.fov_deg, o.fov_deg), y: l(self.y, o.y) }
    }
}

#[derive(Clone, Debug)]
pub struct CameraFx {
    trauma: f32,
    clock: f32,
    fire_trauma: f32,
    aim: Spring,
    sprint: Spring,
    slide: Spring,
    punch: Spring,
    roll: Spring,
    dip: Spring,
    pitch_dip: Spring,
    prev: CamOffsets,
    cur: CamOffsets,
    /// The zoom-less FOV (degrees) after effects, for the viewmodel and menus.
    pub last_fov_deg: f32,
}

impl Default for CameraFx {
    fn default() -> Self {
        Self::new()
    }
}

impl CameraFx {
    pub fn new() -> Self {
        Self {
            trauma: 0.0,
            clock: 0.0,
            fire_trauma: 0.0,
            aim: Spring::default(),
            sprint: Spring::default(),
            slide: Spring::default(),
            punch: Spring::default(),
            roll: Spring::default(),
            dip: Spring::default(),
            pitch_dip: Spring::default(),
            prev: CamOffsets::default(),
            cur: CamOffsets::default(),
            last_fov_deg: 75.0,
        }
    }

    pub fn trauma(&self) -> f32 {
        self.trauma
    }

    pub fn add_trauma(&mut self, t: f32) {
        self.trauma = (self.trauma + t).clamp(0.0, 1.0);
    }

    /// React to one sim event. `eye` is the player's eye at that tick.
    pub fn on_event(&mut self, ev: &GameEvent, eye: Vec3) {
        match *ev {
            GameEvent::WeaponFired { weapon, .. } => {
                let (add, cap): (f32, f32) = match weapon {
                    WeaponKind::PulseRifle => (0.03, 0.30),
                    WeaponKind::Scattergun => (0.30, 0.55),
                    WeaponKind::Launcher => (0.35, 0.55),
                    _ => (0.0, 0.0),
                };
                // Firing alone never builds past `cap`; other sources can push beyond it.
                if self.trauma < cap {
                    self.add_trauma(add.min(cap - self.trauma));
                    self.fire_trauma = self.trauma;
                }
            }
            GameEvent::Explosion { pos, strength, .. } => {
                let d = pos.distance(eye);
                let r = 18.0;
                if d < r {
                    self.add_trauma(0.9 * (1.0 - d / r) * strength.clamp(0.2, 1.5));
                    self.punch.kick(14.0); // a few degrees of FOV, decaying in about a third of a second
                }
            }
            GameEvent::PlayerHurt { amount, shield_broke, .. } => {
                self.add_trauma(0.2 + 0.4 * (amount / 100.0).clamp(0.0, 1.0) + if shield_broke { 0.1 } else { 0.0 });
            }
            GameEvent::Land { speed, .. } => {
                let s = speed.abs();
                if s > 6.0 {
                    self.add_trauma(0.1 * (s - 6.0) / 4.0);
                }
                // Camera dips down: velocity impulse into an under-damped spring.
                self.dip.kick(-(s * 0.006).clamp(0.0, 0.08) * 22.0);
                self.pitch_dip.kick(-(s * 0.0012).clamp(0.0, 0.026) * 22.0);
            }
            GameEvent::GravShockwave { pos, .. } => {
                if pos.distance(eye) < 6.0 {
                    self.add_trauma(0.25);
                }
            }
            GameEvent::Collision { pos, impulse, .. } => {
                let d = pos.distance(eye);
                if d < 10.0 && impulse > 40.0 {
                    self.add_trauma(0.15 * (1.0 - d / 10.0));
                }
            }
            _ => {}
        }
    }

    /// Advance one simulation tick. `dt` is the tick length already multiplied by the game's time scale.
    pub fn tick(&mut self, pv: &PlayerView, dt: f32, s: &FxSettings) {
        self.prev = self.cur;
        self.clock += dt;
        self.trauma = (self.trauma - TRAUMA_DECAY * dt).max(0.0);
        if self.trauma < self.fire_trauma {
            self.fire_trauma = self.trauma;
        }

        // Targets
        let aiming = pv.weapon.aiming && pv.alive;
        self.aim.update_h(if aiming { 1.0 } else { 0.0 }, 0.05, dt);
        self.sprint.update_h(if pv.sprinting && !aiming { 1.0 } else { 0.0 }, 0.10, dt);
        self.slide.update_h(if pv.sliding { 1.0 } else { 0.0 }, 0.10, dt);
        self.punch.update(0.0, 18.0, 0.6, dt);

        let right = Vec3::new(pv.yaw.cos(), 0.0, pv.yaw.sin());
        let lat = (pv.vel.dot(right) / 6.0).clamp(-1.0, 1.0);
        let roll_target = (lat * 1.5f32.to_radians() + if pv.sliding { 3.0f32.to_radians() * lat.signum() } else { 0.0 }) * if pv.grounded { 1.0 } else { 0.4 };
        self.roll.update_h(roll_target, 0.08, dt);
        self.dip.update(0.0, 12.0, 0.5, dt);
        self.pitch_dip.update(0.0, 12.0, 0.5, dt);

        // Shake: trauma squared, three decorrelated noise channels indexed by game time.
        let sh = s.shake.clamp(0.0, 1.0) * self.trauma * self.trauma;
        let t = self.clock * SHAKE_HZ;
        let mut yaw = MAX_SHAKE_YAW * sh * fbm(t, 1);
        let mut pitch = MAX_SHAKE_PITCH * sh * fbm(t, 2);
        let mut roll = MAX_SHAKE_ROLL * sh * fbm(t, 3);
        let m = (yaw * yaw + pitch * pitch + roll * roll).sqrt();
        if m > SHAKE_ANGLE_CAP {
            let k = SHAKE_ANGLE_CAP / m;
            yaw *= k;
            pitch *= k;
            roll *= k;
        }

        let fx = s.fov_effects.clamp(0.0, 1.0);
        let zoom = 1.0 + (ads_zoom(pv.weapon.kind) - 1.0) * self.aim.x.clamp(0.0, 1.0);
        let fov_plus = fx * (4.0 * self.sprint.x + 6.0 * self.slide.x + 2.0 * (self.punch.x * 0.14).clamp(-3.0, 3.0));
        let base = s.base_fov_deg;
        let fov = ((base + fov_plus) / zoom).clamp(20.0, 120.0);

        let tilt = s.tilt.clamp(0.0, 1.0);
        self.cur = CamOffsets {
            yaw,
            pitch: pitch + s.shake.clamp(0.0, 1.0) * self.pitch_dip.x,
            roll: roll + tilt * self.roll.x,
            fov_deg: fov - base,
            y: s.shake.clamp(0.0, 1.0) * self.dip.x,
        };
        if s.shake == 0.0 && s.tilt == 0.0 && s.fov_effects == 0.0 {
            self.cur.fov_deg = (base / zoom) - base; // aiming zoom is a gameplay feature, not "motion"
        }
        self.last_fov_deg = base + self.cur.fov_deg;
    }

    pub fn offsets(&self, alpha: f32) -> CamOffsets {
        self.prev.lerp(self.cur, alpha)
    }

    /// 0..1 aim-down-sights blend (for the viewmodel and the HUD).
    pub fn aim_blend(&self) -> f32 {
        self.aim.x.clamp(0.0, 1.0)
    }

    /// Reset after a respawn or a quick load.
    pub fn reset(&mut self) {
        *self = Self::new();
    }
}

/// Angle between two yaws (for tests and callers that wrap).
pub fn yaw_delta(a: f32, b: f32) -> f32 {
    wrap_pi(b - a)
}


#[cfg(test)]
mod tests {
    use super::*;
    use kestrel_proto::Vec3 as V;

    fn run(fx: &mut CameraFx, pv: &PlayerView, s: &FxSettings, secs: f32) -> f32 {
        let mut max: f32 = 0.0;
        for _ in 0..(secs * 60.0) as usize {
            fx.tick(pv, 1.0 / 60.0, s);
            let o = fx.offsets(1.0);
            max = max.max((o.yaw * o.yaw + o.pitch * o.pitch + o.roll * o.roll).sqrt());
        }
        max
    }

    #[test]
    fn trauma_decays_to_zero_and_is_bounded() {
        let mut fx = CameraFx::new();
        for _ in 0..50 {
            fx.add_trauma(0.4);
        }
        assert!(fx.trauma() <= 1.0);
        let pv = PlayerView::default();
        run(&mut fx, &pv, &FxSettings::default(), 1.2);
        assert!(fx.trauma() < 1e-4, "{}", fx.trauma());
    }

    #[test]
    fn shake_scales_with_trauma_squared() {
        let pv = PlayerView::default();
        let s = FxSettings::default();
        let measure = |tr: f32| {
            let mut fx = CameraFx::new();
            fx.trauma = tr;
            fx.fire_trauma = tr;
            // freeze decay by measuring the very first tick only
            fx.tick(&pv, 1e-6, &s);
            let o = fx.offsets(1.0);
            (o.yaw.abs() + o.pitch.abs() + o.roll.abs()).max(1e-9)
        };
        // Same noise sample (clock ~ 0), so the ratio of magnitudes is the ratio of tr^2.
        let r = measure(0.6) / measure(0.3);
        assert!((r - 4.0).abs() < 0.3, "ratio {r}");
    }

    #[test]
    fn event_storm_never_exceeds_cap_and_noise_is_continuous() {
        let pv = PlayerView::default();
        let s = FxSettings::default();
        let mut fx = CameraFx::new();
        let mut rng = 12345u32;
        let mut prev = CamOffsets::default();
        let mut worst_step = 0.0f32;
        for tick in 0..3600 {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            if rng % 7 == 0 {
                fx.on_event(&GameEvent::Explosion { pos: V::new(1.0, 0.0, 0.0), radius: 5.0, strength: 1.0, surface: Default::default() }, V::ZERO);
            }
            if rng % 11 == 0 {
                fx.on_event(&GameEvent::PlayerHurt { amount: 40.0, from: V::ZERO, shield_broke: true }, V::ZERO);
            }
            fx.tick(&pv, 1.0 / 60.0, &s);
            let o = fx.offsets(1.0);
            let m = (o.yaw * o.yaw + o.pitch * o.pitch + o.roll * o.roll).sqrt();
            assert!(m <= SHAKE_ANGLE_CAP + 0.01, "tick {tick}: {m}");
            assert!(o.yaw.is_finite() && o.fov_deg.is_finite());
            if tick > 0 {
                worst_step = worst_step.max((o.yaw - prev.yaw).abs());
            }
            prev = o;
        }
        // Continuity: with a 7 Hz noise and a max amplitude of 0.04 rad the per-tick step stays well under 0.02 rad (1.1 degrees).
        assert!(worst_step < 0.02, "worst per-tick yaw step {worst_step}");
    }

    #[test]
    fn reduced_motion_is_exactly_zero() {
        let mut pv = PlayerView::default();
        pv.vel = V::new(5.0, 0.0, 0.0);
        pv.sprinting = true;
        let s = FxSettings::reduced_motion(75.0);
        let mut fx = CameraFx::new();
        fx.add_trauma(1.0);
        fx.on_event(&GameEvent::Land { pos: V::ZERO, surface: Default::default(), speed: 12.0 }, V::ZERO);
        for _ in 0..120 {
            fx.tick(&pv, 1.0 / 60.0, &s);
            let o = fx.offsets(0.5);
            assert_eq!((o.yaw, o.pitch, o.roll, o.fov_deg, o.y), (0.0, 0.0, 0.0, 0.0, 0.0));
        }
    }

    #[test]
    fn sprint_widens_and_aim_narrows_the_fov() {
        let s = FxSettings::default();
        let mut pv = PlayerView::default();
        pv.sprinting = true;
        let mut fx = CameraFx::new();
        run(&mut fx, &pv, &s, 1.0);
        assert!(fx.last_fov_deg > 77.0 && fx.last_fov_deg < 80.0, "{}", fx.last_fov_deg);
        pv.sprinting = false;
        pv.weapon.aiming = true;
        run(&mut fx, &pv, &s, 1.0);
        assert!(fx.last_fov_deg < 62.0, "{}", fx.last_fov_deg);
    }

    #[test]
    fn strafing_right_rolls_right_and_landing_dips_down() {
        let s = FxSettings::default();
        let mut pv = PlayerView::default();
        pv.vel = V::new(6.0, 0.0, 0.0); // yaw 0: right = +X
        let mut fx = CameraFx::new();
        run(&mut fx, &pv, &s, 1.0);
        assert!(fx.offsets(1.0).roll > 0.02, "{}", fx.offsets(1.0).roll);
        let mut fx = CameraFx::new();
        fx.on_event(&GameEvent::Land { pos: V::ZERO, surface: Default::default(), speed: 9.0 }, V::ZERO);
        let mut lowest = 0.0f32;
        for _ in 0..30 {
            fx.tick(&PlayerView::default(), 1.0 / 60.0, &s);
            lowest = lowest.min(fx.offsets(1.0).y);
        }
        assert!(lowest < -0.01 && lowest > -0.12, "{lowest}");
    }

    #[test]
    fn slow_motion_slows_the_shake_in_time() {
        // At time scale 0.25 the same trauma decays four times slower in real ticks.
        let pv = PlayerView::default();
        let s = FxSettings::default();
        let mut a = CameraFx::new();
        let mut b = CameraFx::new();
        a.add_trauma(1.0);
        b.add_trauma(1.0);
        for _ in 0..30 {
            a.tick(&pv, 1.0 / 60.0, &s);
            b.tick(&pv, 0.25 / 60.0, &s);
        }
        assert!(b.trauma() > a.trauma() + 0.3, "{} vs {}", a.trauma(), b.trauma());
    }
}
