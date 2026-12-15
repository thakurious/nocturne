//! kit::greeble: reusable fine-detail builders (bolts, seams, louvres, hinges, conduits, gussets, weld beads).
//! They all respect `Part::d`: fasteners only at High, brackets/hinges at Medium and up.

use nocturne_procgen::meshkit::*;
use glam::{Mat4, Vec3, Vec4};

/// Frame with x axis `xd`, y axis `yd` (orthonormalised), z = x cross y, at `o`.
pub fn basis(o: Vec3, xd: Vec3, yd: Vec3) -> Xf {
    let x = xd.normalize();
    let z = x.cross(yd).normalize();
    let y = z.cross(x);
    Xf(Mat4::from_cols(x.extend(0.0), y.extend(0.0), z.extend(0.0), Vec4::new(o.x, o.y, o.z, 1.0)))
}

/// Frame whose +Y is `n` (surface normal) and +X is as close to `along` as possible.
pub fn on_surface(o: Vec3, n: Vec3, along: Vec3) -> Xf {
    let n = n.normalize();
    let x = (along - n * n.dot(along)).normalize_or_zero();
    let x = if x == Vec3::ZERO { n.any_orthonormal_vector() } else { x };
    let z = x.cross(n);
    Xf(Mat4::from_cols(x.extend(0.0), n.extend(0.0), z.extend(0.0), Vec4::new(o.x, o.y, o.z, 1.0)))
}

/// Hex bolt head with washer on a surface with outward normal `n` (High only).
pub fn bolt(p: &mut Part, pos: Vec3, n: Vec3, r: f32) {
    if !p.fine() {
        return;
    }
    let x = on_surface(pos, n, Vec3::X);
    p.add(&cylinder(r, r * 1.1, 6, 0.0), x.mv(0.0, r * 0.55, 0.0));
}

/// A line of bolts from a to b (inclusive) with spacing `s`.
pub fn bolt_line(p: &mut Part, a: Vec3, b: Vec3, n: Vec3, s: f32, r: f32) {
    if !p.fine() {
        return;
    }
    let cnt = (((b - a).length() / s).round() as usize).max(1);
    for i in 0..=cnt {
        bolt(p, a.lerp(b, i as f32 / cnt as f32), n, r);
    }
}

/// Raised seam strip / weld bead / cover strip from a to b on a surface with normal n.
pub fn seam(p: &mut Part, a: Vec3, b: Vec3, n: Vec3, w: f32, h: f32) {
    if !p.mid() {
        return;
    }
    let len = (b - a).length();
    let x = on_surface((a + b) * 0.5, n, b - a);
    p.add(&bevel_box(Vec3::new(len / 2.0, h / 2.0, w / 2.0), (h * 0.45).min(0.004), 1), x.mv(0.0, h / 2.0 - 0.001, 0.0));
}

/// Weld bead along a->b: half-round rod.
pub fn bead(p: &mut Part, a: Vec3, b: Vec3, r: f32) {
    if !p.fine() {
        return;
    }
    p.rod(a, b, r, 5);
}

/// Louvred vent: frame + slanted slats. `n` = outward normal, `up` = which way is up on the surface.
pub fn louvre(p: &mut Part, c: Vec3, n: Vec3, up: Vec3, w: f32, h: f32, slats: usize) {
    if !p.mid() {
        return;
    }
    let x = basis(c, up.cross(n), up); // x = right, y = up, z = n
    let t = 0.018;
    p.bevel_box(x.mv(0.0, h / 2.0 - t / 2.0, 0.0), Vec3::new(w / 2.0, t / 2.0, 0.025), 0.004);
    p.bevel_box(x.mv(0.0, -h / 2.0 + t / 2.0, 0.0), Vec3::new(w / 2.0, t / 2.0, 0.025), 0.004);
    p.bevel_box(x.mv(w / 2.0 - t / 2.0, 0.0, 0.0), Vec3::new(t / 2.0, h / 2.0, 0.025), 0.004);
    p.bevel_box(x.mv(-w / 2.0 + t / 2.0, 0.0, 0.0), Vec3::new(t / 2.0, h / 2.0, 0.025), 0.004);
    for i in 0..slats {
        let y = -h / 2.0 + t + (h - 2.0 * t) * (i as f32 + 0.5) / slats as f32;
        p.box_(x.mv(0.0, y, 0.012).rot_x(-0.6), Vec3::new(w / 2.0 - t, 0.004, 0.028));
    }
}

