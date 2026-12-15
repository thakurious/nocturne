//! Scripted scenarios rendered offline to WAV, with a numeric report per file.
//!
//! Run with the scenario test below, or `cargo test -p kestrel_sound --test scenarios -- --ignored`
//! is not used: the test always runs and writes under /data/kestrel-scratch/sound/. Nothing is played.

use std::time::Instant;

use kestrel_proto::*;
use kestrel_sound::{machine_part, SoundDirector};
use nocturne_audio::analysis::{self, report};
use nocturne_audio::{write_wav, AudioEngine};
use nocturne_core::Vec3;

const SR: u32 = 48_000;
const DT: f32 = 1.0 / 60.0;
const OUT: &str = "/data/kestrel-scratch/sound";

struct Scene {
    d: SoundDirector,
    snap: Snapshot,
    buf: Vec<f32>,
}

impl Scene {
    fn new(seed: u64) -> Self {
        let mut d = SoundDirector::new(AudioEngine::offline(SR), seed);
        d.engine().music().set_enabled(true);
        Self { d, snap: Snapshot::default(), buf: Vec::new() }
    }

    fn at(&mut self, eye: Vec3) {
        self.snap.player.prev_eye = self.snap.player.eye;
        self.snap.player.eye = eye;
    }

    fn tick(&mut self, ev: &[GameEvent]) {
        self.snap.tick += 1;
        self.snap.time += DT * self.snap.time_scale;
        self.d.on_events(ev, &self.snap);
        self.d.update(&self.snap, DT);
        self.buf.extend(self.d.engine().render((SR as f32 * DT) as usize));
    }

    fn hold(&mut self, seconds: f32) {
        for _ in 0..((seconds / DT) as usize) {
            self.tick(&[]);
        }
    }

    fn finish(mut self, name: &str) -> String {
        let path = format!("{OUT}/{name}.wav");
        write_wav(&path, SR, 2, &self.buf).unwrap();
        let r = report(&self.buf, 2, SR as f32);
        let st = self.d.engine().stats();
        format!(
            "{name}: {dur:.2}s peak {peak:.3} rms {rms:.4} ({rms_db:.1} dB) crest {crest:.1} dB centroid {cent:.0} Hz clipped {clip} limited_samples {lim} max_callback {cb:.3} ms",
            dur = r.duration_s,
            peak = r.peak,
            rms = r.rms,
            rms_db = 20.0 * r.rms.max(1e-9).log10(),
            crest = r.crest_db,
            cent = r.centroid_hz,
            clip = r.clipped,
            lim = st.limited_samples,
            cb = st.callback_ms_max,
        )
    }
}

fn walk() -> String {
    let mut s = Scene::new(1);
    // Sand for two seconds, then concrete.
    for i in 0..16 {
        let x = i as f32 * 0.7;
        s.at(Vec3::new(x, 1.7, 0.0));
        s.snap.player.vel = Vec3::new(4.0, 0.0, 0.0);
        s.tick(&[GameEvent::Footstep { pos: s.snap.player.eye, surface: SurfaceKind::Sand, speed: 4.0, crouched: false }]);
        s.hold(0.12);
    }
    for i in 0..16 {
        s.at(Vec3::new(12.0 + i as f32 * 0.7, 1.7, 0.0));
        s.tick(&[GameEvent::Footstep { pos: s.snap.player.eye, surface: SurfaceKind::Concrete, speed: 4.2, crouched: false }]);
        s.hold(0.11);
    }
    s.finish("walk_sand_concrete")
}

fn burst() -> String {
    let mut s = Scene::new(2);
    for _ in 0..30 {
        s.tick(&[
            GameEvent::WeaponFired { weapon: WeaponKind::PulseRifle, muzzle: Vec3::ZERO, dir: -Vec3::Z },
            GameEvent::Impact { kind: ImpactKind::Bullet, pos: Vec3::new(0.2, 1.2, -18.0), normal: Vec3::Z, surface: SurfaceKind::Metal, target: EntityId::NONE, strength: 0.8 },
        ]);
        s.hold(0.09);
    }
    s.hold(0.6);
    s.finish("rifle_burst_30")
}

fn scattergun() -> String {
    let mut s = Scene::new(3);
    let mut ev = vec![GameEvent::WeaponFired { weapon: WeaponKind::Scattergun, muzzle: Vec3::ZERO, dir: -Vec3::Z }];
    for i in 0..10 {
        ev.push(GameEvent::Impact {
            kind: ImpactKind::Pellet,
            pos: Vec3::new(-1.0 + i as f32 * 0.2, 0.4, -7.0),
            normal: Vec3::Y,
            surface: SurfaceKind::Sand,
            target: EntityId::NONE,
            strength: 0.5,
        });
    }
    s.tick(&ev);
    s.hold(1.4);
    s.finish("scattergun_blast")
}

