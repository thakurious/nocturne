//! meshkit::prims: primitive generators. UVs are in metres (1 UV unit = 1 m) unless noted; normals are
//! analytic where the primitive allows it (bevel box, lathe family) and crease-shaded otherwise; tangents are
//! always derived from the UVs. All closed primitives have outward CCW winding (positive signed volume).

use super::core::{triangulate, MeshExt, Mesh};
use glam::{Vec2, Vec3};
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

/// Low-level mesh builder for hand-made faces.
#[derive(Default)]
pub struct Mb(pub Mesh);

impl Mb {
    pub fn new() -> Self {
        Mb(Mesh::default())
    }
    pub fn v(&mut self, p: Vec3, n: Vec3, uv: Vec2) -> u32 {
        let i = self.0.positions.len() as u32;
        self.0.positions.push(p.to_array());
        self.0.normals.push(n.to_array());
        self.0.tangents.push([1.0, 0.0, 0.0, 1.0]);
        self.0.uvs.push(uv.to_array());
        self.0.colors.push([1.0; 4]);
        i
    }
    pub fn tri(&mut self, a: u32, b: u32, c: u32) {
        self.0.indices.extend_from_slice(&[a, b, c]);
    }
    /// a,b,c,d CCW seen from outside.
    pub fn quad(&mut self, a: u32, b: u32, c: u32, d: u32) {
        self.tri(a, b, c);
        self.tri(a, c, d);
    }
    /// Flat convex polygon (CCW from outside) with planar metric UVs on the dominant axis of the normal.
    pub fn face(&mut self, pts: &[Vec3]) {
        if pts.len() < 3 {
            return;
        }
        let n = (pts[1] - pts[0]).cross(pts[2] - pts[0]).normalize_or_zero();
        let a = n.abs();
        let ids: Vec<u32> = pts
            .iter()
            .map(|p| {
                let uv = if a.x >= a.y && a.x >= a.z {
                    Vec2::new(p.z, p.y)
                } else if a.y >= a.z {
                    Vec2::new(p.x, p.z)
                } else {
                    Vec2::new(p.x, p.y)
                };
                self.v(*p, n, uv)
            })
            .collect();
        for k in 1..ids.len() - 1 {
            self.tri(ids[0], ids[k], ids[k + 1]);
        }
    }
    pub fn finish(mut self) -> Mesh {
        self.0.recompute_tangents();
        self.0
    }
}

fn finish(mut m: Mesh) -> Mesh {
    m.recompute_tangents();
    m
}

/// Axis-aligned box centred on the origin, 24 vertices, hard edges.
pub fn box_(half: Vec3) -> Mesh {
    bevel_box(half, 0.0, 1)
}

/// Box with rounded/chamfered edges, smooth shading across the bevel. `r` = bevel radius (clamped),
/// `segs` = segments per bevel quarter (1 = chamfer with smooth normals, 2-3 = rounded).
pub fn bevel_box(half: Vec3, r: f32, segs: usize) -> Mesh {
    let mut mb = Mb::new();
    let r = r.min(half.min_element() * 0.98).max(0.0);
    let axes = [
        (Vec3::Y, Vec3::Z, Vec3::X),
        (Vec3::Z, Vec3::Y, Vec3::NEG_X),
        (Vec3::Z, Vec3::X, Vec3::Y),
        (Vec3::X, Vec3::Z, Vec3::NEG_Y),
        (Vec3::X, Vec3::Y, Vec3::Z),
        (Vec3::Y, Vec3::X, Vec3::NEG_Z),
    ];
    if r < 1e-4 {
        for (u, v, n) in axes {
            let hn = half.dot(n.abs());
            let hu = half.dot(u.abs());
            let hv = half.dot(v.abs());
            let c = n * hn;
            let p = [c - u * hu - v * hv, c + u * hu - v * hv, c + u * hu + v * hv, c - u * hu + v * hv];
            mb.face(&p);
        }
        return mb.finish();
    }
    let m = segs.max(1);
    let inner = half - Vec3::splat(r);
    let steps = 2 * m + 2;
    let ang = |k: usize| -> (f32, f32) {
        if k <= m {
            (-FRAC_PI_4 * (1.0 - k as f32 / m as f32), -1.0)
        } else {
            (FRAC_PI_4 * ((k - m - 1) as f32 / m as f32), 1.0)
        }
    };
    for (u, v, n) in axes {
        let hn = inner.dot(n.abs());
        let hu = inner.dot(u.abs());
        let hv = inner.dot(v.abs());
        let mut ids = vec![0u32; steps * steps];
        for j in 0..steps {
            let (av, sv) = ang(j);
            for i in 0..steps {
                let (au, su) = ang(i);
                let dir = (n + u * au.tan() + v * av.tan()).normalize();
                let p = n * hn + u * (su * hu) + v * (sv * hv) + dir * r;
                ids[j * steps + i] = mb.v(p, dir, Vec2::new(p.dot(u), p.dot(v)));
            }
        }
        for j in 0..steps - 1 {
            for i in 0..steps - 1 {
                let (a, b, c, d) = (ids[j * steps + i], ids[j * steps + i + 1], ids[(j + 1) * steps + i + 1], ids[(j + 1) * steps + i]);
                mb.quad(a, b, c, d);
            }
        }
    }
    mb.finish()
}

