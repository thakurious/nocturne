//! How a `GameEvent` becomes voices: category, bus, priority, spatial range, and the gain that the
//! event's own data scales.
//!
//! Priorities are the mixer's 0..255 rank (128 is neutral, higher wins a real voice under the 48-voice
//! cap). The budget rule, from the SoLoud mixer guide's "loudest voices win, the rest keep advancing",
//! is that a sound the player must never miss sits well above ambience: own-weapon fire, nearby
//! explosions and player damage outrank footsteps, prop clatter and distant loops.

use kestrel_proto::{EnemyKind, ImpactKind, ProjectileKind, WeaponKind};
use nocturne_audio::{Bus, SoundKind};
use nocturne_core::SurfaceKind;

/// Speed of sound used for propagation delay. Matches `nocturne_audio::voice::SPEED_OF_SOUND`.
pub const SPEED_OF_SOUND: f32 = 343.0;

/// Priority bands. Each category lives inside one band so a burst of one kind cannot bury another.
pub struct Prio;
impl Prio {
    pub const AMBIENCE: u8 = 40;
    pub const LOOP: u8 = 70;
    pub const FOOT: u8 = 90;
    pub const PROP: u8 = 110;
    pub const IMPACT: u8 = 150;
    pub const ENEMY: u8 = 170;
    pub const WEAPON: u8 = 200;
    pub const OWN_WEAPON: u8 = 230;
    pub const EXPLOSION: u8 = 245;
    pub const PLAYER: u8 = 250;
    pub const UI: u8 = 210;
}

/// What kind of event a voice is, for spatial defaults and the no-repeat picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Weapon(WeaponKind),
    EnemyShot(EnemyKind),
    Impact(SurfaceKind),
    Foot(SurfaceKind),
    Prop(SurfaceKind),
    Explosion,
    Whiz,
    Body,
    Machine(EnemyKind),
    Ui,
    Ambience,
}

/// One voice to start. `delay` is added on top of the distance propagation delay.
#[derive(Clone, Copy, Debug)]
pub struct Cue {
    pub kind: SoundKind,
    pub cat: Category,
    pub bus: Bus,
    pub gain: f32,
    pub pitch: f32,
    /// True when the voice should be placed in the world.
    pub spatial: bool,
    pub priority: u8,
    pub reverb_send: f32,
    /// Extra start delay beyond propagation, seconds.
    pub delay: f32,
    pub min_dist: f32,
    pub max_dist: f32,
    pub rolloff: f32,
    /// When true, the engine adds distance / 343 s before the voice starts.
    pub propagate: bool,
}

impl Cue {
    /// A spatial voice on the kind's own bus, with the category's distance and priority preset.
    pub fn new(kind: SoundKind, cat: Category) -> Self {
        let (min_d, max_d, roll, prio) = preset(cat);
        Self {
            kind,
            cat,
            bus: kind.default_bus(),
            gain: 1.0,
            pitch: 1.0,
            spatial: true,
            priority: prio,
            reverb_send: 0.12,
            delay: 0.0,
            min_dist: min_d,
            max_dist: max_d,
            rolloff: roll,
            propagate: true,
        }
    }

    fn base(kind: SoundKind, cat: Category) -> Self {
        Self::new(kind, cat)
    }
}

