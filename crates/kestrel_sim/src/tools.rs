//! The Grav Gauntlet (grab, hold, throw, shockwave) and the Fabricator (place, delete, freeze).
//!
//! Hold mechanism: docs/references/physics-movement.md 3.4.2 (Half-Life 2 physcannon behaviour: hold point scaled by
//! object size and clipped against walls, mass limit, drop rules, contact factor, throw speed). Instead of a solver
//! joint the held body is driven with an implicit (unconditionally stable) critically-damped spring on its velocity,
//! speed-capped; it keeps colliding with the world but lives on a layer the player capsule ignores.

use crate::core::*;
use crate::ents::*;
use crate::util::*;
use glam::{Quat, Vec3};
use kestrel_enemies::EnemySystem;
use kestrel_proto::*;
use nocturne_core::SurfaceKind;
use nocturne_physics::{BodyHandle, ColliderRef, QueryFilter};

pub const MAX_HOLD_MASS: f32 = 130.0;
pub const GRAB_RANGE: f32 = 7.0;
const SHOCK_RANGE: f32 = 10.0;
const SHOCK_HALF_ANGLE_DEG: f32 = 32.0;
const SHOCK_COOLDOWN: f32 = 1.6;

#[derive(Clone, Debug, Default)]
pub struct Gauntlet {
    pub held: Option<u32>,
    pub rot_off: Quat,
    pub hold_dist: f32,
    pub grab_time: f32,
    pub err_time: f32,
    pub contact_factor: f32,
    pub last_pos: Vec3,
    pub last_cmd: Vec3,
    /// Spring error (m) recorded last tick, for tests.
    pub last_err: f32,
}

impl Gauntlet {
    pub fn held_id(&self) -> EntityId {
        EntityId(self.held.unwrap_or(0))
    }
}

#[derive(Clone, Debug)]
pub struct Fabricator {
    pub item: FabItem,
    pub flash: f32,
}
impl Default for Fabricator {
    fn default() -> Self {
        Self { item: FabItem::Prop(0), flash: 0.0 }
    }
}

/// Where the Fabricator would put the selected item right now.
#[derive(Clone, Copy, Debug)]
pub struct FabPreview {
    pub item: FabItem,
    pub pos: Vec3,
    pub rot: Quat,
    pub valid: bool,
}

fn support_along(half: Vec3, rot: Quat, n: Vec3) -> f32 {
    let m = glam::Mat3::from_quat(rot);
    half.x * m.x_axis.dot(n).abs() + half.y * m.y_axis.dot(n).abs() + half.z * m.z_axis.dot(n).abs()
}

impl Core {
    // ================================================================== Grav Gauntlet

    pub(crate) fn update_gauntlet(&mut self, enemies: &mut EnemySystem, inp: &PlayerInput, dt: f32) {
        if let Some(id) = self.gauntlet.held {
            let alive = self.ents.idx_of_id(id).and_then(|i| self.ents.get(i)).is_some();
            if !alive {
                self.gauntlet.held = None;
                self.weapons.burden = 0.0;
            }
        }
        if self.gauntlet.held.is_some() {
            if inp.pressed.has(Buttons::FIRE) {
                self.throw_held();
            } else if inp.pressed.has(Buttons::USE) || inp.pressed.has(Buttons::ALT_FIRE) {
                self.release_held(false);
            } else {
                self.hold_step(dt);
            }
        } else {
            if inp.pressed.has(Buttons::FIRE) || inp.pressed.has(Buttons::USE) {
                self.try_grab();
            } else if inp.pressed.has(Buttons::ALT_FIRE) && self.weapons.shockwave_cd <= 0.0 {
                self.shockwave(enemies);
            }
        }
    }