/// Flat grid in the XZ plane facing +Y, `w` along x, `d` along z, centred.
pub fn plane(w: f32, d: f32, nx: usize, nz: usize) -> Mesh {
    let mut mb = Mb::new();
    let (nx, nz) = (nx.max(1), nz.max(1));
    let mut ids = vec![];
    for j in 0..=nz {
        for i in 0..=nx {
            let p = Vec3::new(-w / 2.0 + w * i as f32 / nx as f32, 0.0, -d / 2.0 + d * j as f32 / nz as f32);
            ids.push(mb.v(p, Vec3::Y, Vec2::new(p.x, p.z)));
        }
    }
    for j in 0..nz {
        for i in 0..nx {
            let a = ids[j * (nx + 1) + i];
            let b = ids[(j + 1) * (nx + 1) + i];
            let c = ids[(j + 1) * (nx + 1) + i + 1];
            let dd = ids[j * (nx + 1) + i + 1];
            mb.quad(a, b, c, dd);
        }
    }
    mb.finish()
}

pub fn disc(r: f32, segs: usize) -> Mesh {
    let mut mb = Mb::new();
    let c = mb.v(Vec3::ZERO, Vec3::Y, Vec2::ZERO);
    let ring: Vec<u32> = (0..segs)
        .map(|i| {
            let a = TAU * i as f32 / segs as f32;
            let p = Vec3::new(r * a.cos(), 0.0, -r * a.sin());
            mb.v(p, Vec3::Y, Vec2::new(p.x, p.z))
        })
        .collect();
    for i in 0..segs {
        mb.tri(c, ring[i], ring[(i + 1) % segs]);
    }
    mb.finish()
}

