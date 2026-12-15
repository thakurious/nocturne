//! First-person weapon animation, all procedural and spring-based (no animation files).
//!
//! Layers, summed into one offset + rotation of the weapon root each tick and interpolated to the frame:
//! idle breathing, walk/sprint bob phased by the sim's `stride`, turn sway and rotational lag from look deltas,
//! strafe lean, jump and landing dip, a per-shot kick (own spring character per weapon), aim-down-sights, sprint-low
//! and slide and crouch poses, keyed reload and switch motions driven by `WeaponPhase`, and barrel heat.
//!
//! Guides: `docs/references/gameplay-ai-feel-level.md` Brief 3.2 (layer list, amplitudes, the rule "springs run in the
//! 60 Hz tick and are interpolated, never stepped per render frame"). No Blueprint Bin guide covers weapon animation;
//! the fixed-timestep guide is why this runs per tick. Camera-attached motion lives in `camera_fx.rs`.

use crate::assets::VX9_PART_PREFIX;
use crate::interp::{lerp_pose, pose_matrix};
use crate::optic; // W4-W3c
use crate::scene::{VmAsset, VmPart};
use crate::spring::{smootherstep, Spring, Spring3};
use crate::vx9_anim::{self, part_parent, rifle_part_poses, PartPose, ReloadKind, RifleAnimInput, RifleAnimPose, NO_SHOT};
use glam::{Mat4, Quat, Vec2, Vec3};
use kestrel_proto::{GameEvent, PlayerView, Snapshot, WeaponKind, WeaponPhase};
use nocturne_render::{InstanceFlags, MeshInstance};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VmSettings {
    pub sway: f32,
    pub bob: f32,
    /// Intensity of the per-shot kick of the weapon model (0 = none).
    pub kick: f32,
}
impl Default for VmSettings {
    fn default() -> Self {
        Self { sway: 1.0, bob: 1.0, kick: 1.0 }
    }
}

/// Per-weapon kick character: (back metres, pitch degrees, random roll degrees, random yaw degrees, spring omega, damping ratio).
#[derive(Clone, Copy, Debug)]
pub struct KickProfile {
    pub back: f32,
    pub up: f32,
    pub pitch_deg: f32,
    pub roll_deg: f32,
    pub yaw_deg: f32,
    pub omega: f32,
    pub zeta: f32,
}

pub fn kick_profile(w: WeaponKind) -> KickProfile {
    match w {
        // Light and fast: a sharp snap that is back to rest in about a tenth of a second.
        WeaponKind::PulseRifle => KickProfile { back: 0.016, up: 0.003, pitch_deg: 1.7, roll_deg: 0.6, yaw_deg: 0.4, omega: 26.0, zeta: 0.58 },
        // Heavy: bigger, slower, overshoots and rings once.
        WeaponKind::Scattergun => KickProfile { back: 0.065, up: 0.012, pitch_deg: 6.5, roll_deg: 1.6, yaw_deg: 1.0, omega: 15.0, zeta: 0.40 },
        WeaponKind::Launcher => KickProfile { back: 0.085, up: 0.010, pitch_deg: 7.5, roll_deg: 1.2, yaw_deg: 0.8, omega: 12.0, zeta: 0.48 },
        WeaponKind::GravGauntlet => KickProfile { back: 0.045, up: 0.0, pitch_deg: 3.0, roll_deg: 0.0, yaw_deg: 0.0, omega: 13.0, zeta: 0.60 },
        WeaponKind::Fabricator => KickProfile { back: 0.012, up: 0.0, pitch_deg: 1.0, roll_deg: 0.0, yaw_deg: 0.0, omega: 28.0, zeta: 0.70 },
    }
}

/// Initial velocity that makes an under-damped spring (from rest) peak at displacement `peak`.
pub fn kick_velocity(peak: f32, omega: f32, zeta: f32) -> f32 {
    if zeta >= 1.0 {
        return peak * omega * 2.718;
    }
    let s = (1.0 - zeta * zeta).sqrt();
    let t = (s / zeta).atan() / (omega * s);
    let k = (-zeta * omega * t).exp() * (omega * s * t).sin() / (omega * s);
    peak / k.max(1e-4)
}

/// Rest pose of each weapon in view space: where the grip sits, and where it sits when aiming (sight on the axis).
#[derive(Clone, Copy, Debug)]
pub struct HipPose {
    pub hip: Vec3,
    pub ads: Vec3,
    pub scale: f32,
}

pub fn hip_pose(w: WeaponKind, asset: &VmAsset) -> HipPose {
    let sight = asset.sight_center;
    // ADS: put the sight's centre on the view axis, `ads_depth` in front of the eye.
    let optic_mounted = w == WeaponKind::PulseRifle && optic::has_optic(asset); // W4-W3c
    let (hip, depth) = match w {
        // The imported VX-9 is 1.17 m long: sits further back and lower than the 1.0 m code-built rifle.
        WeaponKind::PulseRifle if optic_mounted => { // W4-W3c
            let hip = if asset.length > 1.1 { Vec3::new(0.220, -0.235, -0.56) } else { Vec3::new(0.150, -0.185, -0.40) }; // W4-W3c
            // The eye sits `EYE_RELIEF_M` behind the optic's Ocular socket; the Reticle socket is 51.2 mm further forward. // W4-W3c
            (hip, optic::eye_to_reticle(optic::EYE_RELIEF_M)) // W4-W3c
        } // W4-W3c
        WeaponKind::PulseRifle if asset.length > 1.1 => (Vec3::new(0.220, -0.235, -0.56), 0.31),
        WeaponKind::PulseRifle => (Vec3::new(0.150, -0.185, -0.40), 0.27),
        WeaponKind::Scattergun => (Vec3::new(0.250, -0.250, -0.60), 0.30),
        WeaponKind::Launcher => (Vec3::new(0.270, -0.270, -0.64), 0.34),
        WeaponKind::GravGauntlet => (Vec3::new(0.260, -0.260, -0.50), 0.36),
        WeaponKind::Fabricator => (Vec3::new(0.260, -0.250, -0.55), 0.36),
    };
    // Tuning hook: `KESTREL_VM_HIP="x,y,z"` overrides the hip position of every weapon, `KESTREL_VM_ADS=depth` the ADS depth.
    let hip = std::env::var("KESTREL_VM_HIP").ok().and_then(|v| {
        let n: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        (n.len() == 3).then(|| Vec3::new(n[0], n[1], n[2]))
    }).unwrap_or(hip);
    let depth = std::env::var("KESTREL_VM_ADS").ok().and_then(|v| v.parse().ok()).unwrap_or(depth);
    let s = asset.scale;
    let ads = Vec3::new(-sight.x * s, -sight.y * s, -depth - sight.z * s);
    HipPose { hip, ads, scale: s }
}

/// A keyed pose: position offset (view space, metres), pitch/roll/yaw in degrees.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Key {
    pub pos: Vec3,
    pub pitch: f32,
    pub roll: f32,
    pub yaw: f32,
}

fn key(x: f32, y: f32, z: f32, pitch: f32, roll: f32, yaw: f32) -> Key {
    Key { pos: Vec3::new(x, y, z), pitch, roll, yaw }
}
fn lerp_key(a: Key, b: Key, t: f32) -> Key {
    Key { pos: a.pos.lerp(b.pos, t), pitch: a.pitch + (b.pitch - a.pitch) * t, roll: a.roll + (b.roll - a.roll) * t, yaw: a.yaw + (b.yaw - a.yaw) * t }
}

/// Evaluate a keyframe track `(time 0..1, key)` with smootherstep between neighbours.
fn eval_track(track: &[(f32, Key)], p: f32) -> Key {
    let p = p.clamp(0.0, 1.0);
    for w in track.windows(2) {
        if p <= w[1].0 {
            let t = if w[1].0 > w[0].0 { (p - w[0].0) / (w[1].0 - w[0].0) } else { 1.0 };
            return lerp_key(w[0].1, w[1].1, smootherstep(t));
        }
    }
    track.last().map(|k| k.1).unwrap_or_default()
}

/// Seconds the pulse rifle takes to swing from the hip pose into the visible reload pose at the start of a reload.
/// It has to be between 0.18 s and 0.30 s and finish before `mag_release` (0.27 s in both clips).
pub const PULSE_RELOAD_ENTER_S: f32 = 0.24;

/// The pulse rifle's visible reload pose: raised and rolled toward the player so the left side of the receiver and
/// the magazine well face the eye, and the muzzle points up and to the left. Chosen so the magazine leaves and returns
/// inside the 0.28 to 0.60 m view range and well within the screen while the left side (+Z component of gun-local -X)
/// faces the viewer.
fn pulse_reload_pose() -> Key {
    key(0.0, 0.10, 0.0, 35.0, 10.0, 35.0)
}

/// Reload pose by progress 0..1. The pulse rifle is raised and rolled toward the player smoothly over
/// `PULSE_RELOAD_ENTER_S`, held through the magazine change (`mag_release`..`mag_seat` on this reload's own
/// timeline), then returned to the hip pose so it is level at `bolt_forward` (empty reload) and at the end of the
/// tactical clip. The others keep their simpler lower / load / raise.
pub fn reload_key(w: WeaponKind, kind: ReloadKind, p: f32) -> Key {
    match w {
        WeaponKind::PulseRifle => {
            let tl = kind.timeline();
            let dur = kind.duration();
            let t = p.clamp(0.0, 1.0) * dur;
            let hold = pulse_reload_pose();
            if t <= 0.0 {
                Key::default()
            } else if t < PULSE_RELOAD_ENTER_S {
                lerp_key(Key::default(), hold, smootherstep(t / PULSE_RELOAD_ENTER_S))
            } else if t <= tl.mag_seat {
                hold
            } else {
                let end = tl.bolt_forward.unwrap_or(dur);
                if t >= end {
                    Key::default()
                } else {
                    lerp_key(hold, Key::default(), smootherstep((t - tl.mag_seat) / (end - tl.mag_seat)))
                }
            }
        }
        WeaponKind::Scattergun => {
            let t = [
                (0.0, Key::default()),
                (0.15, key(-0.020, -0.060, 0.040, -20.0, -14.0, 10.0)),
                (0.80, key(-0.020, -0.060, 0.040, -20.0, -14.0, 10.0)),
                (1.0, Key::default()),
            ];
            let mut k = eval_track(&t, p);
            // three shells pushed in: small downward taps
            let taps = ((p - 0.2) / 0.6 * 3.0 * std::f32::consts::PI).sin().abs().powi(3) * if (0.2..0.8).contains(&p) { 1.0 } else { 0.0 };
            k.pos.y += 0.008 * taps;
            k.pitch += 2.5 * taps;
            k
        }
        _ => {
            let t = [(0.0, Key::default()), (0.2, key(-0.020, -0.080, 0.050, -16.0, -12.0, 8.0)), (0.8, key(-0.020, -0.080, 0.050, -16.0, -12.0, 8.0)), (1.0, Key::default())];
            eval_track(&t, p)
        }
    }
}

/// Switch pose: lowered fully at progress 0.5 (`l` = 1), where the model is swapped.
pub fn switch_key(p: f32) -> Key {
    let l = smootherstep(1.0 - (2.0 * p.clamp(0.0, 1.0) - 1.0).abs());
    Key { pos: Vec3::new(0.07, -0.26, 0.06) * l, pitch: -32.0 * l, roll: 14.0 * l, yaw: -10.0 * l }
}

/// How far the rifle magazine is out of the well (0 seated, 1 gone) during a reload; `None` = hidden (between mags).
pub fn mag_state(p: f32) -> (f32, bool) {
    if p < 0.125 {
        (0.0, true)
    } else if p < 0.275 {
        (smootherstep((p - 0.125) / 0.15), true)
    } else if p < 0.45 {
        (1.0, false)
    } else if p < 0.625 {
        (1.0 - smootherstep((p - 0.45) / 0.175), true)
    } else {
        (0.0, true)
    }
}

/// Charging handle travel 0..1 for the rifle's reload (pulled and released between 0.625 and 0.775).
pub fn handle_pull(p: f32) -> f32 {
    if !(0.625..0.775).contains(&p) {
        return 0.0;
    }
    let t = (p - 0.625) / 0.15;
    if t < 0.5 { smootherstep(t * 2.0) } else { 1.0 - smootherstep((t - 0.5) * 2.0) }
}

