//! Moving parts of the 32-part VX-9 rifle (`assets/weapons/vx9_next/`).
//!
//! One pure function, `rifle_part_poses`, turns the weapon state at one moment (fire cycle, trigger, reload clock) into
//! a pose for each named part. It has no state and no randomness, so the same input always gives the same pose and
//! the viewmodel can evaluate it on every 60 Hz tick and interpolate between ticks.
//!
//! The static `PARTS` table below repeats the part hierarchy, pivots and `extreme_pose_gun_local` values of
//! `vx9_parts.json` (and the clip moments of `events.json`); the tests compare every entry with those files, so the
//! pure function cannot silently drift from the model.
//!
//! Poses are relative to the part's rest pose, about the part's pivot, in gun-local space (+X right, +Y up, -Z muzzle).
//! A child's pose rides on its parent's pose: the carrier's 95 mm travel moves the bolt, extractor and ejector with it,
//! and the magazine's travel moves its follower and top round. Only the parts named in the specification move; the
//! rest stay at identity.
//!
//! Motion curves: hand- or spring-driven easing (smoothstep) for draws and pushes, and a spring release (`u^2`:
//! starts from rest, arrives at full speed and stops hard) for the bolt going forward and the magazine catch springing
//! back. No move is linear.

use glam::{EulerRot, Quat, Vec3};

/// `since_shot` at or above this means no shot has been fired yet: the ejection port cover is still closed.
/// Once a shot has fired the cover stays open for as long as the time since that shot is below this.
pub const NO_SHOT: f32 = 1.0e5;

/// Simulation duration of the pulse rifle's empty reload (`kestrel_sim` `start_reload`: dry magazine, bolt locked back).
pub const RELOAD_EMPTY_DURATION: f32 = 2.4;
/// Simulation duration of the pulse rifle's tactical reload (`kestrel_sim` `start_reload`: rounds left, bolt forward).
pub const RELOAD_TACTICAL_DURATION: f32 = 2.0;

/// Clip moments from `events.json`, seconds from the clip start.
pub mod moments {
    pub mod fire {
        pub const EJECT: f32 = 0.021;
        pub const ROUND_CHAMBERED: f32 = 0.066;
    }
    pub mod reload_empty {
        pub const MAG_RELEASE: f32 = 0.27;
        pub const MAG_OUT: f32 = 0.42;
        pub const MAG_INSERT: f32 = 1.40;
        pub const MAG_SEAT: f32 = 1.60;
        pub const BOLT_RELEASE: f32 = 2.13;
        pub const BOLT_FORWARD: f32 = 2.25;
    }
    pub mod reload_tactical {
        pub const MAG_RELEASE: f32 = 0.27;
        pub const MAG_OUT: f32 = 0.50;
        pub const MAG_INSERT: f32 = 1.48;
        pub const MAG_SEAT: f32 = 1.76;
    }
    /// `cover_open` clip: the ejection port cover has finished swinging open.
    pub const COVER_OPEN: f32 = 0.04;
}

/// Clip moments the animation depends on, as `(clip, moment, seconds)`: the loader refuses a model whose events.json
/// disagrees with these compiled-in times, and the test below compares them with the file.
pub const REQUIRED_EVENTS: [(&str, &str, f32); 13] = [
    ("fire", "eject", moments::fire::EJECT),
    ("fire", "round_chambered", moments::fire::ROUND_CHAMBERED),
    ("reload_empty", "mag_release", moments::reload_empty::MAG_RELEASE),
    ("reload_empty", "mag_out", moments::reload_empty::MAG_OUT),
    ("reload_empty", "mag_insert", moments::reload_empty::MAG_INSERT),
    ("reload_empty", "mag_seat", moments::reload_empty::MAG_SEAT),
    ("reload_empty", "bolt_release", moments::reload_empty::BOLT_RELEASE),
    ("reload_empty", "bolt_forward", moments::reload_empty::BOLT_FORWARD),
    ("reload_tactical", "mag_release", moments::reload_tactical::MAG_RELEASE),
    ("reload_tactical", "mag_out", moments::reload_tactical::MAG_OUT),
    ("reload_tactical", "mag_insert", moments::reload_tactical::MAG_INSERT),
    ("reload_tactical", "mag_seat", moments::reload_tactical::MAG_SEAT),
    ("cover_open", "cover_open", moments::COVER_OPEN),
];

/// Which reload is running. Empty: the magazine ran dry and the bolt is locked back. Tactical: a round was still
/// chambered, so the bolt stays forward and never moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReloadKind {
    Empty,
    Tactical,
}

impl ReloadKind {
    /// Simulation duration of this reload in seconds (progress `p` becomes `seconds = p * duration`).
    pub fn duration(self) -> f32 {
        match self {
            ReloadKind::Empty => RELOAD_EMPTY_DURATION,
            ReloadKind::Tactical => RELOAD_TACTICAL_DURATION,
        }
    }
    /// Moments of this reload: (mag_release, mag_out, mag_insert, mag_seat). `bolt_release` / `bolt_forward` are
    /// `None` for a tactical reload because the bolt does not move.
    pub fn timeline(self) -> ReloadTimeline {
        match self {
            ReloadKind::Empty => ReloadTimeline {
                mag_release: moments::reload_empty::MAG_RELEASE,
                mag_out: moments::reload_empty::MAG_OUT,
                mag_insert: moments::reload_empty::MAG_INSERT,
                mag_seat: moments::reload_empty::MAG_SEAT,
                bolt_release: Some(moments::reload_empty::BOLT_RELEASE),
                bolt_forward: Some(moments::reload_empty::BOLT_FORWARD),
            },
            ReloadKind::Tactical => ReloadTimeline {
                mag_release: moments::reload_tactical::MAG_RELEASE,
                mag_out: moments::reload_tactical::MAG_OUT,
                mag_insert: moments::reload_tactical::MAG_INSERT,
                mag_seat: moments::reload_tactical::MAG_SEAT,
                bolt_release: None,
                bolt_forward: None,
            },
        }
    }
}