    fn try_grab(&mut self) {
        let eye = self.eye_pos();
        let dir = dir_from_angles(self.player.yaw, self.player.pitch);
        let hit = self.phys.sphere_cast(eye, 0.2, dir, GRAB_RANGE, QueryFilter::all());
        let Some(h) = hit else {
            self.ev.push(GameEvent::UiDeny);
            return;
        };
        let ColliderRef::Body(handle) = h.collider else {
            self.ev.push(GameEvent::UiDeny);
            return;
        };
        let Some(idx) = self.ents.idx_of_body(handle) else {
            self.ev.push(GameEvent::UiDeny);
            return;
        };
        let (id, mass, kind) = {
            let e = self.ents.get(idx).unwrap();
            (e.id, e.mass, e.kind)
        };
        if matches!(kind, EntKind::Grenade { .. }) || mass > MAX_HOLD_MASS {
            self.ev.push(GameEvent::UiDeny);
            return;
        }
        if self.ents.get(idx).unwrap().frozen {
            self.set_frozen(idx, false);
        }
        let Some(b) = self.phys.body_mut(handle) else { return };
        let radius = b.shape.bound_radius();
        b.layer = LAYER_HELD;
        b.gravity_scale = 0.0;
        b.ccd = true;
        b.angular_damping = 1.5;
        b.linear_damping = 0.2;
        let rot = b.rot;
        let pos = b.pos;
        self.gauntlet = Gauntlet {
            held: Some(id),
            rot_off: yaw_rot(self.player.yaw).inverse() * rot,
            hold_dist: (1.3 + radius * 1.1).clamp(1.5, 2.9),
            grab_time: 0.0,
            err_time: 0.0,
            contact_factor: 1.0,
            last_pos: pos,
            last_cmd: Vec3::ZERO,
            last_err: 0.0,
        };
        if let Some(e) = self.ents.get_mut(idx) {
            e.held = true;
            e.asleep_time = 0.0;
        }
        self.weapons.burden = (mass / MAX_HOLD_MASS).clamp(0.0, 1.0);
        self.ev.push(GameEvent::GravGrab { target: EntityId(id), pos });
        self.noise(pos, 6.0, true);
    }

    fn restore_body_after_hold(&mut self, handle: BodyHandle) {
        if let Some(b) = self.phys.body_mut(handle) {
            b.layer = LAYER_DEFAULT;
            b.gravity_scale = 1.0;
            b.angular_damping = 0.08;
            b.linear_damping = 0.02;
        }
    }

    /// Let go of whatever is held. `thrown` is only for the event flag; the velocity is clamped to a gentle drop.
    pub fn release_held(&mut self, thrown: bool) {
        let Some(id) = self.gauntlet.held.take() else { return };
        self.weapons.burden = 0.0;
        let Some(idx) = self.ents.idx_of_id(id) else { return };
        let handle = self.ents.get(idx).unwrap().body;
        if let Some(e) = self.ents.get_mut(idx) {
            e.held = false;
        }
        self.restore_body_after_hold(handle);
        let mut pos = Vec3::ZERO;
        if let Some(b) = self.phys.body_mut(handle) {
            b.linvel = b.linvel.clamp_length_max(1.5 * crate::player::SPRINT_SPEED);
            b.angvel = b.angvel.clamp_length_max(12.0);
            pos = b.pos;
        }
        self.ev.push(GameEvent::GravRelease { target: EntityId(id), pos, thrown });
    }

