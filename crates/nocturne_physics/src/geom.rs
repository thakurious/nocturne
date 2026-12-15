//! Geometric primitives: closest points, ray tests, segment-vs-shape distance.

use glam::{Quat, Vec3};

const EPS: f32 = 1e-9;

#[inline]
pub fn closest_on_segment(p: Vec3, a: Vec3, b: Vec3) -> (f32, Vec3) {
    let ab = b - a;
    let l2 = ab.length_squared();
    let t = if l2 > EPS { ((p - a).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (t, a + ab * t)
}

/// Closest points between segments p1-q1 and p2-q2: (s, t, c1, c2).
pub fn closest_seg_seg(p1: Vec3, q1: Vec3, p2: Vec3, q2: Vec3) -> (f32, f32, Vec3, Vec3) {
    let d1 = q1 - p1;
    let d2 = q2 - p2;
    let r = p1 - p2;
    let a = d1.dot(d1);
    let e = d2.dot(d2);
    let f = d2.dot(r);
    let (s, t);
    if a <= EPS && e <= EPS {
        return (0.0, 0.0, p1, p2);
    }
    if a <= EPS {
        s = 0.0;
        t = (f / e).clamp(0.0, 1.0);
    } else {
        let c = d1.dot(r);
        if e <= EPS {
            t = 0.0;
            s = (-c / a).clamp(0.0, 1.0);
        } else {
            let b = d1.dot(d2);
            let denom = a * e - b * b;
            let mut ss = if denom > 1e-6 * a * e { ((b * f - c * e) / denom).clamp(0.0, 1.0) } else { 0.0 };
            let mut tt = (b * ss + f) / e;
            if tt < 0.0 {
                tt = 0.0;
                ss = (-c / a).clamp(0.0, 1.0);
            } else if tt > 1.0 {
                tt = 1.0;
                ss = ((b - c) / a).clamp(0.0, 1.0);
            }
            s = ss;
            t = tt;
        }
    }
    (s, t, p1 + d1 * s, p2 + d2 * t)
}

/// Closest point on triangle; second value is true when the point is in the face interior.
pub fn closest_point_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> (Vec3, bool) {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, false);
    }
    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return (b, false);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return (a + ab * v, false);
    }
    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return (c, false);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return (a + ac * w, false);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return (b + (c - b) * w, false);
    }
    let denom = 1.0 / (va + vb + vc);
    (a + ab * (vb * denom) + ac * (vc * denom), true)
}

/// Signed distance from `q` (box-local) to the box with half extents `h`, the closest boundary point and
/// the outward normal there. Negative distance = inside.
#[inline]
pub fn box_closest(q: Vec3, h: Vec3) -> (f32, Vec3, Vec3) {
    let d = q.abs() - h;
    if d.max_element() <= 0.0 {
        let (i, di) = if d.x >= d.y && d.x >= d.z {
            (0, d.x)
        } else if d.y >= d.z {
            (1, d.y)
        } else {
            (2, d.z)
        };
        let mut n = Vec3::ZERO;
        let mut c = q;
        let s = if q[i] >= 0.0 { 1.0 } else { -1.0 };
        n[i] = s;
        c[i] = s * h[i];
        (di, c, n)
    } else {
        let cl = q.clamp(-h, h);
        let diff = q - cl;
        let dist = diff.length();
        let n = if dist > EPS { diff / dist } else { Vec3::Y };
        (dist, cl, n)
    }
}

/// Parameter t in [0,1] minimising the (convex) box distance along local segment a->b.
pub fn seg_box_min_t(a: Vec3, b: Vec3, h: Vec3) -> f32 {
    let f = |t: f32| box_closest(a + (b - a) * t, h).0;
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    const G: f32 = 0.381_966;
    let mut x1 = lo + (hi - lo) * G;
    let mut x2 = hi - (hi - lo) * G;
    let (mut f1, mut f2) = (f(x1), f(x2));
    for _ in 0..22 {
        if f1 < f2 {
            hi = x2;
            x2 = x1;
            f2 = f1;
            x1 = lo + (hi - lo) * G;
            f1 = f(x1);
        } else {
            lo = x1;
            x1 = x2;
            f1 = f2;
            x2 = hi - (hi - lo) * G;
            f2 = f(x2);
        }
    }
    let t = 0.5 * (lo + hi);
    // endpoints can be the exact minimum
    let (f0, fe, ft) = (f(0.0), f(1.0), f(t));
    if f0 <= ft && f0 <= fe {
        0.0
    } else if fe <= ft {
        1.0
    } else {
        t
    }
}