/// Clip moments of one reload kind, in seconds from the reload's start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReloadTimeline {
    pub mag_release: f32,
    pub mag_out: f32,
    pub mag_insert: f32,
    pub mag_seat: f32,
    pub bolt_release: Option<f32>,
    pub bolt_forward: Option<f32>,
}

/// Everything the parts depend on at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RifleAnimInput {
    /// Which reload is running and seconds since it started; `None` when not reloading.
    pub reload: Option<(ReloadKind, f32)>,
    /// Seconds since the last shot. Use `NO_SHOT` (or anything larger) when no shot has been fired yet.
    pub since_shot: f32,
    /// Rounds left in the magazine right now (0 after the last round, which leaves the carrier locked back).
    pub ammo_in_mag: u32,
    /// Whether the trigger is held down.
    pub trigger_held: bool,
}

/// Pose of one part relative to its rest pose: a translation and a rotation about the part's pivot, in gun-local
/// space. `visible == false` hides the part (a removed magazine and its contents).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartPose {
    pub translate: Vec3,
    pub rotate: Quat,
    pub visible: bool,
}

impl PartPose {
    pub const IDENTITY: PartPose = PartPose { translate: Vec3::ZERO, rotate: Quat::IDENTITY, visible: true };

    /// True when the pose is within the given translation and rotation tolerances of the rest pose.
    #[cfg(test)]
    pub fn is_identity(self, eps_m: f32, eps_deg: f32) -> bool {
        self.translate.length() <= eps_m && self.rotate.angle_between(Quat::IDENTITY) <= eps_deg.to_radians()
    }
}

/// One entry of the static part table (the parts of `vx9_low.glb` as described by `vx9_parts.json`).
#[derive(Clone, Copy, Debug)]
pub struct PartInfo {
    pub name: &'static str,
    pub parent: Option<&'static str>,
    pub pivot: Vec3,
    /// Translation of `extreme_pose_gun_local` (full travel), metres.
    pub extreme_translate: Vec3,
    /// Euler XYZ rotation of `extreme_pose_gun_local`, degrees.
    pub extreme_rotate_deg: Vec3,
}

const fn part(name: &'static str, parent: Option<&'static str>, pivot: [f32; 3], translate: [f32; 3], rotate_deg: [f32; 3]) -> PartInfo {
    PartInfo {
        name,
        parent,
        pivot: Vec3::new(pivot[0], pivot[1], pivot[2]),
        extreme_translate: Vec3::new(translate[0], translate[1], translate[2]),
        extreme_rotate_deg: Vec3::new(rotate_deg[0], rotate_deg[1], rotate_deg[2]),
    }
}