/// Surface of revolution about +Y. `profile` = (radius, y) points; the outward normal is the profile direction
/// rotated -90 degrees ((dy,-dr)), so go bottom-to-top with increasing radius on the outside. Adjacent segments
/// are smoothed when their normals are within `crease_deg`. `closed` joins last->first (tubes, tori).
pub fn lathe(profile: &[(f32, f32)], segs: usize, closed: bool, crease_deg: f32) -> Mesh {
    let n = profile.len();
    let segn = if closed { n } else { n - 1 };
    let seg_normal = |i: usize| -> Vec2 {
        let (a, b) = (profile[i % n], profile[(i + 1) % n]);
        Vec2::new(b.1 - a.1, -(b.0 - a.0)).normalize_or_zero()
    };
    let cos_c = crease_deg.to_radians().cos();
    let rmax = profile.iter().map(|p| p.0).fold(0.05f32, f32::max);
    // cumulative arc length for v
    let mut arc = vec![0.0f32; n + 1];
    for i in 0..segn {
        let (a, b) = (profile[i % n], profile[(i + 1) % n]);
        arc[i + 1] = arc[i] + ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    }
    let mut mb = Mb::new();
    for s in 0..segn {
        let ns = seg_normal(s);
        let end_normal = |other: Option<usize>| -> Vec2 {
            match other {
                Some(o) => {
                    let no = seg_normal(o);
                    if no.dot(ns) >= cos_c {
                        (ns + no).normalize_or_zero()
                    } else {
                        ns
                    }
                }
                None => ns,
            }
        };
        let prev = if s > 0 { Some(s - 1) } else if closed { Some(segn - 1) } else { None };
        let next = if s + 1 < segn { Some(s + 1) } else if closed { Some(0) } else { None };
        let n0 = end_normal(prev);
        let n1 = end_normal(next);
        let (p0, p1) = (profile[s % n], profile[(s + 1) % n]);
        let ring = |p: (f32, f32), nn: Vec2, v: f32, mb: &mut Mb| -> Vec<u32> {
            (0..=segs)
                .map(|i| {
                    let th = TAU * i as f32 / segs as f32;
                    let (c, sn) = (th.cos(), th.sin());
                    let pos = Vec3::new(p.0 * c, p.1, -p.0 * sn);
                    let nrm = Vec3::new(nn.x * c, nn.y, -nn.x * sn);
                    let uv = if nrm.y.abs() > 0.999 { Vec2::new(pos.x, pos.z) } else { Vec2::new(th * rmax, v) };
                    mb.v(pos, nrm, uv)
                })
                .collect()
        };
        let r0 = ring(p0, n0, arc[s], &mut mb);
        let r1 = ring(p1, n1, arc[s + 1], &mut mb);
        for i in 0..segs {
            let (a, b, c, d) = (r0[i], r0[i + 1], r1[i + 1], r1[i]);
            if p0.0 < 1e-5 {
                mb.tri(a, c, d);
            } else if p1.0 < 1e-5 {
                mb.tri(a, b, c);
            } else {
                mb.quad(a, b, c, d);
            }
        }
    }
    let mut m = mb.0;
    m.weld();
    finish(m)
}

fn arc_pts(cx: f32, cy: f32, r: f32, a0: f32, a1: f32, n: usize) -> Vec<(f32, f32)> {
    (0..=n).map(|i| {
        let a = a0 + (a1 - a0) * i as f32 / n as f32;
        (cx + r * a.cos(), cy + r * a.sin())
    }).collect()
}

/// Cylinder along Y centred at the origin, capped. `bevel` rounds both rims (0 = hard).
pub fn cylinder(r: f32, h: f32, segs: usize, bevel: f32) -> Mesh {
    frustum(r, r, h, segs, bevel)
}

/// Frustum along Y centred at origin: bottom radius r0, top radius r1. Optional rim bevel (applies when r0==r1-ish).
pub fn frustum(r0: f32, r1: f32, h: f32, segs: usize, bevel: f32) -> Mesh {
    let hh = h / 2.0;
    let b = bevel.min(r0.min(r1) * 0.9).min(h * 0.45);
    let mut p = vec![(0.0, -hh)];
    if b > 1e-4 {
        p.extend(arc_pts(r0 - b, -hh + b, b, -FRAC_PI_2, 0.0, 3));
        p.extend(arc_pts(r1 - b, hh - b, b, 0.0, FRAC_PI_2, 3));
    } else {
        p.push((r0, -hh));
        p.push((r1, hh));
        p.push((r1, hh));
    }
    p.push((0.0, hh));
    p.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6);
    lathe(&p, segs, false, 50.0)
}

/// Cone with apex up, base at -h/2.
pub fn cone(r: f32, h: f32, segs: usize) -> Mesh {
    lathe(&[(0.0, -h / 2.0), (r, -h / 2.0), (0.0, h / 2.0)], segs, false, 50.0)
}

/// Hollow tube along Y (centred), outer/inner radius, optional rim bevel.
pub fn tube(r_out: f32, r_in: f32, h: f32, segs: usize, bevel: f32) -> Mesh {
    let hh = h / 2.0;
    let b = bevel.min((r_out - r_in) * 0.45).min(h * 0.45);
    let mut p: Vec<(f32, f32)> = vec![];
    if b > 1e-4 {
        p.extend(arc_pts(r_out - b, -hh + b, b, -FRAC_PI_2, 0.0, 2));
        p.extend(arc_pts(r_out - b, hh - b, b, 0.0, FRAC_PI_2, 2));
        p.extend(arc_pts(r_in + b, hh - b, b, FRAC_PI_2, PI, 2));
        p.extend(arc_pts(r_in + b, -hh + b, b, PI, PI + FRAC_PI_2, 2));
    } else {
        p = vec![(r_out, -hh), (r_out, hh), (r_in, hh), (r_in, -hh)];
    }
    lathe(&p, segs, true, 50.0)
}