/// Ray vs box in local space. Returns (t, local normal). Origin inside => t = 0, normal = -dir.
pub fn ray_box_local(o: Vec3, d: Vec3, h: Vec3, max_t: f32) -> Option<(f32, Vec3)> {
    if o.abs().cmple(h).all() {
        return Some((0.0, -d));
    }
    let mut tmin = 0.0f32;
    let mut tmax = max_t;
    let mut nrm = Vec3::ZERO;
    for i in 0..3 {
        if d[i].abs() < 1e-12 {
            if o[i].abs() > h[i] {
                return None;
            }
        } else {
            let inv = 1.0 / d[i];
            let mut t1 = (-h[i] - o[i]) * inv;
            let mut t2 = (h[i] - o[i]) * inv;
            let mut s = -1.0;
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
                s = 1.0;
            }
            if t1 > tmin {
                tmin = t1;
                nrm = Vec3::ZERO;
                nrm[i] = s;
            }
            tmax = tmax.min(t2);
            if tmin > tmax {
                return None;
            }
        }
    }
    Some((tmin, nrm))
}

pub fn ray_box(o: Vec3, d: Vec3, center: Vec3, rot: Quat, h: Vec3, max_t: f32) -> Option<(f32, Vec3)> {
    let inv = rot.inverse();
    ray_box_local(inv * (o - center), inv * d, h, max_t).map(|(t, n)| (t, rot * n))
}

pub fn ray_sphere(o: Vec3, d: Vec3, c: Vec3, r: f32, max_t: f32) -> Option<(f32, Vec3)> {
    let m = o - c;
    let b = m.dot(d);
    let cc = m.dot(m) - r * r;
    if cc <= 0.0 {
        return Some((0.0, -d));
    }
    if b > 0.0 {
        return None;
    }
    let disc = b * b - cc;
    if disc < 0.0 {
        return None;
    }
    let t = -b - disc.sqrt();
    if t > max_t {
        return None;
    }
    let t = t.max(0.0);
    Some((t, ((o + d * t) - c) / r))
}

pub fn ray_capsule(o: Vec3, d: Vec3, a: Vec3, b: Vec3, r: f32, max_t: f32) -> Option<(f32, Vec3)> {
    let ab = b - a;
    let len = ab.length();
    let n = if len > 1e-6 { ab / len } else { Vec3::Y };
    let m = o - a;
    let my = m.dot(n);
    let m_perp = m - n * my;
    if m_perp.length_squared() <= r * r && my >= 0.0 && my <= len {
        return Some((0.0, -d));
    }
    let mut best: Option<(f32, Vec3)> = None;
    let dy = d.dot(n);
    let d_perp = d - n * dy;
    let qa = d_perp.length_squared();
    if qa > 1e-12 {
        let qb = m_perp.dot(d_perp);
        let qc = m_perp.length_squared() - r * r;
        let disc = qb * qb - qa * qc;
        if disc >= 0.0 {
            let t = (-qb - disc.sqrt()) / qa;
            if t >= 0.0 && t <= max_t {
                let y = my + dy * t;
                if y >= 0.0 && y <= len {
                    let p = o + d * t;
                    best = Some((t, (p - (a + n * y)) / r));
                }
            }
        }
    }
    for c in [a, b] {
        if let Some((t, nn)) = ray_sphere(o, d, c, r, best.map_or(max_t, |h| h.0)) {
            if best.map_or(true, |h| t < h.0) {
                best = Some((t, nn));
            }
        }
    }
    best
}

