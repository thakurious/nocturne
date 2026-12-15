//! The CPU particle / decal / transient-light simulation: turns `GameEvent`s into pooled, physically motivated
//! effects. Deterministic from a seed (`nocturne_core::Rng`, never wall-clock time): the same seed and the same event
//! sequence always produce the same particle/decal/light arrays (see `tests::same_seed_same_events_is_deterministic`).
//! Wind-aware: reads `Snapshot::wind`; smoke and dust drift with a wind that strengthens with height above the
//! effect's origin (shear), so a column bends.
//!
//! Rework (S4b). The look comes from three layers, all procedural:
//!  * `particles.wgsl` shades smoke / dust / fire as noise-eroded SPHERE IMPOSTORS with a bump normal, wrap-lit by the
//!    key light, the ambient cube and the cluster lights, rendered in a half-resolution soft layer. Here we only
//!    spawn MANY differently sized, rotated puffs that expand, slow, rise or drift, and carry a `heat` that cools
//!    exponentially (so a fireball is white-yellow, orange, deep red and then black soot in the same particle).
//!  * Fire colour is a blackbody ramp (`blackbody`, same fit as the shader); sparks cool along it.
//!  * Hard things (sparks, chips) are thin streaks / small solid sprites whose streak length is velocity times a short
//!    exposure, not a fat card.
//!
//! Units: sparks and fire are RADIANCE in kilonits (docs/WAVE2.md section 4); the renderer multiplies by the
//! pre-exposure. Daylight sunlit sand is about 15 kilonits, so a spark has to be hundreds to read.

use glam::{Vec2, Vec3};
use kestrel_proto::{BeamKind, BeamView, EnemyKind, EntityId, GameEvent, ImpactKind, Model, ProjectileKind, Snapshot, TracerKind, WeaponKind};
use nocturne_core::{Rng, SurfaceKind};
use nocturne_render::{Decal, DecalKind, Light, ParticleKind, ParticleSprite};

pub const MAX_PARTICLES: usize = 5000;
pub const MAX_DECALS: usize = 300;
pub const MAX_LIGHTS: usize = 32;

// Spawn-time importance: when the pool is full, the lowest-priority / closest-to-death eighth is evicted in one batch.
const PRI_DEBRIS: f32 = 5.0;
const PRI_SPARK: f32 = 4.0;
const PRI_EXPLOSION: f32 = 6.0;
const PRI_SMOKE: f32 = 2.0;
const PRI_DUST: f32 = 1.5;
const PRI_AMBIENT: f32 = 1.0;

/// Exposure time of the virtual camera for streak length: a spark at 20 m/s is drawn 20 / 28 = 0.7 m long.
const SHUTTER: f32 = 1.0 / 90.0; // was 1/28: sparks drew as metre-long bolts (a firework look, worst at night)
const TAU: f32 = std::f32::consts::TAU;

// ------------------------------------------------------------------------------------------------ colour

/// Blackbody-ish colour of a hot body, linear RGB, chromaticity only (max component 1). Tanner Helland's fit of
/// the Planckian locus, 1000 K to 6500 K, with the sRGB curve undone. Same function as `particles.wgsl`.
pub fn blackbody(t_kelvin: f32) -> [f32; 3] {
    let t = t_kelvin.clamp(1000.0, 6500.0) / 100.0;
    let g = ((99.4708 * t.ln() - 161.1196) / 255.0).clamp(0.0, 1.0);
    let b = if t <= 19.0 { 0.0 } else { ((138.5177 * (t - 10.0).ln() - 305.0448) / 255.0).clamp(0.0, 1.0) };
    [1.0, g.powf(2.2), b.powf(2.2)]
}