pub fn uv_sphere(r: f32, segs: usize, rings: usize) -> Mesh {
    let p: Vec<(f32, f32)> = (0..=rings)
        .map(|i| {
            let a = -FRAC_PI_2 + PI * i as f32 / rings as f32;
            (r * a.cos().max(0.0), r * a.sin())
        })
        .collect();
    lathe(&p, segs, false, 80.0)
}

/// Capsule along Y; `h` = length of the straight section.
pub fn capsule(r: f32, h: f32, segs: usize, rings: usize) -> Mesh {
    let mut p = vec![];
    for i in 0..=rings {
        let a = -FRAC_PI_2 + FRAC_PI_2 * i as f32 / rings as f32;
        p.push((r * a.cos().max(0.0), -h / 2.0 + r * a.sin()));
    }
    for i in 0..=rings {
        let a = FRAC_PI_2 * i as f32 / rings as f32;
        p.push((r * a.cos().max(0.0), h / 2.0 + r * a.sin()));
    }
    lathe(&p, segs, false, 80.0)
}

/// Torus in the XZ plane (axis +Y): major radius `big`, tube radius `small`.
pub fn torus(big: f32, small: f32, major: usize, minor: usize) -> Mesh {
    let p: Vec<(f32, f32)> = (0..minor)
        .map(|i| {
            let a = TAU * i as f32 / minor as f32;
            (big + small * a.cos(), small * a.sin())
        })
        .collect();
    lathe(&p, major, true, 80.0)
}

/// Icosphere with `subdiv` subdivisions, smooth normals, box-projected UVs (1 uv = 1 m).
pub fn icosphere(r: f32, subdiv: usize) -> Mesh {
    let t = (1.0 + 5.0f32.sqrt()) / 2.0;
    let raw = [
        (-1.0, t, 0.0), (1.0, t, 0.0), (-1.0, -t, 0.0), (1.0, -t, 0.0),
        (0.0, -1.0, t), (0.0, 1.0, t), (0.0, -1.0, -t), (0.0, 1.0, -t),
        (t, 0.0, -1.0), (t, 0.0, 1.0), (-t, 0.0, -1.0), (-t, 0.0, 1.0),
    ];
    let mut pos: Vec<Vec3> = raw.iter().map(|&(x, y, z)| Vec3::new(x, y, z).normalize()).collect();
    let mut tris: Vec<[u32; 3]> = vec![
        [0, 11, 5], [0, 5, 1], [0, 1, 7], [0, 7, 10], [0, 10, 11], [1, 5, 9], [5, 11, 4], [11, 10, 2], [10, 7, 6], [7, 1, 8],
        [3, 9, 4], [3, 4, 2], [3, 2, 6], [3, 6, 8], [3, 8, 9], [4, 9, 5], [2, 4, 11], [6, 2, 10], [8, 6, 7], [9, 8, 1],
    ];
    for _ in 0..subdiv {
        let mut cache = std::collections::HashMap::new();
        let mut next = vec![];
        for t in &tris {
            let mut m = [0u32; 3];
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                let key = (a.min(b), a.max(b));
                m[k] = *cache.entry(key).or_insert_with(|| {
                    pos.push(((pos[a as usize] + pos[b as usize]) * 0.5).normalize());
                    pos.len() as u32 - 1
                });
            }
            next.extend_from_slice(&[[t[0], m[0], m[2]], [t[1], m[1], m[0]], [t[2], m[2], m[1]], [m[0], m[1], m[2]]]);
        }
        tris = next;
    }
    let mut mb = Mb::new();
    for p in &pos {
        mb.v(*p * r, *p, Vec2::ZERO);
    }
    for t in tris {
        mb.tri(t[0], t[1], t[2]);
    }
    let mut m = mb.0;
    m.uv_box(1.0);
    m
}

