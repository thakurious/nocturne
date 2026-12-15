//! Scene queries: raycast, sphere/capsule casts, overlaps. All run against terrain + statics + bodies.

use crate::body::*;
use crate::geom::*;
use crate::shape::Shape;
use crate::world::*;
use glam::Vec3;
use nocturne_core::{Aabb, Ray};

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

pub(crate) fn body_target(b: &Body) -> Target {
    match b.shape {
        Shape::Sphere { radius } => Target::Sphere { c: b.pos, r: radius },
        Shape::Capsule { radius, half_height } => {
            let ax = b.rot * Vec3::Y * half_height;
            Target::Capsule { a: b.pos - ax, b: b.pos + ax, r: radius }
        }
        Shape::Box { half } => Target::Box { c: b.pos, rot: b.rot, h: half },
    }
}

impl PhysicsWorld {
    fn body_ok(&self, idx: u32, f: &QueryFilter) -> Option<&Body> {
        if !f.include_bodies {
            return None;
        }
        let b = self.slots.get(idx as usize)?.body.as_ref()?;
        if b.layer & f.mask == 0 {
            return None;
        }
        if let Some(ex) = f.exclude_body {
            if ex.0 == idx && ex.1 == self.slots[idx as usize].gen {
                return None;
            }
        }
        Some(b)
    }

    fn static_ok(&self, idx: u32, f: &QueryFilter) -> Option<&crate::world::StaticCol> {
        if !f.include_statics {
            return None;
        }
        let c = self.statics.get(idx as usize)?.col.as_ref()?;
        if c.layer & f.mask == 0 {
            return None;
        }
        Some(c)
    }