/// Door/hatch hinge: barrel + two leaves, axis along `axis`, leaves extend along `side` and `side2`.
pub fn hinge(p: &mut Part, pos: Vec3, axis: Vec3, side: Vec3, len: f32) {
    if !p.mid() {
        return;
    }
    p.rod(pos - axis * len / 2.0, pos + axis * len / 2.0, 0.014, 8);
    let x = basis(pos, side, axis);
    p.bevel_box(x.mv(0.035, 0.0, 0.0), Vec3::new(0.035, len / 2.0, 0.004), 0.002);
    let x2 = basis(pos, -side, axis);
    p.bevel_box(x2.mv(0.035, 0.0, 0.0), Vec3::new(0.035, len / 2.0, 0.004), 0.002);
    if p.fine() {
        for k in [-1.0f32, 1.0] {
            bolt(p, pos + axis * k * len * 0.3 + side * 0.05, side.cross(axis), 0.007);
        }
    }
}

/// Cable conduit / pipe along a polyline with clamps every ~0.9 m; `wall_n` points out of the wall.
pub fn conduit(p: &mut Part, pts: &[Vec3], r: f32, wall_n: Vec3) {
    if !p.mid() {
        return;
    }
    p.pipe(pts, r, 8, r * 3.0);
    if p.fine() {
        for w in pts.windows(2) {
            let l = (w[1] - w[0]).length();
            let n = ((l / 0.9).floor() as usize).max(1);
            for i in 0..n {
                let c = w[0].lerp(w[1], (i as f32 + 0.5) / n as f32);
                let x = on_surface(c - wall_n * r * 0.5, wall_n, w[1] - w[0]);
                p.bevel_box(x.mv(0.0, r * 0.5, 0.0), Vec3::new(0.012, r * 0.9, r * 1.5), 0.003);
            }
        }
    }
}

/// Triangular gusset plate in the plane spanned by `da`, `db` (unit vectors) from corner `c`, leg lengths la, lb.
pub fn gusset(p: &mut Part, c: Vec3, da: Vec3, db: Vec3, la: f32, lb: f32, t: f32) {
    if !p.mid() {
        return;
    }
    let poly = [glam::Vec2::new(0.0, 0.0), glam::Vec2::new(la, 0.0), glam::Vec2::new(la * 0.25, lb * 0.25), glam::Vec2::new(0.0, lb)];
    let m = extrude_axes(&poly, da, db, t);
    p.add(&m, Xf::pos(c));
}

/// A rectangular access panel with bevelled raised border, bolts at the corners.
pub fn access_panel(p: &mut Part, c: Vec3, n: Vec3, up: Vec3, w: f32, h: f32) {
    if !p.mid() {
        return;
    }
    let x = basis(c, up.cross(n), up);
    p.bevel_box(x.mv(0.0, 0.0, 0.004), Vec3::new(w / 2.0, h / 2.0, 0.008), 0.004);
    if p.fine() {
        for (sx, sy) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            bolt(p, c + (up.cross(n)) * sx * (w / 2.0 - 0.02) + up * sy * (h / 2.0 - 0.02) + n * 0.008, n, 0.006);
        }
        p.bevel_box(x.mv(w / 2.0 - 0.05, 0.0, 0.012), Vec3::new(0.012, 0.02, 0.004), 0.002);
    }
}