    fn throw_held(&mut self) {
        let Some(id) = self.gauntlet.held else { return };
        let Some(idx) = self.ents.idx_of_id(id) else {
            self.gauntlet.held = None;
            return;
        };
        let (handle, mass) = {
            let e = self.ents.get(idx).unwrap();
            (e.body, e.mass)
        };
        self.gauntlet.held = None;
        self.weapons.burden = 0.0;
        self.restore_body_after_hold(handle);
        let fwd = self.view_dir();
        let speed = (18.0 * (20.0 / mass.max(1.0)).sqrt()).clamp(6.0, 25.0);
        let spin = Vec3::new(self.rng.range(-1.0, 1.0), self.rng.range(-1.0, 1.0), self.rng.range(-1.0, 1.0)) * 3.0;
        let pvel = self.player.vel;
        let mut pos = Vec3::ZERO;
        if let Some(b) = self.phys.body_mut(handle) {
            b.linvel = fwd * speed + pvel * 0.5;
            b.angvel = spin;
            b.ccd = true;
            pos = b.pos;
        }
        if let Some(e) = self.ents.get_mut(idx) {
            e.held = false;
            e.thrown = 3.0;
        }
        self.weapons.shots_fired += 1;
        self.ev.push(GameEvent::GravRelease { target: EntityId(id), pos, thrown: true });
        self.noise(pos, 10.0, true);
        // throwing kicks the view a little
        self.player.punch_vel.x += 0.35;
    }

    fn hold_step(&mut self, dt: f32) {
        let Some(id) = self.gauntlet.held else { return };
        let Some(idx) = self.ents.idx_of_id(id) else {
            self.gauntlet.held = None;
            return;
        };
        let handle = self.ents.get(idx).unwrap().body;
        let Some(b) = self.phys.body(handle) else {
            self.gauntlet.held = None;
            return;
        };
        let (pos, rot, vel, angvel, radius) = (b.pos, b.rot, b.linvel, b.angvel, b.shape.bound_radius());
        let half_y = match b.shape {
            nocturne_physics::Shape::Box { half } => half.min_element(),
            nocturne_physics::Shape::Sphere { radius } => radius,
            nocturne_physics::Shape::Capsule { radius, .. } => radius,
        };
        self.gauntlet.grab_time += dt;
        let eye = self.eye_pos();
        let pitch = self.player.pitch.clamp(-75f32.to_radians(), 75f32.to_radians());
        let fwd = dir_from_angles(self.player.yaw, pitch);

        // hold point: scaled by object size, shortened by walls so the body is never driven through them
        let mut dist = self.gauntlet.hold_dist;
        let probe = QueryFilter { exclude_body: Some(handle), ..QueryFilter::default() };
        if let Some(h) = self.phys.raycast(nocturne_core::Ray::new(eye, fwd), dist + radius, probe) {
            dist = (h.t - radius).clamp(0.9, dist);
        }
        let mut target = eye + fwd * dist;
        let floor = self.ground_h(target.x, target.z) + half_y + 0.02;
        target.y = target.y.max(floor);
        // actually blocked? measure how much of last tick's commanded motion happened
        let moved = (pos - self.gauntlet.last_pos).length();
        let cmd = self.gauntlet.last_cmd.length();
        if cmd > 0.02 && moved < cmd * 0.35 {
            self.gauntlet.contact_factor = (self.gauntlet.contact_factor - 6.0 * dt).max(0.12);
        } else {
            self.gauntlet.contact_factor = (self.gauntlet.contact_factor + 2.0 * dt).min(1.0);
        }
        let cf = self.gauntlet.contact_factor;

        // implicit damped spring on position (w = 2 pi 5 Hz), speed-capped
        let err = target - pos;
        let w = std::f32::consts::TAU * 5.0;
        let denom = 1.0 + 2.0 * w * dt + w * w * dt * dt;
        let mut v = (vel + err * (w * w * dt)) / denom;
        let cap = 18.0 * cf;
        if v.length() > cap {
            v = v.normalize() * cap;
        }
        // orientation spring (yaw-following, w = 2 pi 4 Hz), rate-capped
        let q_t = yaw_rot(self.player.yaw) * self.gauntlet.rot_off;
        let mut dq = q_t * rot.inverse();
        if dq.w < 0.0 {
            dq = -dq;
        }
        let e_ang = dq.to_scaled_axis();
        let wr = std::f32::consts::TAU * 4.0;
        let dr = 1.0 + 2.0 * wr * dt + wr * wr * dt * dt;
        let mut av = (angvel + e_ang * (wr * wr * dt)) / dr;
        let acap = 10.0 * cf;
        if av.length() > acap {
            av = av.normalize() * acap;
        }
        if let Some(bm) = self.phys.body_mut(handle) {
            bm.linvel = v;
            bm.angvel = av;
        }
        self.gauntlet.last_pos = pos;
        self.gauntlet.last_cmd = v * dt;
        self.gauntlet.last_err = err.length();

        // drop rules: error too large for too long, standing on it, too far away
        if err.length() > 0.8 && self.gauntlet.grab_time > 1.0 {
            self.gauntlet.err_time += dt;
        } else {
            self.gauntlet.err_time = (self.gauntlet.err_time - dt).max(0.0);
        }
        let on_it = self.cs.ground_body == Some(handle);
        if self.gauntlet.err_time > 0.6 || on_it || (pos - eye).length() > 6.0 {
            self.release_held(false);
        }
    }