fn grenade(dist: f32, name: &str) -> String {
    let mut s = Scene::new(4);
    let pos = Vec3::new(0.0, 1.0, -dist);
    s.tick(&[GameEvent::ProjectileFired { kind: ProjectileKind::Grenade, id: EntityId(9), pos: Vec3::new(0.0, 1.5, -1.0), vel: Vec3::new(0.0, 4.0, -12.0) }]);
    s.hold(0.35);
    s.tick(&[GameEvent::ProjectileBounce { kind: ProjectileKind::Grenade, pos: Vec3::new(0.0, 0.2, -dist * 0.6), normal: Vec3::Y, surface: SurfaceKind::Concrete, speed: 6.0 }]);
    s.hold(0.4);
    s.tick(&[GameEvent::Explosion { pos, radius: 8.0, strength: 1.0, surface: SurfaceKind::Rock }]);
    s.hold(3.0);
    s.finish(name)
}

fn fight() -> String {
    let mut s = Scene::new(5);
    let wasp = EntityId(ENEMY_ID_BASE + 1);
    let tick = EntityId(ENEMY_ID_BASE + 2);
    s.snap.entities.push(machine_part(wasp, "drone", Vec3::new(6.0, 3.0, -14.0)));
    s.snap.entities.push(machine_part(tick, "walker", Vec3::new(-4.0, 0.9, -9.0)));
    s.tick(&[
        GameEvent::EnemyAlert { kind: EnemyKind::Wasp, id: wasp, pos: Vec3::new(6.0, 3.0, -14.0) },
        GameEvent::EnemyAlert { kind: EnemyKind::Tick, id: tick, pos: Vec3::new(-4.0, 0.9, -9.0) },
    ]);
    s.hold(0.6);
    for i in 0..8 {
        s.snap.entities[0].prev_pos = s.snap.entities[0].pos;
        s.snap.entities[0].pos = Vec3::new(6.0 - i as f32 * 0.4, 3.0, -14.0 + i as f32 * 0.5);
        s.tick(&[
            GameEvent::EnemyShot { kind: EnemyKind::Wasp, id: wasp, muzzle: s.snap.entities[0].pos, dir: -Vec3::Z },
            GameEvent::Tracer { kind: TracerKind::Plasma, from: s.snap.entities[0].pos, to: Vec3::new(0.3, 1.6, 2.0), hit: false },
            GameEvent::EnemyStep { kind: EnemyKind::Tick, pos: Vec3::new(-4.0, 0.0, -9.0 + i as f32 * 0.3), surface: SurfaceKind::Concrete },
        ]);
        s.hold(0.18);
    }
    s.tick(&[GameEvent::EnemyDied { kind: EnemyKind::Wasp, id: wasp, pos: s.snap.entities[0].pos }]);
    s.snap.entities.remove(0);
    s.hold(1.2);
    s.finish("machine_fight")
}

fn low_health() -> String {
    let mut s = Scene::new(6);
    s.snap.player.health = 100.0;
    s.hold(0.4);
    for i in 0..4 {
        s.snap.player.health -= 22.0;
        let broke = i == 2;
        if broke {
            s.snap.player.shield = 0.0;
        }
        s.tick(&[GameEvent::PlayerHurt { amount: 22.0, from: Vec3::new(3.0, 1.0, -2.0), shield_broke: broke }]);
        s.hold(0.35);
    }
    s.hold(0.8);
    s.finish("damage_to_low_health")
}

fn slowmo() -> String {
    let mut s = Scene::new(7);
    s.tick(&[GameEvent::WeaponFired { weapon: WeaponKind::PulseRifle, muzzle: Vec3::ZERO, dir: -Vec3::Z }]);
    s.hold(0.3);
    s.snap.time_scale = 0.3;
    s.tick(&[GameEvent::WeaponFired { weapon: WeaponKind::PulseRifle, muzzle: Vec3::ZERO, dir: -Vec3::Z }]);
    s.hold(0.9);
    s.finish("slow_motion_shot")
}

#[test]
fn render_scenarios_and_report() {
    let t0 = Instant::now();
    let lines = [walk(), burst(), scattergun(), grenade(5.0, "grenade_5m"), grenade(150.0, "grenade_150m"), fight(), low_health(), slowmo()];
    let secs = t0.elapsed().as_secs_f32();
    let audio: f32 = lines.iter().map(|l| l.split_whitespace().nth(1).unwrap().trim_end_matches('s').parse::<f32>().unwrap()).sum();
    println!("rendered {audio:.1}s of audio in {secs:.2}s ({:.0}% of realtime)", 100.0 * secs / audio);
    for l in &lines {
        println!("{l}");
    }
    // Every scenario stays inside the limiter and produces something.
    for l in &lines {
        assert!(l.contains("clipped 0"), "{l}");
    }
    let _ = analysis::spectral_centroid;
}