/// General sweep of a closed 2D profile along a 3D path with parallel-transport frames. The profile plane is
/// spanned by (n0, b0) at the start with n0 x b0 == path tangent. `scale(t)` scales the profile along the path
/// (t in 0..1). Side faces are crease-shaded; caps are ear-clipped.
pub fn sweep(profile: &[Vec2], path: &[Vec3], n0: Vec3, b0: Vec3, scale: &dyn Fn(f32) -> f32, caps: bool, crease_deg: f32) -> Mesh {
    let np = path.len();
    let nk = profile.len();
    assert!(np >= 2 && nk >= 3);
    let area: f32 = (0..nk).map(|i| profile[i].perp_dot(profile[(i + 1) % nk])).sum::<f32>() * 0.5;
    let prof: Vec<Vec2> = if area >= 0.0 { profile.to_vec() } else { profile.iter().rev().cloned().collect() };
    let tang = |i: usize| -> Vec3 {
        let a = if i == 0 { path[0] } else { path[i - 1] };
        let b = if i + 1 >= np { path[np - 1] } else { path[i + 1] };
        (b - a).normalize_or_zero()
    };
    let mut frames = Vec::with_capacity(np);
    let (mut n, mut b) = (n0.normalize(), b0.normalize());
    let mut t_prev = tang(0);
    for i in 0..np {
        let t = tang(i);
        if i > 0 {
            let q = glam::Quat::from_rotation_arc(t_prev, t);
            n = q * n;
            b = q * b;
        }
        t_prev = t;
        frames.push((n, b, t));
    }
    let mut lens = vec![0.0f32; np];
    for i in 1..np {
        lens[i] = lens[i - 1] + (path[i] - path[i - 1]).length();
    }
    let total = lens[np - 1].max(1e-6);
    let mut elen = vec![0.0f32; nk + 1];
    for k in 0..nk {
        elen[k + 1] = elen[k] + (prof[(k + 1) % nk] - prof[k]).length();
    }
    let pt = |i: usize, k: usize| -> Vec3 {
        let (n, b, _) = frames[i];
        let s = scale(lens[i] / total);
        path[i] + (n * prof[k].x + b * prof[k].y) * s
    };
    let mut mb = Mb::new();
    for i in 0..np - 1 {
        for k in 0..nk {
            let k2 = (k + 1) % nk;
            let (a, bb, c, d) = (pt(i, k), pt(i, k2), pt(i + 1, k2), pt(i + 1, k));
            let ids = [
                mb.v(a, Vec3::Y, Vec2::new(elen[k], lens[i])),
                mb.v(bb, Vec3::Y, Vec2::new(elen[k + 1], lens[i])),
                mb.v(c, Vec3::Y, Vec2::new(elen[k + 1], lens[i + 1])),
                mb.v(d, Vec3::Y, Vec2::new(elen[k], lens[i + 1])),
            ];
            mb.quad(ids[0], ids[1], ids[2], ids[3]);
        }
    }
    if caps {
        let tris = triangulate(&prof);
        for (ring, flip) in [(0usize, true), (np - 1, false)] {
            let base = mb.0.positions.len() as u32;
            for k in 0..nk {
                mb.v(pt(ring, k), Vec3::Y, prof[k]);
            }
            for t in &tris {
                if flip {
                    mb.tri(base + t[0] as u32, base + t[2] as u32, base + t[1] as u32);
                } else {
                    mb.tri(base + t[0] as u32, base + t[1] as u32, base + t[2] as u32);
                }
            }
        }
    }
    let mut m = mb.0;
    m.shade_crease(crease_deg);
    m
}

/// Extrude a 2D polygon (XY plane) symmetric along Z by `depth`.
pub fn extrude(poly: &[Vec2], depth: f32) -> Mesh {
    extrude_axes(poly, Vec3::X, Vec3::Y, depth)
}

