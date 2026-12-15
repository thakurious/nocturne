//! `Core`: every piece of simulated state except the machines. It implements `kestrel_proto::EnemyHost`
//! (host.rs); `World` (world.rs) pairs it with the `EnemySystem` so the machines can borrow the host while
//! the world is being ticked.

use crate::ents::*;
use crate::player::*;
use crate::util::{dir_from_angles, finite3};
use crate::tools::{Fabricator, Gauntlet};
use crate::weapons::Weapons;
use glam::{Quat, Vec2, Vec3};
use kestrel_enemies::EnemySystem;
use kestrel_proto::*;
use nocturne_ai::nav::{NavGrid, NavParams};
use nocturne_core::{Obb, Rng, SurfaceKind};
use nocturne_physics::*;
use nocturne_procgen::types::{self as pg, LevelDesc, PropKind, PropShape};

pub const TICK_DT: f32 = nocturne_core::SIM_DT;
pub const MAX_PROPS: u32 = 400;
pub const MAX_DEBRIS: usize = 260;
pub const MAX_BODIES: usize = 1200;

#[derive(Clone, Debug)]
pub struct PropInfo {
    pub kind: PropKind,
    pub shape: Shape,
    /// Local half extents of the shape's bounding box.
    pub half: Vec3,
    pub mass: f32,
    pub surface: SurfaceKind,
    pub health: f32,
    pub explosive: bool,
}

#[derive(Clone, Debug)]
pub struct DebrisInfo {
    pub model: Model,
    pub half: Vec3,
    pub mass: f32,
    pub surface: SurfaceKind,
}

