//! `SoundDirector`: the facade the game shell calls once per tick and once per frame.
//!
//! `on_events` turns one tick's `GameEvent`s into voices. `update` moves the listener, the loop
//! voices and the mix. Both are deterministic in the seed given to `new`: variant choice, pitch and
//! gain jitter all come from one `nocturne_core::Rng`, never from the clock.

use std::collections::HashMap;

use kestrel_proto::{
    BeamKind, EnemyKind, EntityId, GameEvent, ImpactKind, Model, ProjectileKind, Snapshot, TracerKind, WeaponKind,
};
use nocturne_audio::{AcousticEnv, AudioEngine, Bus, PlayParams, SoundBank, SoundId, SoundKind, Spatial, StingerKind, VoiceHandle, VoiceUpdate};
use nocturne_core::{Rng, SurfaceKind, Vec3};

use crate::loops::{self, Beds, LoopTracker, Role};
use crate::map::{self, Category, Cue, Prio, SPEED_OF_SOUND, louder_surface};
use crate::mix::{self, CombatState, Mix};

/// Recent variants per category, so the same buffer is not heard twice in a row.
struct Picker {
    last: HashMap<u32, u32>,
}

impl Picker {
    fn new() -> Self {
        Self { last: HashMap::new() }
    }

    /// Pick a variant of `kind`, skipping the one just used for `key` when there is a choice.
    fn pick(&mut self, rng: &mut Rng, key: u32, count: u32) -> u32 {
        if count <= 1 {
            return 0;
        }
        let prev = self.last.get(&key).copied();
        let mut v = rng.range_u32(0, count);
        if Some(v) == prev {
            v = (v + 1 + rng.range_u32(0, count - 1)) % count;
        }
        self.last.insert(key, v);
        v
    }
}

fn cat_key(cat: Category) -> u32 {
    match cat {
        Category::Weapon(w) => 1_000 + w as u32,
        Category::EnemyShot(k) => 2_000 + k as u32,
        Category::Impact(s) => 3_000 + s as u32,
        Category::Foot(s) => 4_000 + s as u32,
        Category::Prop(s) => 5_000 + s as u32,
        Category::Explosion => 6,
        Category::Whiz => 7,
        Category::Body => 8,
        Category::Machine(k) => 9_000 + k as u32,
        Category::Ui => 10,
        Category::Ambience => 11,
    }
}

pub struct SoundDirector {
    engine: AudioEngine,
    bank: SoundBank,
    rng: Rng,
    picker: Picker,
    loops: LoopTracker,
    beds: Beds,
    mix: Mix,
    /// Shell override. `None` means estimate from the snapshot.
    enclosure_override: Option<f32>,
    paused: bool,
    listener: Vec3,
    grav_hum: bool,
    sliding: bool,
    /// Voices started by a projectile, so a bounce can be pitched by the projectile's speed.
    last_music_intensity: f32,
    music_on: bool,
    tick_dt: f32,
}

impl SoundDirector {
    /// Takes ownership of the engine (a live device from `AudioEngine::start()` or `AudioEngine::offline`).
    /// Builds the whole sound bank up front; that is the slow call.
    pub fn new(mut engine: AudioEngine, seed: u64) -> Self {
        let bank = SoundBank::generate(&mut engine, seed);
        engine.music().reseed(seed ^ 0x5EED_5EED);
        engine.music().set_intensity(0.12);
        engine.set_environment(AcousticEnv::outdoor());
        engine.set_bus_gain(Bus::Master, 0.9, 0.0);
        let mut d = Self {
            engine,
            bank,
            rng: Rng::new(seed ^ 0xA11D_10),
            picker: Picker::new(),
            loops: LoopTracker::new(),
            beds: Beds::new(),
            mix: Mix::new(),
            enclosure_override: None,
            paused: false,
            listener: Vec3::ZERO,
            grav_hum: false,
            sliding: false,
            last_music_intensity: -1.0,
            music_on: false,
            tick_dt: nocturne_core::SIM_DT,
        };
        d.start_beds();
        d
    }