/// Extrude where polygon (x,y) maps to world axes `ax_u`, `ax_v`; extrusion along ax_u x ax_v, centred.
pub fn extrude_axes(poly: &[Vec2], ax_u: Vec3, ax_v: Vec3, depth: f32) -> Mesh {
    let t = ax_u.cross(ax_v).normalize();
    sweep(poly, &[-t * depth / 2.0, t * depth / 2.0], ax_u, ax_v, &|_| 1.0, true, 40.0)
}

/// Extrude a polygon along a polyline path (profile in the plane perpendicular to the first segment).
pub fn extrude_path(poly: &[Vec2], path: &[Vec3], caps: bool) -> Mesh {
    let t = (path[1] - path[0]).normalize();
    let a = if t.y.abs() < 0.95 { Vec3::Y } else { Vec3::X };
    let b0 = (a - t * t.dot(a)).normalize();
    let n0 = b0.cross(t);
    sweep(poly, path, n0, b0, &|_| 1.0, caps, 40.0)
}

pub fn circle_pts(r: f32, n: usize) -> Vec<Vec2> {
    (0..n).map(|i| {
        let a = TAU * i as f32 / n as f32;
        Vec2::new(r * a.cos(), r * a.sin())
    }).collect()
}

pub fn rect_pts(hx: f32, hy: f32) -> Vec<Vec2> {
    vec![Vec2::new(-hx, -hy), Vec2::new(hx, -hy), Vec2::new(hx, hy), Vec2::new(-hx, hy)]
}

/// Round the corners of a polyline with quadratic arcs of radius ~`bend_r` for pipe bends.
pub fn round_path(pts: &[Vec3], bend_r: f32, steps: usize) -> Vec<Vec3> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let mut out = vec![pts[0]];
    for i in 1..pts.len() - 1 {
        let (p, a, b) = (pts[i], pts[i - 1], pts[i + 1]);
        let k = bend_r.min((p - a).length() * 0.5).min((p - b).length() * 0.5);
        let s = p + (a - p).normalize() * k;
        let e = p + (b - p).normalize() * k;
        for j in 0..=steps {
            let t = j as f32 / steps as f32;
            let q = s * (1.0 - t) * (1.0 - t) + p * (2.0 * t * (1.0 - t)) + e * (t * t);
            out.push(q);
        }
    }
    out.push(*pts.last().unwrap());
    out
}

/// Pipe along a path with rounded bends.
pub fn pipe(path: &[Vec3], radius: f32, segs: usize, bend_r: f32) -> Mesh {
    let p = round_path(path, bend_r, 5);
    extrude_path(&circle_pts(radius, segs), &p, true)
}

/// Straight strut with a square section from a to b.
pub fn strut_box(a: Vec3, b: Vec3, w: f32) -> Mesh {
    let l = (b - a).length();
    let m = bevel_box(Vec3::new(w / 2.0, l / 2.0, w / 2.0), (w * 0.15).min(0.01), 1);
    m.transformed(&super::core::Xf::between(a, b).mv(0.0, l / 2.0, 0.0).0)
}

/// Straight strut with a round section.
pub fn strut_cyl(a: Vec3, b: Vec3, r: f32, segs: usize) -> Mesh {
    let l = (b - a).length();
    cylinder(r, l, segs, 0.0).transformed(&super::core::Xf::between(a, b).mv(0.0, l / 2.0, 0.0).0)
}

/// Wedge/ramp: footprint w (x) by l (z), height h at the -Z end sloping to 0 at +Z (high edge at -Z).
pub fn wedge(size: Vec3) -> Mesh {
    let (hx, h, hz) = (size.x / 2.0, size.y, size.z / 2.0);
    let mut mb = Mb::new();
    let (a, b, c, d) = (Vec3::new(-hx, 0.0, -hz), Vec3::new(hx, 0.0, -hz), Vec3::new(hx, 0.0, hz), Vec3::new(-hx, 0.0, hz));
    let (e, f) = (Vec3::new(-hx, h, -hz), Vec3::new(hx, h, -hz));
    mb.face(&[a, d, c, b]); // bottom
    mb.face(&[a, b, f, e]); // back (-Z)
    mb.face(&[e, f, c, d]); // slope
    mb.face(&[a, e, d]); // -X
    mb.face(&[b, c, f]); // +X
    let mut m = mb.finish();
    m.flip_winding();
    m
}