    pub fn raycast(&self, ray: Ray, max_t: f32, filter: QueryFilter) -> Option<RayHit> {
        let (o, d) = (ray.origin, ray.dir);
        if d == Vec3::ZERO || !(max_t > 0.0) {
            return None;
        }
        let mut best: Option<RayHit> = None;
        let mut best_t = max_t;
        if filter.include_statics && filter.mask & TERRAIN_LAYER != 0 {
            if let Some(t) = &self.terrain {
                if let Some((tt, n)) = t.raycast(o, d, best_t) {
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
        if filter.include_statics {
            self.tree_static.raycast(o, d, best_t, |s, cur| {
                let Some(c) = self.static_ok(s, &filter) else { return cur };
                if let Some((t, n)) = ray_box(o, d, c.obb.center, c.obb.rot, c.obb.half, cur) {
                    if t <= cur {
                        best_t = t;
                        best = Some(RayHit {
                            t,
                            point: o + d * t,
                            normal: n,
                            collider: ColliderRef::Static(StaticHandle(s, self.statics[s as usize].gen)),
                            surface: c.surface,
                            user: c.user,
                        });
                        return t;
                    }
                }
                cur
            });
        }
        if filter.include_bodies {
            let bt = best_t;
            self.tree_dyn.raycast(o, d, bt, |j, cur| {
                let Some(b) = self.body_ok(j, &filter) else { return cur };
                let r = match b.shape {
                    Shape::Sphere { radius } => ray_sphere(o, d, b.pos, radius, cur),
                    Shape::Box { half } => ray_box(o, d, b.pos, b.rot, half, cur),
                    Shape::Capsule { radius, half_height } => {
                        let ax = b.rot * Vec3::Y * half_height;
                        ray_capsule(o, d, b.pos - ax, b.pos + ax, radius, cur)
                    }
                };
                if let Some((t, n)) = r {
                    if t <= cur && t <= best_t {
                        best_t = t;
                        best = Some(RayHit {
                            t,
                            point: o + d * t,
                            normal: n,
                            collider: ColliderRef::Body(BodyHandle(j, self.slots[j as usize].gen)),
                            surface: b.surface,
                            user: b.user,
                        });
                        return t;
                    }
                }
                cur
            });
        }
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
        if dir == Vec3::ZERO || !(max_t > 0.0) {
            return None;
        }
        let mut sw = Aabb::EMPTY;
        for off in [Vec3::ZERO, dir * max_t] {
            sw.grow(a + off);
            sw.grow(b + off);
        }
        let sw = sw.expanded(radius + 0.01);
        let mut best: Option<RayHit> = None;
        let mut best_t = max_t;
        if filter.include_statics && filter.mask & TERRAIN_LAYER != 0 {
            if let Some(t) = &self.terrain {
                if let Some(h) = t.cast(a, b, radius, dir, best_t) {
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
        if filter.include_statics {
            let mut ids = Vec::new();
            self.tree_static.query(&sw, |s| {
                ids.push(s);
                true
            });
            ids.sort_unstable();
            for s in ids {
                let Some(c) = self.static_ok(s, &filter) else { continue };
                let tg = Target::Box { c: c.obb.center, rot: c.obb.rot, h: c.obb.half };
                if let Some(h) = cast_segment(a, b, radius, dir, best_t, &tg) {
                    if h.t <= best_t {
                        best_t = h.t;
                        best = Some(RayHit {
                            t: h.t,
                            point: h.point,
                            normal: h.normal,
                            collider: ColliderRef::Static(StaticHandle(s, self.statics[s as usize].gen)),
                            surface: c.surface,
                            user: c.user,
                        });
                    }
                }
            }
        }
        if filter.include_bodies {
            let mut ids = Vec::new();
            self.tree_dyn.query(&sw, |j| {
                ids.push(j);
                true
            });
            ids.sort_unstable();
            for j in ids {
                let Some(bd) = self.body_ok(j, &filter) else { continue };
                let tg = body_target(bd);
                if let Some(h) = cast_segment(a, b, radius, dir, best_t, &tg) {
                    if h.t <= best_t {
                        best_t = h.t;
                        best = Some(RayHit {
                            t: h.t,
                            point: h.point,
                            normal: h.normal,
                            collider: ColliderRef::Body(BodyHandle(j, self.slots[j as usize].gen)),
                            surface: bd.surface,
                            user: bd.user,
                        });
                    }
                }
            }
        }
        best
    }

    /// Sphere sweep against statics + terrain only (CCD).
    pub(crate) fn cast_static_world(&self, a: Vec3, b: Vec3, radius: f32, dir: Vec3, max_t: f32, mask: u32) -> Option<CastHit> {
        let f = QueryFilter { mask, exclude_body: None, include_statics: true, include_bodies: false };
        self.cast_segment_world(a, b, radius, dir, max_t, f)
            .map(|h| CastHit { t: h.t, point: h.point, normal: h.normal })
    }

    pub fn overlap_sphere(&self, center: Vec3, radius: f32, filter: QueryFilter, out: &mut Vec<ColliderRef>) {
        let q = Aabb::from_center_half(center, Vec3::splat(radius));
        if filter.include_statics {
            if filter.mask & TERRAIN_LAYER != 0 {
                if let Some(t) = &self.terrain {
                    if t.overlaps_capsule(center, center, radius) {
                        out.push(ColliderRef::Terrain);
                    }
                }
            }
            let mut ids = Vec::new();
            self.tree_static.query(&q, |s| {
                ids.push(s);
                true
            });
            ids.sort_unstable();
            for s in ids {
                if let Some(c) = self.static_ok(s, &filter) {
                    let tg = Target::Box { c: c.obb.center, rot: c.obb.rot, h: c.obb.half };
                    if seg_dist(center, center, &tg).d <= radius {
                        out.push(ColliderRef::Static(StaticHandle(s, self.statics[s as usize].gen)));
                    }
                }
            }
        }
        if filter.include_bodies {
            let mut ids = Vec::new();
            self.tree_dyn.query(&q, |j| {
                ids.push(j);
                true
            });
            ids.sort_unstable();
            for j in ids {
                if let Some(b) = self.body_ok(j, &filter) {
                    if seg_dist(center, center, &body_target(b)).d <= radius {
                        out.push(ColliderRef::Body(BodyHandle(j, self.slots[j as usize].gen)));
                    }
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
        let ax = Vec3::Y * half_height;
        let (a, b) = (center - ax, center + ax);
        let mut bb = Aabb::EMPTY;
        bb.grow(a);
        bb.grow(b);
        let bb = bb.expanded(radius);
        let mut push = |collider: ColliderRef, d: Dist| {
            if d.d < radius {
                out.push(Penetration { collider, normal: d.n, depth: radius - d.d, point: d.on_tgt });
            }
        };
        if filter.include_statics {
            if filter.mask & TERRAIN_LAYER != 0 {
                if let Some(t) = &self.terrain {
                    if t.max_height_in(bb.min, bb.max) >= bb.min.y {
                        let (x0, x1, z0, z1) = t.cell_range(bb.min, bb.max);
                        for iz in z0..=z1 {
                            for ix in x0..=x1 {
                                for w in 0..2 {
                                    let tri = t.tri(ix, iz, w);
                                    let tg = Target::Tri { a: tri.v[0], b: tri.v[1], c: tri.v[2], n: tri.n };
                                    push(ColliderRef::Terrain, seg_dist(a, b, &tg));
                                }
                            }
                        }
                    }
                }
            }
            let mut ids = Vec::new();
            self.tree_static.query(&bb, |s| {
                ids.push(s);
                true
            });
            ids.sort_unstable();
            for s in ids {
                if let Some(c) = self.static_ok(s, &filter) {
                    let tg = Target::Box { c: c.obb.center, rot: c.obb.rot, h: c.obb.half };
                    push(ColliderRef::Static(StaticHandle(s, self.statics[s as usize].gen)), seg_dist(a, b, &tg));
                }
            }
        }
        if filter.include_bodies {
            let mut ids = Vec::new();
            self.tree_dyn.query(&bb, |j| {
                ids.push(j);
                true
            });
            ids.sort_unstable();
            for j in ids {
                if let Some(bd) = self.body_ok(j, &filter) {
                    push(ColliderRef::Body(BodyHandle(j, self.slots[j as usize].gen)), seg_dist(a, b, &body_target(bd)));
                }
            }
        }
    }
}