/// Scattergun pump travel 0..1 as a function of seconds since the last shot.
pub fn pump_travel(since_shot: f32) -> f32 {
    let t = since_shot;
    if t < 0.12 {
        0.0
    } else if t < 0.32 {
        smootherstep((t - 0.12) / 0.20)
    } else if t < 0.42 {
        1.0
    } else if t < 0.58 {
        1.0 - smootherstep((t - 0.42) / 0.16)
    } else {
        0.0
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct VmPose {
    pub pos: Vec3,
    pub rot: Quat,
    /// Sub-part animation (code-built and old fused weapons: "mag", "charging_handle", pump, drum, prongs).
    pub mag_out: f32,
    pub mag_visible: bool,
    pub handle: f32,
    pub pump: f32,
    pub drum_turn: f32,
    pub prong_open: f32,
    pub heat: f32,
    /// Per-part poses of the 32-part rifle (identity for the other weapons and while at rest).
    pub rifle: RifleAnimPose,
}

impl VmPose {
    fn rest() -> Self {
        Self { pos: Vec3::ZERO, rot: Quat::IDENTITY, mag_visible: true, ..Default::default() }
    }
}

/// The hard limits the invariant test holds the model to (an offset beyond this means a runaway spring).
pub const MAX_OFFSET_M: f32 = 0.40;
pub const MAX_ROT_RAD: f32 = 1.2;

pub struct Viewmodel {
    pub shown: WeaponKind,
    prev: VmPose,
    cur: VmPose,
    sway_yaw: Spring,
    sway_pitch: Spring,
    sway_roll: Spring,
    lag: Spring3,
    kick_pos: Spring3,
    kick_pitch: Spring,
    kick_roll: Spring,
    kick_yaw: Spring,
    vert: Spring,
    land: Spring,
    land_pitch: Spring,
    aim: Spring,
    sprint: Spring,
    slide: Spring,
    crouch: Spring,
    strafe_roll: Spring,
    bob_amp: Spring,
    phase: f32,
    last_stride: f32,
    clock: f32,
    since_shot: f32,
    since_sprint: f32,
    last_shots: u32,
    last_kind: WeaponKind,
    heat: f32,
    drum_turn: f32,
    prong: Spring,
    seat_done: bool,
    pub shots_seen: u32,
    wall: Spring,
    /// 0..1 how far a wall intrudes into the weapon's reach (set by the shell each tick from `probe.rs`).
    pub wall_target: f32,
    /// Trigger held this tick (set by the shell from the fire button): rotates the rifle's trigger.
    trigger_held: bool,
    /// Which reload the running `WeaponPhase::Reloading` is: chosen from the magazine's ammo when it started.
    reload_kind: ReloadKind,
    was_reloading: bool,
    /// Effective per-part poses of the last drawn frame (velocities for moving parts) and whether one was drawn yet.
    frame_parts: RifleAnimPose,
    frame_parts_valid: bool,
    /// Render call counter (mirrors the renderer frame index) to cancel TAA sub-pixel jitter for the reticle. // W4-W3c
    render_frame: u32, // W4-W3c
}

impl Default for Viewmodel {
    fn default() -> Self {
        Self::new()
    }
}

impl Viewmodel {
    pub fn new() -> Self {
        Self {
            shown: WeaponKind::PulseRifle,
            prev: VmPose::rest(),
            cur: VmPose::rest(),
            sway_yaw: Spring::default(),
            sway_pitch: Spring::default(),
            sway_roll: Spring::default(),
            lag: Spring3::default(),
            kick_pos: Spring3::default(),
            kick_pitch: Spring::default(),
            kick_roll: Spring::default(),
            kick_yaw: Spring::default(),
            vert: Spring::default(),
            land: Spring::default(),
            land_pitch: Spring::default(),
            aim: Spring::default(),
            sprint: Spring::default(),
            slide: Spring::default(),
            crouch: Spring::default(),
            strafe_roll: Spring::default(),
            bob_amp: Spring::default(),
            phase: 0.0,
            last_stride: 0.0,
            clock: 0.0,
            // "No shot yet": the dust cover stays closed until the first shot (vx9_anim::NO_SHOT).
            since_shot: NO_SHOT,
            since_sprint: 10.0,
            last_shots: 0,
            last_kind: WeaponKind::PulseRifle,
            heat: 0.0,
            drum_turn: 0.0,
            prong: Spring::default(),
            seat_done: false,
            shots_seen: 0,
            wall: Spring::default(),
            wall_target: 0.0,
            trigger_held: false,
            reload_kind: ReloadKind::Empty,
            was_reloading: false,
            frame_parts: RifleAnimPose::IDENTITY,
            frame_parts_valid: false,
            render_frame: 0, // W4-W3c
        }
    }

    pub fn aim_blend(&self) -> f32 {
        self.aim.x.clamp(0.0, 1.0)
    }

    /// The shell reports whether the fire button is held, so the rifle's trigger can rotate while pressed.
    pub fn set_trigger_held(&mut self, held: bool) {
        self.trigger_held = held;
    }

    pub fn on_event(&mut self, ev: &GameEvent) {
        match *ev {
            GameEvent::Jump { .. } => self.vert.kick(0.8),
            GameEvent::Land { speed, .. } => {
                let s = speed.abs();
                let dip = (s * 0.006).clamp(0.0, 0.06);
                // Under-damped dip (w = 14, z = 0.45): velocity that peaks at `dip` metres, plus a pitch dip of 2 to 4 degrees.
                self.land.kick(-kick_velocity(dip, 14.0, 0.45));
                self.land_pitch.kick(-kick_velocity((s * 0.0045).clamp(0.0, 0.07), 14.0, 0.45));
            }
            GameEvent::DryFire { .. } => {
                self.kick_pos.kick(Vec3::new(0.0, 0.0, 0.25));
                self.kick_pitch.kick(0.5);
            }
            GameEvent::ReloadEnd { .. } => {}
            _ => {}
        }
    }

    fn apply_kick(&mut self, w: WeaponKind, n: u32, s: &VmSettings) {
        let k = kick_profile(w);
        // Small deterministic jitter from the shot counter (patterns are learnable, bots and tests repeat exactly).
        let h = n.wrapping_mul(0x9e3779b1) ^ 0x5bd1e995;
        let r1 = ((h >> 8) & 0xff) as f32 / 127.5 - 1.0;
        let r2 = ((h >> 16) & 0xff) as f32 / 127.5 - 1.0;
        let m = s.kick;
        let (o, z) = (k.omega, k.zeta);
        self.kick_pos.kick(Vec3::new(r1 * 0.003 * m, kick_velocity(k.up * m, o, z), kick_velocity(k.back * m, o, z)));
        self.kick_pitch.kick(kick_velocity(k.pitch_deg.to_radians() * m * (1.0 + 0.15 * r2), o, z));
        self.kick_roll.kick(kick_velocity(k.roll_deg.to_radians() * m * r1, o, z));
        self.kick_yaw.kick(kick_velocity(k.yaw_deg.to_radians() * m * r2, o, z));
        self.since_shot = 0.0;
        self.shots_seen += 1;
    }

    /// Advance one simulation tick. `dt` already includes the game's time scale. `look` is this tick's look delta (radians).
    pub fn tick(&mut self, snap: &Snapshot, look: Vec2, dt: f32, s: &VmSettings) {
        let pv: &PlayerView = &snap.player;
        self.prev = self.cur;
        self.clock += dt;
        self.since_shot += dt;
        let w = pv.weapon.kind;
        // Which reload is this? Decided once, from the magazine's ammo in the first tick the sim reports Reloading
        // (0 rounds: empty reload with the bolt locked back; otherwise tactical, bolt stays forward).
        if matches!(pv.weapon.phase, WeaponPhase::Reloading(_)) {
            if !self.was_reloading {
                self.reload_kind = if pv.weapon.ammo == 0 { ReloadKind::Empty } else { ReloadKind::Tactical };
            }
            self.was_reloading = true;
        } else {
            self.was_reloading = false;
        }

        // Which model is on screen: swap at the lowest point of a switch.
        match pv.weapon.phase {
            WeaponPhase::Switching(p) => {
                if w != self.shown && p >= 0.5 {
                    self.shown = w;
                    self.drum_turn = 0.0;
                    self.frame_parts_valid = false; // W4-W3: the newly shown weapon's parts start with no previous-frame motion
                }
            }
            _ => self.shown = w,
        }
        if w != self.last_kind {
            self.last_kind = w;
            self.last_shots = pv.weapon.shots_fired; // do not kick for the counter of the other weapon
        }
        if pv.weapon.shots_fired != self.last_shots {
            let n = pv.weapon.shots_fired.saturating_sub(self.last_shots).min(3);
            if pv.weapon.shots_fired > self.last_shots {
                for i in 0..n {
                    self.apply_kick(w, pv.weapon.shots_fired - i, s);
                }
                if w == WeaponKind::Launcher {
                    self.drum_turn += std::f32::consts::FRAC_PI_3;
                }
            }
            self.last_shots = pv.weapon.shots_fired;
        }

        let kp = kick_profile(w);
        // Kick springs return to rest with the weapon's own character.
        self.kick_pos.update(Vec3::ZERO, kp.omega, kp.zeta, dt);
        self.kick_pitch.update(0.0, kp.omega, kp.zeta, dt);
        self.kick_roll.update(0.0, kp.omega, kp.zeta, dt);
        self.kick_yaw.update(0.0, kp.omega, kp.zeta, dt);

        // Blends driven by the player's state.
        let aiming = pv.weapon.aiming && pv.alive && !matches!(pv.weapon.phase, WeaponPhase::Reloading(_) | WeaponPhase::Switching(_));
        self.aim.update_h(if aiming { 1.0 } else { 0.0 }, 0.055, dt);
        let sprinting = pv.sprinting && pv.grounded && !aiming;
        self.sprint.update_h(if sprinting { 1.0 } else { 0.0 }, 0.12, dt);
        self.slide.update_h(if pv.sliding { 1.0 } else { 0.0 }, 0.08, dt);
        self.crouch.update_h(pv.crouch, 0.10, dt);
        if sprinting {
            self.since_sprint = 0.0;
        } else {
            self.since_sprint += dt;
        }
        let a = self.aim.x.clamp(0.0, 1.0);
        let calm = 1.0 - 0.85 * a; // ADS multiplier on sway / bob

        // Turn sway: the weapon lags the view. Target is the look delta of this tick, clamped to 3 degrees.
        let k_sway = 0.9 * s.sway;
        let lim = 3.0f32.to_radians();
        self.sway_yaw.update_h((-look.x * k_sway).clamp(-lim, lim) * calm, 0.085, dt);
        self.sway_pitch.update_h((look.y * k_sway).clamp(-lim, lim) * calm, 0.085, dt);
        self.sway_roll.update_h((look.x * k_sway * 0.5).clamp(-lim, lim) * calm, 0.10, dt);

        // Positional lag from view-space velocity (clamped to 2 cm), plus strafe lean.
        let (sy, cy) = pv.yaw.sin_cos();
        let right = Vec3::new(cy, 0.0, sy);
        let fwd = Vec3::new(sy, 0.0, -cy);
        let v_local = Vec3::new(pv.vel.dot(right), pv.vel.y, pv.vel.dot(fwd));
        let lag_t = Vec3::new(-v_local.x * 0.0035, -v_local.y * 0.0030, v_local.z * 0.0030).clamp(Vec3::splat(-0.02), Vec3::splat(0.02)) * (s.sway * calm);
        self.lag.update_h(lag_t, 0.09, dt);
        self.strafe_roll.update_h((-(v_local.x / 6.0).clamp(-1.0, 1.0) * 1.2f32.to_radians()) * s.sway * calm, 0.10, dt);
        self.vert.update(0.0, 16.0, 0.5, dt);
        self.wall.update_h(self.wall_target.clamp(0.0, 1.0), 0.06, dt);
        self.land.update(0.0, 14.0, 0.45, dt);
        self.land_pitch.update(0.0, 14.0, 0.45, dt);

        // Bob: phase advances with metres walked (so footsteps and bob agree), amplitude with speed and grounding.
        let dstride = (pv.stride - self.last_stride).clamp(0.0, 0.5);
        self.last_stride = pv.stride;
        let speed = Vec2::new(pv.vel.x, pv.vel.z).length();
        let sprint_f = self.sprint.x.clamp(0.0, 1.0);
        // One full bob cycle is one GAIT cycle: two footsteps (left, right). The sim drops a footstep every 1.85 m
        // running and every 2.3 m sprinting (kestrel_sim/src/player.rs), so the cycle is twice that. The side-to-side
        // swing then happens once per two steps and the vertical dip once per step. (The first version used 1.7 m and
        // 2.4 m here, i.e. a whole cycle per single step: the weapon shook at 3.5 Hz sideways and 7 Hz vertically at
        // running speed, more than twice too fast. Reported by the user on first play.)
        let stride_len = 2.0 * (1.85 + (2.3 - 1.85) * sprint_f);
        self.phase = (self.phase + std::f32::consts::TAU * dstride / stride_len) % (std::f32::consts::TAU * 8.0);
        let amp_target = if pv.grounded && !pv.sliding { (speed / 6.0).clamp(0.0, 1.0) } else { 0.0 };
        self.bob_amp.update_h(amp_target, 0.10, dt);
        let amp = self.bob_amp.x.clamp(0.0, 1.0) * s.bob * calm;
        let ph = self.phase;
        let walk = 1.0 - sprint_f;
        let bob_y = amp * (0.007 * walk + 0.011 * sprint_f) * (2.0 * ph).sin();
        let bob_x = amp * (0.009 * walk + 0.013 * sprint_f) * ph.sin();
        let bob_roll = amp * (0.4 * walk + 0.7 * sprint_f).to_radians() * ph.sin();

        // Idle breathing: two slow sines; stronger for 1.5 s after a sprint.
        let breath_k = 1.0 + (1.0 - (self.since_sprint / 1.5).clamp(0.0, 1.0));
        let breath = breath_k * s.bob * (1.0 - 0.9 * a);
        let b1 = (self.clock * std::f32::consts::TAU * 0.22).sin();
        let b2 = (self.clock * std::f32::consts::TAU * 0.31 + 1.3).sin();
        let breath_pitch = 0.2f32.to_radians() * b1 * breath;
        let breath_y = 0.001 * b2 * breath;

        // Keyed poses.
        let mut key_pose = Key::default();
        let (mut mag_out, mut mag_vis, mut handle) = (0.0, true, 0.0);
        match pv.weapon.phase {
            WeaponPhase::Reloading(p) => {
                key_pose = reload_key(w, self.reload_kind, p);
                if w == WeaponKind::PulseRifle {
                    let (m, v) = mag_state(p);
                    mag_out = m;
                    mag_vis = v;
                    handle = handle_pull(p);
                    // The seat click lands when the magazine seats on the reload's own timeline (1.60 s empty,
                    // 1.76 s tactical), not at a single progress value shared by both clips.
                    let secs = p.clamp(0.0, 1.0) * self.reload_kind.duration();
                    let seat = match self.reload_kind {
                        ReloadKind::Empty => vx9_anim::moments::reload_empty::MAG_SEAT,
                        ReloadKind::Tactical => vx9_anim::moments::reload_tactical::MAG_SEAT,
                    };
                    if secs >= seat && !self.seat_done {
                        self.seat_done = true;
                        self.kick_pos.kick(Vec3::new(0.0, -0.18, 0.10)); // mag seats: a click through the whole weapon
                        self.kick_pitch.kick(0.7);
                    }
                    if secs < seat * 0.5 {
                        self.seat_done = false;
                    }
                }
            }
            WeaponPhase::Switching(p) => key_pose = switch_key(p),
            WeaponPhase::Charging(p) => {
                let tremble = (self.clock * 38.0).sin() * 0.0015 * p;
                key_pose = Key { pos: Vec3::new(tremble, tremble * 0.6, 0.02 * p), pitch: 2.0 * p, roll: 0.0, yaw: 0.0 };
            }
            WeaponPhase::Idle => self.seat_done = false,
        }

        let sprint_key = Key { pos: Vec3::new(0.035, -0.050, 0.030), pitch: -7.0, roll: -9.0, yaw: 14.0 };
        let slide_key = Key { pos: Vec3::new(0.030, -0.045, 0.020), pitch: 3.0, roll: -10.0, yaw: 6.0 };
        let crouch_key = Key { pos: Vec3::new(-0.004, 0.006, 0.0), pitch: 0.0, roll: 0.0, yaw: 0.0 };
        let (sp, sl, cr) = (self.sprint.x.clamp(0.0, 1.0), self.slide.x.clamp(0.0, 1.0), self.crouch.x.clamp(0.0, 1.0));
        // Wall retraction: pulled back 12 cm, muzzle up 20 degrees, rolled 8 degrees at full penetration.
        let wl = self.wall.x.clamp(0.0, 1.0);

        let mut pos = key_pose.pos + sprint_key.pos * sp + slide_key.pos * sl + crouch_key.pos * cr + Vec3::new(0.0, -0.01 * wl, 0.12 * wl);
        let mut pitch = key_pose.pitch.to_radians() + sprint_key.pitch.to_radians() * sp + slide_key.pitch.to_radians() * sl + 20f32.to_radians() * wl;
        let mut roll = key_pose.roll.to_radians() + sprint_key.roll.to_radians() * sp + slide_key.roll.to_radians() * sl + 8f32.to_radians() * wl;
        let mut yaw = key_pose.yaw.to_radians() + sprint_key.yaw.to_radians() * sp + slide_key.yaw.to_radians() * sl;

        pos += self.lag.x + Vec3::new(bob_x, bob_y + breath_y + self.vert.x * 0.02 + self.land.x, 0.0) + Vec3::new(self.kick_pos.x.x, self.kick_pos.x.y, self.kick_pos.x.z);
        pitch += self.sway_pitch.x + breath_pitch + self.kick_pitch.x + self.land_pitch.x + self.vert.x * 0.03;
        yaw += self.sway_yaw.x + self.kick_yaw.x;
        roll += self.sway_roll.x + self.strafe_roll.x + bob_roll + self.kick_roll.x;

        // Heat follows the sim's value smoothly (it cools slowly, rises fast).
        let heat_target = pv.weapon.heat.clamp(0.0, 1.0);
        let hr = if heat_target > self.heat { 0.06 } else { 0.5 };
        let mut hs = Spring::new(self.heat);
        hs.update_h(heat_target, hr, dt);
        self.heat = hs.x.clamp(0.0, 1.0);

        self.prong.update_h(if matches!(pv.weapon.phase, WeaponPhase::Charging(_)) || pv.weapon.held.0 != 0 { 1.0 } else { 0.0 }, 0.12, dt);

        // Clamp for safety: a bad input can never fling the weapon across the screen.
        pos = pos.clamp(Vec3::splat(-MAX_OFFSET_M), Vec3::splat(MAX_OFFSET_M));
        pitch = pitch.clamp(-MAX_ROT_RAD, MAX_ROT_RAD);
        yaw = yaw.clamp(-MAX_ROT_RAD, MAX_ROT_RAD);
        roll = roll.clamp(-MAX_ROT_RAD, MAX_ROT_RAD);

        // Rotation: yaw (about up), pitch (about right), roll (about the barrel axis, -Z of the weapon = view forward).
        let rot = Quat::from_rotation_y(yaw) * Quat::from_rotation_x(pitch) * Quat::from_rotation_z(roll);
        // Moving parts of the 32-part rifle: the sim reports reload progress as 0..1 over the reload's own duration.
        let rifle_reload = match (w, pv.weapon.phase) {
            (WeaponKind::PulseRifle, WeaponPhase::Reloading(p)) => Some((self.reload_kind, p.clamp(0.0, 1.0) * self.reload_kind.duration())),
            _ => None,
        };
        let rifle = rifle_part_poses(&RifleAnimInput { reload: rifle_reload, since_shot: self.since_shot, ammo_in_mag: pv.weapon.ammo, trigger_held: self.trigger_held && w == WeaponKind::PulseRifle });
        self.cur = VmPose { pos, rot, mag_out, mag_visible: mag_vis, handle, pump: pump_travel(self.since_shot), drum_turn: self.drum_turn, prong_open: self.prong.x.clamp(0.0, 1.0), heat: self.heat, rifle };
    }

    /// Interpolated animation pose (offsets relative to the hip pose) at frame alpha.
    pub fn pose(&self, alpha: f32) -> VmPose {
        let (pos, rot) = lerp_pose(self.prev.pos, self.cur.pos, self.prev.rot, self.cur.rot, alpha);
        let l = |a: f32, b: f32| a + (b - a) * alpha;
        VmPose {
            pos,
            rot,
            mag_out: l(self.prev.mag_out, self.cur.mag_out),
            mag_visible: self.cur.mag_visible,
            handle: l(self.prev.handle, self.cur.handle),
            pump: l(self.prev.pump, self.cur.pump),
            drum_turn: l(self.prev.drum_turn, self.cur.drum_turn),
            prong_open: l(self.prev.prong_open, self.cur.prong_open),
            heat: l(self.prev.heat, self.cur.heat),
            rifle: self.prev.rifle.lerp(&self.cur.rifle, alpha),
        }
    }

    /// Weapon root in view space for the shown weapon (hip/ads blend, then the animated offsets).
    pub fn root(&self, hip: &HipPose, p: &VmPose) -> Mat4 {
        let a = self.aim_blend();
        let base = hip.hip.lerp(hip.ads, a);
        pose_matrix(base + p.pos, p.rot, hip.scale)
    }

    /// Effective per-part pose for this frame: the pure function's pose plus the rear iron sight, which stays folded
    /// at rest (the model's rest pose) and flips up as the player aims down the iron sights. With the HX-2 optic
    /// mounted the flip sight stays folded at all times.
    fn frame_rifle_pose(&self, base: &RifleAnimPose) -> RifleAnimPose {
        self.frame_rifle_pose_for(base, false)
    }

    fn frame_rifle_pose_for(&self, base: &RifleAnimPose, optic_mounted: bool) -> RifleAnimPose { // W4-W3c
        let k = self.aim_blend();
        if k <= 0.0 || optic_mounted { // W4-W3c
            return *base;
        }
        base.with_rotation("rear_flip_sight", vx9_anim::extreme_rotation("rear_flip_sight", smootherstep(k)))
    }

    /// Rest transform of a vx9_next part by its part-map key.
    fn vx9_rest(asset: &VmAsset, key: &str) -> Option<Mat4> {
        asset.parts.iter().find(|p| p.name.strip_prefix(VX9_PART_PREFIX) == Some(key)).map(|p| p.local)
    }

    /// Transform of one vx9_next part in the weapon frame, relative to the weapon root:
    /// `D(name) * rest(name)` with `D(name) = D(parent) * T(pivot + t) * R(q) * T(-pivot)`, where `(t, q)` is the
    /// part's own pose and `pivot` its rest pivot (the translation of `rest`). Children therefore ride on their
    /// parents (the bolt and extractor travel with the carrier, the follower with the magazine). `None` hides the
    /// part when it or any ancestor is hidden.
    fn vx9_part_local(asset: &VmAsset, pose: &RifleAnimPose, key: &str) -> Option<Mat4> {
        let mut chain: [&str; 8] = [""; 8];
        let mut n = 0usize;
        let mut cur = Some(key);
        while let Some(k) = cur {
            if n == chain.len() {
                return None; // deeper than the model's hierarchy: treat as not drawable
            }
            chain[n] = k;
            n += 1;
            cur = part_parent(k);
        }
        let mut delta = Mat4::IDENTITY;
        for k in chain[..n].iter().rev() {
            let pp: PartPose = pose.get(k);
            if !pp.visible {
                return None;
            }
            let pivot = vx9_anim::part_info(k).map(|i| i.pivot)?;
            let m = Mat4::from_translation(pivot + pp.translate) * Mat4::from_quat(pp.rotate) * Mat4::from_translation(-pivot);
            delta *= m;
        }
        let rest = Self::vx9_rest(asset, key)?;
        Some(delta * rest)
    }

    /// Sub-part transform for animated parts; `None` hides the part. `rifle` holds this frame's per-part poses for
    /// the 32-part rifle.
    fn part_local(&self, part: &VmPart, p: &VmPose, asset: &VmAsset, rifle: &RifleAnimPose) -> Option<Mat4> {
        // The sight's glass is opaque in this engine, so it is hidden while aiming through it.
        if part.hide_in_ads && self.aim_blend() > 0.5 {
            return None;
        }
        // 32-part imported rifle: rest transform times the part's pose about its pivot (and its parents').
        if let Some(key) = part.name.strip_prefix(VX9_PART_PREFIX) {
            return Self::vx9_part_local(asset, rifle, key);
        }
        let mut m = part.local;
        let n = part.name.as_str();
        match (self.shown, n) {
            (WeaponKind::PulseRifle, "mag") => {
                if !p.mag_visible {
                    return None;
                }
                m = Mat4::from_translation(Vec3::new(0.0, -0.16 * p.mag_out, 0.015 * p.mag_out)) * m;
            }
            (WeaponKind::PulseRifle, "charging_handle") => m = Mat4::from_translation(Vec3::new(0.0, 0.0, 0.055 * p.handle)) * m,
            (WeaponKind::Scattergun, "pump") => m = Mat4::from_translation(Vec3::new(0.0, 0.0, asset.pump_travel * p.pump)) * m,
            (WeaponKind::Launcher, "drum") => {
                let c = part.local.w_axis.truncate();
                m = Mat4::from_translation(c) * Mat4::from_rotation_z(p.drum_turn) * Mat4::from_translation(-c) * m;
            }
            (WeaponKind::GravGauntlet, _) if n.starts_with("prong") => {
                m *= Mat4::from_rotation_z(asset.prong_open_max * p.prong_open * if n.ends_with(['1', '3', '5']) { -1.0 } else { 1.0 });
            }
            _ => {}
        }
        Some(m)
    }

    /// Append the weapon's mesh instances, one per visible part. `cam` is the world transform of the camera (roll and
    /// shake included), `prev_cam` last frame's, `prev_root` last frame's weapon root (for the velocity buffer; pass
    /// the current one when unknown). The previous-frame transform of every part is `prev_cam * prev_root * prev
    /// local`: for the 32-part rifle the part's transform from the previous drawn frame, so moving parts carry their
    /// own velocity, and for the old fused weapons the same current local the whole-gun code always used.
    #[allow(clippy::too_many_arguments)]
    pub fn instances(&mut self, asset: &VmAsset, hip: &HipPose, p: &VmPose, cam: Mat4, screen_px: (u32, u32), prev_cam: Mat4, prev_root: Mat4, flags: InstanceFlags, out: &mut Vec<MeshInstance>) -> Mat4 { // W4-W3c: screen_px added
        let root = self.root(hip, p);
        self.render_frame = self.render_frame.wrapping_add(1); // W4-W3c
        let optic_mounted = optic::has_optic(asset); // W4-W3c
        let rifle_now = if optic_mounted { self.frame_rifle_pose_for(&p.rifle, true) } else { self.frame_rifle_pose(&p.rifle) }; // W4-W3c
        let rifle_prev = if self.frame_parts_valid { self.frame_parts } else { rifle_now };
        for part in &asset.parts {
            // W4-W3c: the holographic reticle is unlit, fixed on the view axis at the reticle plane distance so weapon
            // sway cannot blur it, and fades out at the optic's eye box. Visibility starts above aim_blend 0.6.
            if part.name == optic::OPTIC_RETICLE_NAME { // W4-W3c
                let socket = part.local.w_axis.truncate(); // W4-W3c
                let opacity = optic::reticle_opacity(self.aim_blend(), root, socket, optic::LENS_RADIUS_M); // W4-W3c
                if opacity <= 0.0 { // W4-W3c
                    continue; // W4-W3c
                } // W4-W3c
                // The 2 arc-minute dot is half a pixel at 1600x1000, so snap the reticle to the nearest pixel sample
                // centre; otherwise the dot can fall between samples and vanish. // W4-W3c
                let d = optic::eye_to_reticle(optic::EYE_RELIEF_M); // W4-W3c
                let (sw, sh) = screen_px; // W4-W3c
                let px_world = 2.0 * d * (66f32.to_radians() * 0.5).tan() / sh.max(1) as f32; // W4-W3c
                let jit = optic::taa_jitter_pixels(self.render_frame); // W4-W3c
                let off_x = ((sw / 2) as f32 + 0.5 - sw as f32 * 0.5 - jit.x) * px_world; // W4-W3c
                let off_y = ((sh / 2) as f32 + 0.5 - sh as f32 * 0.5 - jit.y) * px_world; // W4-W3c
                let view = Mat4::from_translation(Vec3::new(off_x, -off_y, -d)); // W4-W3c
                let mut inst = MeshInstance::new(part.mesh, part.material, cam * view); // W4-W3c
                inst.prev_transform = cam * view; // W4-W3c
                inst.flags = flags | InstanceFlags::UNLIT; // W4-W3c
                inst.emissive = part.emissive.max(0.0) * opacity; // W4-W3c
                out.push(inst); // W4-W3c
                continue; // W4-W3c
            } // W4-W3c
            let Some(local) = self.part_local(part, p, asset, &rifle_now) else { continue };
            let prev_local = match part.name.strip_prefix(VX9_PART_PREFIX) {
                Some(key) => Self::vx9_part_local(asset, &rifle_prev, key).unwrap_or(local),
                None => local,
            };
            let mut inst = MeshInstance::new(part.mesh, part.material, cam * root * local);
            inst.prev_transform = prev_cam * prev_root * prev_local;
            inst.flags = flags;
            inst.emissive = part.emissive.max(0.0);
            if part.heats {
                // Barrel heat: the heat material glows orange-red; the instance emissive is the glow luminance in kilonits.
                inst.emissive = p.heat * p.heat * 14.0;
                let h = p.heat;
                inst.tint = [1.0 + 0.25 * h, 1.0 - 0.12 * h, 1.0 - 0.30 * h, 1.0];
            }
            out.push(inst);
        }
        self.frame_parts = rifle_now;
        self.frame_parts_valid = true;
        root
    }

    /// Muzzle in the viewmodel's camera space (before projection), for aligning effects.
    pub fn muzzle_view_space(&self, asset: &VmAsset, hip: &HipPose, p: &VmPose) -> Vec3 {
        self.root(hip, p).transform_point3(asset.muzzle)
    }

    /// Shell ejection origin and direction in the viewmodel's camera space (before projection), for aligning
    /// casings: the rifle's `Ejection` socket and `ejection_direction_gun_local` moved by the weapon root. Public API
    /// for the presenter's shell casings, which do not exist yet, so nothing in the game calls it today.
    #[allow(dead_code)]
    pub fn ejection_view_space(&self, hip: &HipPose, p: &VmPose) -> (Vec3, Vec3) {
        let root = self.root(hip, p);
        (root.transform_point3(vx9_anim::EJECTION_SOCKET), root.transform_vector3(vx9_anim::EJECTION_DIRECTION.normalize_or_zero()))
    }
}

/// Where in the WORLD camera's space a point seen through the viewmodel projection lands visually: same screen position,
/// same depth. Effects (tracer starts, muzzle flash) born at this point appear to leave the barrel on screen even
/// though the weapon is drawn with a narrower field of view than the world.
pub fn viewmodel_point_to_world_camera_space(p_vm: Vec3, vm_fov_deg: f32, world_fov_deg: f32) -> Vec3 {
    let d = (-p_vm.z).max(0.05);
    let k = (world_fov_deg.to_radians() * 0.5).tan() / (vm_fov_deg.to_radians() * 0.5).tan();
    Vec3::new(p_vm.x * k, p_vm.y * k, -d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kestrel_proto::Snapshot;

    fn snap() -> Snapshot {
        Snapshot::default()
    }

    #[test]
    fn kick_velocity_gives_the_requested_peak() {
        for (o, z) in [(26.0f32, 0.58f32), (15.0, 0.4), (12.0, 0.48)] {
            let mut s = Spring::default();
            s.kick(kick_velocity(0.05, o, z));
            let mut peak = 0.0f32;
            for _ in 0..300 {
                s.update(0.0, o, z, 1.0 / 240.0);
                peak = peak.max(s.x);
            }
            assert!((peak - 0.05).abs() < 0.002, "w {o} z {z}: peak {peak}");
        }
    }

    #[test]
    fn shot_increment_kicks_back_then_recovers() {
        let mut vm = Viewmodel::new();
        let mut sn = snap();
        let s = VmSettings::default();
        for _ in 0..10 {
            vm.tick(&sn, Vec2::ZERO, 1.0 / 60.0, &s);
        }
        sn.player.weapon.shots_fired = 1;
        let mut peak_z = 0.0f32;
        let mut peak_pitch = 0.0f32;
        for i in 0..90 {
            vm.tick(&sn, Vec2::ZERO, 1.0 / 60.0, &s);
            let p = vm.pose(1.0);
            peak_z = peak_z.max(p.pos.z);
            peak_pitch = peak_pitch.max(p.rot.to_euler(glam::EulerRot::YXZ).1);
            if i == 89 {
                assert!(p.pos.z.abs() < 0.004, "recovered: {}", p.pos.z);
            }
        }
        assert!(peak_z > 0.012 && peak_z < 0.03, "rifle kick back {peak_z}");
        assert!(peak_pitch > 0.02, "rifle pitch kick {peak_pitch}");
    }

    #[test]
    fn heavier_weapons_kick_harder_and_ring_longer() {
        let run = |w: WeaponKind| {
            let mut vm = Viewmodel::new();
            let mut sn = snap();
            sn.player.weapon.kind = w;
            let s = VmSettings::default();
            vm.tick(&sn, Vec2::ZERO, 1.0 / 60.0, &s);
            sn.player.weapon.shots_fired = 1;
            let mut peak = 0.0f32;
            let mut under = 0.0f32;
            for _ in 0..60 {
                vm.tick(&sn, Vec2::ZERO, 1.0 / 60.0, &s);
                let z = vm.pose(1.0).pos.z;
                peak = peak.max(z);
                under = under.min(z);
            }
            (peak, under)
        };
        let (r, ru) = run(WeaponKind::PulseRifle);
        let (g, gu) = run(WeaponKind::Scattergun);
        assert!(g > r * 2.5, "scattergun {g} vs rifle {r}");
        assert!(gu < ru, "the shotgun overshoots forward further ({gu} vs {ru})");
    }

    #[test]
    fn sway_lags_the_look_direction_and_settles() {
        let mut vm = Viewmodel::new();
        let sn = snap();
        let s = VmSettings::default();
        let mut worst = 0.0f32;
        for _ in 0..20 {
            vm.tick(&sn, Vec2::new(0.03, 0.0), 1.0 / 60.0, &s); // turning right
            worst = worst.min(vm.pose(1.0).rot.to_euler(glam::EulerRot::YXZ).0);
        }
        assert!(worst < -0.02, "weapon yaws against the turn: {worst}");
        for _ in 0..120 {
            vm.tick(&sn, Vec2::ZERO, 1.0 / 60.0, &s);
        }
        assert!(vm.pose(1.0).rot.to_euler(glam::EulerRot::YXZ).0.abs() < 0.003);
    }

    #[test]
    fn wall_retracts_the_weapon_with_hysteresis_free_smoothing() {
        let mut vm = Viewmodel::new();
        let sn = snap();
        let s = VmSettings::default();
        vm.wall_target = 1.0;
        for _ in 0..30 {
            vm.tick(&sn, Vec2::ZERO, 1.0 / 60.0, &s);
        }
        let p = vm.pose(1.0);
        assert!(p.pos.z > 0.10 && p.rot.to_euler(glam::EulerRot::YXZ).1 > 0.3, "pulled back and muzzle raised: {:?}", p.pos);
        vm.wall_target = 0.0;
        for _ in 0..60 {
            vm.tick(&sn, Vec2::ZERO, 1.0 / 60.0, &s);
        }
        assert!(vm.pose(1.0).pos.z.abs() < 0.005);
    }

    #[test]
    fn aiming_blends_the_sight_onto_the_axis() {
        let mut vm = Viewmodel::new();
        let mut sn = snap();
        sn.player.weapon.aiming = true;
        let s = VmSettings::default();
        for _ in 0..40 {
            vm.tick(&sn, Vec2::ZERO, 1.0 / 60.0, &s);
        }
        assert!(vm.aim_blend() > 0.98);
        let asset = VmAsset { sight_center: Vec3::new(0.0, 0.1, -0.1), scale: 1.0, muzzle: Vec3::new(0.0, 0.05, -0.7), ..Default::default() };
        let hip = hip_pose(WeaponKind::PulseRifle, &asset);
        let root = vm.root(&hip, &vm.pose(1.0));
        let sight = root.transform_point3(asset.sight_center);
        assert!(sight.x.abs() < 0.01 && sight.y.abs() < 0.01, "sight on the axis: {sight}");
    }

    #[test]
    fn switch_lowers_and_swaps_model_at_the_bottom() {
        let mut vm = Viewmodel::new();
        let mut sn = snap();
        let s = VmSettings::default();
        sn.player.weapon.kind = WeaponKind::Scattergun;
        sn.player.weapon.phase = WeaponPhase::Switching(0.3);
        vm.tick(&sn, Vec2::ZERO, 1.0 / 60.0, &s);
        assert_eq!(vm.shown, WeaponKind::PulseRifle, "old model still shown while lowering");
        sn.player.weapon.phase = WeaponPhase::Switching(0.55);
        vm.tick(&sn, Vec2::ZERO, 1.0 / 60.0, &s);
        assert_eq!(vm.shown, WeaponKind::Scattergun);
        assert!(switch_key(0.5).pos.y < -0.2 && switch_key(0.0).pos.length() < 1e-6 && switch_key(1.0).pos.length() < 1e-6);
    }

    #[test]
    fn reload_track_starts_and_ends_at_rest() {
        for w in WeaponKind::ALL {
            let a = reload_key(w, ReloadKind::Empty, 0.0);
            let b = reload_key(w, ReloadKind::Empty, 1.0);
            assert!(a.pos.length() < 1e-5 && b.pos.length() < 1e-5 && a.pitch.abs() < 1e-4 && b.pitch.abs() < 1e-4, "{w:?}");
        }
        // W4-W3b: the pulse rifle's old downward tilt was replaced by a raised, rolled pose (pitch/roll/yaw positive).
        assert!(reload_key(WeaponKind::PulseRifle, ReloadKind::Empty, 0.4).pitch > 20.0);
        assert!(!mag_state(0.35).1 && mag_state(0.0).1 && mag_state(0.9).0 == 0.0);
        assert!(handle_pull(0.7) > 0.9 && handle_pull(0.2) == 0.0);
        assert!(pump_travel(0.0) == 0.0 && pump_travel(0.35) == 1.0 && pump_travel(1.0) == 0.0);
    }

    /// The rifle's whole-gun reload pose is re-timed for the 32-part model: raised and rolled toward the player while
    /// the magazine is changed (from mag_release to mag_seat on each clip's own timeline) and level again by
    /// bolt_forward / the clip's end.
    #[test]
    fn rifle_reload_key_is_tilted_while_the_magazine_changes_and_level_by_bolt_forward() {
        for kind in [ReloadKind::Empty, ReloadKind::Tactical] {
            let tl = kind.timeline();
            let dur = kind.duration();
            // Raised and rolled throughout the magazine change: from mag_release to mag_seat.
            let mut t = tl.mag_release;
            while t <= tl.mag_seat + 1e-6 {
                let k = reload_key(WeaponKind::PulseRifle, kind, t / dur);
                assert!(k.pitch > 20.0 && k.roll > 5.0 && k.yaw > 20.0 && k.pos.y > 0.05, "{kind:?} t={t:.3}: rifle should be raised and rolled toward the player while the magazine changes: {k:?}");
                t += 0.01;
            }
            // Level at the end and, for the empty reload, already level by bolt_forward.
            let end = reload_key(WeaponKind::PulseRifle, kind, 1.0);
            assert!(end.pos.length() < 1e-5 && end.pitch.abs() < 1e-4, "{kind:?}: level at the end");
            if let (Some(release), Some(forward)) = (tl.bolt_release, tl.bolt_forward) {
                for t in [forward, forward + 0.02] {
                    let k = reload_key(WeaponKind::PulseRifle, kind, t / dur);
                    assert!(k.pos.length() < 1e-5 && k.pitch.abs() < 1e-4 && k.roll.abs() < 1e-4, "{kind:?} t={t:.3}: rifle must be level by bolt_forward: {k:?}");
                }
                // Still returning from the pose when the bolt catch is pressed (2.13 s).
                let k = reload_key(WeaponKind::PulseRifle, kind, release / dur);
                assert!(k.pitch > 0.5 && k.pos.y > 0.002, "{kind:?}: still returning from the raised pose at bolt_release: {k:?}");
            } else {
                // Tactical reload: still returning right after the magazine seats (no bolt_forward in this clip).
                let k = reload_key(WeaponKind::PulseRifle, kind, (tl.mag_seat + 0.1) / dur);
                assert!(k.pitch > 0.5 && k.pitch < 34.0, "{kind:?}: returning shortly after mag_seat: {k:?}");
            }
            // Starts and ends level, and the pose is fully entered before mag_release.
            let start = reload_key(WeaponKind::PulseRifle, kind, 0.0);
            assert!(start.pos.length() < 1e-5 && start.pitch.abs() < 1e-4, "{kind:?}: level at the start");
            let at_release = reload_key(WeaponKind::PulseRifle, kind, tl.mag_release / dur);
            let hold = pulse_reload_pose();
            assert!((at_release.pitch - hold.pitch).abs() < 1e-4 && (at_release.pos - hold.pos).length() < 1e-6, "{kind:?}: pose must be fully entered before mag_release: {at_release:?}");
        }
    }

    #[test]
    fn random_inputs_for_60_seconds_stay_bounded_and_finite() {
        let mut vm = Viewmodel::new();
        let mut sn = snap();
        let s = VmSettings::default();
        let mut rng = 987654321u32;
        let mut rnd = || {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            (rng >> 8) as f32 / 8388608.0 - 1.0
        };
        for tick in 0..3600 {
            sn.player.vel = glam::Vec3::new(rnd() * 8.0, rnd() * 4.0, rnd() * 8.0);
            sn.player.stride += rnd().abs() * 0.1;
            sn.player.sprinting = rnd() > 0.3;
            sn.player.sliding = rnd() > 0.9;
            sn.player.grounded = rnd() > -0.5;
            sn.player.crouch = rnd().abs();
            sn.player.weapon.aiming = rnd() > 0.2;
            sn.player.weapon.heat = rnd().abs();
            if rnd() > 0.5 {
                sn.player.weapon.shots_fired += 1;
            }
            sn.player.weapon.kind = WeaponKind::ALL[(tick / 200) % 5];
            sn.player.weapon.phase = match tick % 400 {
                0..=40 => WeaponPhase::Reloading(tick as f32 % 41.0 / 40.0),
                41..=60 => WeaponPhase::Switching((tick % 400 - 41) as f32 / 20.0),
                _ => WeaponPhase::Idle,
            };
            if rnd() > 0.98 {
                vm.on_event(&GameEvent::Land { pos: glam::Vec3::ZERO, surface: Default::default(), speed: 14.0 });
            }
            vm.tick(&sn, Vec2::new(rnd() * 0.2, rnd() * 0.2), 1.0 / 60.0, &s);
            let p = vm.pose(0.5);
            assert!(p.pos.is_finite() && p.rot.is_finite(), "tick {tick}");
            assert!(p.pos.abs().max_element() <= MAX_OFFSET_M + 1e-4, "tick {tick}: {}", p.pos);
        }
    }

    /// A CPU-side VmAsset standing in for the 32-part imported rifle: one part per named model part, each with its
    /// pivot as the rest transform (what `build_vx9_next` uploads).
    fn vx9_test_asset() -> VmAsset {
        let parts = vx9_anim::PARTS
            .iter()
            .enumerate()
            .map(|(i, p)| VmPart { name: format!("{VX9_PART_PREFIX}{}", p.name), mesh: nocturne_render::MeshId(i as u32), material: nocturne_render::MaterialId(0), local: Mat4::from_translation(p.pivot), emissive: 0.0, heats: false, hide_in_ads: false })
            .collect();
        VmAsset { parts, muzzle: Vec3::new(0.0, 0.0, -0.522), length: 0.962, scale: 1.0, sight_center: Vec3::new(0.0, 0.062, 0.021), ..Default::default() }
    }

    fn mat_diff(a: Mat4, b: Mat4) -> f32 {
        a.to_cols_array().iter().zip(b.to_cols_array().iter()).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max)
    }

    fn vx9_asset_part<'a>(asset: &'a VmAsset, key: &str) -> &'a VmPart {
        asset.parts.iter().find(|p| p.name == format!("{VX9_PART_PREFIX}{key}")).expect("part in test asset")
    }

    /// The viewmodel draws one instance per visible part of the 32-part rifle, moves the carrier on a shot with a
    /// per-part previous-frame transform, hides the magazine and its contents while it is out, and keeps the bolt
    /// forward on a tactical reload.
    #[test]
    fn vx9_viewmodel_draws_each_part_with_its_own_previous_transform() {
        let asset = vx9_test_asset();
        let hip = hip_pose(WeaponKind::PulseRifle, &asset);
        let s = VmSettings::default();
        let mut vm = Viewmodel::new();
        let mut sn = snap();
        sn.player.weapon.ammo = 40;
        let mut out = Vec::new();
        for _ in 0..10 {
            vm.tick(&sn, Vec2::ZERO, 1.0 / 60.0, &s);
        }
        let p = vm.pose(1.0);
        let root = vm.root(&hip, &p);
        let mut prev_root = root;
        vm.instances(&asset, &hip, &p, Mat4::IDENTITY, (1600, 1000), prev_root, Mat4::IDENTITY, InstanceFlags::VIEWMODEL, &mut out);
        assert_eq!(out.len(), 32, "one instance per part at rest");
        // At rest a static part's instance transform is root * local and prev == current (last frame's root).
        let i = asset.parts.iter().position(|p| p.name == format!("{VX9_PART_PREFIX}handguard")).unwrap();
        let want = root * asset.parts[i].local;
        assert!(mat_diff(out[i].transform, want) < 1e-5);
        assert!(mat_diff(out[i].prev_transform, out[i].transform) < 1e-6, "a part at rest has no motion between frames");
        for (inst, part) in out.iter().zip(asset.parts.iter()) {
            assert_eq!(inst.mesh, part.mesh);
        }

        // Fire a shot with rounds left: the carrier moves back and returns within 0.066 s, the charging handle stays put.
        let carrier_idx = asset.parts.iter().position(|q| q.name == format!("{VX9_PART_PREFIX}bolt_carrier_group")).unwrap();
        let ch_idx = asset.parts.iter().position(|q| q.name == format!("{VX9_PART_PREFIX}charging_handle")).unwrap();
        let carrier_pivot = asset.parts[carrier_idx].local.w_axis.truncate();
        sn.player.weapon.shots_fired = 1;
        vm.tick(&sn, Vec2::ZERO, 1.0 / 60.0, &s);
        let mut prev_carrier = {
            let p = vm.pose(1.0);
            prev_root = vm.root(&hip, &p);
            out.clear();
            vm.instances(&asset, &hip, &p, Mat4::IDENTITY, (1600, 1000), prev_root, Mat4::IDENTITY, InstanceFlags::VIEWMODEL, &mut out);
            out[carrier_idx].transform
        };
        let mut peak = 0.0f32;
        let mut carrier_prev_differs = false;
        for tick in 0..10 {
            vm.tick(&sn, Vec2::ZERO, 1.0 / 60.0, &s);
            let p = vm.pose(1.0);
            let root_now = vm.root(&hip, &p);
            out.clear();
            vm.instances(&asset, &hip, &p, Mat4::IDENTITY, (1600, 1000), prev_root, Mat4::IDENTITY, InstanceFlags::VIEWMODEL, &mut out);
            assert_eq!(out.len(), 32);
            // The instance maps the pivot-local mesh origin to root * (pivot + translate); bring that back into the
            // weapon frame and subtract the rest pivot to read the carrier's own translation.
            let pos = root_now.inverse().transform_point3(out[carrier_idx].transform.transform_point3(Vec3::ZERO)) - carrier_pivot;
            peak = peak.max(pos.z);
            // While the carrier moves, its previous-frame transform is last frame's and differs from this frame's.
            if mat_diff(out[carrier_idx].transform, out[carrier_idx].prev_transform) > 1e-4 {
                carrier_prev_differs = true;
                assert!(mat_diff(out[carrier_idx].prev_transform, prev_carrier) < 1e-4, "tick {tick}: carrier prev_transform must be the previous frame's part transform");
            }
            prev_carrier = out[carrier_idx].transform;
            prev_root = root_now;
            assert!(mat_diff(out[ch_idx].transform, root_now * asset.parts[ch_idx].local) < 1e-5, "charging handle must stay at rest during fire");
        }
        assert!(peak > 0.08 && peak <= 0.095 + 1e-4, "carrier peak travel {peak} m");
        assert!(carrier_prev_differs, "the moving carrier must carry its previous-frame transform");

        // Empty reload: the magazine runs out, so the carrier is locked back (full rear travel) and the magazine and
        // its contents are hidden while it is out of the well.
        sn.player.weapon.ammo = 0;
        sn.player.weapon.phase = WeaponPhase::Reloading(0.8 / 2.4);
        vm.tick(&sn, Vec2::ZERO, 1.0 / 60.0, &s);
        let p = vm.pose(1.0);
        let root_now = vm.root(&hip, &p);
        out.clear();
        vm.instances(&asset, &hip, &p, Mat4::IDENTITY, (1600, 1000), prev_root, Mat4::IDENTITY, InstanceFlags::VIEWMODEL, &mut out);
        assert_eq!(out.len(), 29, "magazine, follower and top round are hidden while the magazine is out");
        for hidden in ["magazine", "magazine_follower", "round_in_mag"] {
            let m = vx9_asset_part(&asset, hidden).mesh;
            assert!(out.iter().all(|i| i.mesh != m), "{hidden} should not be drawn while out");
        }
        let pos = root_now.inverse().transform_point3(out[carrier_idx].transform.transform_point3(Vec3::ZERO)) - carrier_pivot;
        assert!((pos - vx9_anim::part_info("bolt_carrier_group").unwrap().extreme_translate).length() < 1e-4, "empty reload: carrier locked back, got {pos:?}");
        prev_root = root_now;

        // End of the empty reload: every part is back and visible again.
        sn.player.weapon.ammo = 0;
        sn.player.weapon.phase = WeaponPhase::Reloading(2.35 / 2.4);
        vm.tick(&sn, Vec2::ZERO, 1.0 / 60.0, &s);
        let p = vm.pose(1.0);
        out.clear();
        vm.instances(&asset, &hip, &p, Mat4::IDENTITY, (1600, 1000), prev_root, Mat4::IDENTITY, InstanceFlags::VIEWMODEL, &mut out);
        assert_eq!(out.len(), 32, "everything visible again before the reload ends");

        // Tactical reload (rounds left): the carrier stays forward the whole time.
        let mut vm2 = Viewmodel::new();
        let mut sn2 = snap();
        sn2.player.weapon.ammo = 39;
        for _ in 0..5 {
            vm2.tick(&sn2, Vec2::ZERO, 1.0 / 60.0, &s);
        }
        for step in 0..=120 {
            sn2.player.weapon.phase = WeaponPhase::Reloading(step as f32 / 120.0);
            vm2.tick(&sn2, Vec2::ZERO, 1.0 / 60.0, &s);
            let p = vm2.pose(1.0);
            let kc = asset.parts.iter().position(|q| q.name == format!("{VX9_PART_PREFIX}bolt_carrier_group")).unwrap();
            let Some(local) = Viewmodel::vx9_part_local(&asset, &p.rifle, "bolt_carrier_group") else { panic!("carrier hidden") };
            assert!(mat_diff(local, asset.parts[kc].local) < 1e-5, "tactical reload step {step}: carrier moved");
        }
    }

    #[test]
    fn vx9_trigger_rear_sight_ads_and_ejection_socket() {
        let asset = vx9_test_asset();
        let hip = hip_pose(WeaponKind::PulseRifle, &asset);
        let s = VmSettings::default();
        let mut vm = Viewmodel::new();
        let mut sn = snap();
        sn.player.weapon.ammo = 40;
        let mut out = Vec::new();
        for _ in 0..5 {
            vm.tick(&sn, Vec2::ZERO, 1.0 / 60.0, &s);
        }
        // Trigger at rest when the button is up, rotated toward its extreme while held.
        let p = vm.pose(1.0);
        assert!(p.rifle.get("trigger").is_identity(1e-6, 1e-4));
        vm.set_trigger_held(true);
        vm.tick(&sn, Vec2::ZERO, 1.0 / 60.0, &s);
        let p = vm.pose(1.0);
        let deg = p.rifle.get("trigger").rotate.angle_between(Quat::IDENTITY).to_degrees();
        assert!((deg - 12.0).abs() < 1e-2, "trigger while held: {deg} deg");
        vm.set_trigger_held(false);
        vm.tick(&sn, Vec2::ZERO, 1.0 / 60.0, &s);
        assert!(vm.pose(1.0).rifle.get("trigger").is_identity(1e-6, 1e-4));

        // Rear flip sight: folded at rest, raised about its hinge in aim-down-sights.
        let key = "rear_flip_sight";
        assert!(vm.pose(1.0).rifle.get(key).is_identity(0.0, 0.0));
        sn.player.weapon.aiming = true;
        for _ in 0..40 {
            vm.tick(&sn, Vec2::ZERO, 1.0 / 60.0, &s);
        }
        assert!(vm.aim_blend() > 0.98);
        let p = vm.pose(1.0);
        let local_rest = vx9_asset_part(&asset, key).local;
        let local_aim = Viewmodel::vx9_part_local(&asset, &vm.frame_rifle_pose(&p.rifle), key).unwrap();
        let pivot = local_rest.w_axis.truncate();
        let raised = local_aim.transform_point3(Vec3::new(0.0, 0.0, 0.03)) - pivot;
        let folded = local_rest.transform_point3(Vec3::new(0.0, 0.0, 0.03)) - pivot;
        assert!(folded.z > 0.025 && folded.y.abs() < 1e-4 && raised.y > 0.025 && raised.z.abs() < 1e-4, "rear sight should stand up when aiming: folded {folded:?}, raised {raised:?}");
        let p = vm.pose(1.0);
        out.clear();
        vm.instances(&asset, &hip, &p, Mat4::IDENTITY, (1600, 1000), Mat4::IDENTITY, Mat4::IDENTITY, InstanceFlags::VIEWMODEL, &mut out);
        assert_eq!(out.len(), 32);

        // Shell ejection uses the Ejection socket and ejection_direction_gun_local, moved with the weapon root.
        let p = vm.pose(1.0);
        let root = vm.root(&hip, &p);
        let (origin, dir) = vm.ejection_view_space(&hip, &p);
        assert!((origin - root.transform_point3(vx9_anim::EJECTION_SOCKET)).length() < 1e-5);
        assert!((dir - root.transform_vector3(vx9_anim::EJECTION_DIRECTION.normalize())).length() < 1e-5);
        // In the weapon's own frame the cases leave to the right, up and a little forward of the port.
        let (o0, d0) = Viewmodel::new().ejection_view_space(&HipPose { hip: Vec3::ZERO, ads: Vec3::ZERO, scale: 1.0 }, &VmPose::rest());
        assert!((o0 - vx9_anim::EJECTION_SOCKET).length() < 1e-5);
        assert!(d0.x > 0.5 && d0.y > 0.3 && d0.z < -0.2 && (d0.length() - 1.0).abs() < 1e-4, "ejection direction {d0:?}");
    }

    #[test]
    fn muzzle_point_alignment_keeps_the_screen_position() {
        let p_vm = Vec3::new(0.2, -0.1, -0.8);
        let w = viewmodel_point_to_world_camera_space(p_vm, 60.0, 78.0);
        // Same NDC through each camera's own projection.
        let ndc_vm = (p_vm.x / (0.8 * 30f32.to_radians().tan()), p_vm.y / (0.8 * 30f32.to_radians().tan()));
        let ndc_w = (w.x / (-w.z * 39f32.to_radians().tan()), w.y / (-w.z * 39f32.to_radians().tan()));
        assert!((ndc_vm.0 - ndc_w.0).abs() < 1e-4 && (ndc_vm.1 - ndc_w.1).abs() < 1e-4);
        assert!((-w.z - 0.8).abs() < 1e-5);
    }

    /// Real vx9_next geometry and the 32-part rest transform table, for the W3b geometric criteria.
    struct W3bModel {
        asset: VmAsset,
        /// Mesh-local bounding box of every model part, keyed by its bare part name.
        bbox: std::collections::HashMap<String, (Vec3, Vec3)>,
        sockets: std::collections::HashMap<String, Vec3>,
    }

    fn w3b_model() -> &'static W3bModel {
        static MODEL: std::sync::OnceLock<W3bModel> = std::sync::OnceLock::new();
        MODEL.get_or_init(|| {
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../assets/weapons/vx9_next");
            let model = nocturne_asset::load_glb_file(&dir.join("vx9_low.glb")).expect("load vx9_low.glb");
            let spec = nocturne_asset::parse_parts_pose_json(&std::fs::read_to_string(dir.join("vx9_parts.json")).expect("read vx9_parts.json")).expect("parse vx9_parts.json");
            let mut parts = Vec::new();
            let mut bbox = std::collections::HashMap::new();
            for (i, p) in model.parts.iter().enumerate() {
                let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                for q in &p.mesh.positions {
                    let v = Vec3::from_array(*q);
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
                bbox.insert(p.name.clone(), (lo, hi));
                parts.push(VmPart {
                    name: format!("{VX9_PART_PREFIX}{}", p.name),
                    mesh: nocturne_render::MeshId(i as u32),
                    material: nocturne_render::MaterialId(0),
                    local: p.local.matrix(),
                    emissive: 0.0,
                    heats: false,
                    hide_in_ads: false,
                });
            }
            let muzzle = spec.socket("Muzzle").expect("Muzzle socket");
            let mut sockets = std::collections::HashMap::new();
            for s in &spec.sockets {
                sockets.insert(s.name.clone(), s.pos);
            }
            let asset = VmAsset {
                parts,
                muzzle,
                length: -muzzle.z + 0.44,
                scale: 1.0,
                sight_center: Vec3::new(0.0, 0.062, 0.021),
                pump_travel: 0.0,
                prong_open_max: 0.0,
            };
            W3bModel { asset, bbox, sockets }
        })
    }

    /// One helper for the W3b geometric tests: the view-space matrix of the rifle root (gun-local to view) and of
    /// every part (mesh-local to view, `root * part_local`), for a given `VmPose`. `None` means the part is hidden.
    fn w3b_view_matrices(vm: &Viewmodel, model: &W3bModel, hip: &HipPose, pose: &VmPose) -> (Mat4, std::collections::HashMap<String, Option<Mat4>>) {
        let root = vm.root(hip, pose);
        let effective = vm.frame_rifle_pose(&pose.rifle);
        let mut parts = std::collections::HashMap::new();
        for info in &vx9_anim::PARTS {
            let local = Viewmodel::vx9_part_local(&model.asset, &effective, info.name);
            parts.insert(info.name.to_string(), local.map(|l| root * l));
        }
        (root, parts)
    }

    fn w3b_reload_pose(kind: ReloadKind, t: f32) -> VmPose {
        let dur = kind.duration();
        let k = reload_key(WeaponKind::PulseRifle, kind, t / dur);
        let rot = Quat::from_rotation_y(k.yaw.to_radians()) * Quat::from_rotation_x(k.pitch.to_radians()) * Quat::from_rotation_z(k.roll.to_radians());
        let rifle = rifle_part_poses(&RifleAnimInput { reload: Some((kind, t)), since_shot: NO_SHOT, ammo_in_mag: 30, trigger_held: false });
        VmPose { pos: k.pos, rot, rifle, mag_visible: true, ..Default::default() }
    }

    /// Screen position in NDC (-1..1) for the viewmodel projection (66 degree vertical FOV, 16:10 aspect).
    fn w3b_screen(v: Vec3) -> (f32, f32) {
        let tv = (66f32.to_radians() * 0.5).tan();
        let aspect = 16.0 / 10.0;
        assert!(v.z < -1e-4, "point behind the eye: {v:?}");
        (v.x / (-v.z * tv * aspect), v.y / (-v.z * tv))
    }

    fn w3b_bbox_corners(lo: Vec3, hi: Vec3) -> [Vec3; 8] {
        [
            Vec3::new(lo.x, lo.y, lo.z),
            Vec3::new(lo.x, lo.y, hi.z),
            Vec3::new(lo.x, hi.y, lo.z),
            Vec3::new(lo.x, hi.y, hi.z),
            Vec3::new(hi.x, lo.y, lo.z),
            Vec3::new(hi.x, lo.y, hi.z),
            Vec3::new(hi.x, hi.y, lo.z),
            Vec3::new(hi.x, hi.y, hi.z),
        ]
    }

    fn w3b_in(t: f32, a: f32, b: f32) -> bool {
        t >= a - 1e-4 && t <= b + 1e-4
    }

    /// W3b A1, A2, A3, A4: both reload clips, sampled every 1/60 s, keep the magazine well in view at 0.28..0.60 m,
    /// the whole moving magazine on screen in front of the near plane, the receiver's left side facing the eye, and
    /// the muzzle on screen at least 0.25 higher than the magazine well.
    #[test]
    fn w3b_a1_a4_visible_reload_keeps_magazine_and_muzzle_in_view() {
        let model = w3b_model();
        let vm = Viewmodel::new();
        let hip = hip_pose(WeaponKind::PulseRifle, &model.asset);
        for kind in [ReloadKind::Empty, ReloadKind::Tactical] {
            let tl = kind.timeline();
            let dur = kind.duration();
            let steps = (dur * 60.0).round() as usize;
            for i in 0..=steps {
                let t = (i as f32 / 60.0).min(dur);
                let pose = w3b_reload_pose(kind, t);
                let (root, parts) = w3b_view_matrices(&vm, model, &hip, &pose);
                let magwell = root.transform_point3(model.sockets["MagWell"]);
                let muzzle = root.transform_point3(model.sockets["Muzzle"]);
                if w3b_in(t, tl.mag_release, tl.mag_seat) {
                    let (x, y) = w3b_screen(magwell);
                    let dist = magwell.length();
                    assert!((0.28..=0.60).contains(&dist), "{kind:?} t={t:.3}: MagWell distance {dist} outside 0.28..0.60 ({magwell:?})");
                    assert!((-0.45..=0.55).contains(&x) && (-0.65..=0.10).contains(&y), "{kind:?} t={t:.3}: MagWell screen ({x:.3}, {y:.3}) outside x -0.45..0.55 y -0.65..0.10");
                }
                let moving = w3b_in(t, tl.mag_release, tl.mag_out) || w3b_in(t, tl.mag_insert, tl.mag_seat);
                if moving {
                    if let Some(mag_m) = parts["magazine"] {
                        let (lo, hi) = model.bbox["magazine"];
                        for c in w3b_bbox_corners(lo, hi) {
                            let v = mag_m.transform_point3(c);
                            assert!(v.z < -0.12, "{kind:?} t={t:.3}: magazine corner z {:.3} not below -0.12", v.z);
                            let (x, y) = w3b_screen(v);
                            assert!(x.abs() <= 0.97 && y.abs() <= 0.97, "{kind:?} t={t:.3}: magazine corner screen ({x:.3}, {y:.3}) outside 0.97");
                        }
                    }
                    let left = root.transform_vector3(Vec3::NEG_X);
                    assert!(left.z >= 0.35, "{kind:?} t={t:.3}: gun-local -X in view space {left:?} has z {:.3} < 0.35", left.z);
                    let (mx, my) = w3b_screen(muzzle);
                    let (_, wy) = w3b_screen(magwell);
                    assert!(mx.abs() <= 0.97 && my.abs() <= 0.97, "{kind:?} t={t:.3}: Muzzle screen ({mx:.3}, {my:.3}) outside 0.97");
                    assert!(my - wy >= 0.25, "{kind:?} t={t:.3}: Muzzle screen y {my:.3} is not >= 0.25 above MagWell y {wy:.3}");
                }
            }
        }
    }

    /// W3b A5: consecutive 1/60 s samples of either reload clip never move the rifle root by 25 mm or turn it by
    /// 9 degrees.
    #[test]
    fn w3b_a5_reload_root_never_jumps() {
        let model = w3b_model();
        let vm = Viewmodel::new();
        let hip = hip_pose(WeaponKind::PulseRifle, &model.asset);
        for kind in [ReloadKind::Empty, ReloadKind::Tactical] {
            let dur = kind.duration();
            let steps = (dur * 60.0).round() as usize;
            let mut prev_pos: Option<Vec3> = None;
            let mut prev_rot = Quat::IDENTITY;
            for i in 0..=steps {
                let t = (i as f32 / 60.0).min(dur);
                let pose = w3b_reload_pose(kind, t);
                let (root, _) = w3b_view_matrices(&vm, model, &hip, &pose);
                let pos = root.w_axis.truncate();
                let rot = pose.rot.normalize();
                if let Some(p) = prev_pos {
                    let dm_mm = (pos - p).length() * 1000.0;
                    let dr = prev_rot.angle_between(rot).to_degrees();
                    assert!(dm_mm < 25.0, "{kind:?} t={t:.3}: root moves {dm_mm:.2} mm between 1/60 s samples");
                    assert!(dr < 9.0, "{kind:?} t={t:.3}: root turns {dr:.2} degrees between 1/60 s samples");
                }
                prev_pos = Some(pos);
                prev_rot = rot;
            }
        }
    }

    /// W3b A6: entering the pose takes 0.18..0.30 s and finishes before mag_release; the rifle is back at its hip
    /// pose within 1 mm and 0.2 degrees at bolt_forward (empty) and at the end of the tactical clip.
    #[test]
    fn w3b_a6_reload_enter_time_and_return_to_hip() {
        let model = w3b_model();
        let vm = Viewmodel::new();
        let hip = hip_pose(WeaponKind::PulseRifle, &model.asset);
        let rest_pose = VmPose { mag_visible: true, ..Default::default() };
        let (hip_root, _) = w3b_view_matrices(&vm, model, &hip, &rest_pose);
        assert!(PULSE_RELOAD_ENTER_S >= 0.18 && PULSE_RELOAD_ENTER_S <= 0.30, "enter time {PULSE_RELOAD_ENTER_S}");
        let hold = reload_key(WeaponKind::PulseRifle, ReloadKind::Empty, PULSE_RELOAD_ENTER_S / ReloadKind::Empty.duration());
        assert!((hold.pos - pulse_reload_pose().pos).length() < 1e-5 && (hold.pitch - pulse_reload_pose().pitch).abs() < 1e-4);
        let before = reload_key(WeaponKind::PulseRifle, ReloadKind::Empty, (PULSE_RELOAD_ENTER_S - 0.01) / ReloadKind::Empty.duration());
        assert!(before.pitch < hold.pitch - 0.01, "pose must still be entering just before the enter time");
        for kind in [ReloadKind::Empty, ReloadKind::Tactical] {
            let tl = kind.timeline();
            let dur = kind.duration();
            assert!(PULSE_RELOAD_ENTER_S < tl.mag_release, "{kind:?}: pose must be entered before mag_release");
            let hold_t = reload_key(WeaponKind::PulseRifle, kind, tl.mag_release / dur);
            assert!((hold_t.pos - pulse_reload_pose().pos).length() < 1e-5 && (hold_t.pitch - pulse_reload_pose().pitch).abs() < 1e-4);
            let back_t = tl.bolt_forward.unwrap_or(dur);
            let back_pose = w3b_reload_pose(kind, back_t);
            let (root, _) = w3b_view_matrices(&vm, model, &hip, &back_pose);
            let dm_mm = (root.w_axis.truncate() - hip_root.w_axis.truncate()).length() * 1000.0;
            let dr = back_pose.rot.normalize().angle_between(Quat::IDENTITY).to_degrees();
            assert!(dm_mm < 1.0 && dr < 0.2, "{kind:?}: rifle not back at hip at {back_t:.3} s: {dm_mm:.3} mm, {dr:.3} deg");
            // And at the very end of the clip too.
            let end_k = reload_key(WeaponKind::PulseRifle, kind, 1.0);
            assert!(end_k.pos.length() < 1e-5 && end_k.pitch.abs() < 1e-4 && end_k.roll.abs() < 1e-4 && end_k.yaw.abs() < 1e-4);
        }
    }

    /// W3b A7: at every 1/60 s sample of both reload clips, no bounding-box corner of any visible rifle part is
    /// above view-space z = -0.06 (nothing pokes through the camera).
    #[test]
    fn w3b_a7_no_reload_part_pokes_through_the_camera() {
        let model = w3b_model();
        let vm = Viewmodel::new();
        let hip = hip_pose(WeaponKind::PulseRifle, &model.asset);
        for kind in [ReloadKind::Empty, ReloadKind::Tactical] {
            let dur = kind.duration();
            let steps = (dur * 60.0).round() as usize;
            for i in 0..=steps {
                let t = (i as f32 / 60.0).min(dur);
                let pose = w3b_reload_pose(kind, t);
                let (_, parts) = w3b_view_matrices(&vm, model, &hip, &pose);
                for info in &vx9_anim::PARTS {
                    if crate::assets::HIDDEN_IN_FIRST_PERSON.contains(&info.name) {
                        continue;
                    }
                    let Some(m) = parts[info.name] else { continue };
                    let (lo, hi) = model.bbox[info.name];
                    for c in w3b_bbox_corners(lo, hi) {
                        let v = m.transform_point3(c);
                        assert!(v.z <= -0.06, "{kind:?} t={t:.3}: {} corner z {:.4} is above -0.06 (view {:?})", info.name, v.z, v);
                    }
                }
            }
        }
    }

    /// W3b B7: the rifle's hip root matrix is the value recorded before the change (and the reload changes did not
    /// touch the hip pose).
    #[test]
    fn w3b_b7_hip_root_matrix_matches_recorded() {
        let model = w3b_model();
        let vm = Viewmodel::new();
        let hip = hip_pose(WeaponKind::PulseRifle, &model.asset);
        let rest_pose = VmPose { mag_visible: true, ..Default::default() };
        let (root, _) = w3b_view_matrices(&vm, model, &hip, &rest_pose);
        let recorded = Mat4::from_translation(Vec3::new(0.150, -0.185, -0.400));
        assert!(mat_diff(root, recorded) < 1e-6, "hip root changed: {:?} vs recorded {:?}", root, recorded);
        let _ = Viewmodel::new().muzzle_view_space(&model.asset, &hip, &rest_pose);
    }

    // ---- W4-W3c: mounted HX-2 holographic sight, aimed pose, clear window, reticle ----

    struct W3cPart {
        name: String,
        mesh: nocturne_core::MeshData,
        local: Mat4,
        hide_in_ads: bool,
    }

    struct W3cModel {
        asset: VmAsset,
        parts: Vec<W3cPart>,
        optic_mount_socket: Vec3,
        ocular_rifle: Vec3,
        reticle_rifle: Vec3,
        optic_body_index: usize,
        reticle_index: usize,
    }

    fn w3c_model() -> &'static W3cModel {
        static MODEL: std::sync::OnceLock<W3cModel> = std::sync::OnceLock::new();
        MODEL.get_or_init(|| {
            let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../assets");
            let rifle = crate::assets::load_vx9(&root).expect("load the vx9_next rifle with the HX-2");
            let spec = rifle.parts_pose.as_ref().expect("vx9_next parts map");
            let optic = rifle.optic.as_ref().expect("HX-2 optic loaded");
            let draw = crate::assets::vx9_draw_parts(&rifle).expect("CPU draw parts");
            let mount_socket = spec.socket("OpticMount2").expect("OpticMount2 socket");
            let mut parts = Vec::new();
            let mut vparts = Vec::new();
            for (i, d) in draw.iter().enumerate() {
                parts.push(W3cPart { name: d.name.clone(), mesh: d.mesh.clone(), local: d.local, hide_in_ads: d.hide_in_ads });
                vparts.push(VmPart {
                    name: d.name.clone(),
                    mesh: nocturne_render::MeshId(i as u32),
                    material: nocturne_render::MaterialId(0),
                    local: d.local,
                    emissive: d.emissive,
                    heats: false,
                    hide_in_ads: d.hide_in_ads,
                });
            }
            let muzzle = spec.socket("Muzzle").expect("Muzzle");
            let reticle_rifle = crate::optic::reticle_socket_rifle(mount_socket, optic);
            let asset = VmAsset {
                parts: vparts,
                muzzle,
                length: -muzzle.z + 0.44,
                scale: 1.0,
                sight_center: reticle_rifle,
                pump_travel: 0.0,
                prong_open_max: 0.0,
            };
            let optic_body_index = parts.iter().position(|p| p.name == crate::optic::OPTIC_BODY_NAME).expect("optic body part");
            let reticle_index = parts.iter().position(|p| p.name == crate::optic::OPTIC_RETICLE_NAME).expect("reticle part");
            W3cModel {
                asset,
                parts,
                optic_mount_socket: mount_socket,
                ocular_rifle: crate::optic::mount_local(mount_socket, optic.mount).transform_point3(optic.ocular),
                reticle_rifle,
                optic_body_index,
                reticle_index,
            }
        })
    }

    fn w3c_aimed_vm() -> Viewmodel {
        let mut vm = Viewmodel::new();
        vm.aim = Spring::new(1.0);
        vm
    }

    /// Local transform of one W3c draw part in the rifle frame at a pose; `None` when hidden by `hide_in_ads`.
    fn w3c_part_local(model: &W3cModel, vm: &Viewmodel, pose: &VmPose, index: usize) -> Option<Mat4> {
        let part = &model.parts[index];
        if part.hide_in_ads && vm.aim_blend() > 0.5 {
            return None;
        }
        let effective = vm.frame_rifle_pose_for(&pose.rifle, crate::optic::has_optic(&model.asset));
        if let Some(key) = part.name.strip_prefix(VX9_PART_PREFIX) {
            Viewmodel::vx9_part_local(&model.asset, &effective, key)
        } else {
            Some(part.local)
        }
    }

    /// View-space matrix of every visible W3c part (mesh-local to view) for a pose. The reticle is placed as the
    /// viewmodel draws it: unlit geometry fixed at the reticle plane on the view axis while aiming above 0.6.
    fn w3c_view_parts(model: &W3cModel, vm: &Viewmodel, hip: &HipPose, pose: &VmPose) -> (Mat4, Vec<Option<Mat4>>) {
        let root = vm.root(hip, pose);
        let mut out = Vec::with_capacity(model.parts.len());
        for (i, part) in model.parts.iter().enumerate() {
            if part.name == crate::optic::OPTIC_RETICLE_NAME {
                let socket = model.reticle_rifle;
                let opacity = crate::optic::reticle_opacity(vm.aim_blend(), root, socket, crate::optic::LENS_RADIUS_M);
                out.push((opacity > 0.0).then(|| Mat4::from_translation(Vec3::new(0.0, 0.0, -crate::optic::eye_to_reticle(crate::optic::EYE_RELIEF_M)))));
            } else {
                out.push(w3c_part_local(model, vm, pose, i).map(|l| root * l));
            }
        }
        (root, out)
    }

    fn w3c_visible_bvh(model: &W3cModel, vm: &Viewmodel, hip: &HipPose, pose: &VmPose, include_reticle: bool) -> (nocturne_trace::MeshBvh, (Vec<Vec3>, Vec<Vec3>)) {
        let (_, mats) = w3c_view_parts(model, vm, hip, pose);
        let mut positions: Vec<[f32; 3]> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();
        let mut lo = Vec3::splat(f32::MAX);
        let mut hi = Vec3::splat(f32::MIN);
        for (i, part) in model.parts.iter().enumerate() {
            if part.name == crate::optic::OPTIC_RETICLE_NAME && !include_reticle {
                continue;
            }
            let Some(m) = mats[i] else { continue };
            let base = positions.len() as u32;
            for p in &part.mesh.positions {
                let w = m.transform_point3(Vec3::from_array(*p));
                lo = lo.min(w);
                hi = hi.max(w);
                positions.push(w.to_array());
            }
            for &idx in &part.mesh.indices {
                indices.push(base + idx);
            }
        }
        (nocturne_trace::MeshBvh::build(&positions, &indices), (vec![lo], vec![hi]))
    }

    fn w3c_screen_ray(x: f32, y: f32) -> Vec3 {
        let tv = (66f32.to_radians() * 0.5).tan();
        let aspect = 16.0 / 10.0;
        Vec3::new(x * tv * aspect, y * tv, -1.0).normalize()
    }

    /// D1: the optic's Mount socket sits on the rifle's OpticMount2 socket within 0.1 mm at rest and at every
    /// 1/60 s sample of both reload clips, and moves with the rifle.
    #[test]
    fn w3c_d1_optic_mount_coincides_with_rifle_socket() {
        let model = w3c_model();
        let mut cases = vec![(Viewmodel::new(), VmPose { mag_visible: true, ..Default::default() }, "rest".to_string())];
        let vm = Viewmodel::new();
        for kind in [ReloadKind::Empty, ReloadKind::Tactical] {
            let dur = kind.duration();
            let steps = (dur * 60.0).round() as usize;
            for i in 0..=steps {
                let t = (i as f32 / 60.0).min(dur);
                cases.push((Viewmodel::new(), w3b_reload_pose(kind, t), format!("{kind:?} t={t:.4}")));
            }
        }
        let _ = vm;
        let hip = hip_pose(WeaponKind::PulseRifle, &model.asset);
        let mut worst = 0.0f32;
        let mut count = 0usize;
        for (vm, pose, label) in cases {
            count += 1;
            let root = vm.root(&hip, &pose);
            let optic_local = model.parts[model.optic_body_index].local;
            let mount_view = root.transform_point3(optic_local.transform_point3(crate::optic::MOUNT));
            let socket_view = root.transform_point3(model.optic_mount_socket);
            let d = (mount_view - socket_view).length();
            worst = worst.max(d);
            assert!(d <= 1e-4, "D1 {label}: optic Mount is {:.4} mm from OpticMount2", d * 1000.0);
            let (_, rot, _) = optic_local.to_scale_rotation_translation();
            assert!(rot.angle_between(Quat::IDENTITY).to_degrees() < 1e-3, "D1 {label}: optic axes rotated");
        }
        eprintln!("[W3c D1] worst optic Mount vs OpticMount2 distance: {:.6} mm over {} poses (rest + both reload clips at 1/60 s)", worst * 1000.0, count);
    }

    /// D2: at aim_blend = 1 the Reticle socket is on the view axis within 0.2 mm and the Ocular socket is the
    /// chosen eye relief in front of the eye within 2 mm.
    #[test]
    fn w3c_d2_aimed_reticle_on_axis_and_eye_relief() {
        let model = w3c_model();
        let vm = w3c_aimed_vm();
        let hip = hip_pose(WeaponKind::PulseRifle, &model.asset);
        let pose = VmPose { mag_visible: true, ..Default::default() };
        let (root, _) = w3c_view_parts(model, &vm, &hip, &pose);
        let reticle = root.transform_point3(model.reticle_rifle);
        assert!(reticle.x.abs() < 2e-4 && reticle.y.abs() < 2e-4, "D2: Reticle off axis x={:.3} mm y={:.3} mm", reticle.x * 1000.0, reticle.y * 1000.0);
        let ocular = root.transform_point3(model.ocular_rifle);
        let relief = -ocular.z;
        assert!((relief - crate::optic::EYE_RELIEF_M).abs() <= 2e-3, "D2: Ocular is {:.4} m in front of eye, expected {:.4}", relief, crate::optic::EYE_RELIEF_M);
        assert!(ocular.x.abs() < 2e-4 && ocular.y.abs() < 2e-4, "D2: Ocular off axis {ocular:?}");
        eprintln!(
            "[W3c D2] Reticle view x={:.4} mm y={:.4} mm z={:.4} m; Ocular relief {:.4} m (file {:.2}, used {:.2})",
            reticle.x * 1000.0,
            reticle.y * 1000.0,
            reticle.z,
            relief,
            crate::optic::FILE_EYE_RELIEF_M,
            crate::optic::EYE_RELIEF_M
        );
    }

    /// D3: 25 rays from the eye through a 5 x 5 grid covering 70 % of the window radius (at the Reticle plane)
    /// hit no geometry of the rifle or the optic.
    #[test]
    fn w3c_d3_clear_view_through_window() {
        let model = w3c_model();
        let vm = w3c_aimed_vm();
        let hip = hip_pose(WeaponKind::PulseRifle, &model.asset);
        let pose = VmPose { mag_visible: true, ..Default::default() };
        let (bvh, _) = w3c_visible_bvh(model, &vm, &hip, &pose, false);
        let root = vm.root(&hip, &pose);
        let d = crate::optic::eye_to_reticle(crate::optic::EYE_RELIEF_M);
        let r = 0.70 * crate::optic::LENS_RADIUS_M;
        let mut misses = 0;
        let mut hits = Vec::new();
        for iy in 0..5 {
            for ix in 0..5 {
                let x = -r + 2.0 * r * ix as f32 / 4.0;
                let y = -r + 2.0 * r * iy as f32 / 4.0;
                let target = Vec3::new(x, y, -d);
                let dir = target.normalize();
                if let Some(hit) = bvh.intersect(Vec3::ZERO, dir, 1e-4, 5.0) {
                    let mut who = String::from("?");
                    for (pi, part) in model.parts.iter().enumerate() {
                        if part.name == crate::optic::OPTIC_RETICLE_NAME { continue; }
                        let Some(local) = w3c_part_local(model, &vm, &pose, pi) else { continue };
                        let m = root * local;
                        let pos: Vec<[f32; 3]> = part.mesh.positions.iter().map(|p| m.transform_point3(Vec3::from_array(*p)).to_array()).collect();
                        let pb = nocturne_trace::MeshBvh::build(&pos, &part.mesh.indices);
                        if pb.intersect(Vec3::ZERO, dir, 1e-4, 5.0).is_some() { who = part.name.clone(); break; }
                    }
                    hits.push(format!("({ix},{iy}) at t={:.4} part {who}", hit.0.t));
                } else {
                    misses += 1;
                }
            }
        }
        eprintln!("[W3c D3] clear rays {misses}/25 through window grid (radius {:.4} m at reticle plane z={:.4})", r, -d);
        assert!(hits.is_empty(), "D3: {} rays hit geometry: {:?}", hits.len(), hits);
    }

    /// D4: the view is not crowded (<= 34 % of a 40 x 25 screen grid hits the rifle/optic, the 12 upper side rays
    /// hit nothing, and nothing visible has view-space z above -0.05 while aiming).
    #[test]
    fn w3c_d4_aimed_view_is_not_crowded_and_nothing_near_camera() {
        let model = w3c_model();
        let vm = w3c_aimed_vm();
        let hip = hip_pose(WeaponKind::PulseRifle, &model.asset);
        let pose = VmPose { mag_visible: true, ..Default::default() };
        let (root, mats) = w3c_view_parts(model, &vm, &hip, &pose);
        let (bvh, _) = w3c_visible_bvh(model, &vm, &hip, &pose, false);
        let mut hits = 0usize;
        let total = 40 * 25;
        for iy in 0..25 {
            for ix in 0..40 {
                let x = -1.0 + 2.0 * (ix as f32 + 0.5) / 40.0;
                let y = -1.0 + 2.0 * (iy as f32 + 0.5) / 25.0;
                if bvh.intersect(Vec3::ZERO, w3c_screen_ray(x, y), 1e-4, 10.0).is_some() {
                    hits += 1;
                }
            }
        }
        let frac = hits as f32 / total as f32;
        eprintln!("[W3c D4] screen grid hits {hits}/{total} = {:.1} % (limit 34 %)", frac * 100.0);
        assert!(frac <= 0.34, "D4: {:.1} % of the screen grid hits the weapon (limit 34 %)", frac * 100.0);
        for &x in &[-0.9f32, -0.5, 0.5, 0.9] {
            for &y in &[0.3f32, 0.6, 0.9] {
                if let Some(hit) = bvh.intersect(Vec3::ZERO, w3c_screen_ray(x, y), 1e-4, 10.0) {
                    panic!("D4: upper side ray (x={x}, y={y}) hits geometry at t={:.4}", hit.0.t);
                }
            }
        }
        // Nothing visible has view-space z above -0.05 (vertices and part bounding-box corners).
        let mut worst_z = f32::MIN;
        let mut worst_part = String::new();
        let mut hidden = Vec::new();
        for (i, part) in model.parts.iter().enumerate() {
            if part.hide_in_ads {
                hidden.push(part.name.clone());
            }
            let Some(m) = mats[i] else { continue };
            if part.name == crate::optic::OPTIC_RETICLE_NAME {
                // The rendered reticle is fixed on the view axis at the reticle plane.
                let d = crate::optic::eye_to_reticle(crate::optic::EYE_RELIEF_M);
                worst_z = worst_z.max(-d);
                continue;
            }
            let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for p in &part.mesh.positions {
                let v = m.transform_point3(Vec3::from_array(*p));
                lo = lo.min(v);
                hi = hi.max(v);
                if v.z > worst_z {
                    worst_z = v.z;
                    worst_part = part.name.clone();
                }
            }
            for c in w3b_bbox_corners(lo, hi) {
                if c.z > worst_z {
                    worst_z = c.z;
                    worst_part = part.name.clone();
                }
            }
        }
        let _ = root;
        eprintln!("[W3c D4] highest visible view-space z {:.4} m on '{}'; parts hidden while aiming: {:?}", worst_z, worst_part, hidden);
        assert!(worst_z <= -0.05, "D4: '{}' has view-space z {:.4} > -0.05 while aiming", worst_part, worst_z);
    }

    /// D5: the reticle ring subtends 65 arc-minutes (within 3 %), its line width is 1.5..3 arc-minutes and the
    /// centre dot is 2 arc-minutes within 20 %.
    #[test]
    fn w3c_d5_reticle_angular_geometry() {
        let model = w3c_model();
        let vm = w3c_aimed_vm();
        let hip = hip_pose(WeaponKind::PulseRifle, &model.asset);
        let pose = VmPose { mag_visible: true, ..Default::default() };
        let (_, mats) = w3c_view_parts(model, &vm, &hip, &pose);
        let m = mats[model.reticle_index].expect("reticle visible while aiming");
        let part = &model.parts[model.reticle_index];
        let ring_verts = crate::optic::RETICLE_SEGMENTS * 4;
        let mut ring_min = f32::MAX;
        let mut ring_max = f32::MIN;
        let mut dot_max = 0.0f32;
        for (i, p) in part.mesh.positions.iter().enumerate() {
            let v = m.transform_point3(Vec3::from_array(*p));
            let ang = (v.x * v.x + v.y * v.y).sqrt().atan2(-v.z).to_degrees() * 60.0;
            if i < ring_verts {
                ring_min = ring_min.min(ang);
                ring_max = ring_max.max(ang);
            } else {
                dot_max = dot_max.max(ang);
            }
        }
        let outer_d = ring_max * 2.0;
        let inner_d = ring_min * 2.0;
        let mean_d = (outer_d + inner_d) * 0.5;
        let width = ring_max - ring_min;
        let dot_d = dot_max * 2.0;
        eprintln!(
            "[W3c D5] reticle ring outer {:.3} arcmin, inner {:.3}, mean {:.3} (target 65 +-3 %), line width {:.3} (target 1.5..3), dot {:.3} (target 2 +-20 %)",
            outer_d, inner_d, mean_d, width, dot_d
        );
        assert!((outer_d - 65.0).abs() <= 0.03 * 65.0 && (inner_d - 65.0).abs() <= 0.03 * 65.0 && (mean_d - 65.0).abs() <= 0.03 * 65.0, "D5: ring diameter outer {outer_d:.3} inner {inner_d:.3} mean {mean_d:.3} arcmin");
        assert!((1.5..=3.0).contains(&width), "D5: ring line width {width:.3} arcmin outside 1.5..3");
        assert!((dot_d - 2.0).abs() <= 0.20 * 2.0, "D5: dot diameter {dot_d:.3} arcmin outside 2 +-20 %");
    }

    /// D6: hip root matrix unchanged, rest instance count <= 16, and reload poses keep the mounted optic clear of
    /// the camera.
    #[test]
    fn w3c_d6_hip_matrix_instances_and_reload_with_optic() {
        let model = w3c_model();
        let vm = Viewmodel::new();
        let hip = hip_pose(WeaponKind::PulseRifle, &model.asset);
        let rest_pose = VmPose { mag_visible: true, ..Default::default() };
        let root = vm.root(&hip, &rest_pose);
        let recorded = Mat4::from_translation(Vec3::new(0.150, -0.185, -0.400));
        assert!(mat_diff(root, recorded) < 1e-6, "D6: hip root changed: {:?} vs recorded {:?}", root, recorded);
        assert!(model.asset.parts.len() <= 16, "D6: rifle asset has {} parts, limit 16", model.asset.parts.len());
        let mut inst_count = 0usize;
        for (i, part) in model.parts.iter().enumerate() {
            if part.name == crate::optic::OPTIC_RETICLE_NAME {
                continue; // reticle is hidden at rest (aim blend 0)
            }
            if w3c_part_local(model, &vm, &rest_pose, i).is_some() {
                inst_count += 1;
            }
        }
        assert!(inst_count <= 16, "D6: {inst_count} drawn instances at rest, limit 16");
        eprintln!("[W3c D6] asset parts {} (limit 16), instances drawn at rest {}", model.asset.parts.len(), inst_count);
        // Reload clips: every visible part including the mounted optic stays in front of the near plane.
        for kind in [ReloadKind::Empty, ReloadKind::Tactical] {
            let dur = kind.duration();
            let steps = (dur * 60.0).round() as usize;
            for i in 0..=steps {
                let t = (i as f32 / 60.0).min(dur);
                let pose = w3b_reload_pose(kind, t);
                let (_, mats) = w3c_view_parts(model, &vm, &hip, &pose);
                for (j, part) in model.parts.iter().enumerate() {
                    if part.name == crate::optic::OPTIC_RETICLE_NAME {
                        continue; // not drawn at aim_blend 0
                    }
                    let Some(m) = mats[j] else { continue };
                    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                    for p in &part.mesh.positions {
                        let v = m.transform_point3(Vec3::from_array(*p));
                        lo = lo.min(v);
                        hi = hi.max(v);
                    }
                    for c in w3b_bbox_corners(lo, hi) {
                        assert!(c.z <= -0.06, "D6 {kind:?} t={t:.3}: {} corner z {:.4} pokes through the camera", part.name, c.z);
                    }
                }
            }
        }
    }

    /// D7: with the optic files absent the rifle loads without an optic, keeps the old iron-sight aimed pose, and
    /// the rear sight still flips up in aim-down-sights.
    #[test]
    fn w3c_d7_fallback_without_optic_files() {
        let base = std::env::temp_dir().join(format!("kestrel-w3c-fallback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("weapons")).unwrap();
        let ws = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../assets/weapons");
        std::os::unix::fs::symlink(ws.join("vx9_next"), base.join("weapons/vx9_next")).unwrap();
        std::os::unix::fs::symlink(ws.join("vx9"), base.join("weapons/vx9")).unwrap();
        let rifle = crate::assets::load_vx9(&base).expect("rifle without optic files must load");
        assert!(rifle.parts_pose.is_some());
        assert!(rifle.optic.is_none(), "no optic files -> no optic");
        let draw = crate::assets::vx9_draw_parts(&rifle).expect("draw parts without optic");
        assert_eq!(draw.len(), 14, "fallback rifle draws the old 14 pieces");
        assert!(draw.iter().all(|p| p.name != crate::optic::OPTIC_BODY_NAME && p.name != crate::optic::OPTIC_RETICLE_NAME), "no optic or reticle parts in fallback");
        let spec = rifle.parts_pose.as_ref().unwrap();
        let rear_z = rifle.model.parts.iter().find(|p| p.name == "rear_flip_sight").unwrap().local.pos.z;
        let front_top = rifle.model.parts.iter().find(|p| p.name == "front_sight_post").unwrap().local.pos.y;
        let _ = (spec, rear_z, front_top);
        let mut vparts = Vec::new();
        let mut all_mesh_ids = Vec::new();
        for (i, d) in draw.iter().enumerate() {
            vparts.push(VmPart {
                name: d.name.clone(),
                mesh: nocturne_render::MeshId(i as u32),
                material: nocturne_render::MaterialId(0),
                local: d.local,
                emissive: d.emissive,
                heats: false,
                hide_in_ads: d.hide_in_ads,
            });
            all_mesh_ids.push(i);
        }
        let _ = all_mesh_ids;
        let front_top_actual = {
            let p = rifle.model.parts.iter().find(|p| p.name == "front_sight_post").unwrap();
            let mut hi = f32::MIN;
            for q in &p.mesh.positions {
                hi = hi.max(p.local.transform_point(Vec3::from_array(*q)).y);
            }
            hi
        };
        let old_sight = Vec3::new(0.0, front_top_actual - 0.0012, rear_z);
        let asset = VmAsset { parts: vparts, muzzle: spec.socket("Muzzle").unwrap(), length: 0.962, scale: 1.0, sight_center: old_sight, ..Default::default() };
        assert!(!crate::optic::has_optic(&asset));
        let hip = hip_pose(WeaponKind::PulseRifle, &asset);
        // The old aimed pose used 0.27 m depth from the old sight centre, not the optic's eye relief.
        let want_ads = Vec3::new(-old_sight.x, -old_sight.y, -0.27 - old_sight.z);
        assert!((hip.ads - want_ads).length() < 1e-6, "D7: fallback aimed pose changed: {:?} vs {:?}", hip.ads, want_ads);
        let mut vm = Viewmodel::new();
        vm.aim = Spring::new(1.0);
        let rest = VmPose { mag_visible: true, ..Default::default() };
        let raised = vm.frame_rifle_pose_for(&rest.rifle, false);
        assert!(raised.get("rear_flip_sight").rotate.angle_between(Quat::IDENTITY) > 1e-4, "D7: rear sight should still flip up without an optic");
        std::fs::remove_dir_all(&base).ok();

        // A single missing optic file also falls back cleanly.
        let base2 = std::env::temp_dir().join(format!("kestrel-w3c-fallback-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base2);
        std::fs::create_dir_all(base2.join("weapons/vx9_attachments/tex")).unwrap();
        std::os::unix::fs::symlink(ws.join("vx9_next"), base2.join("weapons/vx9_next")).unwrap();
        std::os::unix::fs::symlink(ws.join("vx9"), base2.join("weapons/vx9")).unwrap();
        for f in ["attach_parts.json", "hx2_low.glb"] {
            std::os::unix::fs::symlink(ws.join("vx9_attachments").join(f), base2.join("weapons/vx9_attachments").join(f)).unwrap();
        }
        for f in ["vx9_albedo.png", "vx9_normal.png"] {
            std::os::unix::fs::symlink(ws.join("vx9_attachments/tex").join(f), base2.join("weapons/vx9_attachments/tex").join(f)).unwrap();
        }
        // vx9_orm.png is deliberately absent; hx2_optic.tres is absent too.
        let rifle2 = crate::assets::load_vx9(&base2).expect("rifle with an incomplete optic must still load");
        assert!(rifle2.parts_pose.is_some() && rifle2.optic.is_none());
        std::fs::remove_dir_all(&base2).ok();
    }

    /// W4-W3c: reticle visibility rules, unlit brightness and sway independence.
    #[test]
    fn w3c_reticle_visibility_unlit_and_sway_free() {
        let model = w3c_model();
        let hip = hip_pose(WeaponKind::PulseRifle, &model.asset);
        let s = VmSettings::default();
        let out = |vm: &mut Viewmodel, hp: &HipPose, pose: &VmPose| -> Vec<MeshInstance> {
            let mut out = Vec::new();
            vm.instances(&model.asset, hp, pose, Mat4::IDENTITY, (1600, 1000), Mat4::IDENTITY, Mat4::IDENTITY, InstanceFlags::VIEWMODEL, &mut out);
            out
        };
        let rest = VmPose { mag_visible: true, ..Default::default() };
        let mut vm = Viewmodel::new();
        assert!(out(&mut vm, &hip, &rest).iter().all(|i| i.mesh != nocturne_render::MeshId(model.reticle_index as u32)), "reticle must be hidden at hip");
        // 0.6 is the gate: with the optic already on the axis, at or below it the reticle is not drawn.
        let mut centered = hip;
        centered.hip = centered.ads;
        vm.aim = Spring::new(0.6);
        assert!(out(&mut vm, &centered, &rest).iter().all(|i| i.mesh != nocturne_render::MeshId(model.reticle_index as u32)), "reticle hidden at aim_blend 0.6");
        vm.aim = Spring::new(0.61);
        vm.render_frame = 0;
        let drawn = out(&mut vm, &centered, &rest);
        let ret = drawn.iter().find(|i| i.mesh == nocturne_render::MeshId(model.reticle_index as u32)).expect("reticle visible above 0.6");
        assert!(ret.flags.contains(InstanceFlags::UNLIT), "reticle must be unlit");
        assert!(ret.emissive > 0.0, "reticle must be emissive");
        // Fixed on the view axis (within the sub-pixel TAA-jitter snap of one pixel).
        let d = crate::optic::eye_to_reticle(crate::optic::EYE_RELIEF_M);
        let jit = crate::optic::taa_jitter_pixels(1);
        let px_world = 2.0 * d * (66f32.to_radians() * 0.5).tan() / 1000.0;
        let snapped = Mat4::from_translation(Vec3::new((0.5 - jit.x) * px_world, -(0.5 - jit.y) * px_world, -d));
        assert!(mat_diff(ret.transform, snapped) < 1e-5, "reticle must stay fixed on the view axis");
        let centre = ret.transform.w_axis.truncate();
        let net_x = centre.x / px_world + jit.x;
        let net_y = -centre.y / px_world + jit.y;
        assert!((net_x - 0.5).abs() < 1e-4 && (net_y - 0.5).abs() < 1e-4, "reticle lands on the centre pixel sample: ({net_x:.4}, {net_y:.4})");
        assert!(mat_diff(ret.prev_transform, ret.transform) < 1e-6, "reticle must not carry sway motion blur");
        // Weapon sway offsets the rifle root, but the reticle transform does not move; it fades out past the eye box.
        vm.aim = Spring::new(1.0);
        let mut small_sway = rest;
        small_sway.pos = Vec3::new(0.004, 0.0, 0.0);
        vm.render_frame = 0;
        let ret_small = out(&mut vm, &hip, &small_sway).into_iter().find(|i| i.mesh == nocturne_render::MeshId(model.reticle_index as u32)).expect("reticle visible within eye box");
        assert!(mat_diff(ret_small.transform, snapped) < 1e-5, "reticle unchanged by weapon sway");
        assert!((ret_small.emissive - crate::optic::RETICLE_BRIGHTNESS).abs() < 1e-3, "full brightness inside eye box");
        let mut big_sway = rest;
        big_sway.pos = Vec3::new(0.020, 0.0, 0.0);
        assert!(out(&mut vm, &hip, &big_sway).iter().all(|i| i.mesh != nocturne_render::MeshId(model.reticle_index as u32)), "reticle must fade out beyond the window radius");
        // Brightness does not depend on scene lighting: emissive equals the part's fixed unlit value times opacity.
        let mut mid_sway = rest;
        mid_sway.pos = Vec3::new(0.0135, 0.0, 0.0);
        let ret_mid = out(&mut vm, &hip, &mid_sway).into_iter().find(|i| i.mesh == nocturne_render::MeshId(model.reticle_index as u32)).expect("reticle fading near the window edge");
        assert!(ret_mid.emissive > 0.0 && ret_mid.emissive < ret_small.emissive, "reticle should fade toward the window edge: {}", ret_mid.emissive);
        let _ = (&s, &hip);
    }
}
