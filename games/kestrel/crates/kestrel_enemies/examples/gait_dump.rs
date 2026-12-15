//! Dumps a Tick's body pose and foot positions over a walk cycle, and a Wasp's flight path, to CSV on
//! stdout (two sections, `# tick_walk` and `# wasp_flight`). Verification tool for WAVE3.md: run with
//! `nice -n 10 cargo run --release -p kestrel_enemies --example gait_dump > /tmp/gait.csv` and inspect
//! stride length / duty factor / foot slip / bank angle from the numbers (see the printed summary at the
//! end, and `docs/guide-notes/wave3-machines.md` for what the numbers showed).
//!
//! This example builds its own tiny flat-ground `EnemyHost` (examples cannot see the `tests/support`
//! helper module) rather than the richer one the integration tests use.

use glam::{Quat, Vec3};
use kestrel_enemies::EnemySystem;
use kestrel_proto::{EnemyHost, EnemyKind, EntityId, GameEvent, HostHit, Model, Noise, PlayerTarget, ProjectileKind, SurfaceKind, TracerKind};
use nocturne_core::Heightfield;
use nocturne_procgen::level::builder::{build_parts, Builder};
use std::collections::HashMap;

struct FlatHost {
    player: PlayerTarget,
    time: f32,
    hf: Heightfield,
    patrol: Vec<Vec3>,
}

impl EnemyHost for FlatHost {
    fn player(&self) -> PlayerTarget {
        self.player
    }
    fn raycast(&self, from: Vec3, dir: Vec3, max_t: f32, _hit_player: bool) -> Option<HostHit> {
        if dir.y >= -1e-6 {
            return None;
        }
        let t = (from.y - self.hf.height_at(from.x, from.z)) / -dir.y;
        if t > max_t || t < 0.0 {
            return None;
        }
        let p = from + dir * t;
        Some(HostHit { t, point: p, normal: Vec3::Y, surface: SurfaceKind::Rock, entity: EntityId::NONE, is_player: false })
    }
    fn line_clear(&self, _from: Vec3, _to: Vec3) -> bool {
        true
    }
    fn ground_height(&self, x: f32, z: f32) -> f32 {
        self.hf.height_at(x, z)
    }
    fn ground_normal(&self, x: f32, z: f32) -> Vec3 {
        self.hf.normal_at(x, z)
    }
    fn ground_surface(&self, _x: f32, _z: f32) -> SurfaceKind {
        SurfaceKind::Rock
    }
    fn find_path(&self, from: Vec3, to: Vec3, out: &mut Vec<Vec3>) -> bool {
        out.clear();
        out.push(from);
        out.push(to);
        true
    }
    fn nearest_walkable(&self, p: Vec3, _max_radius: f32) -> Option<Vec3> {
        Some(p)
    }
    fn walkable_line(&self, _from: Vec3, _to: Vec3) -> bool {
        true
    }
    fn patrol_points(&self) -> &[Vec3] {
        &self.patrol
    }
    fn noises(&self) -> &[Noise] {
        &[]
    }
    fn time(&self) -> f32 {
        self.time
    }
    fn day_factor(&self) -> f32 {
        1.0
    }
    fn fire_hitscan(&mut self, _owner: EntityId, _kind: TracerKind, _from: Vec3, dir: Vec3, _damage: f32) -> Vec3 {
        dir
    }
    fn fire_projectile(&mut self, _owner: EntityId, _kind: ProjectileKind, _pos: Vec3, _vel: Vec3, _damage: f32) {}
    fn damage_player(&mut self, _amount: f32, _from: Vec3) {}
    fn explode(&mut self, _owner: EntityId, _pos: Vec3, _radius: f32, _strength: f32) {}
    fn spawn_debris(&mut self, _model: Model, _pos: Vec3, _rot: Quat, _linvel: Vec3, _angvel: Vec3, _half_extents: Vec3, _mass: f32) {}
    fn emit(&mut self, _ev: GameEvent) {}
}

fn real_part_library() -> nocturne_procgen::types::PartLibrary {
    let mut b = Builder {
        hf: Heightfield::new_flat(3, 3, 1.0, Vec3::ZERO),
        mats: Vec::new(),
        meshes: Vec::new(),
        mesh_ix: HashMap::new(),
        statics: Vec::new(),
        dynamics: Vec::new(),
        lights: Vec::new(),
        pieces: HashMap::new(),
        base: 0.0,
        tri_stats: HashMap::new(),
    };
    build_parts(&mut b)
}

const DT: f32 = 1.0 / 60.0;