/// Solid staircase: rises along -Z (top step at -Z end), width along x. `steps` risers, total rise `h`, run `l`.
pub fn stairs(width: f32, h: f32, l: f32, steps: usize) -> Mesh {
    let mut poly = vec![Vec2::new(l / 2.0, 0.0)];
    for i in 0..steps {
        let z0 = l / 2.0 - l * i as f32 / steps as f32;
        let z1 = l / 2.0 - l * (i + 1) as f32 / steps as f32;
        let y = h * (i + 1) as f32 / steps as f32;
        poly.push(Vec2::new(z0, y));
        poly.push(Vec2::new(z1, y));
    }
    poly.push(Vec2::new(-l / 2.0, 0.0));
    // poly is (z,y); extrude along X with profile x->Z, y->Y
    extrude_axes(&poly, Vec3::Z, Vec3::Y, width)
}

/// Arch (opening of half-width `a`, straight piers of height `hs`, ring thickness `t`), depth `depth` along z.
pub fn arch(a: f32, hs: f32, t: f32, depth: f32, segs: usize) -> Mesh {
    let mut poly = vec![Vec2::new(-(a + t), 0.0), Vec2::new(-a, 0.0), Vec2::new(-a, hs)];
    for i in 1..segs {
        let ang = PI - PI * i as f32 / segs as f32;
        poly.push(Vec2::new(a * ang.cos(), hs + a * ang.sin()));
    }
    poly.extend([Vec2::new(a, hs), Vec2::new(a, 0.0), Vec2::new(a + t, 0.0), Vec2::new(a + t, hs)]);
    for i in 1..segs {
        let ang = PI * i as f32 / segs as f32;
        poly.push(Vec2::new((a + t) * ang.cos(), hs + (a + t) * ang.sin()));
    }
    poly.push(Vec2::new(-(a + t), hs));
    extrude(&poly, depth)
}

/// I-beam along Z: overall width w, height h, flange thickness tf, web thickness tw, length len.
pub fn i_beam(len: f32, w: f32, h: f32, tf: f32, tw: f32) -> Mesh {
    let (hw, hh, hv) = (w / 2.0, h / 2.0, tw / 2.0);
    let poly = [
        (-hw, -hh), (hw, -hh), (hw, -hh + tf), (hv, -hh + tf), (hv, hh - tf), (hw, hh - tf), (hw, hh), (-hw, hh), (-hw, hh - tf),
        (-hv, hh - tf), (-hv, -hh + tf), (-hw, -hh + tf),
    ]
    .map(|(x, y)| Vec2::new(x, y));
    extrude(&poly, len)
}

/// L-profile angle along Z (legs of `a` x `b`, thickness t), corner at origin-ish (centred bbox).
pub fn l_profile(len: f32, a: f32, b: f32, t: f32) -> Mesh {
    let poly = [(0.0, 0.0), (a, 0.0), (a, t), (t, t), (t, b), (0.0, b)].map(|(x, y)| Vec2::new(x - a / 2.0, y - b / 2.0));
    extrude(&poly, len)
}

/// C-channel along Z.
pub fn channel(len: f32, w: f32, h: f32, t: f32) -> Mesh {
    let (hw, hh) = (w / 2.0, h / 2.0);
    let poly = [(-hw, -hh), (hw, -hh), (hw, -hh + t), (-hw + t, -hh + t), (-hw + t, hh - t), (hw, hh - t), (hw, hh), (-hw, hh)].map(|(x, y)| Vec2::new(x, y));
    extrude(&poly, len)
}