    /// 0 = open desert, 1 = inside a container or bunker. Pass `None` to go back to the estimate.
    pub fn set_enclosure(&mut self, amount: Option<f32>) {
        self.enclosure_override = amount.map(|a| a.clamp(0.0, 1.0));
    }

    pub fn enclosure(&self) -> f32 {
        self.mix.enclosure()
    }

    pub fn combat(&self) -> CombatState {
        self.mix.combat()
    }

    pub fn intensity(&self) -> f32 {
        self.mix.intensity()
    }

    /// Feed one sim tick's events, with the snapshot taken after that tick.
    pub fn on_events(&mut self, events: &[GameEvent], snap: &Snapshot) {
        if self.paused {
            return;
        }
        self.listener = snap.player.eye;
        self.tick_dt = nocturne_core::SIM_DT * snap.time_scale.max(0.05);
        for ev in events {
            self.dispatch(*ev, snap);
        }
    }

    /// Per render frame: listener, loop voices, environment, music.
    pub fn update(&mut self, snap: &Snapshot, dt: f32) {
        self.listener = snap.player.eye;
        let p = &snap.player;
        self.engine.set_listener(p.eye, p.forward(), Vec3::Y, p.vel);
        self.engine.set_time_scale(snap.time_scale);

        if self.paused {
            return;
        }

        let enc = self.enclosure_override.unwrap_or_else(|| mix::estimate_enclosure(snap));
        self.mix.update(snap, dt, enc);
        for (bus, g) in self.mix.bus_gains() {
            self.engine.set_bus_gain(bus, g, 0.05);
        }
        self.engine.set_environment(self.mix.environment());

        let inten = self.mix.intensity();
        if (inten - self.last_music_intensity).abs() > 0.01 {
            self.engine.music().set_intensity(inten);
            self.last_music_intensity = inten;
        }

        self.sync_loops(snap);
        self.update_beds(snap, dt);
    }

