//! Narrowphase: contact manifolds for every shape pair plus shape-vs-heightfield.
//!
//! Every contact point carries its own normal (pointing from collider A toward collider B), a signed
//! separation (negative = penetrating; positive points are kept up to `margin` so the solver can treat
//! them speculatively), and a feature id that stays stable frame to frame so impulses can be warm started.

use crate::geom::*;
use crate::shape::Shape;
use crate::terrain::Terrain;
use glam::{Mat3, Quat, Vec3};

#[derive(Clone, Copy, Debug, Default)]
pub struct CP {
    pub pos: Vec3,
    pub normal: Vec3,
    pub sep: f32,
    pub id: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct ColShape {
    pub shape: Shape,
    pub pos: Vec3,
    pub rot: Quat,
}

/// Collide two shapes. `out` is cleared; normals point A -> B.
pub fn collide(a: &ColShape, b: &ColShape, margin: f32, out: &mut Vec<CP>) {
    out.clear();
    if a.shape.kind_order() <= b.shape.kind_order() {
        dispatch(a, b, margin, out);
    } else {
        dispatch(b, a, margin, out);
        for p in out.iter_mut() {
            p.normal = -p.normal;
        }
    }
    if out.len() > 4 {
        reduce(out);
    }
}

fn dispatch(a: &ColShape, b: &ColShape, margin: f32, out: &mut Vec<CP>) {
    match (a.shape, b.shape) {
        (Shape::Sphere { radius: ra }, Shape::Sphere { radius: rb }) => sphere_sphere(a.pos, ra, b.pos, rb, margin, 0, out),
        (Shape::Sphere { radius: ra }, Shape::Capsule { radius: rb, half_height }) => {
            let ax = b.rot * Vec3::Y * half_height;
            let (_, q) = closest_on_segment(a.pos, b.pos - ax, b.pos + ax);
            sphere_sphere(a.pos, ra, q, rb, margin, 0, out);
        }
        (Shape::Sphere { radius }, Shape::Box { half }) => {
            if let Some(p) = sphere_box(a.pos, radius, b.pos, b.rot, half, margin, 0) {
                out.push(p);
            }
        }
        (Shape::Capsule { radius: ra, half_height: ha }, Shape::Capsule { radius: rb, half_height: hb }) => {
            capsule_capsule(a, ra, ha, b, rb, hb, margin, out)
        }
        (Shape::Capsule { radius, half_height }, Shape::Box { half }) => capsule_box(a, radius, half_height, b, half, margin, out),
        (Shape::Box { half: ha }, Shape::Box { half: hb }) => box_box(a.pos, a.rot, ha, b.pos, b.rot, hb, margin, out),
        _ => unreachable!("dispatch order"),
    }
}

fn sphere_sphere(pa: Vec3, ra: f32, pb: Vec3, rb: f32, margin: f32, id: u32, out: &mut Vec<CP>) {
    let d = pb - pa;
    let l = d.length();
    let sep = l - ra - rb;
    if sep > margin {
        return;
    }
    let n = if l > 1e-7 { d / l } else { Vec3::Y };
    out.push(CP { pos: pa + n * (ra + sep * 0.5), normal: n, sep, id });
}

/// Sphere (A) vs box (B). Normal A -> B.
fn sphere_box(c: Vec3, r: f32, pb: Vec3, qb: Quat, h: Vec3, margin: f32, id: u32) -> Option<CP> {
    let inv = qb.inverse();
    let (d, cl, n) = box_closest(inv * (c - pb), h);
    let sep = d - r;
    if sep > margin {
        return None;
    }
    let nb = qb * n; // box -> sphere
    let box_pt = pb + qb * cl;
    let sph_pt = c - nb * r;
    Some(CP { pos: (box_pt + sph_pt) * 0.5, normal: -nb, sep, id })
}

fn capsule_box(a: &ColShape, r: f32, hh: f32, b: &ColShape, h: Vec3, margin: f32, out: &mut Vec<CP>) {
    let ax = a.rot * Vec3::Y * hh;
    let e0 = a.pos - ax;
    let e1 = a.pos + ax;
    let inv = b.rot.inverse();
    let (l0, l1) = (inv * (e0 - b.pos), inv * (e1 - b.pos));
    let t = if hh > 1e-6 { seg_box_min_t(l0, l1, h) } else { 0.5 };
    for (id, tt) in [(0u32, 0.0f32), (1, 1.0)] {
        if let Some(p) = sphere_box(e0 + (e1 - e0) * tt, r, b.pos, b.rot, h, margin, id) {
            out.push(p);
        }
    }
    if t > 0.08 && t < 0.92 {
        if let Some(p) = sphere_box(e0 + (e1 - e0) * t, r, b.pos, b.rot, h, margin, 2) {
            out.push(p);
        }
    }
}

fn capsule_capsule(a: &ColShape, ra: f32, ha: f32, b: &ColShape, rb: f32, hb: f32, margin: f32, out: &mut Vec<CP>) {
    let da = a.rot * Vec3::Y * ha;
    let db = b.rot * Vec3::Y * hb;
    let (a0, a1, b0, b1) = (a.pos - da, a.pos + da, b.pos - db, b.pos + db);
    let (_, _, c1, c2) = closest_seg_seg(a0, a1, b0, b1);
    sphere_sphere(c1, ra, c2, rb, margin, 0, out);
    // near-parallel: add endpoint contacts so side-by-side barrels get a 2-point manifold
    let cr = (a1 - a0).cross(b1 - b0).length_squared();
    let lens = (a1 - a0).length_squared() * (b1 - b0).length_squared();
    if lens > 1e-8 && cr < 0.04 * lens {
        for (k, e) in [a0, a1].into_iter().enumerate() {
            let (t, q) = closest_on_segment(e, b0, b1);
            if t > 0.0 && t < 1.0 {
                sphere_sphere(e, ra, q, rb, margin, 1 + k as u32, out);
            }
        }
        for (k, e) in [b0, b1].into_iter().enumerate() {
            let (t, q) = closest_on_segment(e, a0, a1);
            if t > 0.0 && t < 1.0 {
                // normal must run A -> B: compute with (q on A, e on B)
                sphere_sphere(q, ra, e, rb, margin, 3 + k as u32, out);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct V {
    p: Vec3,
    id: u32,
}

fn clip(inp: &[V], n: usize, dir: Vec3, origin: Vec3, h: f32, plane: u32, out: &mut [V; 16]) -> usize {
    let mut m = 0;
    for i in 0..n {
        let cur = inp[i];
        let nxt = inp[(i + 1) % n];
        let dc = (cur.p - origin).dot(dir) - h;
        let dn = (nxt.p - origin).dot(dir) - h;
        let inter = |out: &mut [V; 16], m: &mut usize| {
            let t = dc / (dc - dn);
            out[*m] = V {
                p: cur.p + (nxt.p - cur.p) * t,
                id: 0x1000 | (plane << 8) | ((cur.id & 0xF) << 4) | (nxt.id & 0xF),
            };
            *m += 1;
        };
        if dc <= 0.0 {
            if m < 15 {
                out[m] = cur;
                m += 1;
            }
            if dn > 0.0 && m < 15 {
                inter(out, &mut m);
            }
        } else if dn <= 0.0 && m < 15 {
            inter(out, &mut m);
        }
    }
    m
}

fn box_box(pa: Vec3, qa: Quat, ha: Vec3, pb: Vec3, qb: Quat, hb: Vec3, margin: f32, out: &mut Vec<CP>) {
    let ma = Mat3::from_quat(qa);
    let mb = Mat3::from_quat(qb);
    let r = ma.transpose() * mb;
    let t = ma.transpose() * (pb - pa);
    let eps = 1e-5;
    let rc = [r.x_axis, r.y_axis, r.z_axis];
    let arc = [rc[0].abs() + Vec3::splat(eps), rc[1].abs() + Vec3::splat(eps), rc[2].abs() + Vec3::splat(eps)];

    let mut best_a = (f32::NEG_INFINITY, 0usize);
    for i in 0..3 {
        let rad = ha[i] + arc[0][i] * hb.x + arc[1][i] * hb.y + arc[2][i] * hb.z;
        let s = t[i].abs() - rad;
        if s > margin {
            return;
        }
        if s > best_a.0 {
            best_a = (s, i);
        }
    }
    let mut best_b = (f32::NEG_INFINITY, 0usize);
    for j in 0..3 {
        let rad = hb[j] + arc[j].dot(ha);
        let s = t.dot(rc[j]).abs() - rad;
        if s > margin {
            return;
        }
        if s > best_b.0 {
            best_b = (s, j);
        }
    }
    let mut best_e = (f32::NEG_INFINITY, 0usize, 0usize, Vec3::ZERO);
    for i in 0..3 {
        let mut ei = Vec3::ZERO;
        ei[i] = 1.0;
        for j in 0..3 {
            let l = ei.cross(rc[j]);
            let len = l.length();
            if len < 1e-3 {
                continue;
            }
            let l = l / len;
            let ra_ = ha.dot(l.abs());
            let rb_ = hb.x * rc[0].dot(l).abs() + hb.y * rc[1].dot(l).abs() + hb.z * rc[2].dot(l).abs();
            let s = t.dot(l).abs() - ra_ - rb_;
            if s > margin {
                return;
            }
            if s > best_e.0 {
                best_e = (s, i, j, l);
            }
        }
    }

    let (face_sep, ref_is_a, ref_axis) =
        if best_b.0 > 0.95 * best_a.0 + 0.0025 { (best_b.0, false, best_b.1) } else { (best_a.0, true, best_a.1) };

    if best_e.0 > 0.95 * face_sep + 0.005 && best_e.0 > f32::NEG_INFINITY {
        let (_, i, j, l) = best_e;
        let mut lw = ma * l;
        if (pb - pa).dot(lw) < 0.0 {
            lw = -lw;
        }
        let axes_a = [ma.x_axis, ma.y_axis, ma.z_axis];
        let axes_b = [mb.x_axis, mb.y_axis, mb.z_axis];
        let mut ca = pa;
        let mut cb = pb;
        let mut bits = 0u32;
        for k in 0..3 {
            if k != i {
                let s = if lw.dot(axes_a[k]) >= 0.0 { 1.0 } else { -1.0 };
                ca += axes_a[k] * (s * ha[k]);
                bits |= ((s > 0.0) as u32) << k;
            }
            if k != j {
                let s = if (-lw).dot(axes_b[k]) >= 0.0 { 1.0 } else { -1.0 };
                cb += axes_b[k] * (s * hb[k]);
                bits |= ((s > 0.0) as u32) << (3 + k);
            }
        }
        let (_, _, c1, c2) = closest_seg_seg(
            ca - axes_a[i] * ha[i],
            ca + axes_a[i] * ha[i],
            cb - axes_b[j] * hb[j],
            cb + axes_b[j] * hb[j],
        );
        let sep = (c2 - c1).dot(lw);
        if sep <= margin {
            out.push(CP { pos: (c1 + c2) * 0.5, normal: lw, sep, id: 0x8000_0000 | ((i * 3 + j) as u32) << 8 | bits });
        }
        return;
    }

    // Face contact: clip the incident face against the reference face's side planes.
    let (rp, rm, rh, ip, im, ih) = if ref_is_a { (pa, ma, ha, pb, mb, hb) } else { (pb, mb, hb, pa, ma, ha) };
    let rax = [rm.x_axis, rm.y_axis, rm.z_axis];
    let iax = [im.x_axis, im.y_axis, im.z_axis];
    let mut n_ref = rax[ref_axis];
    if n_ref.dot(ip - rp) < 0.0 {
        n_ref = -n_ref;
    }
    let c_ref = rp + n_ref * rh[ref_axis];
    let (ui, vi) = ((ref_axis + 1) % 3, (ref_axis + 2) % 3);
    let (u, v, hu, hv) = (rax[ui], rax[vi], rh[ui], rh[vi]);
    let mut k = 0;
    let mut bd = -1.0;
    for kk in 0..3 {
        let d = n_ref.dot(iax[kk]).abs();
        if d > bd {
            bd = d;
            k = kk;
        }
    }
    let mut n_inc = iax[k];
    if n_inc.dot(n_ref) > 0.0 {
        n_inc = -n_inc;
    }
    let c_inc = ip + n_inc * ih[k];
    let e1 = iax[(k + 1) % 3] * ih[(k + 1) % 3];
    let e2 = iax[(k + 2) % 3] * ih[(k + 2) % 3];
    let mut buf0 = [V { p: Vec3::ZERO, id: 0 }; 16];
    let mut buf1 = buf0;
    buf0[0] = V { p: c_inc + e1 + e2, id: 0 };
    buf0[1] = V { p: c_inc - e1 + e2, id: 1 };
    buf0[2] = V { p: c_inc - e1 - e2, id: 2 };
    buf0[3] = V { p: c_inc + e1 - e2, id: 3 };
    let mut n = 4;
    n = clip(&buf0, n, u, c_ref, hu, 0, &mut buf1);
    if n == 0 {
        return;
    }
    n = clip(&buf1, n, -u, c_ref, hu, 1, &mut buf0);
    if n == 0 {
        return;
    }
    n = clip(&buf0, n, v, c_ref, hv, 2, &mut buf1);
    if n == 0 {
        return;
    }
    n = clip(&buf1, n, -v, c_ref, hv, 3, &mut buf0);
    let tag = ((if ref_is_a { 0 } else { 3 }) + ref_axis as u32 + 1) << 24;
    let normal = if ref_is_a { n_ref } else { -n_ref };
    for p in buf0.iter().take(n) {
        let d = (p.p - c_ref).dot(n_ref);
        if d <= margin {
            out.push(CP { pos: p.p - n_ref * (d * 0.5), normal, sep: d, id: p.id | tag });
        }
    }
}

/// Reduce to the 4 points that best span the manifold (deepest, farthest, then max area).
pub fn reduce(pts: &mut Vec<CP>) {
    if pts.len() <= 4 {
        return;
    }
    let mut i1 = 0;
    for i in 1..pts.len() {
        if pts[i].sep < pts[i1].sep {
            i1 = i;
        }
    }
    let p1 = pts[i1].pos;
    let mut i2 = if i1 == 0 { 1 } else { 0 };
    let mut bd = -1.0;
    for i in 0..pts.len() {
        if i != i1 {
            let d = (pts[i].pos - p1).length_squared();
            if d > bd {
                bd = d;
                i2 = i;
            }
        }
    }
    let p2 = pts[i2].pos;
    let nrm = pts[i1].normal;
    let area = |p: Vec3| (p2 - p1).cross(p - p1).dot(nrm);
    let (mut i3, mut ba) = (usize::MAX, -1.0f32);
    for i in 0..pts.len() {
        if i != i1 && i != i2 {
            let a = area(pts[i].pos).abs();
            if a > ba {
                ba = a;
                i3 = i;
            }
        }
    }
    let s3 = area(pts[i3].pos);
    let (mut i4, mut bb) = (usize::MAX, -1.0f32);
    for i in 0..pts.len() {
        if i != i1 && i != i2 && i != i3 {
            let a = -area(pts[i].pos) * s3.signum();
            if a > bb {
                bb = a;
                i4 = i;
            }
        }
    }
    let mut keep = [pts[i1], pts[i2], pts[i3], pts[i1]];
    let mut n = 3;
    if i4 != usize::MAX && bb > 0.0 {
        keep[3] = pts[i4];
        n = 4;
    }
    pts.clear();
    pts.extend_from_slice(&keep[..n]);
}

/// Sample points (world centre, radius, index) representing a shape against the terrain.
pub fn terrain_samples(shape: &Shape, pos: Vec3, rot: Quat, out: &mut Vec<(Vec3, f32)>) {
    out.clear();
    match *shape {
        Shape::Sphere { radius } => out.push((pos, radius)),
        Shape::Capsule { radius, half_height } => {
            let ax = rot * Vec3::Y * half_height;
            let n = ((2.0 * half_height / 0.6).ceil() as usize).max(1);
            for i in 0..=n {
                out.push((pos - ax + ax * (2.0 * i as f32 / n as f32), radius));
            }
        }
        Shape::Box { half } => {
            let m = Mat3::from_quat(rot);
            let ax = [m.x_axis * half.x, m.y_axis * half.y, m.z_axis * half.z];
            for i in 0..8 {
                let s = |b: usize| if (i >> b) & 1 == 1 { 1.0 } else { -1.0 };
                out.push((pos + ax[0] * s(0) + ax[1] * s(1) + ax[2] * s(2), 0.0));
            }
            // subdivide long edges (> 1.2 m) so a plank over a bump still touches; short edges stay corner-only,
            // which keeps the manifold at <= 4 stable points for ordinary props
            for k in 0..3 {
                let n = ((2.0 * half[k] / 1.2).ceil() as usize).max(1);
                if n < 2 {
                    continue;
                }
                let (a, b) = ((k + 1) % 3, (k + 2) % 3);
                for sa in [-1.0f32, 1.0] {
                    for sb in [-1.0f32, 1.0] {
                        for i in 1..n {
                            let f = -1.0 + 2.0 * i as f32 / n as f32;
                            out.push((pos + ax[k] * f + ax[a] * sa + ax[b] * sb, 0.0));
                        }
                    }
                }
            }
        }
    }
}

/// Shape vs terrain. Normals point from the shape (A) down into the terrain (B).
pub fn collide_terrain(
    shape: &Shape,
    pos: Vec3,
    rot: Quat,
    ter: &Terrain,
    margin: f32,
    samples: &mut Vec<(Vec3, f32)>,
    out: &mut Vec<CP>,
) {
    out.clear();
    terrain_samples(shape, pos, rot, samples);
    let mut cand: [(f32, Vec3, Vec3, u32); 8] = [(0.0, Vec3::ZERO, Vec3::ZERO, 0); 8];
    for (idx, &(p, r)) in samples.iter().enumerate() {
        let idx = idx as u32;
        if r <= 0.0 {
            let tri = ter.tri_at(p.x, p.z);
            let d = (p - tri.v[0]).dot(tri.n);
            if d <= margin {
                out.push(CP { pos: p - tri.n * (d * 0.5), normal: -tri.n, sep: d, id: (idx << 20) | (tri.id & 0xF_FFFF) });
            }
            continue;
        }
        let ext = Vec3::splat(r + margin);
        let (x0, x1, z0, z1) = ter.cell_range(p - ext, p + ext);
        let mut nc = 0usize;
        for iz in z0..=z1 {
            for ix in x0..=x1 {
                for w in 0..2 {
                    let tri = ter.tri(ix, iz, w);
                    if tri.v[0].y.min(tri.v[1].y).min(tri.v[2].y) > p.y + r + margin {
                        continue;
                    }
                    let (q, inside) = closest_point_triangle(p, tri.v[0], tri.v[1], tri.v[2]);
                    let v = p - q;
                    let (n, sep) = if inside {
                        (tri.n, v.dot(tri.n) - r)
                    } else {
                        let dist = v.length();
                        if dist < 1e-6 {
                            continue;
                        }
                        let n = v / dist;
                        if n.dot(tri.n) < -0.001 {
                            continue;
                        }
                        (n, dist - r)
                    };
                    if sep > margin || nc >= 8 {
                        continue;
                    }
                    cand[nc] = (sep, n, q, tri.id);
                    nc += 1;
                }
            }
        }
        if nc == 0 {
            continue;
        }
        let mut bi = 0;
        for i in 1..nc {
            if cand[i].0 < cand[bi].0 {
                bi = i;
            }
        }
        let emit = |c: (f32, Vec3, Vec3, u32), out: &mut Vec<CP>| {
            let (sep, n, q, id) = c;
            let sph = p - n * r;
            out.push(CP { pos: (q + sph) * 0.5, normal: -n, sep, id: (idx << 20) | (id & 0xF_FFFF) });
        };
        let best = cand[bi];
        emit(best, out);
        let mut extras = 0;
        for i in 0..nc {
            if i != bi && extras < 2 && cand[i].0 < 0.005 && cand[i].1.dot(best.1) < 0.9 {
                emit(cand[i], out);
                extras += 1;
            }
        }
    }
    if out.len() > 4 {
        reduce(out);
    }
}