/// Corrugated panel in the XY plane (x width, y height), waves running vertically, outer face toward +Z.
/// Real sine geometry (6 samples per wave). `pitch` = wave length, `amp` = amplitude, `thick` = sheet thickness.
/// Centred on the origin; z spans [-amp, amp + thick]. UVs are metric (x, y).
pub fn corrugated_panel(w: f32, h: f32, pitch: f32, amp: f32, thick: f32) -> Mesh {
    let n = ((w / pitch) * 6.0).round().max(4.0) as usize;
    let xs: Vec<f32> = (0..=n).map(|k| -w / 2.0 + w * k as f32 / n as f32).collect();
    let zf = |x: f32| amp * (TAU * x / pitch).sin();
    let (y0, y1) = (-h / 2.0, h / 2.0);
    let mut mb = Mb::new();
    let mut q = |mb: &mut Mb, a: Vec3, b: Vec3, c: Vec3, d: Vec3| {
        let ia = mb.v(a, Vec3::Y, Vec2::new(a.x, a.y));
        let ib = mb.v(b, Vec3::Y, Vec2::new(b.x, b.y));
        let ic = mb.v(c, Vec3::Y, Vec2::new(c.x, c.y));
        let id = mb.v(d, Vec3::Y, Vec2::new(d.x, d.y));
        mb.quad(ia, ib, ic, id);
    };
    for k in 0..n {
        let (xa, xb) = (xs[k], xs[k + 1]);
        let (fa, fb) = (zf(xa) + thick, zf(xb) + thick);
        let (ba, bb) = (zf(xa), zf(xb));
        // front (+Z facing): CCW seen from +Z: (xa,y0) (xb,y0) (xb,y1) (xa,y1)
        q(&mut mb, Vec3::new(xa, y0, fa), Vec3::new(xb, y0, fb), Vec3::new(xb, y1, fb), Vec3::new(xa, y1, fa));
        // back (-Z facing): reversed
        q(&mut mb, Vec3::new(xb, y0, bb), Vec3::new(xa, y0, ba), Vec3::new(xa, y1, ba), Vec3::new(xb, y1, bb));
        // top (+Y): front edge to back edge
        q(&mut mb, Vec3::new(xa, y1, fa), Vec3::new(xb, y1, fb), Vec3::new(xb, y1, bb), Vec3::new(xa, y1, ba));
        // bottom (-Y)
        q(&mut mb, Vec3::new(xa, y0, ba), Vec3::new(xb, y0, bb), Vec3::new(xb, y0, fb), Vec3::new(xa, y0, fa));
    }
    // end caps
    let (xa, xb) = (xs[0], xs[n]);
    q(&mut mb, Vec3::new(xa, y0, zf(xa)), Vec3::new(xa, y0, zf(xa) + thick), Vec3::new(xa, y1, zf(xa) + thick), Vec3::new(xa, y1, zf(xa)));
    q(&mut mb, Vec3::new(xb, y0, zf(xb) + thick), Vec3::new(xb, y0, zf(xb)), Vec3::new(xb, y1, zf(xb)), Vec3::new(xb, y1, zf(xb) + thick));
    let mut m = mb.0;
    m.shade_crease(35.0);
    // metric UV along the true width / height (x, y) is already set; end caps get x,y too (fine, hidden)
    m
}

/// Lattice (truss) beam along Z, square section `w`, `bays` diagonal bays; members `m` thick.
pub fn lattice_beam(len: f32, w: f32, bays: usize, m: f32) -> Mesh {
    let mut out = Mesh::default();
    let h = w / 2.0;
    let corners = [(-h, -h), (h, -h), (h, h), (-h, h)];
    for &(x, y) in &corners {
        out.merge(&strut_box(Vec3::new(x, y, -len / 2.0), Vec3::new(x, y, len / 2.0), m));
    }
    let bl = len / bays as f32;
    for i in 0..bays {
        let (z0, z1) = (-len / 2.0 + bl * i as f32, -len / 2.0 + bl * (i + 1) as f32);
        for k in 0..4 {
            let (c0, c1) = (corners[k], corners[(k + 1) % 4]);
            let (a, b) = if i % 2 == 0 { (z0, z1) } else { (z1, z0) };
            out.merge(&strut_box(Vec3::new(c0.0, c0.1, a), Vec3::new(c1.0, c1.1, b), m * 0.7));
        }
        if i > 0 {
            for k in 0..4 {
                let (c0, c1) = (corners[k], corners[(k + 1) % 4]);
                out.merge(&strut_box(Vec3::new(c0.0, c0.1, z0), Vec3::new(c1.0, c1.1, z0), m * 0.7));
            }
        }
    }
    out
}