/// Radiance (kilonits) of an incandescent spark / ember of temperature `t_kelvin`: colour from `blackbody`,
/// brightness ~ T^4 (Stefan-Boltzmann), so it fades from blinding white-yellow through orange to a dull red.
pub fn spark_radiance(t_kelvin: f32) -> [f32; 3] {
    let c = blackbody(t_kelvin);
    let lum = (420.0 * (t_kelvin / 2200.0).powi(4)).min(1400.0);
    [c[0] * lum, c[1] * lum, c[2] * lum]
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
fn scale3(c: [f32; 3], k: f32) -> [f32; 3] {
    [c[0] * k, c[1] * k, c[2] * k]
}

const SAND_TINT: [f32; 3] = [0.58, 0.47, 0.32];
const CONCRETE_TINT: [f32; 3] = [0.52, 0.51, 0.49];

fn surface_dust_tint(s: SurfaceKind) -> [f32; 3] {
    match s {
        SurfaceKind::Sand => SAND_TINT,
        SurfaceKind::Rock => [0.43, 0.38, 0.34],
        SurfaceKind::Wood => [0.46, 0.37, 0.26],
        SurfaceKind::Metal => [0.4, 0.4, 0.41],
        _ => CONCRETE_TINT,
    }
}

/// Flash radiance (kilonits) per weapon: white-hot with a cast, never a pure primary.
fn weapon_flash_color(weapon: WeaponKind) -> [f32; 3] {
    match weapon {
        WeaponKind::PulseRifle => [95.0, 100.0, 135.0],
        WeaponKind::Scattergun => [170.0, 125.0, 70.0],
        WeaponKind::Launcher => [165.0, 110.0, 60.0],
        WeaponKind::GravGauntlet => [70.0, 120.0, 220.0],
        WeaponKind::Fabricator => [60.0, 200.0, 170.0],
    }
}

fn tracer_color(kind: TracerKind) -> [f32; 4] {
    match kind {
        TracerKind::Pulse => [70.0, 120.0, 190.0, 1.0],
        TracerKind::Pellet => [160.0, 120.0, 70.0, 1.0],
        TracerKind::Plasma => [40.0, 190.0, 160.0, 1.0],
        TracerKind::SentryRound => [220.0, 60.0, 35.0, 1.0],
    }
}

// ------------------------------------------------------------------------------------------------ pool types

/// A plane a particle bounces off: `normal . p = d`.
#[derive(Clone, Copy)]
struct Plane {
    n: Vec3,
    d: f32,
}

#[derive(Clone, Copy)]
struct Trail {
    rate: f32,
    accum: f32,
    size: f32,
    life: f32,
    albedo: f32,
    alpha: f32,
    embers: bool,
}

struct Particle {
    pos: Vec3,
    vel: Vec3,
    age: f32,
    life: f32,
    size0: f32,
    size1: f32,
    size_pow: f32,
    color0: [f32; 4],
    color1: [f32; 4],
    kind: ParticleKind,
    shape: u8,
    lit: bool,
    seed: u32,
    rotation: f32,
    spin: f32,
    softness: f32,
    drag: f32,
    /// Vertical acceleration, m/s^2 (-9.81 = falls; positive = buoyant).
    ay: f32,
    wind_weight: f32,
    /// Origin height (wind shear grows with height above it).
    y0: f32,
    heat0: f32,
    heat_tau: f32,
    density: f32,
    fade_in: f32,
    /// Streak: length from velocity * shutter, colour from temperature.
    streak: bool,
    /// Fixed segment (tracers, beams): axis and length.
    seg: Option<(Vec3, f32)>,
    t_hot: f32,
    t_cold: f32,
    aspect: f32,
    floor: Option<Plane>,
    restitution: f32,
    bounces: u8,
    resting: bool,
    trail: Option<Trail>,
    priority: f32,
}

impl Particle {
    fn new(pos: Vec3, vel: Vec3, life: f32) -> Self {
        Self {
            pos,
            vel,
            age: 0.0,
            life: life.max(0.02),
            size0: 0.1,
            size1: 0.1,
            size_pow: 2.0,
            color0: [1.0; 4],
            color1: [1.0; 4],
            kind: ParticleKind::Smoke,
            shape: 0,
            lit: true,
            seed: 0,
            rotation: 0.0,
            spin: 0.0,
            softness: 0.3,
            drag: 1.0,
            ay: 0.0,
            wind_weight: 0.0,
            y0: pos.y,
            heat0: 0.0,
            heat_tau: 0.3,
            density: 1.0,
            fade_in: 0.0,
            streak: false,
            seg: None,
            t_hot: 2800.0,
            t_cold: 1100.0,
            aspect: 1.0,
            floor: None,
            restitution: 0.35,
            bounces: 0,
            resting: false,
            trail: None,
            priority: PRI_SMOKE,
        }
    }

    fn t(&self) -> f32 {
        (self.age / self.life).clamp(0.0, 1.0)
    }

    fn heat(&self) -> f32 {
        if self.heat0 <= 0.0 {
            0.0
        } else {
            self.heat0 * (-self.age / self.heat_tau.max(1e-3)).exp()
        }
    }

    fn to_sprite(&self) -> ParticleSprite {
        let t = self.t();
        let size = lerp(self.size0, self.size1, 1.0 - (1.0 - t).powf(self.size_pow));
        // Opacity: lerp of the two colours' alpha, ramped in over `fade_in` seconds, out over the last third.
        let mut a = lerp(self.color0[3], self.color1[3], t);
        if self.fade_in > 0.0 {
            a *= smoothstep(0.0, self.fade_in, self.age);
        }
        let fade_out_from = if self.kind == ParticleKind::Additive { 0.55 } else { 0.5 };
        a *= 1.0 - smoothstep(fade_out_from, 1.0, t);
        let heat = self.heat();
        let mut s = ParticleSprite::new(self.pos, size.max(0.0015), [self.color0[0], self.color0[1], self.color0[2], a], self.kind);
        s.rotation = self.rotation;
        s.shape = self.shape;
        s.softness = self.softness;
        s.lit = self.lit;
        s.seed = self.seed;
        s.age = t;
        s.heat = heat;
        s.density = self.density;
        if let Some((axis, len)) = self.seg {
            s.kind = ParticleKind::Stretched;
            s.axis = axis;
            s.length = len;
            let c = [lerp(self.color0[0], self.color1[0], t), lerp(self.color0[1], self.color1[1], t), lerp(self.color0[2], self.color1[2], t)];
            s.color = [c[0], c[1], c[2], a];
        } else if self.streak {
            let speed = self.vel.length();
            s.kind = ParticleKind::Stretched;
            s.axis = if speed > 1e-3 { self.vel / speed } else { Vec3::Y };
            s.length = (speed * SHUTTER).max(0.012);
            let temp = lerp(self.t_hot, self.t_cold, smoothstep(0.0, 1.0, t.powf(0.8)));
            let c = spark_radiance(temp);
            s.color = [c[0], c[1], c[2], a];
        } else {
            let c = [lerp(self.color0[0], self.color1[0], t), lerp(self.color0[1], self.color1[1], t), lerp(self.color0[2], self.color1[2], t)];
            s.color = [c[0], c[1], c[2], a];
            if self.shape == 2 {
                s.length = self.aspect;
            }
        }
        s
    }
}

struct DecalRec {
    d: Decal,
    age: f32,
    max_age: f32,
    fade_start: f32,
}

struct TransientLight {
    pos: Vec3,
    color: [f32; 3],
    intensity0: f32,
    /// > 0: exponential decay i0 * exp(-t / tau); 0: linear to `intensity1`.
    tau: f32,
    intensity1: f32,
    flicker: f32,
    radius: f32,
    age: f32,
    life: f32,
    phase: f32,
}

/// A scheduled trickle of puffs (explosion aftermath, burning barrel, machine wreck) ticked by `update`.
struct SmokeSource {
    pos: Vec3,
    age: f32,
    life: f32,
    rate: f32,
    accum: f32,
    size: f32,
    albedo: f32,
    /// Flame puffs (hot) instead of plain smoke.
    fire: bool,
    rise: f32,
}

/// The CPU effects engine: pooled particles/decals/lights, fed by `GameEvent`s, advanced every render frame.
pub struct FxSim {
    rng: Rng,
    particles: Vec<Particle>,
    decals: std::collections::VecDeque<DecalRec>,
    lights: Vec<TransientLight>,
    smoke_sources: Vec<SmokeSource>,
    time: f32,
    /// Recent shots: warms the barrel so sustained fire throws more smoke (decays 0.35 / s).
    barrel_heat: f32,
    /// Explosions in the last second or two (decays with a 1.5 s time constant): chain reactions thin out the sparks, fireball
    /// and dust puffs of later blasts so a barrel pile does not melt the frame budget; the flash, the light and the scorch
    /// are never thinned.
    blast_load: f32,
    sprite_scratch: Vec<ParticleSprite>,
    decal_scratch: Vec<Decal>,
    /// Plasma bolt entity ids seen last frame, to find newly-appeared bolts without querying the sim.
    seen_bolts: std::collections::HashSet<u32>,
}

impl FxSim {
    pub fn new(seed: u64) -> Self {
        Self {
            rng: Rng::new(seed ^ 0xF5_1234_ABCD),
            particles: Vec::with_capacity(MAX_PARTICLES),
            decals: std::collections::VecDeque::with_capacity(MAX_DECALS),
            lights: Vec::new(),
            smoke_sources: Vec::new(),
            time: 0.0,
            barrel_heat: 0.0,
            blast_load: 0.0,
            sprite_scratch: Vec::with_capacity(MAX_PARTICLES),
            decal_scratch: Vec::with_capacity(MAX_DECALS),
            seen_bolts: std::collections::HashSet::new(),
        }
    }

    pub fn particles(&self) -> &[ParticleSprite] {
        &self.sprite_scratch
    }
    pub fn decals(&self) -> &[Decal] {
        &self.decal_scratch
    }
    pub fn live_particle_count(&self) -> usize {
        self.particles.len()
    }
    pub fn live_decal_count(&self) -> usize {
        self.decals.len()
    }

    fn spawn(&mut self, mut p: Particle) {
        if self.particles.len() >= MAX_PARTICLES {
            // Make room in one batch (an eighth of the pool): evict the least important / soonest-to-die.
            let mut scores: Vec<(f32, usize)> = self.particles.iter().enumerate().map(|(i, e)| (e.priority + (1.0 - e.t()) * 0.5, i)).collect();
            let k = MAX_PARTICLES / 8;
            scores.select_nth_unstable_by(k, |a, b| a.0.total_cmp(&b.0));
            let mut idx: Vec<usize> = scores[..k].iter().map(|s| s.1).collect();
            idx.sort_unstable_by(|a, b| b.cmp(a));
            for i in idx {
                self.particles.swap_remove(i);
            }
        }
        if p.seed == 0 {
            p.seed = self.rng.next_u32() | 1;
        }
        self.particles.push(p);
    }

    fn push_decal(&mut self, d: Decal, max_age: f32, fade_time: f32) {
        if self.decals.len() >= MAX_DECALS {
            // Bullet holes go first; scorch marks (which are meant to stay) only when nothing else is left.
            let i = self.decals.iter().position(|r| r.d.kind != DecalKind::Scorch).unwrap_or(0);
            self.decals.remove(i);
        }
        self.decals.push_back(DecalRec { d, age: 0.0, max_age, fade_start: (max_age - fade_time).max(0.0) });
    }

    #[allow(clippy::too_many_arguments)]
    fn push_light(&mut self, pos: Vec3, color: [f32; 3], i0: f32, tau: f32, i1: f32, flicker: f32, radius: f32, life: f32) {
        if self.lights.len() >= MAX_LIGHTS {
            self.lights.remove(0);
        }
        let phase = self.rng.range(0.0, 100.0);
        self.lights.push(TransientLight { pos, color, intensity0: i0, tau, intensity1: i1, flicker, radius, age: 0.0, life: life.max(0.01), phase });
    }

    // ------------------------------------------------------------------------------------------ spawners

    /// General smoke / dust / fire puff (the soft layer). `albedo` is the body colour (soot 0.05, dust 0.5).
    /// Returns the particle's index so the caller can set `heat` right after.
    #[allow(clippy::too_many_arguments)]
    fn puff(&mut self, pos: Vec3, vel: Vec3, size0: f32, size1: f32, life: f32, albedo: [f32; 3], alpha: f32, density: f32, drag: f32, lift: f32, wind: f32, priority: f32) -> usize {
        let mut p = Particle::new(pos, vel, life);
        p.size0 = size0;
        p.size1 = size1;
        p.size_pow = 2.0;
        p.color0 = [albedo[0], albedo[1], albedo[2], alpha];
        p.color1 = p.color0;
        p.rotation = self.rng.range(0.0, TAU);
        p.spin = self.rng.range(-0.45, 0.45);
        p.drag = drag;
        p.ay = lift;
        p.wind_weight = wind;
        p.density = density;
        p.fade_in = 0.05;
        p.priority = priority;
        self.spawn(p);
        self.particles.len() - 1
    }

    fn set_heat(&mut self, idx: usize, heat0: f32, tau: f32) {
        if let Some(p) = self.particles.get_mut(idx) {
            p.heat0 = heat0;
            p.heat_tau = tau;
        }
    }

    /// Thin incandescent streak: bounces off `floor`, cools from `t_hot` to `t_cold` over its life.
    fn spark(&mut self, pos: Vec3, vel: Vec3, life: f32, floor: Option<Plane>, t_hot: f32) {
        let mut p = Particle::new(pos, vel, life);
        p.kind = ParticleKind::Stretched;
        p.streak = true;
        p.lit = false;
        p.size0 = self.rng.range(0.004, 0.008); // millimetres: the shader's thin-line rule keeps it visible
        p.size1 = p.size0 * 0.6;
        p.size_pow = 1.0;
        p.drag = 0.55;
        p.ay = -9.81;
        p.t_hot = t_hot * self.rng.range(0.9, 1.05);
        p.t_cold = 1050.0;
        p.floor = floor;
        p.restitution = self.rng.range(0.28, 0.42);
        p.bounces = if floor.is_some() { 1 + self.rng.chance(0.25) as u8 } else { 0 };
        p.priority = PRI_SPARK;
        self.spawn(p);
    }

    /// Solid lit debris chip: small, dark, tumbling, falls under gravity, bounces on `floor`, then lies there.
    #[allow(clippy::too_many_arguments)]
    fn chip(&mut self, pos: Vec3, vel: Vec3, size: f32, aspect: f32, albedo: [f32; 3], life: f32, floor: Option<Plane>) -> usize {
        let mut p = Particle::new(pos, vel, life);
        p.shape = 2;
        p.size0 = size;
        p.size1 = size;
        p.size_pow = 1.0;
        p.aspect = aspect;
        p.color0 = [albedo[0], albedo[1], albedo[2], 1.0];
        p.color1 = p.color0;
        p.rotation = self.rng.range(0.0, TAU);
        p.spin = self.rng.range(-14.0, 14.0);
        p.drag = 0.25;
        p.ay = -9.81;
        p.floor = floor;
        p.restitution = 0.32;
        p.bounces = 2;
        p.softness = 0.0;
        p.priority = PRI_DEBRIS;
        self.spawn(p);
        self.particles.len() - 1
    }

    /// Additive emissive sprite (flash / glow / ring). `shape`: 1 glow dot, 3 irregular flash, 4 ring.
    fn glow(&mut self, pos: Vec3, size0: f32, size1: f32, life: f32, color: [f32; 3], shape: u8) {
        let mut p = Particle::new(pos, Vec3::ZERO, life);
        p.kind = ParticleKind::Additive;
        p.shape = shape;
        p.lit = false;
        p.size0 = size0;
        p.size1 = size1;
        p.size_pow = 1.0;
        p.color0 = [color[0], color[1], color[2], 1.0];
        p.color1 = p.color0;
        p.rotation = self.rng.range(0.0, TAU);
        p.drag = 0.0;
        p.softness = (size0.max(size1) * 0.45).max(0.05);
        p.priority = PRI_EXPLOSION;
        self.spawn(p);
    }

    /// A fixed segment (tracer, beam, muzzle jet): additive, thin, bright.
    fn segment(&mut self, from: Vec3, to: Vec3, width: f32, color: [f32; 4], life: f32, priority: f32) {
        let d = to - from;
        let len = d.length();
        if len < 0.005 {
            return;
        }
        let mut p = Particle::new((from + to) * 0.5, Vec3::ZERO, life);
        p.kind = ParticleKind::Stretched;
        p.lit = false;
        p.size0 = width;
        p.size1 = width * 0.6;
        p.size_pow = 1.0;
        p.color0 = color;
        p.color1 = [color[0], color[1], color[2], color[3]];
        p.seg = Some((d / len, len));
        p.priority = priority;
        self.spawn(p);
    }

    fn ground_plane(y: f32) -> Plane {
        Plane { n: Vec3::Y, d: y }
    }

    fn surface_plane(pos: Vec3, n: Vec3) -> Plane {
        Plane { n, d: n.dot(pos) }
    }

    /// A random direction in a cone of half-angle `half` (radians) around `axis`.
    fn cone(&mut self, axis: Vec3, half: f32) -> Vec3 {
        let a = axis.normalize_or_zero();
        let up = if a.y.abs() > 0.95 { Vec3::X } else { Vec3::Y };
        let r = a.cross(up).normalize_or_zero();
        let u = a.cross(r);
        let ang = self.rng.range(0.0, TAU);
        let spread = half * self.rng.f32().sqrt();
        (a * spread.cos() + (r * ang.cos() + u * ang.sin()) * spread.sin()).normalize_or_zero()
    }

    #[allow(clippy::too_many_arguments)]
    fn decal_for(&mut self, pos: Vec3, normal: Vec3, surface: SurfaceKind, kind: DecalKind, size: f32, color: [f32; 4], max_age: f32, fade_time: f32) {
        let n = if normal.length_squared() > 1e-6 { normal.normalize() } else { Vec3::Y };
        // Right-handed orthonormal basis (right, up, n) with right x up == n (determinant +1), so
        // `Quat::from_mat3` gets a genuine rotation, never a reflection. Local -Z (= -n) is the projection
        // direction, pointing INTO the surface from outside, matching `Decal::transform`'s contract.
        let up_guess = if n.dot(Vec3::Y).abs() > 0.95 { Vec3::X } else { Vec3::Y };
        let right = up_guess.cross(n).normalize_or_zero();
        let up = n.cross(right);
        let rot = glam::Mat3::from_cols(right, up, n);
        let seed = self.rng.next_u32();
        let transform = glam::Mat4::from_scale_rotation_translation(Vec3::new(size, size, if size > 1.0 { 0.9 } else { size.max(0.2) }), glam::Quat::from_mat3(&rot), pos + n * 0.01);
        self.push_decal(Decal { transform, color, kind, fade: 1.0, seed, surface }, max_age, fade_time);
    }

    // ------------------------------------------------------------------------------------------ event handling

    /// Feed one tick's events. `snap` is the snapshot taken AFTER the tick that produced them.
    pub fn on_events(&mut self, events: &[GameEvent], snap: &Snapshot) {
        let wind = snap.wind;
        for ev in events {
            self.handle_event(*ev, wind);
        }
    }

    fn handle_event(&mut self, ev: GameEvent, wind: Vec2) {
        use GameEvent::*;
        match ev {
            WeaponFired { weapon, muzzle, dir } => self.muzzle(muzzle, dir, weapon_flash_color(weapon), if weapon == WeaponKind::Scattergun { 1.7 } else if weapon == WeaponKind::Launcher { 1.4 } else { 1.0 }, wind),
            Tracer { kind, from, to, hit: _ } => {
                // The bullet is instant; the tracer is cosmetic: a bright thin streak, brightest at the far end.
                let len = (to - from).length();
                let from2 = from + (to - from).normalize_or_zero() * len.min(0.5);
                self.segment(from2, to, 0.014, tracer_color(kind), 0.06, PRI_SPARK);
            }
            Impact { kind, pos, normal, surface, target: _, strength } => self.impact(kind, pos, normal, surface, strength),
            DryFire { .. } => {}
            ReloadStart { .. } | ReloadEnd { .. } | WeaponSwitch { .. } => {}
            GravGrab { .. } | GravRelease { .. } => {}
            GravShockwave { pos, dir } => {
                // A visible pressure ring: a fast outward dust sheet plus a pale ring of glow motes.
                for i in 0..14 {
                    let a = i as f32 / 14.0 * TAU + self.rng.range(-0.1, 0.1);
                    let radial = Vec3::new(a.cos(), 0.1, a.sin());
                    let v = (radial + dir * 0.35).normalize_or_zero() * self.rng.range(5.0, 9.0);
                    self.puff(pos, v, 0.3, 1.3, 1.1, [0.62, 0.66, 0.7], 0.22, 0.6, 3.0, 0.1, 0.3, PRI_DUST);
                    let g = self.rng.range(0.0, 1.0);
                    self.glow(pos + radial * 0.3, 0.05 + 0.04 * g, 0.02, 0.18, [30.0, 55.0, 90.0], 1);
                }
                self.push_light(pos, [0.7, 0.85, 1.0], 60.0, 0.08, 0.0, 0.0, 7.0, 0.3);
            }
            HitConfirm { .. } => {}
            ProjectileFired { .. } => {}
            ProjectileBounce { kind, pos, normal, surface, speed } => {
                let n = if normal.length_squared() > 1e-6 { normal.normalize() } else { Vec3::Y };
                let count = (speed / 4.0).clamp(1.0, 4.0) as u32;
                let tint = surface_dust_tint(surface);
                for _ in 0..count {
                    let v = n * self.rng.range(0.4, 1.3) + self.rng.in_sphere() * 0.5;
                    let s = self.rng.range(0.08, 0.16);
                    self.puff(pos + n * 0.05, v, s, s * 3.0, 0.9, tint, 0.3, 0.6, 2.0, 0.2, 0.8, PRI_DUST);
                }
                if kind == ProjectileKind::PlasmaBolt || surface == SurfaceKind::Metal {
                    let plane = Self::surface_plane(pos, n);
                    for _ in 0..5 {
                        let v = n * self.rng.range(1.5, 4.0) + self.rng.in_sphere() * 1.5;
                        let _r1 = self.rng.range(0.25, 0.5);
                        self.spark(pos + n * 0.02, v, _r1, Some(plane), 2700.0);
                    }
                }
            }
            Explosion { pos, radius, strength, surface } => self.explosion(pos, radius, strength, surface),
            Collision { pos, normal, surface_a, surface_b, impulse, rel_speed: _ } => {
                let n = if normal.length_squared() > 1e-6 { normal.normalize() } else { Vec3::Y };
                let surf = if surface_a == SurfaceKind::Metal { surface_b } else { surface_a };
                let scale = (impulse / 400.0).clamp(0.15, 1.6).sqrt();
                let tint = surface_dust_tint(surf);
                self.puff(pos + n * 0.05, n * 0.5, 0.1 * scale, 0.45 * scale, 0.9, tint, 0.3, 0.6, 2.0, 0.2, 0.8, PRI_DUST);
                if surface_a == SurfaceKind::Metal && surface_b == SurfaceKind::Metal && scale > 0.6 {
                    let plane = Self::surface_plane(pos, n);
                    for _ in 0..4 {
                        let v = n * self.rng.range(1.0, 3.0) + self.rng.in_sphere();
                        let _r2 = self.rng.range(0.2, 0.4);
                        self.spark(pos, v, _r2, Some(plane), 2500.0);
                    }
                }
            }
            PropBroken { pos, surface, .. } => {
                // A broken crate is not on fire: chips (not embers) and a dust burst.
                let tint = surface_dust_tint(surface);
                let floor = Self::ground_plane(pos.y - 0.3);
                for _ in 0..10 {
                    let v = self.rng.in_sphere() * self.rng.range(1.5, 4.0) + Vec3::Y * 1.5;
                    let c = scale3(tint, self.rng.range(0.35, 0.7));
                    let s = self.rng.range(0.025, 0.07);
                    let asp = if surface == SurfaceKind::Wood { self.rng.range(1.5, 4.5) } else { 1.0 };
                    let _r3 = self.rng.range(2.0, 3.2);
                    self.chip(pos, v, s, asp, c, _r3, Some(floor));
                }
                for _ in 0..3 {
                    let v = self.rng.in_sphere() * 0.8 + Vec3::Y * 0.5;
                    self.puff(pos + Vec3::Y * 0.1, v, 0.3, 1.1, 1.8, tint, 0.34, 0.7, 1.8, 0.15, 0.8, PRI_DUST);
                }
            }
            Spawned { pos } => self.shimmer(pos, true),
            Deleted { pos } => self.shimmer(pos, false),
            Footstep { pos, surface, speed, crouched } => {
                if surface == SurfaceKind::Sand {
                    let scale = if crouched { 0.4 } else { (speed / 4.0).clamp(0.3, 1.2) };
                    let jitter = self.rng.in_sphere() * 0.1;
                    self.puff(pos + Vec3::Y * 0.04, Vec3::new(0.0, 0.3, 0.0) + jitter, 0.1 * scale, 0.42 * scale, 0.8, SAND_TINT, 0.22, 0.55, 2.0, 0.2, 0.9, PRI_DUST);
                }
            }
            Jump { .. } => {}
            Land { pos, surface, speed } => {
                if surface == SurfaceKind::Sand {
                    let scale = (speed / 5.0).clamp(0.5, 2.0);
                    for _ in 0..4 {
                        let a = self.rng.range(0.0, TAU);
                        let v = Vec3::new(a.cos(), 0.15, a.sin()) * self.rng.range(1.0, 2.5) * scale;
                        self.puff(pos + Vec3::Y * 0.05, v, 0.12, 0.5 * scale, 1.0, SAND_TINT, 0.26, 0.55, 2.4, 0.2, 0.9, PRI_DUST);
                    }
                }
            }
            SlideStart { pos, surface } => {
                if matches!(surface, SurfaceKind::Sand | SurfaceKind::Rock) {
                    self.puff(pos + Vec3::Y * 0.05, Vec3::new(0.0, 0.2, 0.0), 0.15, 0.55, 0.9, surface_dust_tint(surface), 0.26, 0.55, 2.0, 0.2, 0.9, PRI_DUST);
                }
            }
            SlideEnd => {}
            PlayerHurt { .. } | ShieldRechargeStart | PlayerDied | PlayerRespawned { .. } => {}
            EnemySpawned { pos, .. } => self.shimmer(pos, true),
            EnemyAlert { pos, .. } => {
                self.glow(pos + Vec3::Y * 0.3, 0.3, 0.2, 0.25, [60.0, 32.0, 6.0], 1);
                self.push_light(pos + Vec3::Y * 0.3, [1.0, 0.6, 0.15], 15.0, 0.0, 0.0, 0.0, 5.0, 0.25);
            }
            EnemyLostTarget { .. } => {}
            EnemyShot { kind, muzzle, dir, .. } => {
                let color = match kind {
                    EnemyKind::Wasp => [60.0, 190.0, 210.0],
                    EnemyKind::Tick => [230.0, 130.0, 50.0],
                    EnemyKind::Sentry => [240.0, 70.0, 45.0],
                };
                self.muzzle(muzzle, dir, color, 0.8, wind);
            }
            EnemyStep { kind, pos, surface } => {
                if kind == EnemyKind::Tick {
                    let scale: f32 = if matches!(surface, SurfaceKind::Sand) { 1.0 } else { 0.35 };
                    self.puff(pos + Vec3::Y * 0.04, Vec3::new(0.0, 0.2, 0.0), 0.08, 0.3 * scale.max(0.3), 0.7, surface_dust_tint(surface), 0.24, 0.5, 2.0, 0.2, 0.9, PRI_DUST);
                }
            }
            EnemyWindup { pos, lead, .. } => {
                self.push_light(pos + Vec3::Y * 0.5, [1.0, 0.25, 0.15], 0.5, 0.0, 25.0, 0.0, 4.0, lead.max(0.1));
            }
            EnemyHurt { pos, amount, .. } => {
                let n = (amount / 12.0).clamp(2.0, 7.0) as u32;
                for _ in 0..n {
                    let v = self.rng.unit_sphere() * self.rng.range(3.0, 9.0);
                    let _r4 = self.rng.range(0.2, 0.5);
                    self.spark(pos, v, _r4, None, 2700.0);
                }
                self.puff(pos, Vec3::Y * 0.5, 0.08, 0.35, 0.9, [0.1, 0.1, 0.11], 0.3, 0.7, 1.4, 0.5, 0.9, PRI_SMOKE);
            }
            EnemyDied { pos, .. } => self.machine_death(pos),
            UiDeny => {}
        }
    }

    fn shimmer(&mut self, pos: Vec3, appearing: bool) {
        let color = [20.0, 50.0, 46.0];
        for i in 0..12 {
            let a = i as f32 / 12.0 * TAU;
            let r = Vec3::new(a.cos(), 0.0, a.sin()) * 0.4;
            let (from, vel) = if appearing { (pos + r + Vec3::Y * 0.9, -r * 2.0 - Vec3::Y * 1.0) } else { (pos + Vec3::Y * 0.3, r * 2.0 + Vec3::Y * 1.5) };
            self.glow(from, 0.07, 0.025, 0.35, color, 1);
            let n = self.particles.len() - 1;
            self.particles[n].vel = vel;
            self.particles[n].drag = 1.5;
        }
        self.push_light(pos + Vec3::Y * 0.4, [0.5, 1.0, 0.9], 8.0, 0.0, 0.0, 0.0, 3.0, 0.3);
    }

    // ------------------------------------------------------------------------------------------ muzzle

    /// An irregular flash card, two or three forward jets, a few fast sparks, a matching short light, and a thin
    /// grey wisp of barrel smoke whose density follows how much has been fired lately.
    fn muzzle(&mut self, pos: Vec3, dir: Vec3, color: [f32; 3], big: f32, wind: Vec2) {
        let dir = dir.normalize_or_zero();
        self.barrel_heat = (self.barrel_heat + 1.0).min(14.0);
        self.glow(pos + dir * 0.07, 0.15 * big, 0.22 * big, 0.034, color, 3);
        if self.rng.chance(0.7) {
            self.glow(pos + dir * 0.02, 0.09 * big, 0.14 * big, 0.03, scale3(color, 1.4), 1);
        }
        let jets = if big > 1.2 { 5 } else { 2 + self.rng.chance(0.5) as u32 };
        for _ in 0..jets {
            let d = self.cone(dir, 0.22);
            let len = self.rng.range(0.28, 0.7) * big;
            self.segment(pos + d * 0.03, pos + d * (0.03 + len), 0.045, [color[0] * 1.2, color[1] * 1.2, color[2] * 1.2, 1.0], 0.03, PRI_SPARK);
        }
        for _ in 0..(3 + big as u32 * 2) {
            let d = self.cone(dir, 0.35);
            let speed = self.rng.range(8.0, 22.0);
            let _r5 = self.rng.range(0.1, 0.3);
            self.spark(pos + dir * 0.05, d * speed, _r5, None, 2600.0);
        }
        let cn = color[0].max(color[1]).max(color[2]);
        self.push_light(pos + dir * 0.3, [color[0] / cn, color[1] / cn, color[2] / cn], 28.0 * big, 0.016, 0.0, 0.0, 7.0, 0.06);
        // Barrel smoke: thin grey wisp; thicker the longer the burst has gone on.
        let thick = 0.06 + 0.013 * self.barrel_heat;
        let drift = dir * 1.5 + Vec3::new(wind.x, 0.4, wind.y) * 0.25;
        let s0 = self.rng.range(0.04, 0.07) * big;
        let life = self.rng.range(1.0, 1.6);
        self.puff(pos + dir * 0.08, drift, s0, 0.3 * big, life, [0.42, 0.43, 0.45], thick, 0.55, 1.3, 0.22, 0.9, PRI_SMOKE);
    }

    // ------------------------------------------------------------------------------------------ impacts

    fn impact(&mut self, kind: ImpactKind, pos: Vec3, normal: Vec3, surface: SurfaceKind, strength: f32) {
        let n = if normal.length_squared() > 1e-6 { normal.normalize() } else { Vec3::Y };
        let s = strength.clamp(0.4, 2.5);
        let plane = Self::surface_plane(pos, n);
        let p0 = pos + n * 0.012;
        if kind == ImpactKind::Plasma {
            self.glow(p0 + n * 0.04, 0.35 * s, 0.5 * s, 0.06, [40.0, 190.0, 170.0], 3);
            for _ in 0..10 {
                let d = self.cone(n, 1.1);
                let _r6 = self.rng.range(3.0, 10.0);
                let _r7 = self.rng.range(0.15, 0.35);
                self.spark(p0, d * _r6, _r7, Some(plane), 4500.0);
            }
            self.push_light(pos + n * 0.3, [0.35, 1.0, 0.9], 30.0 * s, 0.04, 0.0, 0.0, 5.0, 0.18);
            self.puff(p0, n * 0.4 + Vec3::Y * 0.3, 0.08, 0.4, 0.8, [0.3, 0.32, 0.34], 0.2, 0.6, 1.5, 0.3, 0.9, PRI_SMOKE);
            self.decal_for(pos, n, surface, DecalKind::PlasmaBurn, 0.26 * s, [0.8, 1.3, 1.3, 1.0], 25.0, 8.0);
            return;
        }
        match surface {
            SurfaceKind::Metal | SurfaceKind::Machine => {
                let machine = surface == SurfaceKind::Machine;
                let count = if machine { 7 } else { (7.0 * s) as u32 + 7 };
                for _ in 0..count {
                    let d = self.cone(n, 0.95);
                    let speed = self.rng.range(4.0, 14.0);
                    let life = self.rng.range(0.3, 0.7);
                    self.spark(p0, d * speed, life, Some(plane), 3000.0);
                }
                // hot spot at the strike point: a brief bright dot and a tiny irregular flash
                self.glow(p0 + n * 0.01, 0.10 * s, 0.07 * s, 0.07, [380.0, 300.0, 170.0], 1);
                self.glow(p0 + n * 0.02, 0.07 * s, 0.1 * s, 0.035, [400.0, 340.0, 220.0], 3);
                self.push_light(pos + n * 0.2, [1.0, 0.75, 0.45], 1.2 * s, 0.03, 0.0, 0.0, 3.0, 0.1);
                self.puff(p0, n * 0.35 + Vec3::Y * 0.25, 0.05, 0.28, 1.0, [0.4, 0.4, 0.42], 0.20, 0.5, 1.3, 0.3, 0.9, PRI_SMOKE);
                if !machine {
                    self.decal_for(pos, n, surface, DecalKind::BulletHole, 0.2 * s, [1.0; 4], 60.0, 15.0);
                }
            }
            SurfaceKind::Wood => {
                for _ in 0..8 {
                    let d = self.cone(n, 1.0);
                    let v = d * self.rng.range(1.2, 4.5);
                    let c = [self.rng.range(0.34, 0.5), self.rng.range(0.22, 0.34), self.rng.range(0.12, 0.2)];
                    let asp = self.rng.range(3.0, 7.0);
                    let _r8 = self.rng.range(0.006, 0.011);
                    let _r9 = self.rng.range(0.6, 1.2);
                    self.chip(p0, v, _r8, asp, c, _r9, Some(plane));
                }
                let tint = [0.55, 0.44, 0.3];
                for _ in 0..2 {
                    let v = n * self.rng.range(0.5, 1.2) + Vec3::Y * 0.3 + self.rng.in_sphere() * 0.3;
                    let _r10 = self.rng.range(0.9, 1.4);
                    self.puff(p0, v, 0.06, 0.32, _r10, tint, 0.34, 0.6, 1.8, 0.2, 0.9, PRI_DUST);
                }
                self.decal_for(pos, n, surface, DecalKind::BulletHole, 0.15 * s, [1.0; 4], 70.0, 15.0);
            }
            SurfaceKind::Sand => {
                // A tall, narrow plume (several puffs launched at different speeds so the column stretches) and a
                // fan of grains.
                for i in 0..8 {
                    let up = 0.6 + i as f32 * 0.3 + self.rng.range(-0.1, 0.1);
                    let v = n * up * (1.0 + 0.4 * s) + self.rng.in_sphere() * 0.25;
                    let s0 = 0.07 + 0.012 * i as f32;
                    let life = self.rng.range(1.1, 1.8);
                    self.puff(p0, v, s0 * 1.4, 0.5 + 0.07 * i as f32, life, SAND_TINT, 0.62, 0.9, 1.6, 0.18, 0.9, PRI_DUST);
                }
                let side = self.rng.range(0.9, 1.3);
                self.puff(p0, n * 0.4, 0.3, 1.0 * side, 2.0, SAND_TINT, 0.6, 0.9, 2.2, 0.15, 0.9, PRI_DUST);
                for _ in 0..16 {
                    let d = self.cone(n, 0.9);
                    let c = scale3(SAND_TINT, self.rng.range(0.5, 0.8));
                    let _r11 = self.rng.range(1.5, 5.5);
                    let _r12 = self.rng.range(0.004, 0.009);
                    let _r13 = self.rng.range(0.6, 1.0);
                    self.chip(p0, d * _r11, _r12, 1.0, c, _r13, Some(plane));
                }
                self.decal_for(pos, n, surface, DecalKind::BulletHole, 0.22 * s, [1.0; 4], 20.0, 12.0);
            }
            _ => {
                // Concrete / rock / rubber / default: a pale dust puff that hangs and drifts, plus dark chips.
                let tint = surface_dust_tint(surface);
                let v = n * self.rng.range(0.5, 0.9) + self.rng.in_sphere() * 0.2;
                let _r14 = self.rng.range(1.5, 2.2);
                self.puff(p0, v, 0.12 * s, 0.6 * s.sqrt(), _r14, tint, 0.40, 0.7, 1.4, 0.16, 0.9, PRI_DUST);
                for _ in 0..2 {
                    let v = n * self.rng.range(0.3, 1.2) + self.rng.in_sphere() * 0.5;
                    let _r15 = self.rng.range(1.0, 1.5);
                    self.puff(p0, v, 0.07, 0.30, _r15, tint, 0.30, 0.6, 1.6, 0.2, 0.9, PRI_DUST);
                }
                let chips = if kind == ImpactKind::Blunt { 4 } else { 8 };
                for _ in 0..chips {
                    let d = self.cone(n, 1.1);
                    let c = scale3(tint, self.rng.range(0.28, 0.55));
                    let _r16 = self.rng.range(1.2, 5.0);
                    let _r17 = self.rng.range(0.006, 0.016);
                    let _r18 = self.rng.range(0.7, 1.2);
                    self.chip(p0, d * _r16, _r17, 1.0, c, _r18, Some(plane));
                }
                if self.rng.chance(0.25) {
                    for _ in 0..3 {
                        let d = self.cone(n, 0.9);
                        let _r19 = self.rng.range(3.0, 8.0);
                        let _r20 = self.rng.range(0.15, 0.35);
                        self.spark(p0, d * _r19, _r20, Some(plane), 2800.0);
                    }
                }
                if kind != ImpactKind::Blunt {
                    self.decal_for(pos, n, surface, DecalKind::BulletHole, 0.2 * s, [1.0; 4], 90.0, 20.0);
                }
            }
        }
    }

    // ------------------------------------------------------------------------------------------ explosion

    fn explosion(&mut self, pos: Vec3, radius: f32, strength: f32, surface: SurfaceKind) {
        let s = strength.clamp(0.3, 3.0);
        let k = s.sqrt();
        let barrel = s > 1.25;
        // Chain-reaction LOD: later blasts of a salvo get a thinner cloud of sparks / puffs.
        let thin = (1.0 / (1.0 + 0.35 * self.blast_load)).clamp(0.22, 1.0);
        self.blast_load += s;
        let ground_y = pos.y - if barrel { 0.45 } else { 0.12 };
        let floor = Self::ground_plane(ground_y);
        let tint = surface_dust_tint(surface);
        let soot: f32 = if barrel { 0.032 } else { 0.07 };
        let centre = Vec3::new(pos.x, ground_y + 0.5 * k, pos.z);

        // ---- light: a hard flash that is gone in 0.15 s, and the fireball's slower orange glow
        self.push_light(centre, [1.0, 0.80, 0.55], 330.0 * s, 0.045, 0.0, 0.0, (radius * 2.6).max(10.0), 0.3);
        self.push_light(centre + Vec3::Y * 0.8 * k, [1.0, 0.52, 0.20], 55.0 * s, if barrel { 1.0 } else { 0.26 }, 0.0, 0.2, (radius * 2.0).max(8.0), if barrel { 4.5 } else { 1.4 });

        // ---- stage 1: flash, one or two frames
        let fc = centre + Vec3::Y * 0.5 * k;
        self.glow(fc, 3.4 * k, 5.2 * k, 0.05, scale3(blackbody(4800.0), 330.0), 3);
        self.glow(fc, 1.8 * k, 3.4 * k, 0.10, scale3(blackbody(3300.0), 150.0), 1);

        // ---- stage 2: fireball. Short-lived, fast-expanding hot puffs; they cool to nothing within ~0.4 s.
        let n_fire = (((12.0 * k) as usize).max(9) as f32 * thin).ceil() as usize;
        for _ in 0..n_fire {
            let mut d = self.rng.unit_sphere();
            d.y = d.y.abs() * 0.75 + 0.2;
            let d = d.normalize_or_zero();
            let speed = self.rng.range(2.5, 8.0) * k.sqrt();
            let start = centre + d * 0.25 * k * self.rng.range(0.2, 1.0);
            let s0 = self.rng.range(0.5, 0.9) * k;
            let s1 = self.rng.range(1.9, 2.7) * k;
            let life = self.rng.range(0.9, 1.5) * if barrel { 1.5 } else { 1.0 };
            let i = self.puff(start, d * speed, s0, s1, life, [soot * 1.4; 3], 0.9, 1.6, 2.8, 1.0, 0.45, PRI_EXPLOSION);
            self.particles[i].size_pow = 3.0;
            let hot = self.rng.range(1.0, 1.22);
            let tau = self.rng.range(0.13, 0.20) * if barrel { 1.6 } else { 1.0 };
            self.set_heat(i, hot, tau);
        }
        // a persistent hot core that glows a little longer
        for _ in 0..4 {
            let d = self.rng.unit_sphere() * 0.3 * k;
            let i = self.puff(centre + d, Vec3::new(0.0, 1.5, 0.0) + d * 3.0, 0.5 * k, 1.6 * k, 1.4, [soot; 3], 0.8, 1.3, 2.2, 1.5, 0.4, PRI_EXPLOSION);
            self.particles[i].size_pow = 3.0;
            self.set_heat(i, 1.05, 0.32 * if barrel { 1.6 } else { 1.0 });
        }

        // ---- stage 3: the dark smoke body: puffs that start inside the fireball, rise, shear in the wind, linger
        let n_smoke = (((9.0 * k) as usize).max(7) as f32 * thin).ceil() as usize;
        let long = if barrel { 1.5 } else { 1.0 };
        let soot_col = [soot, soot * 0.99, soot * 0.97];
        for _ in 0..n_smoke {
            let d = self.rng.in_sphere();
            let start = centre + Vec3::new(d.x * 0.9 * k, self.rng.range(0.1, 1.7) * k, d.z * 0.9 * k);
            let up = self.rng.range(1.2, 3.8) * k.sqrt();
            let v = Vec3::new(d.x * 2.0, up, d.z * 2.0);
            let s0 = self.rng.range(0.8, 1.3) * k;
            let s1 = self.rng.range(3.4, 5.4) * k.sqrt() * (0.9 + 0.2 * long);
            let life = self.rng.range(5.0, 8.0) * long;
            let i = self.puff(start, v, s0, s1, life, soot_col, 0.8, 1.1, 0.9, 0.4, 1.0, PRI_EXPLOSION);
            self.particles[i].size_pow = 1.6;
            self.particles[i].fade_in = 0.12;
            self.set_heat(i, 0.65, 0.5); // embers inside the column glow for the first moments
        }
        // a few more, lower and wider: the skirt of the column
        for _ in 0..(n_smoke / 3) {
            let a = self.rng.range(0.0, TAU);
            let rr = self.rng.range(0.3, 2.0) * k;
            let start = Vec3::new(pos.x + a.cos() * rr, ground_y + self.rng.range(0.4, 1.4), pos.z + a.sin() * rr);
            let v = Vec3::new(a.cos() * 1.5, self.rng.range(1.0, 3.0), a.sin() * 1.5);
            let _r21 = self.rng.range(2.6, 4.0);
            let _r22 = self.rng.range(4.5, 7.0);
            self.puff(start, v, 0.9 * k, _r21 * k, _r22 * long, [soot * 2.0; 3], 0.8, 1.0, 0.9, 0.4, 1.0, PRI_EXPLOSION);
        }
        // trickle: the column keeps feeding for a couple of seconds (barrels burn: flames and black smoke for much longer)
        self.smoke_sources.push(SmokeSource { pos: centre + Vec3::Y * 0.3, age: 0.0, life: if barrel { 9.0 } else { 2.4 }, rate: if barrel { 4.0 } else { 2.5 }, accum: 0.0, size: 1.0 * k, albedo: soot * 1.5, fire: false, rise: 4.0 });
        if barrel {
            self.smoke_sources.push(SmokeSource { pos: Vec3::new(pos.x, ground_y + 0.3, pos.z), age: 0.0, life: 5.5, rate: 14.0, accum: 0.0, size: 0.55, albedo: 0.03, fire: true, rise: 3.0 });
        }

        // ---- stage 4: ground dust ring, low and fast, expanding to several metres
        let n_ring = (((15.0 * k) as usize).max(11) as f32 * thin).ceil() as usize;
        for i in 0..n_ring {
            let a = (i as f32 + self.rng.range(-0.4, 0.4)) / n_ring as f32 * TAU;
            let dir = Vec3::new(a.cos(), 0.0, a.sin());
            let speed = self.rng.range(9.0, 15.0) * k.sqrt();
            let start = Vec3::new(pos.x, ground_y + 0.22, pos.z) + dir * 0.5;
            let v = dir * speed + Vec3::Y * self.rng.range(0.3, 1.4);
            let s0 = self.rng.range(0.8, 1.2) * k.sqrt();
            let s1 = self.rng.range(2.0, 3.0) * k;
            let c = scale3(tint, self.rng.range(0.9, 1.05));
            let _r23 = self.rng.range(1.8, 3.0);
            let j = self.puff(start, v, s0, s1, _r23, c, 0.5, 0.8, 2.8, 0.5, 0.6, PRI_DUST);
            self.particles[j].size_pow = 1.5;
        }
        // lifted dust that rises and then settles slowly
        for _ in 0..(((5.0 * k) * thin) as usize) {
            let a = self.rng.range(0.0, TAU);
            let rr = self.rng.range(0.5, 3.0 * k);
            let start = Vec3::new(pos.x + a.cos() * rr, ground_y + 0.3, pos.z + a.sin() * rr);
            let v = Vec3::new(a.cos() * 2.0, self.rng.range(1.5, 4.0), a.sin() * 2.0);
            let c = scale3(tint, 1.0);
            let _r24 = self.rng.range(2.2, 3.8);
            let _r25 = self.rng.range(3.5, 6.0);
            self.puff(start, v, 0.9, _r24 * k, _r25, c, 0.24, 0.6, 1.4, 0.0, 0.9, PRI_DUST);
        }

        // ---- stage 5: sparks, thin, very bright, gravity-arcing, bouncing once
        let n_spark = ((((75.0 * s) as usize).clamp(50, 220)) as f32 * thin).ceil() as usize;
        for _ in 0..n_spark {
            let mut d = self.rng.unit_sphere();
            d.y = d.y.abs() * 0.8 + 0.18;
            let d = d.normalize_or_zero();
            let speed = self.rng.range(7.0, 34.0) * k.sqrt();
            let _r26 = self.rng.range(0.7, 2.0);
            self.spark(centre + d * 0.2, d * speed, _r26, Some(floor), 3050.0);
        }

        // ---- stage 6: burning fragments with smoke trails, and dark chips
        for _ in 0..(((3.0 * k) * thin) as usize + 2) {
            let mut d = self.rng.unit_sphere();
            d.y = d.y.abs() * 0.7 + 0.3;
            let d = d.normalize_or_zero();
            let _r27 = self.rng.range(6.0, 16.0);
            let _r28 = self.rng.range(0.05, 0.09);
            let _r29 = self.rng.range(1.0, 2.0);
            let _r30 = self.rng.range(1.6, 2.6);
            let i = self.chip(centre, d * _r27, _r28, _r29, [0.06, 0.055, 0.05], _r30, Some(floor));
            self.particles[i].heat0 = 1.0;
            self.particles[i].heat_tau = 0.8;
            self.particles[i].drag = 0.12;
            self.particles[i].trail = Some(Trail { rate: 8.0, accum: 0.0, size: 0.26, life: 1.1, albedo: 0.14, alpha: 0.32, embers: true });
        }
        for _ in 0..(((20.0 * k) * thin) as usize) {
            let mut d = self.rng.unit_sphere();
            d.y = d.y.abs() * 0.8 + 0.2;
            let d = d.normalize_or_zero();
            let c = scale3(tint, self.rng.range(0.25, 0.5));
            let _r31 = self.rng.range(3.0, 13.0);
            let _r32 = self.rng.range(0.02, 0.05);
            let _r33 = self.rng.range(3.0, 4.2);
            self.chip(centre, d * _r31, _r32, 1.0, c, _r33, Some(floor));
        }

        // ---- scorch: an irregular soot stain that STAYS (fades only over its last two minutes of an hour)
        let size = ((radius * 0.8).clamp(2.6, 4.6) * k.min(1.4)).clamp(2.6, 5.6);
        self.decal_for(Vec3::new(pos.x, ground_y, pos.z), Vec3::Y, surface, DecalKind::Scorch, size, [1.0; 4], 3600.0, 120.0);
    }

    fn machine_death(&mut self, pos: Vec3) {
        let floor = Self::ground_plane(pos.y - 0.4);
        for _ in 0..22 {
            let mut d = self.rng.unit_sphere();
            d.y = d.y.abs() * 0.8 + 0.1;
            let speed = self.rng.range(4.0, 15.0);
            let _r34 = self.rng.range(0.4, 1.0);
            self.spark(pos, d.normalize_or_zero() * speed, _r34, Some(floor), 2900.0);
        }
        self.glow(pos, 1.4, 2.2, 0.05, scale3(blackbody(4200.0), 220.0), 3);
        for _ in 0..4 {
            let d = self.rng.in_sphere() * 0.3;
            let i = self.puff(pos + d, d * 3.0 + Vec3::Y * 1.0, 0.35, 1.2, 0.9, [0.06; 3], 0.8, 1.3, 2.5, 1.0, 0.5, PRI_EXPLOSION);
            self.particles[i].size_pow = 3.0;
            self.set_heat(i, 1.0, 0.17);
        }
        for _ in 0..5 {
            let d = self.rng.in_sphere();
            let _r35 = self.rng.range(1.6, 2.4);
            let _r36 = self.rng.range(3.0, 4.5);
            self.puff(pos + d * 0.2, Vec3::new(d.x, 1.5 + d.y, d.z), 0.45, _r35, _r36, [0.07; 3], 0.8, 1.2, 0.9, 0.5, 1.0, PRI_EXPLOSION);
        }
        self.smoke_sources.push(SmokeSource { pos, age: 0.0, life: 3.5, rate: 4.0, accum: 0.0, size: 0.5, albedo: 0.08, fire: false, rise: 2.2 });
        self.push_light(pos, [1.0, 0.6, 0.3], 90.0, 0.08, 0.0, 0.0, 6.0, 0.4);
    }

    // ------------------------------------------------------------------------------------------ per-frame

    /// Advance one render frame. `snap` provides beams (for continuous laser/tether visuals), entity poses (for
    /// the plasma-bolt trail) and the player state (for the slide trail).
    pub fn update(&mut self, dt: f32, snap: &Snapshot) {
        self.time += dt;
        self.barrel_heat = (self.barrel_heat - 0.35 * dt).max(0.0);
        self.blast_load *= (-dt / 1.5).exp();
        let wind = snap.wind;
        let wind3 = Vec3::new(wind.x, 0.0, wind.y);
        let mut spawns: Vec<Particle> = Vec::new();

        let mut i = 0;
        while i < self.particles.len() {
            let dead = {
                let p = &mut self.particles[i];
                p.age += dt;
                if p.age >= p.life {
                    true
                } else {
                    if !p.resting {
                        p.vel.y += p.ay * dt;
                        // Wind (with shear: stronger higher above the origin) and drag relax the velocity towards it.
                        let h = (p.pos.y - p.y0).max(0.0);
                        let shear = 0.35 + 0.65 * (h / 7.0).clamp(0.0, 1.0);
                        let target = wind3 * (p.wind_weight * shear);
                        let k = 1.0 - (-p.drag * dt).exp();
                        p.vel += (target - p.vel) * k;
                        p.pos += p.vel * dt;
                        p.rotation += p.spin * dt;
                        if let Some(pl) = p.floor {
                            let dist = p.pos.dot(pl.n) - pl.d;
                            if dist < 0.0 {
                                let vn = p.vel.dot(pl.n);
                                p.pos -= pl.n * dist;
                                if vn < 0.0 {
                                    if p.bounces > 0 && -vn > 1.0 {
                                        p.vel -= pl.n * vn * (1.0 + p.restitution);
                                        let vt = p.vel - pl.n * p.vel.dot(pl.n);
                                        p.vel -= vt * 0.3;
                                        p.bounces -= 1;
                                        p.spin *= 0.6;
                                    } else {
                                        p.vel = Vec3::ZERO;
                                        p.spin = 0.0;
                                        p.resting = true;
                                        p.trail = None;
                                        if p.shape == 2 {
                                            p.pos += pl.n * (p.size0 * 0.3);
                                        }
                                    }
                                }
                            }
                        }
                        if let Some(tr) = p.trail.as_mut() {
                            // `rate` is puffs per metre travelled, so a fast fragment leaves a continuous ribbon.
                            tr.accum += tr.rate * p.vel.length() * dt;
                            while tr.accum >= 1.0 {
                                tr.accum -= 1.0;
                                let mut sp = Particle::new(p.pos, Vec3::ZERO, tr.life);
                                sp.size0 = tr.size * 0.6;
                                sp.size1 = tr.size * 4.0;
                                sp.size_pow = 2.0;
                                sp.color0 = [tr.albedo, tr.albedo, tr.albedo * 0.95, tr.alpha];
                                sp.color1 = sp.color0;
                                sp.drag = 1.5;
                                sp.ay = 0.3;
                                sp.wind_weight = 0.9;
                                sp.density = 0.8;
                                sp.fade_in = 0.04;
                                sp.rotation = (p.seed % 628) as f32 * 0.01;
                                sp.spin = 0.2;
                                sp.priority = PRI_SMOKE;
                                spawns.push(sp);
                            }
                        }
                    }
                    false
                }
            };
            if dead {
                self.particles.swap_remove(i);
            } else {
                i += 1;
            }
        }
        for sp in spawns {
            self.spawn(sp);
        }

        // Scheduled puff trickles (explosion column, burning barrel flames, machine wreck).
        let mut si = 0;
        while si < self.smoke_sources.len() {
            let (pos, size, albedo, fire, rise, n_spawn, dead) = {
                let s = &mut self.smoke_sources[si];
                s.age += dt;
                s.accum += dt * s.rate;
                let mut n = 0;
                while s.accum >= 1.0 {
                    s.accum -= 1.0;
                    n += 1;
                }
                (s.pos, s.size, s.albedo, s.fire, s.rise, n, s.age >= s.life)
            };
            for _ in 0..n_spawn {
                let j = self.rng.in_sphere();
                if fire {
                    let v = Vec3::new(j.x * 0.4, self.rng.range(1.5, 3.0), j.z * 0.4);
                    let _r37 = self.rng.range(0.6, 1.0);
                    let idx = self.puff(pos + Vec3::new(j.x * 0.35, 0.0, j.z * 0.35), v, size * 0.6, size * 1.6, _r37, [albedo; 3], 0.7, 1.0, 1.5, 1.5, 0.7, PRI_SMOKE);
                    let _r38 = self.rng.range(0.75, 1.0);
                    self.set_heat(idx, _r38, 0.28);
                } else {
                    let v = Vec3::new(j.x * 0.6, rise * self.rng.range(0.6, 1.0) * 0.5, j.z * 0.6);
                    let life = self.rng.range(3.0, 5.0);
                    let _r39 = self.rng.range(2.4, 3.2);
                    let idx = self.puff(pos + j * 0.4, v, size * 0.7, size * _r39, life, [albedo; 3], 0.85, 1.15, 0.8, 0.5, 1.0, PRI_SMOKE);
                    self.particles[idx].fade_in = 0.15;
                }
            }
            if dead {
                self.smoke_sources.remove(si);
            } else {
                si += 1;
            }
        }

        // Decals: age/fade. Scorch marks have an hour-long life.
        for d in self.decals.iter_mut() {
            d.age += dt;
            let t = ((d.age - d.fade_start) / (d.max_age - d.fade_start).max(0.01)).clamp(0.0, 1.0);
            d.d.fade = 1.0 - t;
        }
        let mut k = 0;
        while k < self.decals.len() {
            if self.decals[k].age >= self.decals[k].max_age {
                self.decals.remove(k);
            } else {
                k += 1;
            }
        }

        // Transient lights: age out.
        self.lights.retain_mut(|l| {
            l.age += dt;
            l.age < l.life
        });

        // Continuous beams (laser / tether / fabricator ray): thin segments refreshed every frame from the snapshot.
        for b in &snap.beams {
            self.beam_visual(b);
        }

        // Plasma bolt glow + trail, following whichever entities are modelled as the plasma bolt.
        for e in &snap.entities {
            if matches!(e.model, Model::Part { assembly: "plasma_bolt", .. }) {
                self.plasma_bolt_trail(e.id, e.pos);
            }
        }

        // Slide trail: continuous dust while the player is sliding (approximated feet position).
        if snap.player.sliding && matches!(snap.player.ground_surface, SurfaceKind::Sand | SurfaceKind::Rock | SurfaceKind::Concrete) {
            let feet = snap.player.eye - Vec3::Y * 1.5;
            if self.rng.chance((dt * 14.0).min(1.0)) {
                self.puff(feet, -snap.player.vel * 0.1 + Vec3::Y * 0.2, 0.15, 0.5, 0.8, surface_dust_tint(snap.player.ground_surface), 0.26, 0.55, 2.0, 0.2, 0.9, PRI_DUST);
            }
        }

        self.rebuild_scratch();
    }

    fn beam_visual(&mut self, b: &BeamView) {
        let (color, width) = match b.kind {
            BeamKind::SentryLaser => ([2.0, 0.22, 0.14], 0.012),
            BeamKind::GravTether => ([0.7, 0.9, 1.2], 0.02),
            BeamKind::FabricatorRay => ([0.6, 2.2, 2.0], 0.018),
        };
        let gain = 60.0;
        let i = b.intensity;
        self.segment(b.from, b.to, width * (0.5 + i), [color[0] * gain * i, color[1] * gain * i, color[2] * gain * i, i], 1.0 / 60.0 * 1.5, PRI_AMBIENT);
        if b.kind == BeamKind::SentryLaser && self.rng.chance(0.3) {
            let t = self.rng.f32();
            let p = b.from + (b.to - b.from) * t + self.rng.in_sphere() * 0.1;
            self.glow(p, 0.03, 0.015, 0.15, [color[0] * 8.0, color[1] * 8.0, color[2] * 8.0], 1);
        }
    }

    fn plasma_bolt_trail(&mut self, id: EntityId, pos: Vec3) {
        if self.seen_bolts.insert(id.0) {
            self.push_light(pos, [0.6, 1.8, 1.6], 8.0, 0.0, 0.0, 0.0, 3.0, 1.0 / 30.0);
        }
        self.glow(pos, 0.12, 0.05, 0.12, [30.0, 110.0, 100.0], 1);
    }

    fn rebuild_scratch(&mut self) {
        self.sprite_scratch.clear();
        // Soft puffs that have all but faded out cost fill-rate and show nothing: leave them out.
        self.sprite_scratch.extend(self.particles.iter().filter(|p| !(p.kind == ParticleKind::Smoke && p.shape == 0 && p.t() > 0.5 && p.to_sprite().color[3] * p.density < 0.03)).map(Particle::to_sprite));
        self.decal_scratch.clear();
        self.decal_scratch.extend(self.decals.iter().map(|d| d.d));
    }

    /// Append effect lights to `out`, kilocandela (docs/WAVE3.md section 3).
    pub fn collect_lights(&self, out: &mut Vec<Light>) {
        for l in &self.lights {
            let t = (l.age / l.life).clamp(0.0, 1.0);
            let mut intensity = if l.tau > 0.0 { l.intensity0 * (-l.age / l.tau).exp() } else { l.intensity0 + (l.intensity1 - l.intensity0) * t };
            if l.flicker > 0.0 {
                let f = 0.5 * (self.time * 37.0 + l.phase).sin() + 0.5 * (self.time * 61.3 + l.phase * 1.7).sin();
                intensity *= 1.0 + l.flicker * f;
            }
            if intensity <= 0.01 {
                continue;
            }
            out.push(Light::point(l.pos, l.color, intensity, l.radius));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(fx: &mut FxSim, seconds: f32) {
        let snap = Snapshot::default();
        let mut t = 0.0;
        while t < seconds {
            fx.update(1.0 / 60.0, &snap);
            t += 1.0 / 60.0;
        }
    }

    fn explode(strength: f32) -> FxSim {
        let mut fx = FxSim::new(5);
        fx.on_events(&[GameEvent::Explosion { pos: Vec3::new(0.0, 0.1, -8.0), radius: 5.0, strength, surface: SurfaceKind::Concrete }], &Snapshot::default());
        fx.update(1.0 / 60.0, &Snapshot::default());
        fx
    }

    #[test]
    fn explosion_has_every_stage() {
        let fx = explode(1.0);
        let p = fx.particles();
        let soft = |s: &&ParticleSprite| s.kind == ParticleKind::Smoke && s.shape == 0;
        assert!(p.iter().filter(soft).any(|s| s.heat > 0.8), "no hot fireball puffs");
        assert!(p.iter().filter(soft).filter(|s| s.heat == 0.0).count() >= 15, "no dust / smoke body");
        let sparks = p.iter().filter(|s| s.kind == ParticleKind::Stretched).count();
        assert!(sparks >= 50, "only {sparks} sparks");
        assert!(p.iter().any(|s| s.shape == 2), "no debris chips");
        assert!(p.iter().any(|s| s.kind == ParticleKind::Additive && s.shape == 3), "no flash");
        let mut lights = Vec::new();
        fx.collect_lights(&mut lights);
        assert!(lights.len() >= 2 && lights[0].intensity > 200.0, "flash light missing: {lights:?}");
        assert_eq!(fx.live_decal_count(), 1);
    }

    #[test]
    fn fireball_cools_to_soot_and_smoke_lingers() {
        let mut fx = explode(1.0);
        run(&mut fx, 0.8);
        let hot = fx.particles().iter().filter(|s| s.kind == ParticleKind::Smoke && s.shape == 0 && s.heat > 0.3).count();
        assert!(hot <= 3, "{hot} puffs still glowing after 0.8 s");
        run(&mut fx, 3.2);
        let smoke = fx.particles().iter().filter(|s| s.kind == ParticleKind::Smoke && s.shape == 0 && s.color[3] > 0.1).count();
        assert!(smoke >= 6, "smoke gone after 4 s ({smoke})");
        run(&mut fx, 10.0);
        let left = fx.particles().iter().filter(|s| s.kind == ParticleKind::Smoke && s.shape == 0 && s.color[3] > 0.05).count();
        assert_eq!(left, 0, "smoke should have dissipated after 14 s");
    }

    #[test]
    fn scorch_stays() {
        let mut fx = explode(1.0);
        run(&mut fx, 300.0);
        assert_eq!(fx.live_decal_count(), 1);
        assert!(fx.decals()[0].fade > 0.99, "scorch faded after 5 minutes: {}", fx.decals()[0].fade);
        assert_eq!(fx.decals()[0].kind, DecalKind::Scorch);
    }

    #[test]
    fn barrels_burn_longer_and_blacker() {
        let (mut a, mut b) = (explode(1.0), explode(1.4));
        run(&mut a, 7.0);
        run(&mut b, 7.0);
        let live = |fx: &FxSim| fx.particles().iter().filter(|s| s.kind == ParticleKind::Smoke && s.shape == 0 && s.color[3] > 0.05).count();
        assert!(live(&b) > live(&a), "barrel smoke {} vs grenade {}", live(&b), live(&a));
        let albedo = |fx: &FxSim| {
            let v: Vec<f32> = fx.particles().iter().filter(|s| s.kind == ParticleKind::Smoke && s.shape == 0 && s.heat > 0.0 && s.color[0] < 0.2).map(|s| s.color[0]).collect();
            v.iter().sum::<f32>() / v.len().max(1) as f32
        };
        let (ga, gb) = (explode(1.0), explode(1.4));
        assert!(albedo(&gb) < albedo(&ga), "barrel smoke must be blacker");
    }

    #[test]
    fn sparks_are_thin_streaks_that_cool() {
        let mut fx = FxSim::new(9);
        fx.on_events(&[GameEvent::Impact { kind: ImpactKind::Bullet, pos: Vec3::new(0.0, 1.0, -5.0), normal: Vec3::Z, surface: SurfaceKind::Metal, target: EntityId::NONE, strength: 1.0 }], &Snapshot::default());
        fx.update(1.0 / 60.0, &Snapshot::default());
        let sparks: Vec<_> = fx.particles().iter().filter(|s| s.kind == ParticleKind::Stretched).collect();
        assert!(sparks.len() >= 10);
        for s in &sparks {
            assert!(s.size < 0.01, "spark is {} m wide", s.size);
            assert!(s.length >= 0.012);
        }
        let early = sparks[0].color[1];
        run(&mut fx, 0.3);
        if let Some(s) = fx.particles().iter().find(|s| s.kind == ParticleKind::Stretched) {
            assert!(s.color[1] < early, "spark did not cool: {} -> {}", early, s.color[1]);
        }
    }

    #[test]
    fn impacts_differ_per_surface() {
        let hit = |surface: SurfaceKind| {
            let mut fx = FxSim::new(3);
            fx.on_events(&[GameEvent::Impact { kind: ImpactKind::Bullet, pos: Vec3::new(0.0, 1.0, -5.0), normal: Vec3::Y, surface, target: EntityId::NONE, strength: 1.0 }], &Snapshot::default());
            fx.update(1.0 / 60.0, &Snapshot::default());
            fx
        };
        let count = |fx: &FxSim, f: &dyn Fn(&ParticleSprite) -> bool| fx.particles().iter().filter(|s| f(s)).count();
        let concrete = hit(SurfaceKind::Concrete);
        assert!(count(&concrete, &|s| s.kind == ParticleKind::Smoke && s.shape == 0) >= 3, "concrete dust");
        assert!(count(&concrete, &|s| s.shape == 2) >= 6, "concrete chips");
        let sand = hit(SurfaceKind::Sand);
        assert!(count(&sand, &|s| s.kind == ParticleKind::Smoke && s.shape == 0) >= 6, "sand plume");
        let metal = hit(SurfaceKind::Metal);
        assert!(count(&metal, &|s| s.kind == ParticleKind::Stretched) >= 10, "metal sparks");
        let wood = hit(SurfaceKind::Wood);
        assert!(wood.particles().iter().filter(|s| s.shape == 2).any(|s| s.length > 2.5), "wood splinters must be elongated");
        for fx in [&concrete, &sand, &metal, &wood] {
            assert_eq!(fx.live_decal_count(), 1);
        }
    }
}
