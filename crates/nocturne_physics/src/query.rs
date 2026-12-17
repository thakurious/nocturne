//! Scene queries: raycast, sphere/capsule casts, overlaps and capsule contacts.
//!
//! Terrain heightfield queries run on the original deterministic triangle grid while statics, bodies,
//! hulls, trimeshes and compounds are queried through Rapier's query pipeline.

use crate::body::*;
use crate::geom::{seg_dist, Dist, Target};
use crate::shape::{Shape, ShapeData};
use crate::world::*;
use glam::{Quat, Vec3};
use nocturne_core::{Aabb, Ray};
use rapier3d::prelude as rp;

/// Layer bit used by terrain for filtering.
pub const TERRAIN_LAYER: u32 = LAYER_DEFAULT;

/// One overlapping collider found by `capsule_contacts` (normal points from the collider toward the capsule).
#[derive(Clone, Copy, Debug)]
pub struct Penetration {
    pub collider: ColliderRef,
    pub normal: Vec3,
    pub depth: f32,
    pub point: Vec3,
}

fn target_from_shape(shape: Shape, pos: Vec3, rot: Quat) -> Option<Target> {
    match shape.data() {
        ShapeData::Box { half } => Some(Target::Box { c: pos, rot, h: half }),
        ShapeData::Sphere { radius } => Some(Target::Sphere { c: pos, r: radius }),
        ShapeData::Capsule { radius, half_height } => {
            let ax = rot * Vec3::Y * half_height;
            Some(Target::Capsule { a: pos - ax, b: pos + ax, r: radius })
        }
        _ => None,
    }
}

/// Conservative signed-distance estimate from a segment to a convex/composite shape using Parry's
/// point projection sampled along the segment.
fn seg_dist_shape(a: Vec3, b: Vec3, shape: &rp::SharedShape, pos: Vec3, rot: Quat) -> Dist {
    let pose = rpose(pos, rot);
    let mut best = Dist { d: f32::INFINITY, on_seg: a, on_tgt: a, n: Vec3::Y };
    for k in 0..=8 {
        let t = k as f32 / 8.0;
        let p = a + (b - a) * t;
        let proj = shape.project_point(&pose, rv(p), false);
        let on_tgt = gv(proj.point);
        let v = p - on_tgt;
        let len = v.length();
        let (d, n) = if proj.is_inside {
            let n = if len > 1e-7 { -v / len } else { Vec3::Y };
            (-len, n)
        } else {
            let n = if len > 1e-7 { v / len } else { Vec3::Y };
            (len, n)
        };
        if d < best.d {
            best = Dist { d, on_seg: p, on_tgt, n };
        }
    }
    best
}

impl PhysicsWorld {
    fn exclude_raw(&self, filter: QueryFilter) -> Option<u32> {
        let b = filter.exclude_body?;
        self.body(b).map(|_| b.0)
    }

    fn collider_allowed(
        &self,
        filter: QueryFilter,
        exclude_terrain: bool,
        exclude_raw: Option<u32>,
        c: &rp::Collider,
    ) -> bool {
        let raw = c.user_data as u32;
        if exclude_terrain && raw == TERRAIN_ID {
            return false;
        }
        let is_static = raw == TERRAIN_ID || (raw & STATIC_FLAG) != 0;
        if is_static {
            if !filter.include_statics {
                return false;
            }
        } else if !filter.include_bodies {
            return false;
        }
        if c.collision_groups().memberships.bits() & filter.mask == 0 {
            return false;
        }
        if exclude_raw == Some(raw) {
            return false;
        }
        true
    }