/// Two-sided Moller-Trumbore. Returns t.
#[inline]
pub fn ray_triangle(o: Vec3, d: Vec3, a: Vec3, b: Vec3, c: Vec3, max_t: f32) -> Option<f32> {
    let e1 = b - a;
    let e2 = c - a;
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let tv = o - a;
    let u = tv.dot(p) * inv;
    if !(-1e-6..=1.0 + 1e-6).contains(&u) {
        return None;
    }
    let q = tv.cross(e1);
    let v = d.dot(q) * inv;
    if v < -1e-6 || u + v > 1.0 + 1e-6 {
        return None;
    }
    let t = e2.dot(q) * inv;
    if t >= 0.0 && t <= max_t {
        Some(t)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------------------------------
// Segment-vs-target distance (used by shape casts and the character controller).
// ---------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
pub enum Target {
    Box { c: Vec3, rot: Quat, h: Vec3 },
    Sphere { c: Vec3, r: f32 },
    Capsule { a: Vec3, b: Vec3, r: f32 },
    Tri { a: Vec3, b: Vec3, c: Vec3, n: Vec3 },
}

#[derive(Clone, Copy, Debug)]
pub struct Dist {
    /// Signed surface-to-surface distance of the segment (as a zero-radius shape) to the target.
    pub d: f32,
    #[allow(dead_code)]
    pub on_seg: Vec3,
    pub on_tgt: Vec3,
    /// Unit direction from target toward segment (gradient of `d`).
    pub n: Vec3,
}

pub fn seg_dist(a: Vec3, b: Vec3, t: &Target) -> Dist {
    match *t {
        Target::Sphere { c, r } => {
            let (_, q) = closest_on_segment(c, a, b);
            let v = q - c;
            let l = v.length();
            let n = if l > 1e-7 { v / l } else { Vec3::Y };
            Dist { d: l - r, on_seg: q, on_tgt: c + n * r, n }
        }
        Target::Capsule { a: ca, b: cb, r } => {
            let (_, _, p, q) = closest_seg_seg(a, b, ca, cb);
            let v = p - q;
            let l = v.length();
            let n = if l > 1e-7 { v / l } else { Vec3::Y };
            Dist { d: l - r, on_seg: p, on_tgt: q + n * r, n }
        }
        Target::Box { c, rot, h } => {
            let inv = rot.inverse();
            let la = inv * (a - c);
            let lb = inv * (b - c);
            let tt = if (lb - la).length_squared() > 1e-12 { seg_box_min_t(la, lb, h) } else { 0.0 };
            let q = la + (lb - la) * tt;
            let (d, cl, n) = box_closest(q, h);
            Dist { d, on_seg: c + rot * q, on_tgt: c + rot * cl, n: rot * n }
        }
        Target::Tri { a: ta, b: tb, c: tc, n } => seg_tri(a, b, ta, tb, tc, n),
    }
}

fn seg_tri(a: Vec3, b: Vec3, ta: Vec3, tb: Vec3, tc: Vec3, n: Vec3) -> Dist {
    let da = (a - ta).dot(n);
    let db = (b - ta).dot(n);
    if da * db <= 0.0 && (da - db).abs() > 1e-9 {
        let t = da / (da - db);
        let p = a + (b - a) * t;
        let (cp, inside) = closest_point_triangle(p, ta, tb, tc);
        if inside || (cp - p).length_squared() < 1e-12 {
            // pierces the triangle: penetrating, one-sided => push out along the face normal
            let (pt, dd) = if da < db { (a, da) } else { (b, db) };
            return Dist { d: dd.min(0.0), on_seg: pt, on_tgt: pt - n * dd, n };
        }
    }
    let mut best = Dist { d: f32::INFINITY, on_seg: a, on_tgt: a, n: Vec3::Y };
    fn consider(best: &mut Dist, p: Vec3, q: Vec3, n: Vec3) {
        let v = p - q;
        let l = v.length();
        if l < best.d {
            *best = Dist { d: l, on_seg: p, on_tgt: q, n: if l > 1e-7 { v / l } else { n } };
        }
    }
    for e in [a, b] {
        let (q, inside) = closest_point_triangle(e, ta, tb, tc);
        if inside {
            let s = (e - ta).dot(n);
            if s.abs() < best.d {
                best = Dist { d: s, on_seg: e, on_tgt: q, n };
            }
        } else {
            consider(&mut best, e, q, n);
        }
    }
    for (p, q) in [(ta, tb), (tb, tc), (tc, ta)] {
        let (_, _, c1, c2) = closest_seg_seg(a, b, p, q);
        consider(&mut best, c1, c2, n);
    }
    best
}

#[derive(Clone, Copy, Debug)]
pub struct CastHit {
    pub t: f32,
    pub point: Vec3,
    pub normal: Vec3,
}

/// Sweep the capsule (segment a-b, `radius`) along unit `dir` for up to `max_t`; first contact with `tgt`.
/// Conservative advancement along the exact distance gradient: for convex shapes the distance is convex in
/// the sweep parameter, so each Newton-from-the-left step can never overshoot the first contact.
pub fn cast_segment(a: Vec3, b: Vec3, radius: f32, dir: Vec3, max_t: f32, tgt: &Target) -> Option<CastHit> {
    let mut t = 0.0f32;
    for _ in 0..32 {
        let off = dir * t;
        let d = seg_dist(a + off, b + off, tgt);
        let gap = d.d - radius;
        let closing = -dir.dot(d.n);
        if gap <= 1e-4 {
            if t > 0.0 || closing > 1e-6 {
                return Some(CastHit { t, point: d.on_tgt, normal: d.n });
            }
            return None;
        }
        if closing <= 1e-6 {
            return None;
        }
        t += gap / closing;
        if t > max_t {
            return None;
        }
    }
    if t <= max_t {
        let off = dir * t;
        let d = seg_dist(a + off, b + off, tgt);
        return Some(CastHit { t, point: d.on_tgt, normal: d.n });
    }
    None
}