fn main() {
    let parts = real_part_library();
    let foot_part = parts.assemblies["walker"].iter().position(|p| p.name == "foot").unwrap() as u16;
    let body_part = parts.assemblies["walker"].iter().position(|p| p.name == "body").unwrap() as u16;
    // Resolved by name, never assumed positional order: the asset authors the rotors *before*
    // pod/frame/eye/gun inside `nocturne_procgen::meshkit::kit::machines::drone()` (a rotor loop runs ahead
    // of the body parts), so "pod" is NOT part index 0 in the real library. `kestrel_enemies` itself
    // never assumes this (every lookup goes through `PartTables`/`Assembly::model` by name); this
    // example's first draft got it wrong by hardcoding `part == 0`, which actually matched "rotor0" and
    // made the dumped flight path look like it was teleporting. Lesson for the guide notes.
    let pod_part = parts.assemblies["drone"].iter().position(|p| p.name == "pod").unwrap() as u16;

    // --- Tick walk cycle ---
    {
        let mut host = FlatHost { player: PlayerTarget { pos: Vec3::new(0.0, 1.0, 40.0), eye: Vec3::new(0.0, 1.6, 40.0), vel: Vec3::ZERO, alive: true, crouched: false, visibility: 1.0 }, time: 0.0, hf: Heightfield::new_flat(5, 5, 50.0, Vec3::new(-100.0, 0.0, -100.0)), patrol: vec![Vec3::new(0.0, 0.0, 40.0)] };
        let mut sys = EnemySystem::new(&parts, 1);
        sys.spawn(&mut host, EnemyKind::Tick, Vec3::new(0.0, 0.0, 0.0));

        println!("# tick_walk");
        println!("tick,t,body_x,body_y,body_z,body_tilt_deg,foot0_x,foot0_y,foot0_z,foot0_delta_m");
        let mut last_foot0: Option<Vec3> = None;
        let mut slip_max = 0.0f32;
        let mut stride_xs: Vec<f32> = Vec::new();
        for i in 0..600u32 {
            sys.tick(&mut host, DT);
            host.time += DT;
            let mut entities = Vec::new();
            let mut lights = Vec::new();
            let mut beams = Vec::new();
            sys.views(&mut entities, &mut lights, &mut beams);
            let body = entities.iter().find(|e| matches!(e.model, Model::Part { part, .. } if part == body_part));
            let foot0 = entities.iter().find(|e| matches!(e.model, Model::Part { part, .. } if part == foot_part));
            if let (Some(body), Some(foot0)) = (body, foot0) {
                // tilt from world-up: combines pitch+roll but is independent of yaw (see tests/tick_tests.rs).
                let tilt = (body.rot * Vec3::Y).angle_between(Vec3::Y).to_degrees();
                let delta = last_foot0.map(|p: Vec3| (foot0.pos - p).length()).unwrap_or(0.0);
                if last_foot0.is_some() {
                    if delta < 0.03 {
                        slip_max = slip_max.max(delta);
                    } else if delta > 0.2 {
                        stride_xs.push(foot0.pos.x);
                    }
                }
                last_foot0 = Some(foot0.pos);
                println!("{i},{:.4},{:.4},{:.4},{:.4},{tilt:.3},{:.4},{:.4},{:.4},{delta:.4}", i as f32 * DT, body.pos.x, body.pos.y, body.pos.z, foot0.pos.x, foot0.pos.y, foot0.pos.z);
            }
        }
        let stride_len = if stride_xs.len() >= 2 { (stride_xs[stride_xs.len() - 1] - stride_xs[0]).abs() / (stride_xs.len() - 1) as f32 } else { f32::NAN };
        eprintln!("# tick summary: approx max foot slip while planted = {slip_max:.4} m; approx stride spacing sample (x) = {stride_len:.4} m over {} swing events", stride_xs.len());
    }

    // --- Wasp flight path ---
    {
        let mut host = FlatHost { player: PlayerTarget { pos: Vec3::new(0.0, 1.0, 0.0), eye: Vec3::new(0.0, 1.6, 0.0), vel: Vec3::ZERO, alive: true, crouched: false, visibility: 1.0 }, time: 0.0, hf: Heightfield::new_flat(5, 5, 50.0, Vec3::new(-100.0, 0.0, -100.0)), patrol: vec![Vec3::new(10.0, 0.0, 0.0), Vec3::new(-10.0, 0.0, 10.0), Vec3::new(-10.0, 0.0, -10.0)] };
        let mut sys = EnemySystem::new(&parts, 2);
        sys.spawn(&mut host, EnemyKind::Wasp, Vec3::new(10.0, 0.0, 0.0));

        println!("# wasp_flight");
        println!("tick,t,x,y,z,bank_deg,speed");
        let mut prev_pos = None;
        let mut max_bank = 0.0f32;
        for i in 0..600u32 {
            sys.tick(&mut host, DT);
            host.time += DT;
            let mut entities = Vec::new();
            let mut lights = Vec::new();
            let mut beams = Vec::new();
            sys.views(&mut entities, &mut lights, &mut beams);
            if let Some(pod) = entities.iter().find(|e| matches!(e.model, Model::Part { assembly: "drone", part } if part == pod_part)) {
                let up = pod.rot * Vec3::Y;
                let bank = up.angle_between(Vec3::Y).to_degrees();
                max_bank = max_bank.max(bank);
                let speed = prev_pos.map(|p: Vec3| (pod.pos - p).length() / DT).unwrap_or(0.0);
                prev_pos = Some(pod.pos);
                println!("{i},{:.4},{:.4},{:.4},{:.4},{bank:.3},{speed:.3}", i as f32 * DT, pod.pos.x, pod.pos.y, pod.pos.z);
            }
        }
        eprintln!("# wasp summary: max bank angle observed = {max_bank:.2} deg over 10 s");
    }
}