    fn shockwave(&mut self, enemies: &mut EnemySystem) {
        self.weapons.shockwave_cd = SHOCK_COOLDOWN;
        self.weapons.shots_fired += 1;
        let eye = self.eye_pos();
        let fwd = self.view_dir();
        let cos_lim = SHOCK_HALF_ANGLE_DEG.to_radians().cos();
        self.ev.push(GameEvent::GravShockwave { pos: eye + fwd * 0.8, dir: fwd });
        self.noise(eye, 25.0, true);
        self.player.punch_vel.x += 0.25;
        let mut found = Vec::new();
        self.phys.overlap_sphere(eye + fwd * (SHOCK_RANGE * 0.5), SHOCK_RANGE * 0.5 + 1.0, QueryFilter::bodies_only(), &mut found);
        for c in found {
            let ColliderRef::Body(h) = c else { continue };
            let Some(idx) = self.ents.idx_of_body(h) else { continue };
            let Some(b) = self.phys.body(h) else { continue };
            let to = b.pos - eye;
            let d = to.length();
            if d < 0.2 || d > SHOCK_RANGE {
                continue;
            }
            let slack = (b.shape.bound_radius() / d).min(0.5);
            if to.dot(fwd) / d < cos_lim - slack {
                continue;
            }
            // line of sight (statics only: a wall stops the wave)
            if self.phys.raycast(nocturne_core::Ray::new(eye, to / d), d - b.shape.bound_radius(), QueryFilter::statics_only()).is_some() {
                continue;
            }
            let mass = b.mass.max(0.1);
            let w = 1.0 - d / SHOCK_RANGE;
            let dv = (220.0 * w / mass).min(14.0);
            let pos = b.pos;
            if self.ents.get(idx).map_or(false, |e| e.frozen) {
                self.set_frozen(idx, false);
            }
            let dir = (to / d + Vec3::Y * 0.15).normalize();
            self.phys.apply_impulse(h, dir * (dv * mass), Some(pos));
        }
        // machines: stagger only (damage 0 = pure impulse); the enemy system decides what a stagger does
        let mut vols = Vec::new();
        enemies.volumes(&mut vols);
        for v in vols {
            let to = v.center - eye;
            let d = to.length();
            if d < 0.2 || d > SHOCK_RANGE {
                continue;
            }
            let slack = (v.radius / d).min(0.5);
            if to.dot(fwd) / d < cos_lim - slack || !self.line_clear_pts(eye, v.center) {
                continue;
            }
            let w = 1.0 - d / SHOCK_RANGE;
            enemies.damage(self, v.id, 0.0, (to / d) * (160.0 * w), v.center);
        }
    }

    pub fn line_clear_pts(&self, from: Vec3, to: Vec3) -> bool {
        let d = to - from;
        let l = d.length();
        if l < 1e-3 {
            return true;
        }
        self.phys.raycast(nocturne_core::Ray::new(from, d / l), l - 0.05, QueryFilter::all()).is_none()
    }

    // ================================================================== freezing

