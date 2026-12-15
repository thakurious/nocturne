#![allow(dead_code)]
//! Shared test fixtures: a mock `EnemyHost` (flat or sloped ground, box obstacles, a scripted player)
//! and a cheap way to get the REAL `PartLibrary` (same mesh/socket/scalar data the actual game uses,
//! via `nocturne_procgen::level::builder::build_parts`) without generating a whole level.

use glam::{Quat, Vec2, Vec3};
use kestrel_proto::{EnemyHost, GameEvent, HostHit, Model, Noise, PlayerTarget, ProjectileKind, SurfaceKind, TracerKind};
use nocturne_ai::nav::{NavGrid, NavParams};
use nocturne_core::{Heightfield, Obb};
use nocturne_procgen::level::builder::{build_parts, Builder};
use nocturne_procgen::types::PartLibrary;
use std::collections::HashMap;

/// The real part/socket/scalar data for "drone"/"walker"/"turret", built the same way the actual game
/// does (`nocturne_procgen::level::builder::build_parts`) but without generating a whole level (no terrain,
/// no erosion): just the three enemy assemblies, which is fast enough for unit tests.
pub fn real_part_library() -> PartLibrary {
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

/// Axis-aligned box obstacle, standing on `y_base`.
pub fn aabb_box(center_xz: (f32, f32), half: Vec3, y_base: f32) -> Obb {
    Obb::axis_aligned(Vec3::new(center_xz.0, y_base + half.y, center_xz.1), half)
}

pub struct MockHost {
    pub hf: Heightfield,
    pub obstacles: Vec<Obb>,
    pub nav: NavGrid,
    pub player: PlayerTarget,
    pub player_health: f32,
    pub noises: Vec<Noise>,
    pub time: f32,
    pub day_factor: f32,
    pub patrol_points: Vec<Vec3>,

    pub events: Vec<GameEvent>,
    pub hitscans: Vec<(Vec3, Vec3, f32)>,
    pub projectiles: Vec<(ProjectileKind, Vec3, Vec3, f32)>,
    pub player_damage_events: Vec<(f32, Vec3)>,
    pub explosions: Vec<(Vec3, f32, f32)>,
    pub debris: Vec<(Model, Vec3, Quat, Vec3, Vec3, Vec3, f32)>,
}

impl MockHost {
    pub fn flat(size_m: f32) -> Self {
        Self::new(Heightfield::new_flat(5, 5, size_m, Vec3::new(-size_m * 2.0, 0.0, -size_m * 2.0)), Vec::new())
    }

    /// A heightfield sloped `deg` degrees, rising toward +z.
    pub fn sloped(size_m: f32, samples: usize, deg: f32) -> Self {
        let mut hf = Heightfield::new_flat(samples, samples, size_m / (samples as f32 - 1.0), Vec3::new(-size_m / 2.0, 0.0, -size_m / 2.0));
        let slope = deg.to_radians().tan();
        for iz in 0..samples {
            let z = -size_m / 2.0 + iz as f32 * (size_m / (samples as f32 - 1.0));
            for ix in 0..samples {
                hf.heights[iz * samples + ix] = z * slope;
            }
        }
        Self::new(hf, Vec::new())
    }

    pub fn with_obstacles(size_m: f32, obstacles: Vec<Obb>) -> Self {
        Self::new(Heightfield::new_flat(5, 5, size_m, Vec3::new(-size_m * 2.0, 0.0, -size_m * 2.0)), obstacles)
    }

    fn new(hf: Heightfield, obstacles: Vec<Obb>) -> Self {
        let nav = NavGrid::build(&hf, &obstacles, &NavParams { cell_size: 0.5, ..NavParams::default() });
        Self {
            hf,
            obstacles,
            nav,
            player: PlayerTarget { pos: Vec3::new(0.0, 1.0, 10.0), eye: Vec3::new(0.0, 1.6, 10.0), vel: Vec3::ZERO, alive: true, crouched: false, visibility: 1.0 },
            player_health: 100.0,
            noises: Vec::new(),
            time: 0.0,
            day_factor: 1.0,
            patrol_points: vec![Vec3::new(-8.0, 0.0, -8.0), Vec3::new(8.0, 0.0, -8.0), Vec3::new(8.0, 0.0, 8.0), Vec3::new(-8.0, 0.0, 8.0)],
            events: Vec::new(),
            hitscans: Vec::new(),
            projectiles: Vec::new(),
            player_damage_events: Vec::new(),
            explosions: Vec::new(),
            debris: Vec::new(),
        }
    }

    pub fn advance(&mut self, dt: f32) {
        self.time += dt;
    }

    fn ray_obb(&self, from: Vec3, dir: Vec3, max_t: f32, o: &Obb) -> Option<(f32, Vec3, Vec3)> {
        // slab test in the box's local frame
        let inv = o.rot.inverse();
        let lo = inv * (from - o.center);
        let ld = inv * dir;
        let mut tmin = 0.0f32;
        let mut tmax = max_t;
        let mut normal = Vec3::ZERO;
        for axis in 0..3 {
            let (o_, d_, h_) = match axis {
                0 => (lo.x, ld.x, o.half.x),
                1 => (lo.y, ld.y, o.half.y),
                _ => (lo.z, ld.z, o.half.z),
            };
            if d_.abs() < 1e-7 {
                if o_.abs() > h_ {
                    return None;
                }
                continue;
            }
            let mut t0 = (-h_ - o_) / d_;
            let mut t1 = (h_ - o_) / d_;
            let mut n = -1.0f32;
            if t0 > t1 {
                std::mem::swap(&mut t0, &mut t1);
                n = 1.0;
            }
            if t0 > tmin {
                tmin = t0;
                normal = match axis {
                    0 => Vec3::new(n, 0.0, 0.0),
                    1 => Vec3::new(0.0, n, 0.0),
                    _ => Vec3::new(0.0, 0.0, n),
                };
            }
            tmax = tmax.min(t1);
            if tmin > tmax {
                return None;
            }
        }
        if tmin <= 0.0 || tmin > max_t {
            return None;
        }
        Some((tmin, from + dir * tmin, o.rot * normal))
    }

    fn ray_ground(&self, from: Vec3, dir: Vec3, max_t: f32) -> Option<(f32, Vec3, Vec3)> {
        if dir.y.abs() < 1e-6 {
            // near-horizontal: sample a few points for a crossing (good enough for tests' flat/sloped grids)
            let steps = 64;
            let mut prev = from.y - self.hf.height_at(from.x, from.z);
            for k in 1..=steps {
                let t = max_t * k as f32 / steps as f32;
                let p = from + dir * t;
                let d = p.y - self.hf.height_at(p.x, p.z);
                if d <= 0.0 && prev > 0.0 {
                    return Some((t, p, self.hf.normal_at(p.x, p.z)));
                }
                prev = d;
            }
            return None;
        }
        let steps = 256;
        let mut prev = from.y - self.hf.height_at(from.x, from.z);
        for k in 1..=steps {
            let t = max_t * k as f32 / steps as f32;
            let p = from + dir * t;
            let d = p.y - self.hf.height_at(p.x, p.z);
            if d <= 0.0 && prev > 0.0 {
                return Some((t, p, self.hf.normal_at(p.x, p.z)));
            }
            prev = d;
        }
        None
    }

    fn ray_player(&self, from: Vec3, dir: Vec3, max_t: f32) -> Option<(f32, Vec3, Vec3)> {
        let center = self.player.pos + Vec3::Y * 0.9;
        let oc = from - center;
        let b = oc.dot(dir);
        let r = 0.6f32;
        let c = oc.dot(oc) - r * r;
        let disc = b * b - c;
        if disc < 0.0 {
            return None;
        }
        let sq = disc.sqrt();
        let t = if -b - sq >= 0.0 { -b - sq } else { -b + sq };
        if t < 0.0 || t > max_t {
            return None;
        }
        let p = from + dir * t;
        Some((t, p, (p - center).normalize_or_zero()))
    }
}

impl EnemyHost for MockHost {
    fn player(&self) -> PlayerTarget {
        self.player
    }

    fn raycast(&self, from: Vec3, dir: Vec3, max_t: f32, hit_player: bool) -> Option<HostHit> {
        let dir = dir.normalize_or_zero();
        if dir == Vec3::ZERO || max_t <= 0.0 {
            return None;
        }
        let mut best: Option<(f32, Vec3, Vec3, bool)> = None;
        if let Some((t, p, n)) = self.ray_ground(from, dir, max_t) {
            if best.map_or(true, |b| t < b.0) {
                best = Some((t, p, n, false));
            }
        }
        for o in &self.obstacles {
            if let Some((t, p, n)) = self.ray_obb(from, dir, max_t, o) {
                if best.map_or(true, |b| t < b.0) {
                    best = Some((t, p, n, false));
                }
            }
        }
        if hit_player && self.player.alive {
            if let Some((t, p, n)) = self.ray_player(from, dir, max_t) {
                if best.map_or(true, |b| t < b.0) {
                    best = Some((t, p, n, true));
                }
            }
        }
        best.map(|(t, point, normal, is_player)| HostHit { t, point, normal, surface: SurfaceKind::Rock, entity: kestrel_proto::EntityId::NONE, is_player })
    }

    fn line_clear(&self, from: Vec3, to: Vec3) -> bool {
        let d = to - from;
        let dist = d.length();
        if dist < 1e-5 {
            return true;
        }
        match self.raycast(from, d / dist, dist - 0.05, false) {
            Some(_) => false,
            None => true,
        }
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
        self.nav.find_path(from, to, out)
    }
    fn nearest_walkable(&self, p: Vec3, max_radius: f32) -> Option<Vec3> {
        self.nav.nearest_walkable(p, max_radius)
    }
    fn walkable_line(&self, from: Vec3, to: Vec3) -> bool {
        self.nav.raycast_walkable(from, to)
    }
    fn patrol_points(&self) -> &[Vec3] {
        &self.patrol_points
    }
    fn noises(&self) -> &[Noise] {
        &self.noises
    }
    fn time(&self) -> f32 {
        self.time
    }
    fn day_factor(&self) -> f32 {
        self.day_factor
    }

    fn fire_hitscan(&mut self, _owner: kestrel_proto::EntityId, _kind: TracerKind, from: Vec3, dir: Vec3, damage: f32) -> Vec3 {
        let dir = dir.normalize_or_zero();
        self.hitscans.push((from, dir, damage));
        let hit = self.raycast(from, dir, 200.0, true);
        if let Some(h) = &hit {
            if h.is_player {
                self.player_health -= damage;
                self.player_damage_events.push((damage, from));
            }
        }
        hit.map(|h| h.point).unwrap_or(from + dir * 200.0)
    }

    fn fire_projectile(&mut self, _owner: kestrel_proto::EntityId, kind: ProjectileKind, pos: Vec3, vel: Vec3, damage: f32) {
        self.projectiles.push((kind, pos, vel, damage));
    }

    fn damage_player(&mut self, amount: f32, from: Vec3) {
        self.player_health -= amount;
        self.player_damage_events.push((amount, from));
    }

    fn explode(&mut self, _owner: kestrel_proto::EntityId, pos: Vec3, radius: f32, strength: f32) {
        self.explosions.push((pos, radius, strength));
    }

    fn spawn_debris(&mut self, model: Model, pos: Vec3, rot: Quat, linvel: Vec3, angvel: Vec3, half_extents: Vec3, mass: f32) {
        self.debris.push((model, pos, rot, linvel, angvel, half_extents, mass));
    }

    fn emit(&mut self, ev: GameEvent) {
        self.events.push(ev);
    }
}

pub fn xz(v: Vec3) -> Vec2 {
    Vec2::new(v.x, v.z)
}
