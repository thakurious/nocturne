//! Explosions: radial impulse with line-of-sight falloff, damage to props, the player and machines.
//! Model: docs/references/physics-movement.md 3.5.1 (visibility by ray fraction, falloff from the closest surface
//! point, upward bias 0.3, torque point blended 70/30, omega clamp, mass-compressed delta-v) and the launcher
//! tuning sheet in gameplay-ai-feel-level.md 4.1 (120 damage at the centre falling to 20 at the radius).

use crate::core::*;
use crate::util::*;
use glam::Vec3;
use kestrel_enemies::EnemySystem;
use kestrel_proto::*;
use nocturne_core::SurfaceKind;
use nocturne_physics::{ColliderRef, QueryFilter};

const MAX_BODIES_PER_BLAST: usize = 64;

impl Core {
    pub(crate) fn process_explosions(&mut self, enemies: &mut EnemySystem, dt: f32) {
        if self.explosions.is_empty() {
            return;
        }
        let list = std::mem::take(&mut self.explosions);
        for mut p in list {
            if p.delay <= dt {
                self.explode_now(enemies, p.pos, p.radius, p.strength, p.by_player, p.owner);
            } else {
                p.delay -= dt;
                self.explosions.push(p);
            }
        }
    }

    fn blast_visibility(&self, centre: Vec3, pts: &[Vec3]) -> f32 {
        let mut clear = 0;
        for &p in pts {
            let d = p - centre;
            let l = d.length();
            if l < 0.05 {
                clear += 1;
                continue;
            }
            if self.phys.raycast(nocturne_core::Ray::new(centre, d / l), l - 0.05, QueryFilter::statics_only()).is_none() {
                clear += 1;
            }
        }
        clear as f32 / pts.len().max(1) as f32
    }

    pub fn explode_now(&mut self, enemies: &mut EnemySystem, pos: Vec3, radius: f32, strength: f32, by_player: bool, owner: EntityId) {
        self.stats.explosions += 1;
        let surface = match self.phys.raycast(nocturne_core::Ray::new(pos + Vec3::Y * 0.3, -Vec3::Y), 2.5, QueryFilter::all()) {
            Some(h) => h.surface,
            None => SurfaceKind::Sand,
        };
        self.ev.push(GameEvent::Explosion { pos, radius, strength, surface });
        self.noise(pos, 70.0, by_player);
        let dmg0 = 120.0 * strength;
        let lin = |d: f32| -> f32 { (0.17 + 0.83 * (1.0 - d / radius)).clamp(0.0, 1.0) };

        // ---- rigid bodies
        let mut found = Vec::new();
        self.phys.overlap_sphere(pos, radius, QueryFilter::bodies_only(), &mut found);
        let mut cand: Vec<(f32, nocturne_physics::BodyHandle)> = Vec::new();
        for c in found {
            let ColliderRef::Body(h) = c else { continue };
            let Some(b) = self.phys.body(h) else { continue };
            if b.fixed {
                // frozen props do not move but can still be hurt
            }
            let bb = b.aabb();
            let cp = closest_on_aabb(pos, bb.min, bb.max);
            cand.push(((cp - pos).length(), h));
        }
        cand.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal).then(a.1.cmp(&b.1)));
        cand.truncate(MAX_BODIES_PER_BLAST);
        for (d, h) in cand {
            if d >= radius {
                continue;
            }
            let Some(b) = self.phys.body(h) else { continue };
            let (centre, mass, fixed) = (b.pos, b.mass.max(0.05), b.fixed);
            let bb = b.aabb();
            let cp = closest_on_aabb(pos, bb.min, bb.max);
            let pts = [centre, cp, Vec3::new(centre.x, bb.max.y, centre.z), Vec3::new(centre.x, bb.min.y, centre.z)];
            let vis = self.blast_visibility(pos, &pts);
            if vis <= 0.0 {
                continue;
            }
            let w = (1.0 - d / radius).powf(1.5);
            if !fixed {
                let dir = (cp - pos).try_normalize().unwrap_or_else(|| safe_norm(centre - pos, Vec3::Y));
                let dir = (dir + Vec3::Y * 0.3).normalize();
                let dv = 26.0 * strength * w * vis * (20.0 / (mass + 20.0)).sqrt();
                let at = cp * 0.7 + centre * 0.3;
                self.phys.apply_impulse(h, dir * (mass * dv), Some(at));
                if let Some(bm) = self.phys.body_mut(h) {
                    bm.angvel = bm.angvel.clamp_length_max(25.0);
                    if mass < 80.0 {
                        bm.ccd = true;
                    }
                }
            }
            self.damage_body(h, dmg0 * lin(d) * vis, by_player, cp);
        }

        // ---- the player
        if self.player.alive {
            let a = self.cs.pos - Vec3::Y * self.ctrl.half_height;
            let b = self.cs.pos + Vec3::Y * self.ctrl.half_height;
            let cp = closest_on_segment(pos, a, b);
            let d = ((cp - pos).length() - crate::player::RADIUS).max(0.0);
            if d < radius {
                let eye = self.eye_pos();
                let vis = self.blast_visibility(pos, &[self.cs.pos, eye, cp]);
                if vis > 0.0 {
                    let w = (1.0 - d / radius).powf(1.5);
                    let mut dmg = dmg0 * lin(d) * vis;
                    if by_player && owner == EntityId::NONE {
                        dmg *= 0.5; // self damage
                    }
                    let dir = (self.cs.pos - pos).try_normalize().unwrap_or(Vec3::Y);
                    let dir = (dir + Vec3::Y * 0.35).normalize();
                    self.player.vel += dir * (11.0 * strength.min(1.3) * w * vis);
                    self.cs.grounded = false;
                    self.cs.ground_body = None;
                    self.player.jumped = true;
                    self.hurt_player(dmg, pos, false);
                    self.player.punch_vel.x += 0.5 * w;
                }
            }
        }

        // ---- machines
        let mut vols = Vec::new();
        enemies.volumes(&mut vols);
        for v in vols {
            if v.id == owner {
                continue;
            }
            let d = ((v.center - pos).length() - v.radius).max(0.0);
            if d >= radius || !self.line_clear_pts(pos, v.center) {
                continue;
            }
            let w = (1.0 - d / radius).powf(1.5);
            let dir = (v.center - pos).try_normalize().unwrap_or(Vec3::Y);
            let killed = enemies.damage(self, v.id, dmg0 * lin(d), (dir + Vec3::Y * 0.3).normalize() * (220.0 * strength * w), v.center);
            if by_player {
                if killed {
                    self.stats.kills += 1;
                }
                self.ev.push(GameEvent::HitConfirm { killed, weak_spot: false });
            }
        }
    }
}