    pub fn set_frozen(&mut self, idx: usize, frozen: bool) {
        let Some(e) = self.ents.get(idx) else { return };
        if e.frozen == frozen || !matches!(e.kind, EntKind::Prop { .. } | EntKind::Debris { .. }) {
            return;
        }
        let handle = e.body;
        if frozen {
            let Some(b) = self.phys.body_mut(handle) else { return };
            let saved = (b.inv_mass, b.inv_inertia_local);
            b.fixed = true;
            b.inv_mass = 0.0;
            b.inv_inertia_local = Vec3::ZERO;
            b.linvel = Vec3::ZERO;
            b.angvel = Vec3::ZERO;
            b.prev_pos = b.pos;
            b.prev_rot = b.rot;
            if let Some(e) = self.ents.get_mut(idx) {
                e.saved_inv = saved;
                e.frozen = true;
            }
        } else {
            let saved = e.saved_inv;
            let Some(b) = self.phys.body_mut(handle) else { return };
            b.fixed = false;
            b.inv_mass = saved.0;
            b.inv_inertia_local = saved.1;
            b.sleeping = false;
            if let Some(e) = self.ents.get_mut(idx) {
                e.frozen = false;
            }
            self.phys.wake(handle);
        }
    }

    // ================================================================== Fabricator

    pub(crate) fn update_fabricator(&mut self, enemies: &mut EnemySystem, inp: &PlayerInput, dt: f32) {
        self.fab.flash = (self.fab.flash - dt * 4.0).max(0.0);
        if (inp.pressed.has(Buttons::FIRE) || (inp.held.has(Buttons::FIRE) && self.weapons.fab_cd <= 0.0)) && self.weapons.fab_cd <= 0.0 {
            self.fab_place(enemies, false);
        }
        if inp.pressed.has(Buttons::ALT_FIRE) {
            self.fab_delete_aimed(enemies);
        }
        if inp.pressed.has(Buttons::USE) {
            self.fab_freeze_aimed();
        }
    }

    pub fn fab_preview(&self) -> Option<FabPreview> {
        let h = self.aim?;
        if matches!(h.what, HitWhat::Enemy { .. }) {
            return None;
        }
        let item = self.fab.item;
        let (pos, rot, valid) = self.fab_placement(item, &h);
        Some(FabPreview { item, pos, rot, valid })
    }

    /// (position, rotation, valid) for placing `item` on the surface at `h`.
    pub fn fab_placement(&self, item: FabItem, h: &Hit) -> (Vec3, Quat, bool) {
        let yaw_snap = (self.player.yaw / 15f32.to_radians()).round() * 15f32.to_radians();
        let rot = yaw_rot(yaw_snap);
        let n = if h.normal.length_squared() > 0.5 { h.normal.normalize() } else { Vec3::Y };
        let (support, check_r, bound) = match item {
            FabItem::Prop(def) => match self.lv.props.get(def as usize) {
                Some(p) => {
                    let s = support_along(p.half, rot, n);
                    (s, (p.shape.inner_radius() * 0.9).max(0.12), p.shape.bound_radius())
                }
                None => (0.5, 0.3, 0.7),
            },
            FabItem::Enemy(k) => match k {
                EnemyKind::Wasp => (0.4, 0.3, 0.5),
                EnemyKind::Tick => (0.1, 0.5, 0.9),
                EnemyKind::Sentry => (0.1, 0.4, 0.7),
            },
        };
        let mut pos = h.point + n * (support + 0.02);
        let mut valid = h.t > 0.8 && h.t < 30.0;
        // never below the ground: grazing the underside of a standing prop gives a downward normal; lift the item
        // onto the terrain and refuse the placement if that is a real correction
        let min_y = self.ground_h(pos.x, pos.z) + match item {
            FabItem::Prop(def) => self.lv.props.get(def as usize).map_or(0.3, |p| support_along(p.half, rot, Vec3::Y)),
            FabItem::Enemy(_) => 0.1,
        } + 0.02;
        if pos.y < min_y {
            if min_y - pos.y > 0.05 {
                valid = false;
            }
            pos.y = min_y;
        }
        if n.y < -0.3 {
            valid = false; // under an overhang or a hanging underside
        }
        // not inside geometry or other bodies
        let mut found = Vec::new();
        self.phys.overlap_sphere(pos, check_r, QueryFilter { include_statics: true, include_bodies: true, ..QueryFilter::default() }, &mut found);
        if found.iter().any(|c| !matches!(c, ColliderRef::Terrain)) {
            valid = false;
        }
        // not inside the player
        let a = self.cs.pos - Vec3::Y * self.ctrl.half_height;
        let b = self.cs.pos + Vec3::Y * self.ctrl.half_height;
        if (closest_on_segment(pos, a, b) - pos).length() < bound + crate::player::RADIUS {
            valid = false;
        }
        (pos, rot, valid)
    }