    fn body_filter(
        &self,
        filter: QueryFilter,
        exclude_terrain: bool,
        exclude_raw: Option<u32>,
    ) -> impl Fn(rp::ColliderHandle, &rp::Collider) -> bool + '_ {
        move |_h, c| self.collider_allowed(filter, exclude_terrain, exclude_raw, c)
    }

    pub fn raycast(&self, ray: Ray, max_t: f32, filter: QueryFilter) -> Option<RayHit> {
        let (o, d) = (ray.origin, ray.dir);
        if !crate::math::is_finite3(o)
            || !crate::math::is_finite3(d)
            || d == Vec3::ZERO
            || !(max_t > 0.0)
        {
            return None;
        }
        let mut best: Option<RayHit> = None;
        let mut best_t = max_t;
        if filter.include_statics && filter.mask & TERRAIN_LAYER != 0 {
            if let Some(t) = &self.terrain {
                if let Some((tt, n)) = t.raycast(o, d, best_t) {
                    if tt >= 0.0 && tt <= best_t {
                        best_t = tt;
                        best = Some(RayHit {
                            t: tt,
                            point: o + d * tt,
                            normal: n,
                            collider: ColliderRef::Terrain,
                            surface: t.surface,
                            user: 0,
                        });
                    }
                }
            }
        }
        if !(best_t > 0.0) {
            return best;
        }
        let exclude_raw = self.exclude_raw(filter);
        let pred = self.body_filter(filter, true, exclude_raw);
        let rp_filter = rp::QueryFilter { predicate: Some(&pred), ..Default::default() };
        let hit = self.with_rp_query(|rw| {
            let rp_ray = rp::Ray::new(rv(o), rv(d));
            rw.cast_ray_and_get_normal(&rp_ray, best_t, true, rp_filter).and_then(|(h, inter)| {
                let col = rw.colliders.get(h)?;
                Some((col.user_data as u32, inter.time_of_impact, gv(inter.normal)))
            })
        });
        if let Some((raw, tt, n)) = hit {
            if tt.is_finite() && tt >= 0.0 && tt <= best_t {
                if let Some((collider, surface, user)) = self.raw_info(raw) {
                    let normal = crate::math::safe_normalize(n, -d);
                    best_t = tt;
                    best = Some(RayHit { t: tt, point: o + d * tt, normal, collider, surface, user });
                }
            }
        }
        let _ = best_t;
        best
    }

    pub fn sphere_cast(&self, origin: Vec3, radius: f32, dir: Vec3, max_t: f32, filter: QueryFilter) -> Option<RayHit> {
        self.cast_segment_world(origin, origin, radius, dir, max_t, filter)
    }

    /// Capsule (axis = Y, `half_height` = half the core segment) swept along `dir`.
    pub fn capsule_cast(
        &self,
        center: Vec3,
        radius: f32,
        half_height: f32,
        dir: Vec3,
        max_t: f32,
        filter: QueryFilter,
    ) -> Option<RayHit> {
        let ax = Vec3::Y * half_height;
        self.cast_segment_world(center - ax, center + ax, radius, dir, max_t, filter)
    }

    pub fn cast_segment_world(
        &self,
        a: Vec3,
        b: Vec3,
        radius: f32,
        dir: Vec3,
        max_t: f32,
        filter: QueryFilter,
    ) -> Option<RayHit> {
        let dir = dir.normalize_or_zero();
        if dir == Vec3::ZERO
            || !(max_t > 0.0)
            || !crate::math::is_finite3(a)
            || !crate::math::is_finite3(b)
            || !radius.is_finite()
        {
            return None;
        }
        let radius = radius.max(0.0);
        let mut best: Option<RayHit> = None;
        let mut best_t = max_t;
        if filter.include_statics && filter.mask & TERRAIN_LAYER != 0 {
            if let Some(t) = &self.terrain {
                if let Some(h) = t.cast(a, b, radius, dir, best_t) {
                    if h.t >= 0.0 && h.t <= best_t {
                        best_t = h.t;
                        best = Some(RayHit {
                            t: h.t,
                            point: h.point,
                            normal: h.normal,
                            collider: ColliderRef::Terrain,
                            surface: t.surface,
                            user: 0,
                        });
                    }
                }
            }
        }
        if !(best_t > 0.0) {
            return best;
        }
        let exclude_raw = self.exclude_raw(filter);
        let pred = self.body_filter(filter, true, exclude_raw);
        let rp_filter = rp::QueryFilter { predicate: Some(&pred), ..Default::default() };
        let seg = b - a;
        let len = seg.length();
        let (shape, pose) = if len > 1e-5 {
            let mid = (a + b) * 0.5;
            let axis = seg / len;
            let rot = Quat::from_rotation_arc(Vec3::Y, axis);
            (rp::SharedShape::capsule_y(len * 0.5, radius), rpose(mid, rot))
        } else {
            (rp::SharedShape::ball(radius), rpose(a, Quat::IDENTITY))
        };
        // Swept AABB for broadphase candidate gathering (primitive casts use our original
        // conservative-advancement routine for exact parity with the character controller).
        let tmax = if max_t.is_finite() { max_t } else { 1.0e6 };
        let mut sw = Aabb::EMPTY;
        sw.grow(a);
        sw.grow(b);
        sw.grow(a + dir * tmax);
        sw.grow(b + dir * tmax);
        let sw = sw.expanded(radius + 0.02);
        let qaabb = rp::Aabb { mins: rv(sw.min), maxs: rv(sw.max) };
        let handle_only = move |_h: rp::ColliderHandle, c: &rp::Collider| -> bool {
            let raw = c.user_data as u32;
            if raw == TERRAIN_ID || !self.collider_allowed(filter, false, exclude_raw, c) {
                return false;
            }
            if raw & STATIC_FLAG != 0 {
                self.statics
                    .get((raw & !STATIC_FLAG) as usize)
                    .and_then(|s| s.col.as_ref())
                    .map_or(false, |s| s.shape.is_handle_shape())
            } else {
                self.slots
                    .get(raw as usize)
                    .and_then(|s| s.body.as_ref())
                    .map_or(false, |b| b.shape.is_handle_shape())
            }
        };
        let handle_filter = rp::QueryFilter { predicate: Some(&handle_only), ..Default::default() };
        let max_toi = if best_t.is_finite() { best_t } else { f32::MAX };
        let options = rapier3d::parry::query::ShapeCastOptions {
            max_time_of_impact: max_toi,
            target_distance: 0.0,
            stop_at_penetration: false,
            compute_impact_geometry_on_penetration: true,
        };
        struct HitOut {
            raw: u32,
            t: f32,
            point: Vec3,
            normal: Vec3,
        }
        let hit = self.with_rp_query(|rw| {
            let mut raws: Vec<u32> = Vec::new();
            for (_h, coll) in rw.intersect_aabb_conservative(qaabb, rp_filter) {
                let raw = coll.user_data as u32;
                if raw != TERRAIN_ID {
                    raws.push(raw);
                }
            }
            raws.sort_unstable();
            raws.dedup();
            let mut best_out: Option<HitOut> = None;
            let mut best_local = best_t;
            for raw in raws {
                let target = if raw & STATIC_FLAG != 0 {
                    let i = (raw & !STATIC_FLAG) as usize;
                    let Some(c) = self.statics.get(i).and_then(|s| s.col.as_ref()) else { continue };
                    target_from_shape(c.shape, c.pos, c.rot)
                } else {
                    let Some(b) = self.slots.get(raw as usize).and_then(|s| s.body.as_ref()) else { continue };
                    target_from_shape(b.shape, b.pos, b.rot)
                };
                let Some(tg) = target else { continue };
                if let Some(h) = crate::geom::cast_segment(a, b, radius, dir, best_local, &tg) {
                    if h.t <= best_local {
                        best_local = h.t;
                        best_out = Some(HitOut { raw, t: h.t, point: h.point, normal: h.normal });
                    }
                }
            }
            let opts = if best_local.is_finite() {
                rapier3d::parry::query::ShapeCastOptions { max_time_of_impact: best_local, ..options }
            } else {
                options
            };
            if let Some((h, ch)) = rw.cast_shape(&pose, rv(dir), shape.as_ref(), opts, handle_filter) {
                if let Some(col) = rw.colliders.get(h) {
                    let tt = ch.time_of_impact;
                    let n = gv(ch.normal1);
                    let p1 = gv(ch.witness1);
                    if tt.is_finite() && tt >= 0.0 && tt <= best_local {
                        let raw = col.user_data as u32;
                        best_local = tt;
                        best_out = Some(HitOut {
                            raw,
                            t: tt,
                            point: if crate::math::is_finite3(p1) { p1 } else { a + dir * tt },
                            normal: crate::math::safe_normalize(n, -dir),
                        });
                    }
                }
            }
            let _ = best_local;
            best_out
        });
        if let Some(h) = hit {
            if let Some((collider, surface, user)) = self.raw_info(h.raw) {
                best_t = h.t;
                best = Some(RayHit {
                    t: h.t,
                    point: h.point,
                    normal: crate::math::safe_normalize(h.normal, -dir),
                    collider,
                    surface,
                    user,
                });
            }
        }
        let _ = best_t;
        best
    }

    pub fn overlap_sphere(&self, center: Vec3, radius: f32, filter: QueryFilter, out: &mut Vec<ColliderRef>) {
        if !crate::math::is_finite3(center) || !radius.is_finite() {
            return;
        }
        let radius = radius.max(0.0);
        let mut terrain_hit = false;
        if filter.include_statics && filter.mask & TERRAIN_LAYER != 0 {
            if let Some(t) = &self.terrain {
                if t.overlaps_capsule(center, center, radius) {
                    terrain_hit = true;
                }
            }
        }
        let exclude_raw = self.exclude_raw(filter);
        let pred = self.body_filter(filter, true, exclude_raw);
        let rp_filter = rp::QueryFilter { predicate: Some(&pred), ..Default::default() };
        let shape = rp::SharedShape::ball(radius);
        let pose = rpose(center, Quat::IDENTITY);
        let half = Vec3::splat(radius + 0.01);
        let aabb = Aabb { min: center - half, max: center + half };
        let mut raws = self.with_rp_query(|rw| {
            let mut ids = Vec::new();
            let qaabb = rp::Aabb { mins: rv(aabb.min), maxs: rv(aabb.max) };
            for (_h, coll) in rw.intersect_aabb_conservative(qaabb, rp_filter) {
                let raw = coll.user_data as u32;
                if raw == TERRAIN_ID {
                    continue;
                }
                let hit = rapier3d::parry::query::intersection_test(&pose, shape.as_ref(), coll.position(), coll.shape());
                if matches!(hit, Ok(si) if si.intersecting) {
                    ids.push(raw);
                }
            }
            ids
        });
        raws.sort_unstable();
        raws.dedup();
        if terrain_hit {
            out.push(ColliderRef::Terrain);
        }
        for raw in raws.iter().copied().filter(|r| (r & STATIC_FLAG) != 0) {
            let i = raw & !STATIC_FLAG;
            if let Some(s) = self.statics.get(i as usize) {
                if s.col.is_some() {
                    out.push(ColliderRef::Static(StaticHandle(i, s.gen)));
                }
            }
        }
        for raw in raws.iter().copied().filter(|r| *r < STATIC_FLAG) {
            if let Some(s) = self.slots.get(raw as usize) {
                if s.body.is_some() {
                    out.push(ColliderRef::Body(BodyHandle(raw, s.gen)));
                }
            }
        }
    }

    /// Everything a Y-axis capsule overlaps (distance < radius), with push-out normals and depths.
    pub fn capsule_contacts(
        &self,
        center: Vec3,
        radius: f32,
        half_height: f32,
        filter: QueryFilter,
        out: &mut Vec<Penetration>,
    ) {
        if !crate::math::is_finite3(center) || !radius.is_finite() || !half_height.is_finite() {
            return;
        }
        let radius = radius.max(0.0);
        let ax = Vec3::Y * half_height;
        let (a, b) = (center - ax, center + ax);
        let mut bb = Aabb::EMPTY;
        bb.grow(a);
        bb.grow(b);
        let bb = bb.expanded(radius);
        let push = |collider: ColliderRef, d: Dist, out: &mut Vec<Penetration>| {
            if d.d < radius {
                out.push(Penetration { collider, normal: d.n, depth: radius - d.d, point: d.on_tgt });
            }
        };
        if filter.include_statics && filter.mask & TERRAIN_LAYER != 0 {
            if let Some(t) = &self.terrain {
                if t.max_height_in(bb.min, bb.max) >= bb.min.y {
                    let (x0, x1, z0, z1) = t.cell_range(bb.min, bb.max);
                    for iz in z0..=z1 {
                        for ix in x0..=x1 {
                            for w in 0..2 {
                                let tri = t.tri(ix, iz, w);
                                let tg = Target::Tri { a: tri.v[0], b: tri.v[1], c: tri.v[2], n: tri.n };
                                push(ColliderRef::Terrain, seg_dist(a, b, &tg), out);
                            }
                        }
                    }
                }
            }
        }
        let exclude_raw = self.exclude_raw(filter);
        let pred = self.body_filter(filter, true, exclude_raw);
        let rp_filter = rp::QueryFilter { predicate: Some(&pred), ..Default::default() };
        let query_r = radius + 0.02;
        let shape = rp::SharedShape::capsule_y(half_height.abs(), query_r);
        let pose = rpose(center, Quat::IDENTITY);
        let aabb = Aabb { min: bb.min - Vec3::splat(0.05), max: bb.max + Vec3::splat(0.05) };
        let mut raws = self.with_rp_query(|rw| {
            let mut ids = Vec::new();
            let qaabb = rp::Aabb { mins: rv(aabb.min), maxs: rv(aabb.max) };
            for (_h, coll) in rw.intersect_aabb_conservative(qaabb, rp_filter) {
                let raw = coll.user_data as u32;
                if raw == TERRAIN_ID {
                    continue;
                }
                let hit = rapier3d::parry::query::intersection_test(&pose, shape.as_ref(), coll.position(), coll.shape());
                if matches!(hit, Ok(si) if si.intersecting) {
                    ids.push(raw);
                }
            }
            ids
        });
        raws.sort_unstable();
        raws.dedup();
        for raw in raws {
            if raw & STATIC_FLAG != 0 {
                let i = raw & !STATIC_FLAG;
                let Some(s) = self.statics.get(i as usize) else { continue };
                let Some(c) = s.col.as_ref() else { continue };
                if !filter.include_statics || c.layer & filter.mask == 0 {
                    continue;
                }
                if let Some(tg) = target_from_shape(c.shape, c.pos, c.rot) {
                    push(ColliderRef::Static(StaticHandle(i, s.gen)), seg_dist(a, b, &tg), out);
                } else if let Some(entry) = self.shape_entry(c.shape) {
                    let d = seg_dist_shape(a, b, &entry.shape, c.pos, c.rot);
                    push(ColliderRef::Static(StaticHandle(i, s.gen)), d, out);
                }
            } else if raw < STATIC_FLAG {
                let Some(s) = self.slots.get(raw as usize) else { continue };
                let Some(body) = s.body.as_ref() else { continue };
                if !filter.include_bodies || body.layer & filter.mask == 0 {
                    continue;
                }
                let cref = ColliderRef::Body(BodyHandle(raw, s.gen));
                if let Some(tg) = target_from_shape(body.shape, body.pos, body.rot) {
                    push(cref, seg_dist(a, b, &tg), out);
                } else if let Some(entry) = self.shape_entry(body.shape) {
                    let d = seg_dist_shape(a, b, &entry.shape, body.pos, body.rot);
                    push(cref, d, out);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Deterministic swept combat queries (blade segment vs hurtbox capsules)
// ---------------------------------------------------------------------------

/// One capsule-shaped hurtbox (body limb/torso segment) for swept combat tests.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HurtboxCapsule {
    pub id: u32,
    pub a: Vec3,
    pub b: Vec3,
    pub radius: f32,
    pub zone_tag: u32,
}

/// Exact geometric contact between a swept blade segment and one hurtbox
/// capsule. `hit_normal` points outward from the capsule surface toward the
/// blade, and `t_sweep` is the first-contact fraction in `0..=1` of the sweep.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BladeHit {
    pub hit_point: Vec3,
    pub hit_normal: Vec3,
    pub capsule_id: u32,
    pub zone_tag: u32,
    pub t_sweep: f32,
}

fn closest_segment_segment(p1: Vec3, q1: Vec3, p2: Vec3, q2: Vec3) -> (Vec3, Vec3, f32) {
    let d1 = q1 - p1;
    let d2 = q2 - p2;
    let r = p1 - p2;
    let a = d1.dot(d1);
    let e = d2.dot(d2);
    let f = d2.dot(r);
    let eps = 1e-10f32;
    if a <= eps && e <= eps {
        return (p1, p2, p1.distance(p2));
    }
    if a <= eps {
        let t = (f / e).clamp(0.0, 1.0);
        let c2 = p2 + d2 * t;
        return (p1, c2, p1.distance(c2));
    }
    let c = d1.dot(r);
    if e <= eps {
        let s = (-c / a).clamp(0.0, 1.0);
        let c1 = p1 + d1 * s;
        return (c1, p2, c1.distance(p2));
    }
    let b = d1.dot(d2);
    let denom = a * e - b * b;
    let s_raw = if denom > eps { ((b * f - c * e) / denom).clamp(0.0, 1.0) } else { 0.0 };
    let t_raw = (b * s_raw + f) / e;
    let (s, t) = if t_raw < 0.0 {
        (0.0, (-c / a).clamp(0.0, 1.0))
    } else if t_raw > 1.0 {
        (1.0, ((b - c) / a).clamp(0.0, 1.0))
    } else {
        (s_raw, t_raw)
    };
    let c1 = p1 + d1 * s;
    let c2 = p2 + d2 * t;
    (c1, c2, c1.distance(c2))
}

fn fallback_normal(cap: &HurtboxCapsule) -> Vec3 {
    let axis = cap.b - cap.a;
    let mut n = axis.cross(Vec3::Y);
    if n.length_squared() < 1e-8 {
        n = axis.cross(Vec3::X);
    }
    if n.length_squared() < 1e-8 {
        Vec3::Y
    } else {
        n.normalize()
    }
}

/// Sweep a blade core segment from `(base_prev, tip_prev)` to
/// `(base_curr, tip_curr)` against a set of hurtbox capsules.
///
/// The motion is sub-stepped so even a fast swing cannot tunnel through a thin
/// hurtbox; the first contact time inside the entering substep is refined by
/// bisection on exact segment-segment distance, yielding the exact capsule
/// surface contact point and outward normal. Returns at most one hit per
/// capsule, sorted deterministically by `(t_sweep, capsule_id)`.
pub fn sweep_blade_against_hurtboxes(
    base_prev: Vec3,
    tip_prev: Vec3,
    base_curr: Vec3,
    tip_curr: Vec3,
    capsules: &[HurtboxCapsule],
    substeps: u32,
) -> Vec<BladeHit> {
    if !base_prev.is_finite()
        || !tip_prev.is_finite()
        || !base_curr.is_finite()
        || !tip_curr.is_finite()
        || capsules.is_empty()
    {
        return Vec::new();
    }
    let base_delta = base_curr - base_prev;
    let tip_delta = tip_curr - tip_prev;
    let max_move = base_delta.length().max(tip_delta.length());
    if !max_move.is_finite() {
        return Vec::new();
    }
    let requested = substeps.max(1) as usize;
    let mut hits: Vec<BladeHit> = Vec::new();
    for cap in capsules {
        if !cap.a.is_finite() || !cap.b.is_finite() || !cap.radius.is_finite() || cap.radius < 0.0 {
            continue;
        }
        let radius = cap.radius;
        // Cap sub-step displacement relative to the capsule radius so the swept
        // blade can never jump entirely across the hurtbox between samples.
        let auto_steps = if max_move > 0.0 && radius > 1e-4 {
            ((max_move / (0.45 * radius.max(0.005))).ceil() as usize).clamp(1, 512)
        } else {
            1
        };
        let steps = requested.max(auto_steps).min(4096);
        let signed_distance = |t: f32| -> f32 {
            let base = base_prev + base_delta * t;
            let tip = tip_prev + tip_delta * t;
            let (_p1, _p2, dist) = closest_segment_segment(base, tip, cap.a, cap.b);
            if dist.is_finite() {
                dist - radius
            } else {
                f32::INFINITY
            }
        };
        let make_hit = |t: f32| -> BladeHit {
            let base = base_prev + base_delta * t;
            let tip = tip_prev + tip_delta * t;
            let (p1, p2, dist) = closest_segment_segment(base, tip, cap.a, cap.b);
            let normal = if dist.is_finite() && dist > 1e-7 {
                let d = p1 - p2;
                let l = d.length();
                if l > 1e-7 {
                    d / l
                } else {
                    fallback_normal(cap)
                }
            } else {
                fallback_normal(cap)
            };
            let hit_point = p2 + normal * radius;
            BladeHit {
                hit_point: if hit_point.is_finite() { hit_point } else { p2 },
                hit_normal: normal,
                capsule_id: cap.id,
                zone_tag: cap.zone_tag,
                t_sweep: t,
            }
        };
        let d0 = signed_distance(0.0);
        if !d0.is_finite() {
            continue;
        }
        if d0 <= 0.0 {
            hits.push(make_hit(0.0));
            continue;
        }
        let mut prev_t = 0.0f32;
        let mut hit_t: Option<f32> = None;
        for k in 1..=steps {
            let cur_t = k as f32 / steps as f32;
            let d_cur = signed_distance(cur_t);
            if !d_cur.is_finite() {
                break;
            }
            if d_cur <= 0.0 {
                let mut lo = prev_t;
                let mut hi = cur_t;
                for _ in 0..32 {
                    let mid = (lo + hi) * 0.5;
                    if signed_distance(mid) <= 0.0 {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                    if hi - lo < 1e-7 {
                        break;
                    }
                }
                hit_t = Some(hi);
                break;
            }
            prev_t = cur_t;
        }
        if let Some(t) = hit_t {
            hits.push(make_hit(t));
        }
    }
    hits.sort_by(|a, b| {
        a.t_sweep
            .partial_cmp(&b.t_sweep)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.capsule_id.cmp(&b.capsule_id))
    });
    hits
}