/// Spatial preset per category. Own-weapon fire is non-spatial (the player hears it from the
/// shoulder, not from a point in the world) but still sends to the reverb so the tail follows the room.
pub fn preset(cat: Category) -> (f32, f32, f32, u8) {
    match cat {
        Category::Weapon(_) => (1.2, 90.0, 1.1, Prio::OWN_WEAPON),
        Category::EnemyShot(EnemyKind::Sentry) => (4.0, 260.0, 1.0, Prio::ENEMY),
        Category::EnemyShot(_) => (3.0, 200.0, 1.05, Prio::ENEMY),
        Category::Explosion => (6.0, 520.0, 0.85, Prio::EXPLOSION),
        Category::Impact(SurfaceKind::Metal) | Category::Impact(SurfaceKind::Machine) => (1.5, 140.0, 1.15, Prio::IMPACT),
        Category::Impact(_) => (1.5, 90.0, 1.2, Prio::IMPACT),
        Category::Foot(_) => (0.6, 28.0, 1.4, Prio::FOOT),
        Category::Prop(_) => (1.2, 70.0, 1.15, Prio::PROP),
        Category::Whiz => (0.8, 14.0, 1.6, Prio::WEAPON),
        Category::Body => (0.8, 16.0, 1.0, Prio::PLAYER),
        Category::Machine(EnemyKind::Wasp) => (2.5, 90.0, 1.0, Prio::LOOP),
        Category::Machine(_) => (2.0, 80.0, 1.1, Prio::ENEMY),
        Category::Ui => (1.0, 12.0, 1.0, Prio::UI),
        Category::Ambience => (8.0, 400.0, 0.6, Prio::AMBIENCE),
    }
}

/// Map an impact's strength (the sim's 0..several value) onto a gain. A grazing hit is quiet, a
/// full-energy hit is full, and nothing exceeds about +3 dB.
pub fn strength_gain(strength: f32) -> f32 {
    let s = strength.max(0.0);
    (0.25 + 0.85 * (s / (s + 0.6))).clamp(0.2, 1.45)
}

/// Collision loudness from impulse and relative speed. A 2 m/s nudge is barely there; 12 m/s is full.
pub fn collision_gain(impulse: f32, rel_speed: f32) -> f32 {
    let v = rel_speed.max(0.0);
    let by_speed = (v / 9.0).clamp(0.0, 1.6);
    let by_impulse = (impulse / 40.0).clamp(0.0, 0.8);
    (0.15 + by_speed + 0.5 * by_impulse).clamp(0.12, 1.8)
}

/// Footstep loudness: quiet when creeping, full at a run, ducked further while crouched.
pub fn foot_gain(speed: f32, crouched: bool) -> f32 {
    let s = (speed / 5.5).clamp(0.15, 1.15);
    s * if crouched { 0.55 } else { 1.0 }
}

/// Pitch lift with speed, so a sprint does not sound like a fast walk of the same sample.
pub fn foot_pitch(speed: f32) -> f32 {
    1.0 + (speed / 8.0).clamp(0.0, 0.5) * 0.06
}

/// How "close and sharp" versus "far and low" an explosion should play, 0 = at the listener, 1 = far.
pub fn explosion_distance_character(dist: f32) -> f32 {
    ((dist - 12.0) / 160.0).clamp(0.0, 1.0)
}

pub fn explosion_gain(strength: f32, dist: f32) -> f32 {
    let s = strength.max(0.05);
    // Inverse-distance is the mixer's job; this only scales by the blast's own energy, with a gentle
    // extra cut past 80 m so a distant rumble does not compete with a fight in front of the player.
    let far = 1.0 / (1.0 + (dist / 220.0).powi(2));
    (0.55 + 0.7 * (s / (s + 0.5))) * far
}

pub fn weapon_kind(w: WeaponKind) -> SoundKind {
    match w {
        WeaponKind::PulseRifle => SoundKind::RifleShot,
        WeaponKind::Scattergun => SoundKind::ShotgunShot,
        WeaponKind::Launcher => SoundKind::LauncherThump,
        WeaponKind::GravGauntlet => SoundKind::GravThrow,
        WeaponKind::Fabricator => SoundKind::Spawn,
    }
}

pub fn projectile_kind(k: ProjectileKind) -> SoundKind {
    match k {
        ProjectileKind::Grenade => SoundKind::LauncherThump,
        ProjectileKind::PlasmaBolt => SoundKind::DroneShot,
    }
}