    pub fn fab_place(&mut self, enemies: &mut EnemySystem, force: bool) {
        let Some(h) = self.aim else {
            self.ev.push(GameEvent::UiDeny);
            return;
        };
        if matches!(h.what, HitWhat::Enemy { .. }) {
            self.ev.push(GameEvent::UiDeny);
            return;
        }
        let item = self.fab.item;
        let (pos, rot, valid) = self.fab_placement(item, &h);
        if !valid && !force {
            self.ev.push(GameEvent::UiDeny);
            self.weapons.fab_cd = 0.15;
            return;
        }
        if !self.place_item(enemies, item, pos, rot) {
            self.ev.push(GameEvent::UiDeny);
        } else {
            self.weapons.shots_fired += 1;
            self.fab.flash = 1.0;
        }
        self.weapons.fab_cd = 0.25;
    }

    /// Create a prop or machine at `pos`. False when a cap is reached.
    pub fn place_item(&mut self, enemies: &mut EnemySystem, item: FabItem, pos: Vec3, rot: Quat) -> bool {
        match item {
            FabItem::Prop(def) => {
                if self.ents.count_props() >= MAX_PROPS {
                    return false;
                }
                if self.spawn_prop(def, pos, rot, Vec3::ZERO).is_none() {
                    return false;
                }
            }
            FabItem::Enemy(kind) => {
                if enemies.alive_count() >= 24 {
                    return false;
                }
                enemies.spawn(self, kind, pos);
            }
        }
        self.ev.push(GameEvent::Spawned { pos });
        self.noise(pos, 6.0, true);
        true
    }

    pub fn fab_delete_aimed(&mut self, enemies: &mut EnemySystem) {
        let Some(h) = self.aim else {
            self.ev.push(GameEvent::UiDeny);
            return;
        };
        match h.what {
            HitWhat::Body(handle) => {
                if let Some(idx) = self.ents.idx_of_body(handle) {
                    let pos = self.phys.body(handle).map_or(h.point, |b| b.pos);
                    self.remove_ent(idx);
                    self.ev.push(GameEvent::Deleted { pos });
                    self.fab.flash = 1.0;
                    return;
                }
            }
            HitWhat::Enemy { id, .. } => {
                enemies.remove(id);
                self.ev.push(GameEvent::Deleted { pos: h.point });
                self.fab.flash = 1.0;
                return;
            }
            _ => {}
        }
        self.ev.push(GameEvent::UiDeny);
    }

    pub fn fab_freeze_aimed(&mut self) {
        if let Some(Hit { what: HitWhat::Body(handle), .. }) = self.aim {
            if let Some(idx) = self.ents.idx_of_body(handle) {
                let f = self.ents.get(idx).map_or(false, |e| e.frozen);
                if self.ents.get(idx).map_or(false, |e| e.held) {
                    return;
                }
                self.set_frozen(idx, !f);
                self.fab.flash = 1.0;
                return;
            }
        }
        self.ev.push(GameEvent::UiDeny);
    }
}

#[allow(dead_code)]
fn _s(_: SurfaceKind) {}