/// Level data the sim keeps after construction (the heavy meshes and textures are not retained).
pub struct LevelInfo {
    pub props: Vec<PropInfo>,
    pub dynamics: Vec<(u16, Vec3, Quat)>,
    pub enemy_spawns: Vec<(EnemyKind, Vec3)>,
    pub lamps: Vec<pg::LightDef>,
    pub patrol: Vec<Vec3>,
    pub pois: Vec<(String, Vec3)>,
    pub spawn: Vec3,
    pub spawn_yaw: f32,
    pub wood_debris: Vec<DebrisInfo>,
    pub metal_debris: Vec<DebrisInfo>,
    pub bounds_min: Vec2,
    pub bounds_max: Vec2,
    pub floor_y: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Bolt {
    pub id: u32,
    pub owner: EntityId,
    pub pos: Vec3,
    pub prev: Vec3,
    pub vel: Vec3,
    pub damage: f32,
    pub age: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct PendingExplosion {
    pub pos: Vec3,
    pub radius: f32,
    pub strength: f32,
    pub by_player: bool,
    pub owner: EntityId,
    pub delay: f32,
}

#[derive(Clone, Copy, Debug)]
pub enum HitWhat {
    Terrain,
    Static,
    Body(BodyHandle),
    Enemy { id: EntityId, kind: EnemyKind, weak_spot: bool },
}

#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub t: f32,
    pub point: Vec3,
    pub normal: Vec3,
    pub surface: SurfaceKind,
    pub what: HitWhat,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Counters {
    pub shots: u32,
    pub kills: u32,
    pub deaths: u32,
    pub damage_taken: f32,
    pub props_broken: u32,
    pub explosions: u32,
    pub contacts_raised: u32,
    pub contacts_dropped: u32,
}

pub struct Core {
    pub phys: PhysicsWorld,
    pub ctrl: CharacterController,
    pub cs: CharacterState,
    pub nav: NavGrid,
    pub lv: LevelInfo,
    pub player: Player,
    pub weapons: Weapons,
    pub gauntlet: Gauntlet,
    pub fab: Fabricator,
    pub ents: Ents,
    pub bolts: Vec<Bolt>,
    pub noises: Vec<Noise>,
    pub ev: Vec<GameEvent>,
    pub explosions: Vec<PendingExplosion>,
    pub rng: Rng,
    pub seed: u64,
    pub tick: u64,
    pub time: f32,
    pub tod: f32,
    pub day_rate: f32,
    pub time_scale: f32,
    pub god: bool,
    pub inf_ammo: bool,
    pub passive: bool,
    pub next_id: u32,
    pub stats: Counters,
    pub aim: Option<Hit>,
    pub aim_ent: u32,
    pub dt: f32,
    pub contact_buf: Vec<ContactEvent>,
    pub collision_tokens: f32,
    pub detonations_this_tick: u32,
    pub nav_dirty: f32,
    pub stamp_budget: u32,
    pub phys_ms: f32,
    pub enemies_ms: f32,
    pub last_tick_ms: f32,
    /// Per-phase milliseconds of the last tick: cmds, player, weapons, machines, bolts+explosions, ents, physics, contacts.
    pub prof: [f32; 8],
    /// Nav query accounting for the machines: (calls, failed calls, total ms, worst single ms).
    pub nav_stats: std::cell::Cell<(u32, u32, f32, f32)>,
    /// Node expansions left for machine path queries this tick.
    pub path_pool: std::cell::Cell<u32>,
    pub path_search: std::cell::RefCell<nocturne_ai::nav::PathSearch>,
    /// Goal cells (2 m buckets) whose search failed or ran out of budget recently, with their expiry time.
    pub path_fail: std::cell::RefCell<Vec<((i32, i32), f32)>>,
    /// Used by `load`: the next allocated id is this one (restores saved entity ids).
    pub force_id: Option<u32>,
}

fn map_enemy(k: pg::EnemyKind) -> EnemyKind {
    match k {
        pg::EnemyKind::Drone => EnemyKind::Wasp,
        pg::EnemyKind::Walker => EnemyKind::Tick,
        pg::EnemyKind::Turret => EnemyKind::Sentry,
    }
}

fn to_shape(s: PropShape) -> Shape {
    match s {
        PropShape::Box { half } => Shape::Box { half },
        PropShape::Sphere { radius } => Shape::Sphere { radius },
        PropShape::Capsule { radius, half_height } => Shape::Capsule { radius, half_height },
    }
}

fn shape_half(s: Shape) -> Vec3 {
    match s {
        Shape::Box { half } => half,
        Shape::Sphere { radius } => Vec3::splat(radius),
        Shape::Capsule { radius, half_height } => Vec3::new(radius, radius + half_height, radius),
    }
}

/// Props are solid in the level data (density x volume); real crates and drums are hollow. Mass overrides per kind
/// (kg), from the toy-design table in docs/references/gameplay-ai-feel-level.md 3.7.
fn prop_mass(kind: PropKind, vol: f32, density: f32) -> f32 {
    match kind {
        PropKind::WoodCrate => 60.0,
        PropKind::MetalCrate => 90.0,
        PropKind::Barrel => 45.0,
        PropKind::ExplosiveBarrel => 55.0,
        PropKind::Tire => 14.0,
        PropKind::Plank => 9.0,
        PropKind::Sphere => 30.0,
        PropKind::Cone => 5.0,
        PropKind::Pallet => 22.0,
        PropKind::TargetDummy => 28.0,
        _ => (vol * density).max(0.5),
    }
}

pub const WOOD_DEBRIS: [&str; 4] = ["plank_piece0", "plank_piece1", "splinter0", "splinter1"];
pub const METAL_DEBRIS: [&str; 8] = ["debris0", "debris1", "debris2", "debris3", "debris4", "debris5", "debris6", "debris7"];

fn debris_infos(level: &LevelDesc, names: &'static [&'static str], density: f32, surface: SurfaceKind) -> Vec<DebrisInfo> {
    let mut out = Vec::new();
    for &name in names {
        let Some(parts) = level.parts.assemblies.get(name) else { continue };
        let Some(p) = parts.first() else { continue };
        let Some(m) = level.meshes.get(p.mesh) else { continue };
        let bb = m.mesh.aabb();
        let half = ((bb.max - bb.min) * 0.5 * p.local.scale).abs().max(Vec3::splat(0.015));
        let vol = 8.0 * half.x * half.y * half.z;
        let mass = (vol * density * 0.35).clamp(0.25, 12.0);
        out.push(DebrisInfo { model: Model::Part { assembly: name, part: 0 }, half, mass, surface });
    }
    out
}

impl Core {
    pub fn build(level: &LevelDesc, seed: u64) -> Core {
        let mut phys = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
        phys.set_heightfield(level.heightfield.clone(), SurfaceKind::Sand);
        let mut obstacles: Vec<Obb> = Vec::new();
        for sp in &level.statics {
            for o in &sp.colliders {
                phys.add_static(*o, sp.surface, 0);
                obstacles.push(*o);
            }
        }
        let params = NavParams { extra_component_radii: vec![0.7], ..NavParams::default() };
        let nav = NavGrid::build(&level.heightfield, &obstacles, &params);

        let props: Vec<PropInfo> = level
            .prop_defs
            .iter()
            .map(|d| {
                let shape = to_shape(d.shape);
                let mass = prop_mass(d.kind, shape.volume(), d.density);
                PropInfo { kind: d.kind, shape, half: shape_half(shape), mass, surface: d.surface, health: d.health, explosive: d.explosive }
            })
            .collect();
        let find_def = |k: PropKind| level.prop_defs.iter().position(|d| d.kind == k).map(|i| i as u16);
        let dynamics: Vec<(u16, Vec3, Quat)> = level
            .dynamics
            .iter()
            .filter_map(|d| find_def(d.kind).map(|i| (i, d.transform.pos, d.transform.rot)))
            .collect();
        let hf = &level.heightfield;
        let (floor_y, _) = hf.min_max_height();
        let spawn = level.player_spawn.pos;
        let f = level.player_spawn.rot * Vec3::NEG_Z;
        let spawn_yaw = f.x.atan2(-f.z);
        let lv = LevelInfo {
            props,
            dynamics,
            enemy_spawns: level.enemy_spawns.iter().map(|e| (map_enemy(e.kind), e.pos)).collect(),
            lamps: level.lights.clone(),
            patrol: level.patrol_points.clone(),
            pois: level.points_of_interest.clone(),
            spawn,
            spawn_yaw,
            wood_debris: debris_infos(level, &WOOD_DEBRIS, 450.0, SurfaceKind::Wood),
            metal_debris: debris_infos(level, &METAL_DEBRIS, 1500.0, SurfaceKind::Metal),
            bounds_min: hf.world_min(),
            bounds_max: hf.world_max(),
            floor_y,
        };
        let mut ctrl = CharacterController::default();
        ctrl.radius = RADIUS;
        ctrl.half_height = HALF_STAND;
        ctrl.filter.mask = !(LAYER_HELD | LAYER_DEBRIS);
        let mut core = Core {
            phys,
            ctrl,
            cs: CharacterState::new(spawn + Vec3::Y * 1.0),
            nav,
            lv,
            player: Player::new(spawn_yaw),
            weapons: Weapons::new(),
            gauntlet: Gauntlet::default(),
            fab: Fabricator::default(),
            ents: Ents::default(),
            bolts: Vec::new(),
            noises: Vec::new(),
            ev: Vec::new(),
            explosions: Vec::new(),
            rng: Rng::new(seed),
            seed,
            tick: 0,
            time: 0.0,
            tod: 17.5,
            day_rate: 0.0,
            time_scale: 1.0,
            god: false,
            inf_ammo: false,
            passive: false,
            next_id: 1,
            stats: Counters::default(),
            aim: None,
            aim_ent: 0,
            dt: TICK_DT,
            contact_buf: Vec::new(),
            collision_tokens: 20.0,
            detonations_this_tick: 0,
            nav_dirty: 0.0,
            stamp_budget: 0,
            phys_ms: 0.0,
            enemies_ms: 0.0,
            last_tick_ms: 0.0,
            prof: [0.0; 8],
            nav_stats: std::cell::Cell::new((0, 0, 0.0, 0.0)),
            path_pool: std::cell::Cell::new(0),
            path_search: std::cell::RefCell::new(nocturne_ai::nav::PathSearch::new()),
            path_fail: std::cell::RefCell::new(Vec::new()),
            force_id: None,
        };
        core.place_player(spawn, spawn_yaw);
        core.spawn_level_dynamics();
        core
    }