/// Every named part of the rifle, in the order of `vx9_parts.json`.
pub static PARTS: [PartInfo; 32] = [
    part("lower_receiver", None, [0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
    part("pistol_grip", Some("lower_receiver"), [0.0, -0.049, 0.0175], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
    part("pivot_pin", Some("lower_receiver"), [0.0, -0.021, -0.1095], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
    part("takedown_pin", Some("lower_receiver"), [0.0, -0.022, 0.0458], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
    part("upper_receiver", Some("lower_receiver"), [0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
    part("barrel_assembly", Some("upper_receiver"), [0.0, 0.0, -0.1165], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
    part("flash_hider", Some("barrel_assembly"), [0.0, 0.0, -0.477], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
    part("front_sight_post", Some("barrel_assembly"), [0.0, 0.019, -0.3465], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
    part("handguard", Some("upper_receiver"), [0.0, 0.0, -0.1165], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
    part("optic_rail", Some("upper_receiver"), [0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
    part("rear_sight_base", Some("upper_receiver"), [0.0, 0.036, 0.011], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
    part("rear_flip_sight", Some("upper_receiver"), [0.0, 0.0345, 0.021], [0.0, 0.0, 0.0], [-90.0, 0.0, 0.0]),
    part("bolt_carrier_group", Some("upper_receiver"), [0.0, 0.0, -0.074], [0.0, 0.0, 0.095], [0.0, 0.0, 0.0]),
    part("bolt", Some("bolt_carrier_group"), [0.0, 0.0, -0.098], [0.0, 0.0, 0.0], [0.0, 0.0, -22.5]),
    part("extractor", Some("bolt"), [0.0086, 0.0, -0.084], [0.0, 0.0, 0.0], [0.0, -8.2, 0.0]),
    part("ejector_plunger", Some("bolt"), [-0.0046, -0.0042, -0.098], [0.0, 0.0, -0.006], [0.0, 0.0, 0.0]),
    part("charging_handle", Some("upper_receiver"), [0.0, 0.02, 0.06], [0.0, 0.0, 0.1], [0.0, 0.0, 0.0]),
    part("charging_handle_latch", Some("charging_handle"), [0.0, 0.021, 0.066], [0.0, 0.0, 0.0], [-20.0, 0.0, 0.0]),
    part("ejection_port_cover", Some("upper_receiver"), [0.019, -0.0062, -0.063], [0.0, 0.0, 0.0], [0.0, 0.0, -100.0]),
    part("forward_assist", Some("upper_receiver"), [0.021, 0.008, 0.002], [0.0, 0.0, -0.012], [0.0, 0.0, 0.0]),
    part("bolt_catch", Some("lower_receiver"), [0.0, -0.026, -0.036], [0.0, 0.0, 0.0], [-20.0, 0.0, 0.0]),
    part("magazine_catch_button", Some("lower_receiver"), [0.018, -0.035, -0.035], [-0.006, 0.0, 0.0], [0.0, 0.0, 0.0]),
    part("magazine", Some("lower_receiver"), [0.0, -0.014, -0.062], [0.0, -0.109059, -0.014358], [0.0, 0.0, 0.0]),
    part("magazine_follower", Some("magazine"), [0.0, -0.152802, -0.080274], [0.0, 0.133845, 0.017621], [0.0, 0.0, 0.0]),
    part("round_in_mag", Some("magazine"), [0.0, -0.014, -0.062], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
    part("selector_lever", Some("lower_receiver"), [0.0, -0.0325, 0.025], [0.0, 0.0, 0.0], [90.0, 0.0, 0.0]),
    part("trigger", Some("lower_receiver"), [0.0, -0.04, -0.002], [0.0, 0.0, 0.0], [-12.0, 0.0, 0.0]),
    part("hammer", Some("lower_receiver"), [0.0, -0.034, 0.013], [0.0, 0.0, 0.0], [55.0, 0.0, 0.0]),
    part("stock_tube", Some("lower_receiver"), [0.0, -0.001, 0.072], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
    part("stock_slider", Some("stock_tube"), [0.0, -0.001, 0.161], [0.0, 0.0, -0.081], [0.0, 0.0, 0.0]),
    part("stock_release_lever", Some("stock_slider"), [0.0, -0.037, 0.192], [0.0, 0.0, 0.0], [15.0, 0.0, 0.0]),
    part("magazine_spare", None, [-0.26, -0.054, -0.062], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
];

/// Number of named parts.
pub const PART_COUNT: usize = PARTS.len();

/// `Ejection` socket of `vx9_parts.json`, gun-local metres (where spent cases leave the receiver).
pub const EJECTION_SOCKET: Vec3 = Vec3::new(0.023, 0.005, -0.062);
/// `ejection_direction_gun_local` of `vx9_parts.json` (right, up and slightly forward of the port).
pub const EJECTION_DIRECTION: Vec3 = Vec3::new(0.75, 0.45, -0.48);

/// Quaternion for a fraction `k` (0..1) of a named part's extreme rotation.
pub fn extreme_rotation(name: &str, k: f32) -> Quat {
    let ext = part_info(name).map(|p| p.extreme_rotate_deg).unwrap_or(Vec3::ZERO);
    quat_from_deg_xyz(ext * k.clamp(0.0, 1.0))
}

/// Index of a named part in `PARTS` / `RifleAnimPose::parts`.
pub fn part_index(name: &str) -> Option<usize> {
    PARTS.iter().position(|p| p.name == name)
}

/// The part table entry for a name.
pub fn part_info(name: &str) -> Option<&'static PartInfo> {
    part_index(name).map(|i| &PARTS[i])
}

/// Parent name of a moving part, if it has one ("lower_receiver" for a root part is still a parent).
pub fn part_parent(name: &str) -> Option<&'static str> {
    part_info(name).and_then(|p| p.parent)
}

/// Euler XYZ rotation (degrees) as a quaternion. Every extreme pose in the file turns about a single axis, so the
/// Euler order does not matter, but it is fixed here so the function is well defined for any input.
fn quat_from_deg_xyz(deg: Vec3) -> Quat {
    Quat::from_euler(EulerRot::XYZ, deg.x.to_radians(), deg.y.to_radians(), deg.z.to_radians())
}

/// A pose that is a scalar fraction `k` (0..1) of the part's extreme translation.
fn slide(name: &str, k: f32) -> PartPose {
    let ext = part_info(name).map(|p| p.extreme_translate).unwrap_or(Vec3::ZERO);
    PartPose { translate: ext * k.clamp(0.0, 1.0), rotate: Quat::IDENTITY, visible: true }
}

/// A pose that is a scalar fraction `k` (0..1) of the part's extreme rotation.
fn spin(name: &str, k: f32) -> PartPose {
    let ext = part_info(name).map(|p| p.extreme_rotate_deg).unwrap_or(Vec3::ZERO);
    PartPose { translate: Vec3::ZERO, rotate: quat_from_deg_xyz(ext * k.clamp(0.0, 1.0)), visible: true }
}

/// Pose of every named part at one moment. Indexed like `PARTS`; `get` looks up by part name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RifleAnimPose {
    parts: [PartPose; PART_COUNT],
}

impl Default for RifleAnimPose {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl RifleAnimPose {
    pub const IDENTITY: RifleAnimPose = RifleAnimPose { parts: [PartPose::IDENTITY; PART_COUNT] };

    /// Pose of a named part (identity and visible for a name that is not in the table).
    pub fn get(&self, name: &str) -> PartPose {
        part_index(name).map(|i| self.parts[i]).unwrap_or(PartPose::IDENTITY)
    }

    fn set(&mut self, name: &str, pose: PartPose) {
        if let Some(i) = part_index(name) {
            self.parts[i] = pose;
        }
    }

    /// Copy with one named part's rotation replaced (used by the viewmodel for the rear sight flipping up in ADS).
    pub fn with_rotation(mut self, name: &str, rotate: Quat) -> Self {
        if let Some(i) = part_index(name) {
            self.parts[i].rotate = rotate;
        }
        self
    }

    /// Interpolate between two poses (translations lerped, rotations the short way round). Visibility comes from the
    /// newer pose (`b`), like the old magazine's `mag_visible` did, so a hidden part never blends into view.
    pub fn lerp(&self, b: &RifleAnimPose, alpha: f32) -> RifleAnimPose {
        let mut out = *self;
        for i in 0..PART_COUNT {
            let (p, q) = (&self.parts[i], &b.parts[i]);
            out.parts[i] = PartPose {
                translate: p.translate.lerp(q.translate, alpha),
                rotate: crate::interp::rot_lerp(p.rotate, q.rotate, alpha),
                visible: q.visible,
            };
        }
        out
    }
}

/// Smoothstep ease in and out (hand-driven or damped motion).
fn smooth(t: f32) -> f32 {
    let u = t.clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

/// Spring release: leaves rest with zero speed, arrives with full speed and stops hard. `f(0) = 0`, `f(1) = 1`.
fn spring_release(t: f32) -> f32 {
    let u = t.clamp(0.0, 1.0);
    u * u
}

/// The bolt turns in and out of battery during the first 45 % of the carrier's travel. A real bolt clears its lugs in
/// about 10 mm, but the empty-reload carrier release covers 95 mm in 0.12 s, and turning the bolt over half of that
/// keeps its rotation below 8 degrees per 240 Hz sample (about 4 degrees) while still reading as an unlock before the
/// carrier travels.
const BOLT_UNLOCK_TRAVEL: f32 = 0.45;
/// The bolt catch springs clear of the carrier over this many seconds after `bolt_release`.
const BOLT_CATCH_RELEASE_S: f32 = 0.06;
/// Magazine seating: the magazine reaches the well this long before `mag_seat`, rebounds by `MAG_BOUNCE_TRAVEL` of its
/// travel and settles exactly at `mag_seat`.
const MAG_BOUNCE_SETTLE_S: f32 = 0.05;
const MAG_BOUNCE_TRAVEL: f32 = 0.04;
/// Magazine catch button: pushed in during the 40 ms before `mag_release`, held 30 ms, springs back over 60 ms.
const MAG_CATCH_PRESS_S: f32 = 0.04;
const MAG_CATCH_HOLD_S: f32 = 0.03;
const MAG_CATCH_SPRING_S: f32 = 0.06;

/// Magazine position along its magwell axis: 0 seated, 1 at full travel (110 mm down). Returns `(s, visible)`.
fn magazine_slide(t: f32, release: f32, out: f32, insert: f32, seat: f32) -> (f32, bool) {
    if t <= release {
        return (0.0, true);
    }
    if t < out {
        // Leaves the well between mag_release and mag_out.
        return (smooth((t - release) / (out - release)), true);
    }
    if t < insert {
        // Gone: fallen away or stowed. A fresh magazine comes from the pouch at mag_insert, already at the well mouth.
        return (1.0, false);
    }
    let contact = seat - MAG_BOUNCE_SETTLE_S;
    if t < contact {
        // Pushed up the well: arrives at the seat at speed.
        return (1.0 - spring_release((t - insert) / (contact - insert)), true);
    }
    if t < seat {
        // Small bounce out of the well, then settle exactly at the seat.
        let s = ((t - contact) / MAG_BOUNCE_SETTLE_S * std::f32::consts::PI).sin();
        return (MAG_BOUNCE_TRAVEL * s * s, true);
    }
    (0.0, true)
}

/// Magazine catch button 0..1: pressed at `mag_release`, springs back after a short hold.
fn magazine_catch(t: f32, release: f32) -> f32 {
    let start = release - MAG_CATCH_PRESS_S;
    if t <= start {
        0.0
    } else if t < release {
        smooth((t - start) / MAG_CATCH_PRESS_S)
    } else if t < release + MAG_CATCH_HOLD_S {
        1.0
    } else if t < release + MAG_CATCH_HOLD_S + MAG_CATCH_SPRING_S {
        1.0 - spring_release((t - release - MAG_CATCH_HOLD_S) / MAG_CATCH_SPRING_S)
    } else {
        0.0
    }
}

/// Pose of every moving part of the rifle at one moment. Pure: no state, no randomness, no I/O.
pub fn rifle_part_poses(input: &RifleAnimInput) -> RifleAnimPose {
    let mut pose = RifleAnimPose::IDENTITY;
    let eject = moments::fire::EJECT;
    let chambered = moments::fire::ROUND_CHAMBERED;

    // Ejection port cover: closed until the first shot, swings open in 40 ms and stays open.
    let cover_k = if input.since_shot >= 0.0 && input.since_shot < NO_SHOT { smooth(input.since_shot / moments::COVER_OPEN) } else { 0.0 };

    // Carrier position 0 (forward) .. 1 (full rear, 95 mm), bolt catch 0..1 and magazine 0..1.
    let mut carrier = 0.0f32;
    let mut bolt_catch_k = 0.0f32;
    let mut mag_s = 0.0f32;
    let mut mag_visible = true;
    let mut mag_catch_k = 0.0f32;

    match input.reload {
        None => {
            if input.ammo_in_mag == 0 {
                // Last round (or dry): the carrier cycles back on the shot and stays locked back on the bolt catch.
                if input.since_shot >= 0.0 && input.since_shot < eject {
                    carrier = smooth(input.since_shot / eject);
                } else {
                    carrier = 1.0;
                    bolt_catch_k = smooth((input.since_shot - eject) / BOLT_CATCH_RELEASE_S);
                }
            } else if input.since_shot >= 0.0 {
                if input.since_shot < eject {
                    // Driven back: full rear at the eject moment.
                    carrier = smooth(input.since_shot / eject);
                } else if input.since_shot < chambered {
                    // Spring return: accelerates forward and stops hard in battery at round_chambered (0.066 s).
                    carrier = 1.0 - spring_release((input.since_shot - eject) / (chambered - eject));
                }
            }
        }
        Some((kind, t)) => {
            let tl = kind.timeline();
            let (s, vis) = magazine_slide(t, tl.mag_release, tl.mag_out, tl.mag_insert, tl.mag_seat);
            mag_s = s;
            mag_visible = vis;
            mag_catch_k = magazine_catch(t, tl.mag_release);
            match (tl.bolt_release, tl.bolt_forward) {
                (Some(release), Some(forward)) => {
                    // Empty reload: the bolt is locked back from the start.
                    if t < release {
                        carrier = 1.0;
                        bolt_catch_k = 1.0;
                    } else if t < forward {
                        carrier = 1.0 - spring_release((t - release) / (forward - release));
                        bolt_catch_k = if t - release < BOLT_CATCH_RELEASE_S { 1.0 - spring_release((t - release) / BOLT_CATCH_RELEASE_S) } else { 0.0 };
                    } else {
                        // Rest including the end of the clip: carrier forward, catch at rest.
                        carrier = 0.0;
                        bolt_catch_k = 0.0;
                    }
                }
                // Tactical reload: the bolt never moves.
                _ => {}
            }
        }
    }

    // The bolt unlocks as the carrier leaves battery and locks again as it returns; reads 0..1 of its 22.5 degrees.
    let bolt_k = smooth(carrier / BOLT_UNLOCK_TRAVEL);
    // The hammer follows the carrier back (cocked) and forward.
    let hammer_k = carrier;
    let trigger_k = if input.trigger_held { 1.0 } else { 0.0 };

    // Own poses. Children inherit their parents' motion through the hierarchy (see `PARTS` and the viewmodel).
    pose.set("bolt_carrier_group", slide("bolt_carrier_group", carrier));
    pose.set("bolt", spin("bolt", bolt_k));
    // The charging handle does not reciprocate when firing (it stays latched); it is listed so tests can see it at rest.
    pose.set("charging_handle", PartPose::IDENTITY);
    pose.set("ejection_port_cover", spin("ejection_port_cover", cover_k));
    pose.set("trigger", spin("trigger", trigger_k));
    pose.set("hammer", spin("hammer", hammer_k));
    pose.set("bolt_catch", spin("bolt_catch", bolt_catch_k));
    pose.set("magazine_catch_button", slide("magazine_catch_button", mag_catch_k));
    pose.set("magazine", PartPose { translate: slide("magazine", mag_s).translate, rotate: Quat::IDENTITY, visible: mag_visible });
    // The follower and the top round ride inside the magazine: hidden exactly while it is out.
    pose.set("magazine_follower", PartPose { visible: mag_visible, ..PartPose::IDENTITY });
    pose.set("round_in_mag", PartPose { visible: mag_visible, ..PartPose::IDENTITY });
    pose
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_DT: f32 = 1.0 / 240.0;

    /// The test this crate ships against the real files: every PARTS entry agrees with vx9_parts.json.
    #[test]
    fn parts_table_matches_vx9_parts_json() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../assets/weapons/vx9_next/vx9_parts.json");
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        let map = nocturne_asset::parse_parts_pose_json(&text).expect("parse vx9_parts.json");
        assert_eq!(map.parts.len(), PART_COUNT, "the table must cover every named part");
        // Ejection socket and direction agree with the file too.
        assert!((map.socket("Ejection").unwrap() - EJECTION_SOCKET).length() < 1e-6, "EJECTION_SOCKET {:?} vs json {:?}", EJECTION_SOCKET, map.socket("Ejection"));
        assert!((map.ejection_direction - EJECTION_DIRECTION).length() < 1e-6, "EJECTION_DIRECTION {:?} vs json {:?}", EJECTION_DIRECTION, map.ejection_direction);
        for spec in &map.parts {
            let info = part_info(&spec.name).unwrap_or_else(|| panic!("part {} missing from PARTS", spec.name));
            assert_eq!(info.parent, spec.parent.as_deref(), "parent of {}", spec.name);
            assert!((info.pivot - spec.pivot).length() < 1e-5, "pivot of {}: table {:?} json {:?}", spec.name, info.pivot, spec.pivot);
            assert!((info.extreme_translate - spec.extreme_translate).length() < 1e-6, "extreme translate of {}: table {:?} json {:?}", spec.name, info.extreme_translate, spec.extreme_translate);
            assert!((info.extreme_rotate_deg - spec.extreme_rotate_deg).length() < 1e-4, "extreme rotate of {}: table {:?} json {:?}", spec.name, info.extreme_rotate_deg, spec.extreme_rotate_deg);
        }
    }

    /// Every clip moment hard-coded in `moments` agrees with events.json.
    #[test]
    fn moment_constants_match_events_json() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../assets/weapons/vx9_next/events.json");
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        let events = nocturne_asset::parse_events_json(&text).expect("parse events.json");
        for (clip, moment, want) in REQUIRED_EVENTS {
            let got = events.moment(clip, moment).unwrap_or_else(|| panic!("events.json lacks {clip}/{moment}"));
            assert!((got - want).abs() < 1e-6, "{clip}/{moment}: events.json {got}, constant {want}");
        }
    }

    fn rest_input() -> RifleAnimInput {
        RifleAnimInput { reload: None, since_shot: NO_SHOT, ammo_in_mag: 30, trigger_held: false }
    }

    fn max_move(pose: &RifleAnimPose) -> (f32, f32) {
        // Largest translation (m) and rotation (deg) over all parts, for a quick sanity message.
        let mut t = 0.0f32;
        let mut r = 0.0f32;
        for p in &pose.parts {
            t = t.max(p.translate.length());
            r = r.max(p.rotate.angle_between(Quat::IDENTITY).to_degrees());
        }
        (t, r)
    }

    /// Criterion 1: at rest every part pose is the identity.
    #[test]
    fn c1_rest_pose_is_identity() {
        let pose = rifle_part_poses(&rest_input());
        for (info, p) in PARTS.iter().zip(&pose.parts) {
            assert!(p.is_identity(0.0, 0.0) && p.visible, "{} at rest: {p:?}", info.name);
        }
        // Also with any "large" since_shot sentinel; and while the trigger is held only the trigger moves.
        for large in [NO_SHOT, 1.0e6, 1.0e9, f32::INFINITY] {
            let inp = RifleAnimInput { since_shot: large, ..rest_input() };
            let pose = rifle_part_poses(&inp);
            for (info, p) in PARTS.iter().zip(&pose.parts) {
                assert!(p.is_identity(0.0, 0.0), "{} with since_shot {large}: {p:?}", info.name);
            }
        }
        let held = RifleAnimInput { trigger_held: true, ..rest_input() };
        let pose = rifle_part_poses(&held);
        for (info, p) in PARTS.iter().zip(&pose.parts) {
            if info.name == "trigger" {
                assert!(!p.is_identity(1e-6, 0.5), "trigger should rotate while held");
            } else {
                assert!(p.is_identity(1e-7, 1e-4), "{} must not move when only the trigger is held: {p:?}", info.name);
            }
        }
        let _ = max_move(&pose);
    }

    /// Criterion 2: both reload clips sampled at 240 Hz stay within travel, move smoothly, end at rest with the
    /// magazine visible.
    #[test]
    fn c2_reload_clips_are_within_travel_smooth_and_end_at_rest() {
        for kind in [ReloadKind::Empty, ReloadKind::Tactical] {
            let duration = kind.duration();
            let steps = (duration / SAMPLE_DT).round() as usize;
            assert!((steps as f32 * SAMPLE_DT - duration).abs() < 1e-4, "clip {kind:?} must be a whole number of 240 Hz samples");
            let mut prev = rifle_part_poses(&RifleAnimInput { reload: Some((kind, 0.0)), ..rest_input() });
            for (i, p) in PARTS.iter().zip(&prev.parts) {
                // The travel limits of this part: the pose must lie on the segment from rest to extreme.
                let ext_t = i.extreme_translate;
                let ext_r = i.extreme_rotate_deg;
                assert!(p.translate.length() <= ext_t.length() + 1e-6, "{kind:?} {} translate {:?} exceeds travel {:?}", i.name, p.translate, ext_t);
                let deg = p.rotate.angle_between(Quat::IDENTITY).to_degrees();
                assert!(deg <= ext_r.length() + 1e-3, "{kind:?} {} rotation {deg} deg exceeds travel {:?}", i.name, ext_r);
            }
            for k in 1..=steps {
                let t = k as f32 * SAMPLE_DT;
                let cur = rifle_part_poses(&RifleAnimInput { reload: Some((kind, t)), ..rest_input() });
                for (j, info) in PARTS.iter().enumerate() {
                    let a = &prev.parts[j];
                    let b = &cur.parts[j];
                    // Never past the extreme pose, in either direction: the extreme is the full travel of the part.
                    let lim_t = info.extreme_translate.length();
                    let lim_r = info.extreme_rotate_deg.length();
                    assert!(b.translate.length() <= lim_t + 1e-6, "{kind:?} t={t:.4} {}: translate {:?} longer than travel {lim_t}", info.name, b.translate);
                    let deg = b.rotate.angle_between(Quat::IDENTITY).to_degrees();
                    assert!(deg <= lim_r + 1e-3, "{kind:?} t={t:.4} {}: rotation {deg} deg exceeds travel {lim_r}", info.name);
                    if lim_t > 0.0 {
                        // Direction is fixed by the extreme pose: each component has the same sign and never passes it.
                        for c in 0..3 {
                            let e = info.extreme_translate[c];
                            let v = b.translate[c];
                            assert!(if e > 0.0 { v >= -1e-7 && v <= e + 1e-6 } else if e < 0.0 { v <= 1e-7 && v >= e - 1e-6 } else { v.abs() < 1e-7 }, "{kind:?} t={t:.4} {} component {c} = {v}, extreme {e}", info.name);
                        }
                    }
                    if lim_r > 0.0 {
                        // Rotation about the single extreme axis, angle between 0 and the extreme angle.
                        let axis = info.extreme_rotate_deg.normalize();
                        let (ax, ang) = b.rotate.to_axis_angle();
                        assert!(ang <= 1e-6 || ax.dot(axis).abs() > 0.9999, "{kind:?} t={t:.4} {}: rotation axis {ax:?} is not the extreme axis {axis:?}", info.name);
                        assert!(ang.to_degrees() <= lim_r + 1e-3, "{kind:?} t={t:.4} {}: angle {} > {lim_r}", info.name, ang.to_degrees());
                    }
                    // Step between consecutive 240 Hz samples.
                    let dt_mm = (b.translate - a.translate).length() * 1000.0;
                    let dr_deg = a.rotate.angle_between(b.rotate).to_degrees();
                    assert!(dt_mm < 12.0, "{kind:?} t={t:.4} {} translation step {dt_mm:.3} mm >= 12 mm", info.name);
                    assert!(dr_deg < 8.0, "{kind:?} t={t:.4} {} rotation step {dr_deg:.3} deg >= 8 deg", info.name);
                    // Visibility only changes for the magazine and its contents, and only while it is out of the well.
                    if a.visible != b.visible || !b.visible {
                        assert!(matches!(info.name, "magazine" | "magazine_follower" | "round_in_mag"), "{kind:?} t={t:.4} {} toggled visibility", info.name);
                    }
                }
                prev = cur;
            }
            // End of the clip: identity within 0.1 mm and 0.1 degree, magazine visible.
            let end = rifle_part_poses(&RifleAnimInput { reload: Some((kind, duration)), ..rest_input() });
            for (info, p) in PARTS.iter().zip(&end.parts) {
                assert!(p.is_identity(1e-4, 0.1), "{kind:?} at end {}: {:?}", info.name, p);
                assert!(p.visible, "{kind:?} at end {} hidden", info.name);
            }
            assert!(end.get("magazine").visible, "{kind:?}: magazine must be visible at the end");
            // And it stays at rest for a while after the clip (progress clamped by the caller, but be robust).
            for extra in [0.05, 0.5, 5.0] {
                let after = rifle_part_poses(&RifleAnimInput { reload: Some((kind, duration + extra)), ..rest_input() });
                for (info, p) in PARTS.iter().zip(&after.parts) {
                    assert!(p.is_identity(1e-4, 0.1), "{kind:?} +{extra} s {}: {:?}", info.name, p);
                }
            }
        }
    }

    /// Criterion 3: magazine seated before mag_release, at full travel or hidden between mag_out and mag_insert,
    /// seated again from mag_seat.
    #[test]
    fn c3_magazine_seats_and_releases_on_the_clip_moments() {
        for kind in [ReloadKind::Empty, ReloadKind::Tactical] {
            let tl = kind.timeline();
            let ext = part_info("magazine").unwrap().extreme_translate;
            let s_of = |t: f32| rifle_part_poses(&RifleAnimInput { reload: Some((kind, t)), ..rest_input() }).get("magazine");
            // Seated before mag_release (including t = 0 and just before the release).
            for t in [0.0, 0.05, 0.1, tl.mag_release - 0.05, tl.mag_release - 1e-3] {
                let m = s_of(t);
                assert!(m.visible && m.translate.length() < 5e-4, "{kind:?} t={t}: magazine should be seated, got {m:?}");
            }
            // Between mag_out and mag_insert: at full travel or hidden; exactly hidden in between.
            for t in [tl.mag_out, tl.mag_out + 1e-3, (tl.mag_out + tl.mag_insert) * 0.5, tl.mag_insert - 1e-3] {
                let m = s_of(t);
                let at_travel = (m.translate - ext).length() < 1e-4;
                assert!(at_travel || !m.visible, "{kind:?} t={t}: magazine neither at full travel nor hidden: {m:?}");
            }
            for t in [tl.mag_out, tl.mag_out + 0.05, (tl.mag_out + tl.mag_insert) * 0.5, tl.mag_insert - 1e-3] {
                let m = s_of(t);
                assert!(!m.visible, "{kind:?} t={t}: magazine must be hidden between mag_out and mag_insert");
                assert!((m.translate - ext).length() < 1e-4, "{kind:?} t={t}: hidden magazine should rest at full travel");
            }
            // Visible again, at the well mouth, moving up from mag_insert.
            let at_insert = s_of(tl.mag_insert);
            assert!(at_insert.visible && (at_insert.translate - ext).length() < 1e-4, "{kind:?}: magazine visible at full travel at mag_insert: {at_insert:?}");
            // Somewhere between mag_insert and mag_seat it has moved toward the seat (a real travel, not a cut).
            let mid = s_of((tl.mag_insert + tl.mag_seat) * 0.5);
            assert!(mid.visible && mid.translate.length() > 1e-3 && mid.translate.length() < ext.length() - 1e-3, "{kind:?}: magazine mid-insert {mid:?}");
            // Seated again from mag_seat: within 0.5 mm from mag_seat on.
            for t in [tl.mag_seat, tl.mag_seat + 0.01, tl.mag_seat + 0.05, kind.duration()] {
                let m = s_of(t);
                assert!(m.visible && m.translate.length() < 5e-4, "{kind:?} t={t}: magazine should be seated within 0.5 mm, got {m:?}");
            }
            // The magazine catch button presses at mag_release: moving around it, at the press stop at mag_release.
            let btn_ext = part_info("magazine_catch_button").unwrap().extreme_translate;
            let btn = |t: f32| rifle_part_poses(&RifleAnimInput { reload: Some((kind, t)), ..rest_input() }).get("magazine_catch_button");
            assert!(btn(tl.mag_release - 0.1).translate.length() < 1e-5, "{kind:?}: catch button at rest before the press");
            assert!((btn(tl.mag_release).translate - btn_ext).length() < 1e-5, "{kind:?}: catch button fully pressed at mag_release: {:?}", btn(tl.mag_release));
            assert!(btn(tl.mag_release - 0.02).translate.length() > 1e-4, "{kind:?}: catch button is already moving before mag_release");
            assert!(btn(tl.mag_release + 0.3).translate.length() < 1e-5, "{kind:?}: catch button back at rest after the release");
        }
    }

    /// Criterion 4: empty reload holds the carrier at full rear travel until bolt_release and brings it home by
    /// bolt_forward + 0.02 s; the tactical reload never moves the carrier.
    #[test]
    fn c4_carrier_locked_back_on_empty_reload_and_still_on_tactical() {
        let ext = part_info("bolt_carrier_group").unwrap().extreme_translate;
        // Empty: at full rear travel from the start until bolt_release.
        let release = moments::reload_empty::BOLT_RELEASE;
        let forward = moments::reload_empty::BOLT_FORWARD;
        for t in [0.0, 0.1, 0.42, 1.0, 1.6, 2.0, release - 1e-3, release] {
            let c = rifle_part_poses(&RifleAnimInput { reload: Some((ReloadKind::Empty, t)), ..rest_input() }).get("bolt_carrier_group");
            assert!((c.translate - ext).length() < 5e-4, "empty t={t}: carrier should be at full rear travel, got {:?}", c.translate);
        }
        // Between bolt_release and bolt_forward it is moving forward (monotonic) and reaches forward at bolt_forward.
        let mut last = ext.length();
        let mut t = release;
        while t < forward {
            let len = rifle_part_poses(&RifleAnimInput { reload: Some((ReloadKind::Empty, t)), ..rest_input() }).get("bolt_carrier_group").translate.length();
            assert!(len <= last + 1e-5, "empty t={t}: carrier moved rearward while releasing");
            last = len;
            t += SAMPLE_DT;
        }
        for t in [forward, forward + 0.001, forward + 0.02, forward + 0.1, RELOAD_EMPTY_DURATION] {
            let c = rifle_part_poses(&RifleAnimInput { reload: Some((ReloadKind::Empty, t)), ..rest_input() }).get("bolt_carrier_group");
            assert!(c.translate.length() < 5e-4, "empty t={t}: carrier should be forward within 0.5 mm, got {:?}", c.translate);
        }
        // The bolt catch moves at bolt_release: engaged before, back at rest after.
        let catch_travel = part_info("bolt_catch").unwrap().extreme_rotate_deg.length();
        let catch = |t: f32| rifle_part_poses(&RifleAnimInput { reload: Some((ReloadKind::Empty, t)), ..rest_input() }).get("bolt_catch").rotate.angle_between(Quat::IDENTITY).to_degrees();
        assert!((catch(release - 1e-3) - catch_travel).abs() < 1e-3, "bolt catch engaged before bolt_release: {}", catch(release - 1e-3));
        assert!(catch(release + 0.02) < catch_travel - 1.0, "bolt catch should be moving at bolt_release: {}", catch(release + 0.02));
        assert!(catch(forward) < 1e-3, "bolt catch back at rest by bolt_forward: {}", catch(forward));
        // Tactical: the carrier never moves, the bolt catch stays at rest, the hammer too.
        let mut t = 0.0f32;
        while t <= RELOAD_TACTICAL_DURATION + 1e-4 {
            let pose = rifle_part_poses(&RifleAnimInput { reload: Some((ReloadKind::Tactical, t)), ..rest_input() });
            for name in ["bolt_carrier_group", "bolt", "bolt_catch", "hammer"] {
                let p = pose.get(name);
                assert!(p.is_identity(1e-6, 1e-3), "tactical t={t:.4}: {name} moved: {p:?}");
            }
            t += SAMPLE_DT;
        }
    }

    /// Criterion 5: fire cycle reaches at least 90 % of travel within 0.066 s, is back forward by 0.075 s, and the
    /// charging handle never moves.
    #[test]
    fn c5_fire_cycle_reaches_rear_and_returns_with_fixed_charging_handle() {
        let ext = part_info("bolt_carrier_group").unwrap().extreme_translate;
        let inp = |since_shot: f32, ammo: u32| RifleAnimInput { reload: None, since_shot, ammo_in_mag: ammo, trigger_held: false };
        let mut peak_frac = 0.0f32;
        let mut peak_t = 0.0f32;
        // Fine sampling over the first 0.08 s at 1 ms steps (well past 0.075 s and 0.066 s).
        for i in 0..=80 {
            let ts = i as f32 * 0.001;
            let pose = rifle_part_poses(&inp(ts, 20));
            let c = pose.get("bolt_carrier_group");
            let frac = c.translate.dot(ext) / ext.length_squared();
            if frac > peak_frac {
                peak_frac = frac;
                peak_t = ts;
            }
            assert!((pose.get("charging_handle").translate).length() == 0.0 && pose.get("charging_handle").rotate.angle_between(Quat::IDENTITY) < 1e-6, "charging handle moved at {ts}: {:?}", pose.get("charging_handle"));
            assert!(pose.get("charging_handle").visible);
            if ts >= 0.075 {
                assert!(c.translate.length() < 5e-4, "carrier not forward within 0.5 mm at {ts}: {:?}", c.translate);
            }
            // The single-axis travel direction is preserved.
            assert!(c.translate.z >= -1e-7 && c.translate.z <= ext.z + 1e-6 && c.translate.x.abs() < 1e-6 && c.translate.y.abs() < 1e-6);
        }
        assert!(peak_frac >= 0.9, "carrier only reached {peak_frac} of its travel");
        assert!(peak_t > 0.0 && peak_t < 0.066, "peak at {peak_t} s is outside (0, 0.066)");
        // At exactly 0.066 s (round_chambered) the carrier is home.
        let at_chambered = rifle_part_poses(&inp(moments::fire::ROUND_CHAMBERED, 20)).get("bolt_carrier_group");
        assert!(at_chambered.translate.length() < 5e-4, "carrier not forward at round_chambered: {:?}", at_chambered.translate);
        // After the last round (ammo 0) the carrier stays locked back.
        let last = rifle_part_poses(&inp(0.2, 0)).get("bolt_carrier_group");
        assert!((last.translate - ext).length() < 1e-5, "carrier should stay locked back after the last round: {:?}", last.translate);
        for ts in [0.5, 2.0, 30.0] {
            assert!((rifle_part_poses(&inp(ts, 0)).get("bolt_carrier_group").translate - ext).length() < 1e-5, "locked back at {ts}");
        }
        // With rounds left the carrier returns to rest after the cycle.
        for ts in [0.066, 0.075, 0.1, 1.0] {
            assert!(rifle_part_poses(&inp(ts, 20)).get("bolt_carrier_group").translate.length() < 5e-4, "carrier at rest at {ts}");
        }
        // The ejection port cover swings open on the first shot and stays open; closed when no shot was fired.
        let closed = rifle_part_poses(&inp(NO_SHOT, 20)).get("ejection_port_cover");
        assert!(closed.is_identity(0.0, 0.0), "cover closed with no shot: {closed:?}");
        let cover_travel = part_info("ejection_port_cover").unwrap().extreme_rotate_deg.length();
        assert!(rifle_part_poses(&inp(moments::COVER_OPEN, 20)).get("ejection_port_cover").rotate.angle_between(Quat::IDENTITY).to_degrees() > cover_travel - 0.01);
        for ts in [0.5, 5.0, 60.0] {
            let open = rifle_part_poses(&inp(ts, 20)).get("ejection_port_cover").rotate.angle_between(Quat::IDENTITY).to_degrees();
            assert!((open - cover_travel).abs() < 1e-3, "cover stays open at {ts}: {open} deg");
        }
        // The hammer follows the carrier: rear (cocked) at the peak, back with the carrier.
        let hammer_travel = part_info("hammer").unwrap().extreme_rotate_deg.length();
        let hm = rifle_part_poses(&inp(moments::fire::EJECT, 20)).get("hammer").rotate.angle_between(Quat::IDENTITY).to_degrees();
        assert!((hm - hammer_travel).abs() < 1e-3, "hammer should be fully back with the carrier at the peak: {hm} deg of {hammer_travel}");
        let hm = rifle_part_poses(&inp(0.075, 20)).get("hammer").rotate.angle_between(Quat::IDENTITY).to_degrees();
        assert!(hm < 1e-3, "hammer should be home with the carrier: {hm} deg");
        // Trigger rotates while held.
        let held = rifle_part_poses(&RifleAnimInput { reload: None, since_shot: 5.0, ammo_in_mag: 20, trigger_held: true });
        let trig = held.get("trigger");
        assert!((trig.rotate.angle_between(Quat::IDENTITY).to_degrees() - part_info("trigger").unwrap().extreme_rotate_deg.length()).abs() < 1e-3, "trigger rotates while held");
    }

    #[test]
    fn pose_get_and_interpolation_are_consistent() {
        let a = rifle_part_poses(&rest_input());
        let b = RifleAnimPose::IDENTITY;
        let mid = a.lerp(&b, 0.5);
        assert!(mid == a, "rest pose interpolates to itself");
        let f = a.lerp(&b, 0.0);
        assert!(f == a);
        assert_eq!(a.get("not_a_part"), PartPose::IDENTITY);
        assert_eq!(part_parent("bolt"), Some("bolt_carrier_group"));
        assert_eq!(part_parent("magazine_follower"), Some("magazine"));
        assert_eq!(part_parent("lower_receiver"), None);
    }
}
