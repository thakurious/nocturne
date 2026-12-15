//! level::check: validation helpers used by the tests (and callable from tools).

use crate::types::*;
use glam::{Mat3, Quat, Vec3};
use nocturne_core::Obb;

/// Separating-axis overlap test for two OBBs; returns the minimum penetration depth (<= 0 means separated).
pub fn obb_penetration(a: &Obb, b: &Obb) -> f32 {
    let ra = Mat3::from_quat(a.rot);
    let rb = Mat3::from_quat(b.rot);
    let mut axes: Vec<Vec3> = vec![ra.x_axis, ra.y_axis, ra.z_axis, rb.x_axis, rb.y_axis, rb.z_axis];
    for i in 0..3 {
        for j in 0..3 {
            let c = ra.col(i).cross(rb.col(j));
            if c.length_squared() > 1e-8 {
                axes.push(c.normalize());
            }
        }
    }
    let t = b.center - a.center;
    let mut min_pen = f32::MAX;
    for ax in axes {
        let pa = a.half.x * ra.x_axis.dot(ax).abs() + a.half.y * ra.y_axis.dot(ax).abs() + a.half.z * ra.z_axis.dot(ax).abs();
        let pb = b.half.x * rb.x_axis.dot(ax).abs() + b.half.y * rb.y_axis.dot(ax).abs() + b.half.z * rb.z_axis.dot(ax).abs();
        let pen = pa + pb - t.dot(ax).abs();
        if pen <= 0.0 {
            return pen;
        }
        min_pen = min_pen.min(pen);
    }
    min_pen
}

/// Conservative collision box of a dynamic prop (spheres -> exact sphere test is done separately).
pub fn prop_obb(shape: &PropShape, t: &nocturne_core::Transform) -> Obb {
    match *shape {
        PropShape::Box { half } => Obb::new(t.pos, half, t.rot),
        PropShape::Sphere { radius } => Obb::new(t.pos, Vec3::splat(radius), t.rot),
        PropShape::Capsule { radius, half_height } => Obb::new(t.pos, Vec3::new(radius, half_height + radius, radius), t.rot),
    }
}

/// Distance from a point to an OBB (0 inside).
pub fn point_obb_dist(p: Vec3, o: &Obb) -> f32 {
    let l = o.rot.inverse() * (p - o.center);
    let q = l.abs() - o.half;
    q.max(Vec3::ZERO).length()
}

/// Penetration depth of a prop against a static OBB (exact for spheres, box approximation otherwise).
pub fn prop_vs_static(shape: &PropShape, t: &nocturne_core::Transform, s: &Obb) -> f32 {
    match *shape {
        PropShape::Sphere { radius } => radius - point_obb_dist(t.pos, s),
        _ => obb_penetration(&prop_obb(shape, t), s),
    }
}

/// Ray vs OBB (slab method) in the OBB's local frame; returns hit distance.
pub fn ray_obb(o: Vec3, d: Vec3, b: &Obb) -> Option<f32> {
    let inv = Quat::inverse(b.rot);
    let lo = inv * (o - b.center);
    let ld = inv * d;
    let mut tmin = 0.0f32;
    let mut tmax = f32::MAX;
    for i in 0..3 {
        if ld[i].abs() < 1e-9 {
            if lo[i].abs() > b.half[i] {
                return None;
            }
        } else {
            let (mut t1, mut t2) = ((-b.half[i] - lo[i]) / ld[i], (b.half[i] - lo[i]) / ld[i]);
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
            }
            tmin = tmin.max(t1);
            tmax = tmax.min(t2);
            if tmin > tmax {
                return None;
            }
        }
    }
    Some(tmin)
}

/// Mesh content hash for determinism tests (FNV over positions, indices, statics and dynamics).
pub fn level_hash(l: &LevelDesc) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut mix = |v: u64| {
        h ^= v;
        h = h.wrapping_mul(0x100000001b3);
    };
    for m in &l.meshes {
        mix(m.mesh.positions.len() as u64);
        mix(m.mesh.indices.len() as u64);
        for p in m.mesh.positions.iter().step_by(7) {
            mix(p[0].to_bits() as u64 ^ ((p[1].to_bits() as u64) << 20) ^ ((p[2].to_bits() as u64) << 40));
        }
    }
    for s in &l.statics {
        mix(s.mesh as u64);
        mix(s.transform.pos.x.to_bits() as u64 ^ ((s.transform.pos.z.to_bits() as u64) << 24));
        mix(s.colliders.len() as u64);
    }
    for d in &l.dynamics {
        mix(d.kind as u64);
        mix(d.transform.pos.x.to_bits() as u64 ^ ((d.transform.pos.y.to_bits() as u64) << 16) ^ ((d.transform.pos.z.to_bits() as u64) << 32));
    }
    for s in &l.scatter {
        mix(s.transforms.len() as u64);
        for t in s.transforms.iter().step_by(13) {
            mix(t.pos.x.to_bits() as u64);
        }
    }
    for (i, v) in l.heightfield.heights.iter().enumerate().step_by(97) {
        mix(v.to_bits() as u64 ^ i as u64);
    }
    mix(l.lights.len() as u64);
    // W4-W11: water volumes are part of the generated level content.
    mix(l.water.len() as u64); // W4-W11
    for w in &l.water { // W4-W11
        mix(w.center.x.to_bits() as u64 ^ ((w.center.z.to_bits() as u64) << 24)); // W4-W11
        mix(w.half_extent.x.to_bits() as u64 ^ ((w.half_extent.y.to_bits() as u64) << 32)); // W4-W11
        mix(w.level.to_bits() as u64 ^ ((w.depth.to_bits() as u64) << 32)); // W4-W11
    } // W4-W11
    h
}