    pub fn spawn_level_dynamics(&mut self) {
        let list = self.lv.dynamics.clone();
        for (def, pos, rot) in list {
            self.spawn_prop(def, pos, rot, Vec3::ZERO);
        }
    }

    pub fn alloc_id(&mut self) -> u32 {
        if let Some(id) = self.force_id.take() {
            return id;
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        if self.next_id >= ENEMY_ID_BASE {
            self.next_id = 1;
        }
        id
    }

    // ------------------------------------------------------------------ spawning

    pub fn spawn_prop(&mut self, def: u16, pos: Vec3, rot: Quat, linvel: Vec3) -> Option<u32> {
        let info = self.lv.props.get(def as usize)?.clone();
        if self.phys.stats().bodies >= MAX_BODIES {
            return None;
        }
        let id = self.alloc_id();
        let (f, r) = info.surface.physical();
        let mut d = BodyDesc::new(info.shape, pos);
        d.rot = rot;
        d.linvel = linvel;
        d.mass = Some(info.mass);
        d.surface = info.surface;
        d.friction = f.max(0.5);
        d.restitution = r;
        d.user = id as u64;
        d.ccd = info.shape.inner_radius() < 0.35;
        d.linear_damping = 0.02;
        d.angular_damping = 0.08;
        let body = self.phys.add_body(d);
        self.ents.insert(Ent {
            id,
            body,
            kind: EntKind::Prop { def },
            health: info.health,
            max_health: info.health,
            mass: info.mass,
            frozen: false,
            saved_inv: (0.0, Vec3::ZERO),
            fuse: None,
            fuse_by_player: false,
            thrown: 0.0,
            hit_cd: 0.0,
            age: 0.0,
            asleep_time: 0.0,
            stamped: None,
            held: false,
            doomed: false,
        });
        Some(id)
    }

    pub fn spawn_debris_ent(&mut self, model: Model, pos: Vec3, rot: Quat, linvel: Vec3, angvel: Vec3, half: Vec3, mass: f32, surface: SurfaceKind) -> Option<u32> {
        // keep the debris budget: drop the oldest one when full
        let mut count = 0usize;
        let mut oldest: Option<(usize, f32)> = None;
        for (i, e) in self.ents.iter() {
            if matches!(e.kind, EntKind::Debris { .. }) {
                count += 1;
                if oldest.map_or(true, |(_, a)| e.age > a) {
                    oldest = Some((i, e.age));
                }
            }
        }
        if count >= MAX_DEBRIS {
            if let Some((i, _)) = oldest {
                self.remove_ent(i);
            }
        }
        if self.phys.stats().bodies >= MAX_BODIES {
            return None;
        }
        let id = self.alloc_id();
        let (f, r) = surface.physical();
        let mut d = BodyDesc::new(Shape::Box { half: half.max(Vec3::splat(0.012)) }, pos);
        d.rot = if rot.is_finite() && rot.length_squared() > 0.5 { rot.normalize() } else { Quat::IDENTITY };
        d.linvel = if finite3(linvel) { linvel } else { Vec3::ZERO };
        d.angvel = if finite3(angvel) { angvel } else { Vec3::ZERO };
        d.mass = Some(mass.max(0.05));
        d.surface = surface;
        d.friction = f.max(0.5);
        d.restitution = r.min(0.3);
        d.user = id as u64;
        d.layer = LAYER_DEBRIS;
        d.mask = !LAYER_DEBRIS;
        d.angular_damping = 0.15;
        d.linear_damping = 0.05;
        let body = self.phys.add_body(d);
        self.ents.insert(Ent {
            id,
            body,
            kind: EntKind::Debris { model },
            health: 1.0,
            max_health: 1.0,
            mass,
            frozen: false,
            saved_inv: (0.0, Vec3::ZERO),
            fuse: None,
            fuse_by_player: false,
            thrown: 0.0,
            hit_cd: 0.0,
            age: 0.0,
            asleep_time: 0.0,
            stamped: None,
            held: false,
            doomed: false,
        });
        Some(id)
    }

    pub fn spawn_grenade(&mut self, pos: Vec3, vel: Vec3, by_player: bool) -> Option<u32> {
        if self.phys.stats().bodies >= MAX_BODIES {
            return None;
        }
        let id = self.alloc_id();
        let mut d = BodyDesc::new(Shape::Sphere { radius: 0.06 }, pos);
        d.mass = Some(0.45);
        d.linvel = vel;
        d.restitution = 0.45;
        d.friction = 0.5;
        d.surface = SurfaceKind::Metal;
        d.ccd = true;
        d.user = id as u64;
        d.linear_damping = 0.02;
        d.angular_damping = 0.3;
        d.can_sleep = false;
        let body = self.phys.add_body(d);
        self.ents.insert(Ent {
            id,
            body,
            kind: EntKind::Grenade { fuse: crate::weapons::GRENADE_FUSE, by_player },
            health: 1.0,
            max_health: 1.0,
            mass: 0.45,
            frozen: false,
            saved_inv: (0.0, Vec3::ZERO),
            fuse: None,
            fuse_by_player: by_player,
            thrown: 0.0,
            hit_cd: 0.0,
            age: 0.0,
            asleep_time: 0.0,
            stamped: None,
            held: false,
            doomed: false,
        });
        Some(id)
    }

    /// Remove an entity and its body (and its nav stamp). No events.
    pub fn remove_ent(&mut self, idx: usize) {
        if let Some(e) = self.ents.remove(idx) {
            if let Some(o) = e.stamped {
                self.nav.stamp_obstacle(&o, false);
            }
            if self.gauntlet.held == Some(e.id) {
                self.gauntlet.held = None;
            }
            self.phys.remove_body(e.body);
        }
    }

    // ------------------------------------------------------------------ queries

    pub fn ray_world(&self, from: Vec3, dir: Vec3, max_t: f32) -> Option<RayHit> {
        self.phys.raycast(nocturne_core::Ray::new(from, dir), max_t, QueryFilter::all())
    }

    /// Nearest of world geometry, props and machines along a player shot (with a small near-miss allowance for
    /// machines: an inflated sphere test when the exact ray misses).
    pub fn trace_player_shot(&self, enemies: &EnemySystem, from: Vec3, dir: Vec3, max_t: f32) -> Option<Hit> {
        let world = self.ray_world(from, dir, max_t);
        let wt = world.map_or(max_t, |h| h.t);
        let mut best: Option<Hit> = world.map(|h| Hit {
            t: h.t,
            point: h.point,
            normal: h.normal,
            surface: h.surface,
            what: match h.collider {
                ColliderRef::Terrain => HitWhat::Terrain,
                ColliderRef::Static(_) => HitWhat::Static,
                ColliderRef::Body(b) => HitWhat::Body(b),
            },
        });
        if let Some(eh) = enemies.raycast(from, dir, wt) {
            if eh.t <= wt {
                best = Some(Hit { t: eh.t, point: eh.point, normal: eh.normal, surface: SurfaceKind::Machine, what: HitWhat::Enemy { id: eh.id, kind: eh.kind, weak_spot: eh.weak_spot } });
            }
        } else {
            // near-miss forgiveness: 4 cm at 25 m, scaling with distance, capped at 12 cm
            let mut vols = Vec::new();
            enemies.volumes(&mut vols);
            let mut nearest: Option<(f32, EnemyVolume)> = None;
            for v in &vols {
                let to = v.center - from;
                let t = to.dot(dir);
                if t < 0.5 || t > wt {
                    continue;
                }
                let slack = (0.04 * t / 25.0).clamp(0.01, 0.12);
                let d = (to - dir * t).length();
                if d <= v.radius + slack && nearest.map_or(true, |(nt, _)| t < nt) {
                    nearest = Some((t, *v));
                }
            }
            if let Some((t, v)) = nearest {
                let p = from + dir * t;
                let n = (p - v.center).normalize_or_zero();
                best = Some(Hit { t, point: p, normal: if n == Vec3::ZERO { -dir } else { n }, surface: SurfaceKind::Machine, what: HitWhat::Enemy { id: v.id, kind: v.kind, weak_spot: false } });
            }
        }
        best
    }

    pub fn update_aim(&mut self, enemies: &EnemySystem) {
        let eye = self.eye_pos();
        let dir = dir_from_angles(self.player.yaw, self.player.pitch);
        self.aim = self.trace_player_shot(enemies, eye, dir, 40.0);
        self.aim_ent = match self.aim {
            Some(Hit { what: HitWhat::Body(h), .. }) => self.ents.idx_of_body(h).and_then(|i| self.ents.get(i)).map_or(0, |e| e.id),
            _ => 0,
        };
    }

    pub fn noise(&mut self, pos: Vec3, loudness: f32, by_player: bool) {
        if self.noises.len() >= 48 {
            self.noises.remove(0);
        }
        self.noises.push(Noise { pos, loudness, age: 0.0, by_player });
    }

    pub fn ground_h(&self, x: f32, z: f32) -> f32 {
        self.phys.heightfield().map_or(0.0, |h| h.height_at(x, z))
    }

    // ------------------------------------------------------------------ time of day

    pub fn day_factor_at(tod: f32) -> f32 {
        // sunrise 6.0, sunset 19.0; smooth elevation proxy
        let t = tod.rem_euclid(24.0);
        let e = if (6.0..=19.0).contains(&t) { (std::f32::consts::PI * (t - 6.0) / 13.0).sin() } else { -0.3 };
        crate::util::smoothstep(0.0, 0.25, e)
    }
    pub fn day_factor(&self) -> f32 {
        Self::day_factor_at(self.tod)
    }

    /// 0..1 how easy the player is to see right now.
    pub fn player_visibility(&self) -> f32 {
        let day = self.day_factor();
        let mut vis = 0.18 + 0.82 * day;
        let p = self.cs.pos;
        if self.player.flashlight {
            vis = vis.max(0.9);
        }
        if vis < 0.95 {
            for l in &self.lv.lamps {
                let d = (l.pos - p).length();
                if d < l.radius {
                    let mut k = 1.0 - d / l.radius;
                    if let Some((dir, _inner, outer)) = l.spot {
                        let c = (p - l.pos).normalize_or_zero().dot(dir.normalize_or_zero());
                        if c < outer.cos() {
                            k = 0.0;
                        }
                    }
                    vis = vis.max(0.9 * k.sqrt());
                }
            }
        }
        if self.player.crouched {
            vis *= 0.9;
        }
        vis.clamp(0.05, 1.0)
    }

    // ------------------------------------------------------------------ invariants / stats

    pub fn count_awake(&self) -> u32 {
        self.phys.stats().awake as u32
    }
}

pub fn quat_ok(q: Quat) -> bool {
    q.is_finite() && (q.length_squared() - 1.0).abs() < 0.01
}