    pub fn set_paused(&mut self, paused: bool) {
        if paused == self.paused {
            return;
        }
        self.paused = paused;
        if paused {
            self.engine.set_bus_gain(Bus::Master, 0.0, 0.05);
            self.engine.music().set_enabled(false);
            self.music_on = false;
        } else {
            self.engine.set_bus_gain(Bus::Master, 0.9, 0.08);
            self.engine.music().set_enabled(true);
            self.music_on = true;
        }
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn engine(&mut self) -> &mut AudioEngine {
        &mut self.engine
    }

    /// The score. The shell does not normally need this: intensity follows combat on its own.
    /// Use it to force the music off (a menu) or to fire a stinger the sim did not.
    pub fn music(&mut self) -> &mut nocturne_audio::MusicDirector {
        self.engine.music()
    }

    pub fn bank_buffers(&self) -> usize {
        self.bank.stats.buffers
    }

    pub fn loop_count(&self) -> usize {
        self.loops.count() + usize::from(self.beds.wind.is_some()) + usize::from(self.beds.range.is_some())
    }

    // --------------------------------------------------------------------------------- events

    fn dispatch(&mut self, ev: GameEvent, snap: &Snapshot) {
        use GameEvent::*;
        match ev {
            WeaponFired { weapon, muzzle, dir: _ } => self.weapon_fired(weapon, muzzle, true),
            Tracer { kind, from, to, hit: _ } => self.tracer(kind, from, to),
            Impact { kind, pos, normal: _, surface, target: _, strength } => self.impact(kind, pos, surface, strength),
            DryFire { weapon } => self.one(SoundKind::DryFire, Category::Weapon(weapon), false, snap.player.eye, 0.7, 1.0),
            ReloadStart { weapon, duration: _ } => self.reload(weapon, true),
            ReloadEnd { weapon } => self.reload(weapon, false),
            WeaponSwitch { from: _, to } => self.switch_weapon(to),
            GravGrab { target: _, pos } => {
                self.grav_hum = true;
                self.one(SoundKind::GravGrab, Category::Weapon(WeaponKind::GravGauntlet), false, pos, 1.0, 1.0);
            }
            GravRelease { target: _, pos, thrown } => {
                self.grav_hum = false;
                let g = if thrown { 1.0 } else { 0.55 };
                self.one(SoundKind::GravThrow, Category::Weapon(WeaponKind::GravGauntlet), false, pos, g, if thrown { 1.05 } else { 0.92 });
            }
            GravShockwave { pos, dir: _ } => {
                self.mix.explosion(4.0, 0.6);
                self.one(SoundKind::ExplosionClose, Category::Explosion, false, pos, 0.45, 1.35);
            }
            HitConfirm { killed, weak_spot } => {
                if killed {
                    self.play_ui(SoundKind::Kill, 1.0);
                    self.engine.music().stinger(StingerKind::KillStreak);
                    self.mix.poke_combat(1.0);
                } else {
                    self.play_ui(SoundKind::Hitmarker, if weak_spot { 1.15 } else { 0.85 });
                }
            }
            ProjectileFired { kind, id: _, pos, vel } => self.projectile_fired(kind, pos, vel),
            ProjectileBounce { kind, pos, normal: _, surface, speed } => self.bounce(kind, pos, surface, speed),
            Explosion { pos, radius: _, strength, surface: _ } => self.explosion(pos, strength),
            Collision { pos, normal: _, surface_a, surface_b, impulse, rel_speed } => {
                self.collision(pos, surface_a, surface_b, impulse, rel_speed);
            }
            PropBroken { kind: _, pos, surface } => {
                let k = if matches!(surface, SurfaceKind::Metal | SurfaceKind::Machine) { SoundKind::PropCollide(SurfaceKind::Metal) } else { SoundKind::CrateBreak };
                self.one(k, Category::Prop(surface), true, pos, 1.1, 1.0);
            }
            Spawned { pos } => self.one(SoundKind::Spawn, Category::Ui, true, pos, 0.7, 1.0),
            Deleted { pos } => self.one(SoundKind::UiDeny, Category::Ui, false, pos, 0.5, 0.8),
            Footstep { pos, surface, speed, crouched } => self.footstep(pos, surface, speed, crouched),
            Jump { pos } => self.one(SoundKind::Jump, Category::Body, false, pos, 0.8, 1.0),
            Land { pos, surface, speed } => self.land(pos, surface, speed),
            SlideStart { pos, surface: _ } => {
                self.sliding = true;
                self.one(SoundKind::Slide, Category::Body, false, pos, 0.6, 0.9);
            }
            SlideEnd => self.sliding = false,
            PlayerHurt { amount, from, shield_broke } => self.hurt(amount, from, shield_broke, snap),
            ShieldRechargeStart => self.play_ui(SoundKind::ShieldRecharge, 0.8),
            PlayerDied => {
                self.play_ui(SoundKind::Hurt, 1.3);
                self.engine.music().stinger(StingerKind::PlayerDeath);
                self.mix.poke_combat(1.0);
            }
            PlayerRespawned { pos: _ } => {
                self.grav_hum = false;
                self.sliding = false;
                self.play_ui(SoundKind::Spawn, 0.6);
            }
            EnemySpawned { kind, id: _, pos } => self.enemy_spawn(kind, pos),
            EnemyAlert { kind, id: _, pos } => self.enemy_alert(kind, pos),
            EnemyLostTarget { kind: _, id: _, pos: _ } => {}
            EnemyShot { kind, id: _, muzzle, dir: _ } => self.enemy_shot(kind, muzzle),
            EnemyStep { kind, pos, surface } => self.enemy_step(kind, pos, surface),
            EnemyWindup { kind, id: _, pos, lead: _ } => self.enemy_windup(kind, pos),
            EnemyHurt { kind, id: _, pos, amount } => self.enemy_hurt(kind, pos, amount),
            EnemyDied { kind, id, pos } => self.enemy_died(kind, id, pos),
            UiDeny => self.play_ui(SoundKind::UiDeny, 1.0),
        }
    }

    fn weapon_fired(&mut self, weapon: WeaponKind, muzzle: Vec3, own: bool) {
        if own {
            self.mix.gunshot();
        }
        let kind = match weapon {
            WeaponKind::PulseRifle => SoundKind::RifleShot,
            WeaponKind::Scattergun => SoundKind::ShotgunShot,
            WeaponKind::Launcher => SoundKind::LauncherThump,
            WeaponKind::GravGauntlet => SoundKind::GravThrow,
            WeaponKind::Fabricator => SoundKind::Spawn,
        };
        let cat = Category::Weapon(weapon);
        let layers = map::weapon_layers(kind, own, cat);
        let n = layers.len();
        for (i, mut cue) in layers.into_iter().enumerate() {
            // Spread the body's pitch per shot; keep the mechanism click stable so the gun stays identifiable.
            if i == 0 {
                cue.pitch *= 1.0 + self.rng.range(-0.025, 0.025);
                cue.gain *= 1.0 + self.rng.range(-0.04, 0.04);
            } else if i + 1 == n {
                cue.reverb_send = (cue.reverb_send + 0.25 * self.mix.enclosure()).clamp(0.0, 1.0);
            }
            self.fire_cue(cue, muzzle);
        }
    }

    fn tracer(&mut self, kind: TracerKind, from: Vec3, to: Vec3) {
        // A whiz is the shock of a round that passes close but does not hit the listener.
        if !matches!(kind, TracerKind::SentryRound | TracerKind::Plasma | TracerKind::Pulse) {
            return;
        }
        let (dist, at) = closest_approach(from, to, self.listener);
        if dist < 2.4 && dist > 0.35 {
            let g = (1.0 - dist / 2.4).clamp(0.25, 1.0);
            let mut c = cue(SoundKind::BulletWhiz, Category::Whiz);
            c.gain = 0.7 * g;
            c.pitch = 1.05 + 0.15 * (1.0 - dist / 2.4);
            c.propagate = false;
            c.priority = Prio::WEAPON;
            self.fire_cue(c, at);
        }
    }

    fn impact(&mut self, kind: ImpactKind, pos: Vec3, surface: SurfaceKind, strength: f32) {
        // Pellets from one blast arrive together; keep only the louder ones or the mix fills with sand.
        if matches!(kind, ImpactKind::Pellet) && strength < 0.25 && self.rng.f32() < 0.55 {
            return;
        }
        for mut c in map::impact_layers(kind, surface, strength) {
            c.pitch *= 1.0 + self.rng.range(-0.03, 0.03);
            self.fire_cue(c, pos);
        }
    }

    fn reload(&mut self, weapon: WeaponKind, start: bool) {
        let mut c = cue(SoundKind::Reload, Category::Weapon(weapon));
        c.spatial = false;
        c.propagate = false;
        c.gain = if start { 0.85 } else { 0.7 };
        c.pitch = if start { 0.97 } else { 1.06 };
        c.priority = Prio::WEAPON;
        c.reverb_send = 0.05;
        if !start {
            c.delay = 0.0;
        }
        self.fire_cue(c, self.listener);
    }

    fn switch_weapon(&mut self, to: WeaponKind) {
        let mut c = cue(SoundKind::Reload, Category::Weapon(to));
        c.spatial = false;
        c.propagate = false;
        c.gain = 0.45;
        c.pitch = 1.25;
        c.priority = Prio::UI;
        c.reverb_send = 0.0;
        self.fire_cue(c, self.listener);
    }

    fn projectile_fired(&mut self, kind: ProjectileKind, pos: Vec3, vel: Vec3) {
        let k = map::projectile_kind(kind);
        let mut c = cue(k, Category::EnemyShot(EnemyKind::Wasp));
        c.gain = 0.8;
        c.priority = Prio::ENEMY;
        let _ = vel;
        self.fire_cue(c, pos);
    }

    fn bounce(&mut self, kind: ProjectileKind, pos: Vec3, surface: SurfaceKind, speed: f32) {
        let g = (speed / 14.0).clamp(0.2, 1.3);
        let k = match kind {
            ProjectileKind::Grenade => SoundKind::PropCollide(louder_surface(surface, SurfaceKind::Metal)),
            ProjectileKind::PlasmaBolt => SoundKind::Impact(SurfaceKind::Energy),
        };
        let mut c = cue(k, Category::Prop(surface));
        c.gain = g;
        c.pitch = 0.9 + (speed / 20.0).clamp(0.0, 0.4);
        c.priority = Prio::PROP;
        self.fire_cue(c, pos);
    }

    fn explosion(&mut self, pos: Vec3, strength: f32) {
        let dist = (pos - self.listener).length();
        self.mix.explosion(dist, strength);
        let g = map::explosion_gain(strength, dist);
        let kind = if map::explosion_distance_character(dist) > 0.55 { SoundKind::ExplosionFar } else { SoundKind::ExplosionClose };
        let mut body = cue(kind, Category::Explosion);
        body.gain = g;
        body.pitch = if matches!(kind, SoundKind::ExplosionFar) { 0.9 } else { 1.0 };
        body.priority = Prio::EXPLOSION;
        body.reverb_send = if matches!(kind, SoundKind::ExplosionFar) { 0.55 } else { 0.22 };
        body.min_dist = 6.0;
        body.max_dist = 600.0;
        body.rolloff = 0.75;
        self.fire_cue(body, pos);
    }

    fn collision(&mut self, pos: Vec3, a: SurfaceKind, b: SurfaceKind, impulse: f32, rel_speed: f32) {
        let g = map::collision_gain(impulse, rel_speed);
        if g < 0.18 {
            return;
        }
        let surface = louder_surface(a, b);
        let mut c = cue(SoundKind::PropCollide(surface), Category::Prop(surface));
        c.gain = g;
        c.pitch = 1.0 + self.rng.range(-0.04, 0.04) - 0.05 * (g - 1.0).max(0.0);
        c.priority = if g > 1.0 { Prio::IMPACT } else { Prio::PROP };
        self.fire_cue(c, pos);
    }

    fn footstep(&mut self, pos: Vec3, surface: SurfaceKind, speed: f32, crouched: bool) {
        let mut c = cue(SoundKind::Footstep(surface), Category::Foot(surface));
        c.gain = map::foot_gain(speed, crouched);
        c.pitch = map::foot_pitch(speed) * (1.0 + self.rng.range(-0.02, 0.02));
        c.spatial = false;
        c.propagate = false;
        c.priority = Prio::FOOT;
        c.reverb_send = 0.06 + 0.1 * self.mix.enclosure();
        self.fire_cue(c, pos);
    }

    fn land(&mut self, pos: Vec3, surface: SurfaceKind, speed: f32) {
        let mut c = cue(SoundKind::Land(surface), Category::Foot(surface));
        c.gain = (speed / 8.0).clamp(0.35, 1.4);
        c.pitch = 1.0 - 0.04 * (speed / 10.0).clamp(0.0, 1.0);
        c.spatial = false;
        c.propagate = false;
        c.priority = Prio::PLAYER;
        self.fire_cue(c, pos);
    }

    fn hurt(&mut self, amount: f32, from: Vec3, shield_broke: bool, snap: &Snapshot) {
        let max = snap.player.max_health.max(1.0);
        let left = (snap.player.health / max).clamp(0.0, 1.0);
        self.mix.hurt(left);
        let g = (amount / 25.0).clamp(0.4, 1.4);
        self.play_ui(SoundKind::Hurt, g);
        if shield_broke {
            self.play_ui(SoundKind::ShieldBreak, 1.0);
        }
        // A directional thud from where the hit came, so damage has a place.
        if from != Vec3::ZERO {
            let mut c = cue(SoundKind::Impact(SurfaceKind::Energy), Category::Body);
            c.gain = 0.4 * g;
            c.priority = Prio::PLAYER;
            c.max_dist = 30.0;
            self.fire_cue(c, from);
        }
    }

    fn enemy_spawn(&mut self, kind: EnemyKind, pos: Vec3) {
        let k = match kind {
            EnemyKind::Wasp => SoundKind::DroneAlert,
            EnemyKind::Tick => SoundKind::WalkerAlert,
            EnemyKind::Sentry => SoundKind::TurretShot,
        };
        let mut c = cue(k, Category::Machine(kind));
        c.gain = 0.6;
        c.pitch = 0.85;
        self.fire_cue(c, pos);
    }

    fn enemy_alert(&mut self, kind: EnemyKind, pos: Vec3) {
        let k = match kind {
            EnemyKind::Wasp => SoundKind::DroneAlert,
            EnemyKind::Tick => SoundKind::WalkerAlert,
            EnemyKind::Sentry => SoundKind::TurretShot,
        };
        self.mix.poke_combat(0.45);
        self.engine.music().stinger(StingerKind::EnemySpotted);
        let mut c = cue(k, Category::Machine(kind));
        c.gain = 0.9;
        self.fire_cue(c, pos);
    }

    fn enemy_shot(&mut self, kind: EnemyKind, muzzle: Vec3) {
        self.mix.gunshot();
        let k = match kind {
            EnemyKind::Wasp => SoundKind::DroneShot,
            EnemyKind::Tick => SoundKind::DroneShot,
            EnemyKind::Sentry => SoundKind::TurretShot,
        };
        let cat = Category::EnemyShot(kind);
        for mut c in map::weapon_layers(k, false, cat) {
            c.pitch *= 1.0 + self.rng.range(-0.02, 0.02);
            self.fire_cue(c, muzzle);
        }
    }

    fn enemy_step(&mut self, kind: EnemyKind, pos: Vec3, surface: SurfaceKind) {
        let k = match kind {
            EnemyKind::Tick => SoundKind::WalkerStep,
            _ => SoundKind::Footstep(surface),
        };
        let mut c = cue(k, Category::Machine(kind));
        c.gain = if matches!(kind, EnemyKind::Tick) { 0.9 } else { 0.5 };
        c.pitch = 1.0 + self.rng.range(-0.03, 0.03);
        c.priority = Prio::ENEMY;
        self.fire_cue(c, pos);
    }

    fn enemy_windup(&mut self, kind: EnemyKind, pos: Vec3) {
        let k = match kind {
            EnemyKind::Wasp => SoundKind::DroneAlert,
            EnemyKind::Tick => SoundKind::WalkerServo,
            EnemyKind::Sentry => SoundKind::TurretShot,
        };
        let mut c = cue(k, Category::Machine(kind));
        c.gain = 0.7;
        c.pitch = match kind {
            EnemyKind::Sentry => 1.4,
            EnemyKind::Tick => 1.15,
            EnemyKind::Wasp => 1.3,
        };
        self.fire_cue(c, pos);
    }

    fn enemy_hurt(&mut self, kind: EnemyKind, pos: Vec3, amount: f32) {
        let mut c = cue(SoundKind::Impact(SurfaceKind::Machine), Category::Machine(kind));
        c.gain = (amount / 30.0).clamp(0.35, 1.2);
        c.priority = Prio::ENEMY;
        self.fire_cue(c, pos);
    }

    fn enemy_died(&mut self, kind: EnemyKind, id: EntityId, pos: Vec3) {
        let _ = id;
        self.mix.poke_combat(0.6);
        let k = match kind {
            EnemyKind::Wasp => SoundKind::DroneDeath,
            EnemyKind::Tick => SoundKind::CrateBreak,
            EnemyKind::Sentry => SoundKind::ExplosionClose,
        };
        let mut c = cue(k, Category::Machine(kind));
        c.gain = match kind {
            EnemyKind::Sentry => 0.7,
            _ => 1.0,
        };
        c.priority = Prio::EXPLOSION;
        self.fire_cue(c, pos);
    }

    fn one(&mut self, kind: SoundKind, cat: Category, spatial: bool, pos: Vec3, gain: f32, pitch: f32) {
        let mut c = cue(kind, cat);
        c.spatial = spatial;
        c.propagate = spatial;
        c.gain = gain;
        c.pitch = pitch * (1.0 + self.rng.range(-0.015, 0.015));
        self.fire_cue(c, pos);
    }

    fn play_ui(&mut self, kind: SoundKind, gain: f32) {
        let mut c = cue(kind, Category::Ui);
        c.spatial = false;
        c.propagate = false;
        c.gain = gain;
        c.bus = Bus::Ui;
        c.priority = Prio::UI;
        c.reverb_send = 0.0;
        self.fire_cue(c, self.listener);
    }

    // ------------------------------------------------------------------------------- playback

    fn fire_cue(&mut self, cue: Cue, pos: Vec3) {
        let n = self.bank.variant_count(cue.kind).max(1);
        let v = self.picker.pick(&mut self.rng, cat_key(cue.cat) ^ kind_salt(cue.kind), n);
        let id: SoundId = self.bank.id(cue.kind, v);
        let mut p = PlayParams {
            bus: cue.bus,
            gain: cue.gain.max(0.0),
            pitch: cue.pitch.clamp(0.25, 3.0),
            looped: false,
            spatial: None,
            priority: cue.priority,
            occlusion: 0.0,
            reverb_send: cue.reverb_send.clamp(0.0, 1.0),
            start_delay_s: cue.delay.max(0.0),
            seed: 0,
        };
        if cue.spatial {
            p.spatial = Some(Spatial { pos, vel: Vec3::ZERO, min_dist: cue.min_dist, max_dist: cue.max_dist, rolloff: cue.rolloff });
        }
        if cue.propagate {
            if let Some(s) = p.spatial {
                let d = (s.pos - self.listener).length();
                p.start_delay_s += propagation_delay(d, self.engine.sample_rate() as f32);
            }
        }
        self.engine.play(id, p);
    }

    fn start_beds(&mut self) {
        self.beds.wind = Some(self.start_bed(SoundKind::WindLoop, 0.6));
        self.beds.range = Some(self.start_bed(SoundKind::RangeHumLoop, 0.5));
    }

    fn start_bed(&mut self, kind: SoundKind, gain: f32) -> VoiceHandle {
        let id = self.bank.id(kind, 0);
        self.engine.play(
            id,
            PlayParams {
                bus: Bus::Ambience,
                gain,
                pitch: 1.0,
                looped: true,
                spatial: None,
                priority: Prio::AMBIENCE,
                occlusion: 0.0,
                reverb_send: 0.12,
                start_delay_s: 0.0,
                seed: self.rng.next_u32(),
            },
        )
    }

    fn update_beds(&mut self, snap: &Snapshot, dt: f32) {
        let (wt, rt) = self.beds.targets(snap);
        let (w, r) = self.beds.smoothed(wt, rt, dt);
        if let Some(h) = self.beds.wind {
            self.engine.set_voice(h, VoiceUpdate::gain(w));
        }
        if let Some(h) = self.beds.range {
            let d = snap.player.eye.length();
            // A little darker and lower as the player leaves the compound.
            let mut u = VoiceUpdate::gain(r);
            u.pitch = Some(1.0 - (d / 400.0).clamp(0.0, 0.08));
            self.engine.set_voice(h, u);
        }
    }

    fn sync_loops(&mut self, snap: &Snapshot) {
        let held = snap.player.weapon.held != EntityId::NONE || self.grav_hum || snap.beams.iter().any(|b| b.kind == BeamKind::GravTether);
        let sliding = snap.player.sliding || self.sliding;
        let sync = self.loops.sync(snap, held, sliding);
        for h in sync.stop {
            self.engine.stop(h, 0.18);
        }
        for w in sync.start {
            let handle = self.start_loop(w);
            self.loops.note_started(w.key(), handle, w.pitch);
        }
        for u in sync.update {
            self.engine.set_voice(
                u.handle,
                VoiceUpdate { gain: Some(u.gain), pitch: Some(u.pitch), pos: Some(u.pos), vel: Some(u.vel), occlusion: None, reverb_send: None },
            );
        }
    }

    fn start_loop(&mut self, w: loops::Want) -> VoiceHandle {
        let kind = w.sound();
        let n = self.bank.variant_count(kind).max(1);
        let v = self.rng.range_u32(0, n);
        let id = self.bank.id(kind, v);
        let (min_d, max_d, roll) = w.spatial_range();
        let spatial = if w.spatial() {
            Some(Spatial { pos: w.pos, vel: w.vel, min_dist: min_d, max_dist: max_d, rolloff: roll })
        } else {
            None
        };
        self.engine.play(
            id,
            PlayParams {
                bus: w.bus(),
                gain: w.gain,
                pitch: w.pitch,
                looped: !matches!(w.role, Role::Slide | Role::Tick),
                spatial,
                priority: w.priority(),
                occlusion: 0.0,
                reverb_send: 0.1,
                start_delay_s: 0.0,
                seed: self.rng.next_u32(),
            },
        )
    }
}

/// Below one mixer block the delay is left exact (the voice consumes the fraction). At or above a
/// block the mixer holds the voice out for whole blocks and the voice finishes the remainder, so the
/// heard onset is the physical delay to the sample.
fn propagation_delay(dist: f32, _sample_rate: f32) -> f32 {
    // Inside a few metres the delay is a handful of samples and reads as lag on the player's own
    // impacts, so it is dropped. Past that it is the physical travel time.
    let raw = dist / SPEED_OF_SOUND;
    if dist < 8.0 { 0.0 } else { raw }
}

fn kind_salt(k: SoundKind) -> u32 {
    // Stable, cheap, and different for every kind including the surface-carrying ones.
    let n = format!("{k:?}");
    let mut h = 2166136261u32;
    for b in n.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(16777619);
    }
    h
}

/// Closest distance from point `p` to the segment `a -> b`, and the point on the segment.
fn closest_approach(a: Vec3, b: Vec3, p: Vec3) -> (f32, Vec3) {
    let ab = b - a;
    let len2 = ab.length_squared();
    if len2 < 1e-6 {
        return ((p - a).length(), a);
    }
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    let q = a + ab * t;
    ((p - q).length(), q)
}

fn cue(kind: SoundKind, cat: Category) -> Cue {
    Cue::new(kind, cat)
}

/// Used by tests that want a machine in the snapshot without building a whole level.
pub fn machine_part(id: EntityId, assembly: &'static str, pos: Vec3) -> kestrel_proto::EntityView {
    kestrel_proto::EntityView {
        id,
        model: Model::Part { assembly, part: 0 },
        pos,
        rot: kestrel_proto::Quat::IDENTITY,
        prev_pos: pos,
        prev_rot: kestrel_proto::Quat::IDENTITY,
        scale: 1.0,
        emissive: 0.0,
        tint: [1.0, 1.0, 1.0, 1.0],
        flags: 0,
    }
}