/// The surface that rings when two things meet: metal wins over wood, wood over stone, stone over sand.
pub fn louder_surface(a: SurfaceKind, b: SurfaceKind) -> SurfaceKind {
    fn rank(s: SurfaceKind) -> u8 {
        match s {
            SurfaceKind::Metal | SurfaceKind::Machine => 6,
            SurfaceKind::Energy => 5,
            SurfaceKind::Wood => 4,
            SurfaceKind::Concrete | SurfaceKind::Rock => 3,
            SurfaceKind::Rubber => 2,
            SurfaceKind::Sand => 1,
        }
    }
    if rank(a) >= rank(b) { a } else { b }
}

/// Weapon fire: mechanism click, body, and (for the player's own gun) a separate tail voice whose
/// send follows the room. The body is non-spatial for the player and spatial for a machine.
pub fn weapon_layers(kind: SoundKind, own: bool, cat: Category) -> Vec<Cue> {
    let (min_d, max_d, roll, prio) = preset(cat);
    let mut body = Cue::base(kind, cat);
    body.spatial = !own;
    body.propagate = !own;
    body.priority = if own { Prio::OWN_WEAPON } else { prio };
    body.min_dist = min_d;
    body.max_dist = max_d;
    body.rolloff = roll;
    body.reverb_send = if own { 0.22 } else { 0.18 };
    body.bus = Bus::Weapons;
    let mut layers = vec![body];
    if own {
        // Mechanical layer, a touch early and quieter, so a burst has a click under the body.
        let mut mech = Cue::base(SoundKind::DryFire, cat);
        mech.spatial = false;
        mech.propagate = false;
        mech.gain = 0.28;
        mech.priority = Prio::WEAPON;
        mech.reverb_send = 0.0;
        mech.bus = Bus::Weapons;
        mech.delay = 0.0;
        layers.push(mech);
        // Tail: the reload-end clack is too short; use a low-gain explosion body as the room slap,
        // heavily ducked and sent almost entirely to the reverb. Only on the louder weapons.
        if matches!(kind, SoundKind::RifleShot | SoundKind::ShotgunShot | SoundKind::LauncherThump) {
            let mut tail = Cue::base(SoundKind::ExplosionClose, cat);
            tail.spatial = false;
            tail.propagate = false;
            tail.gain = match kind {
                SoundKind::ShotgunShot => 0.16,
                SoundKind::LauncherThump => 0.2,
                _ => 0.1,
            };
            tail.pitch = 0.72;
            tail.priority = Prio::IMPACT;
            tail.reverb_send = 0.85;
            tail.bus = Bus::Weapons;
            tail.delay = 0.012;
            layers.push(tail);
        }
    }
    layers
}

pub fn impact_layers(kind: ImpactKind, surface: SurfaceKind, strength: f32) -> Vec<Cue> {
    let cat = Category::Impact(surface);
    let (min_d, max_d, roll, prio) = preset(cat);
    let g = strength_gain(strength)
        * match kind {
            ImpactKind::Pellet => 0.55,
            ImpactKind::Plasma => 0.85,
            ImpactKind::Blunt => 1.15,
            ImpactKind::Bullet => 1.0,
        };
    let mut c = Cue::base(SoundKind::Impact(surface), cat);
    c.gain = g;
    c.priority = prio;
    c.min_dist = min_d;
    c.max_dist = max_d;
    c.rolloff = roll;
    c.reverb_send = match surface {
        SurfaceKind::Metal | SurfaceKind::Machine => 0.28,
        SurfaceKind::Concrete | SurfaceKind::Rock => 0.16,
        _ => 0.08,
    };
    // A hard ricochet adds a short whine on top of the impact.
    if matches!(surface, SurfaceKind::Metal | SurfaceKind::Rock | SurfaceKind::Concrete)
        && matches!(kind, ImpactKind::Bullet | ImpactKind::Pellet)
        && strength > 0.45
    {
        let mut w = Cue::base(SoundKind::BulletWhiz, Category::Whiz);
        w.gain = 0.35 * g;
        w.priority = Prio::IMPACT;
        w.delay = 0.012;
        w.max_dist = 40.0;
        vec![c, w]
    } else {
        vec![c]
    }
}
