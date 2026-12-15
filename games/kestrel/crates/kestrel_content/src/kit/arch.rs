//! kit::arch: buildings and fixed architecture. Every piece has its origin at the centre of its footprint on
//! the ground plane (y = 0 is the lowest floor surface), +Z is the "front" (door side) unless documented,
//! all colliders are local-space boxes that match the visible solids (walls >= 0.2 m thick).
//!
//! Piece catalogue (name -> footprint x by z, notes):
//!   bunker(w,d)         door on +Z, window slits on +Z/-Z/-X, roof stairs outside the +X wall, parapet
//!   container_*         6.06 (x) x 2.44 (z) x 2.59 (y); closed (one collider) or open-ended tunnel (along x)
//!   watchtower          5 x 5, platform at 6 m, stairs up the +X side, roof
//!   hangar              20 (x) x 14 (z) wide open +Z front, arched ribbed roof
//!   jersey, wall straight/corner, berm, slab, landing pad, fences, gate

use super::{greeble, weather};
use crate::kit::Piece;
use crate::materials::MaterialKind as M;
use nocturne_procgen::meshkit::*;
use glam::{Vec2, Vec3};
use nocturne_core::SurfaceKind;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

pub(crate) fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

/// Pieces of a wall along one axis: spans [a0,a1] along the axis, vertical [y0,y1], with openings
/// (centre, width, bottom, top). Returns boxes (a0, a1, y0, y1).
pub(crate) fn wall_boxes(a0: f32, a1: f32, y0: f32, y1: f32, ops: &[(f32, f32, f32, f32)]) -> Vec<(f32, f32, f32, f32)> {
    let mut o: Vec<_> = ops.to_vec();
    o.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    let mut out = vec![];
    let mut cur = a0;
    for (c, w, b, t) in o {
        let (l, r) = (c - w / 2.0, c + w / 2.0);
        if l > cur + 1e-4 {
            out.push((cur, l, y0, y1));
        }
        if b > y0 + 1e-4 {
            out.push((l, r, y0, b));
        }
        if t < y1 - 1e-4 {
            out.push((l, r, t, y1));
        }
        cur = r;
    }
    if a1 > cur + 1e-4 {
        out.push((cur, a1, y0, y1));
    }
    out
}

/// Box helper that records both mesh + collider.
pub(crate) struct Solid {
    pub mesh: Part,
    pub cols: Vec<(Vec3, Vec3)>,
}

impl Solid {
    pub fn new() -> Self {
        Solid { mesh: Part::new(), cols: vec![] }
    }
    pub fn add(&mut self, min: Vec3, max: Vec3, bevel: f32) {
        self.mesh.slab(min, max, bevel);
        self.cols.push((min, max));
    }
    /// Visual only.
    pub fn vis(&mut self, min: Vec3, max: Vec3, bevel: f32) {
        self.mesh.slab(min, max, bevel);
    }
}

/// Steel window/door surround: four bevelled strips proud of the wall face around an opening.
fn surround(p: &mut Part, c: Vec3, n: Vec3, up: Vec3, w: f32, h: f32, t: f32, depth: f32) {
    let x = greeble::basis(c, up.cross(n), up);
    let (hw, hh) = (w / 2.0, h / 2.0);
    p.bevel_box(x.mv(0.0, hh + t / 2.0, depth / 2.0), v(hw + t, t / 2.0, depth / 2.0), 0.008);
    p.bevel_box(x.mv(0.0, -hh - t / 2.0, depth / 2.0), v(hw + t, t / 2.0, depth / 2.0), 0.008);
    p.bevel_box(x.mv(hw + t / 2.0, 0.0, depth / 2.0), v(t / 2.0, hh, depth / 2.0), 0.008);
    p.bevel_box(x.mv(-hw - t / 2.0, 0.0, depth / 2.0), v(t / 2.0, hh, depth / 2.0), 0.008);
    if p.fine() {
        for i in 0..=((w / 0.45) as usize) {
            let k = i as f32 / ((w / 0.45) as usize).max(1) as f32;
            greeble::bolt(p, c + up.cross(n) * (-hw + w * k) + up * (hh + t / 2.0) + n * depth, n, 0.008);
        }
    }
}

/// Dark tie-hole dots in a grid over a rectangular wall face (formwork pattern).
fn tie_holes(p: &mut Part, o: Vec3, xa: Vec3, ya: Vec3, n: Vec3, w: f32, h: f32, sx: f32, sy: f32) {
    if !p.fine() {
        return;
    }
    let (nx, ny) = ((w / sx) as usize, (h / sy) as usize);
    for i in 0..nx {
        for j in 0..ny {
            let c = o + xa * (sx * (i as f32 + 0.5) + (w - nx as f32 * sx) / 2.0) + ya * (sy * (j as f32 + 0.5) + (h - ny as f32 * sy) / 2.0);
            p.add(&cylinder(0.016, 0.006, 6, 0.0), greeble::on_surface(c + n * 0.002, n, xa));
        }
    }
}

pub fn bunker(w: f32, d: f32, dt: Detail) -> Piece {
    let (hw, hd) = (w / 2.0, d / 2.0);
    let t = 0.5;
    let y0 = 0.08; // interior floor height
    let wh = 2.9; // wall height above floor
    let roof_t = 0.3;
    let top = y0 + wh + roof_t;
    let bv = 0.035;
    let mut conc = Solid::new();
    conc.mesh = Part::with(dt);
    let mut metal = Part::with(dt);
    let mut dark = Part::with(dt); // tie holes, drains
    let mut metal_cols: Vec<(Vec3, Vec3)> = vec![];
    let mut inner = Part::with(dt);
    let mut lamps = Part::with(dt);
    let mut screens = Part::with(dt);

    // plinth (sunk 0.25 so it sits on slopes) + chamfered base skirt
    conc.add(v(-hw - 0.2, -0.25, -hd - 0.2), v(hw + 0.2, y0, hd + 0.2), 0.03);
    let door_w = 1.5;
    let door_h = 2.35;
    let win = |c: f32| (c, 1.4, y0 + 1.45, y0 + 1.82);
    let front = wall_boxes(-hw, hw, y0, y0 + wh, &[(0.0, door_w, y0, y0 + door_h), win(-w * 0.3), win(w * 0.3)]);
    for (a, b, c, e) in &front {
        conc.add(v(*a, *c, hd - t), v(*b, *e, hd), bv);
    }
    for (a, b, c, e) in wall_boxes(-hw, hw, y0, y0 + wh, &[win(-w * 0.25), win(w * 0.25)]) {
        conc.add(v(a, c, -hd), v(b, e, -hd + t), bv);
    }
    for (a, b, c, e) in wall_boxes(-hd + t, hd - t, y0, y0 + wh, &[(0.0, 1.2, y0 + 1.45, y0 + 1.82)]) {
        conc.add(v(-hw, c, a), v(-hw + t, e, b), bv);
    }
    conc.add(v(hw - t, y0, -hd + t), v(hw, y0 + wh, hd - t), bv);
    // roof slab with drip-edge overhang, parapet with coping
    conc.add(v(-hw - 0.12, y0 + wh, -hd - 0.12), v(hw + 0.12, top, hd + 0.12), 0.04);
    let (pt, ph) = (0.3, 0.75);
    conc.add(v(-hw - 0.12, top, hd + 0.12 - pt), v(hw + 0.12, top + ph, hd + 0.12), 0.03);
    conc.add(v(-hw - 0.12, top, -hd - 0.12), v(hw + 0.12, top + ph, -hd - 0.12 + pt), 0.03);
    conc.add(v(-hw - 0.12, top, -hd - 0.12 + pt), v(-hw - 0.12 + pt, top + ph, hd + 0.12 - pt), 0.03);
    conc.add(v(hw + 0.12 - pt, top, -hd + 1.5), v(hw + 0.12, top + ph, hd + 0.12 - pt), 0.03);
    // coping caps (visual, slight overhang) + roof upstand kerb
    conc.vis(v(-hw - 0.16, top + ph, hd + 0.12 - pt - 0.04), v(hw + 0.16, top + ph + 0.05, hd + 0.16), 0.015);
    conc.vis(v(-hw - 0.16, top + ph, -hd - 0.16), v(hw + 0.16, top + ph + 0.05, -hd - 0.12 + pt + 0.04), 0.015);
    conc.vis(v(-hw - 0.16, top + ph, -hd - 0.12 + pt), v(-hw - 0.12 + pt + 0.04, top + ph + 0.05, hd + 0.12 - pt), 0.015);
    // base skirt (visual only, 4 cm proud)
    for (a, b) in [(v(-hw - 0.04, y0, hd), v(hw + 0.04, y0 + 0.35, hd + 0.04)), (v(-hw - 0.04, y0, -hd - 0.04), v(hw + 0.04, y0 + 0.35, -hd))] {
        conc.vis(a, b, 0.02);
    }
    conc.vis(v(-hw - 0.04, y0, -hd), v(-hw, y0 + 0.35, hd), 0.02);
    conc.vis(v(hw, y0, -hd), v(hw + 0.04, y0 + 0.35, hd), 0.02);
    // stairs outside the +X wall, rising towards -Z
    let steps = 13usize;
    let st_w = 1.6;
    let st_run = 0.55;
    let l = st_run * steps as f32;
    let z_top = -hd - 0.12;
    let st_x = hw + 0.12 + st_w / 2.0;
    let rise = top;
    conc.mesh.add(&stairs(st_w, rise, l, steps), Xf::at(st_x, 0.0, z_top + l / 2.0));
    let mut stair_cols = vec![];
    for i in 0..steps {
        let ze = z_top + l - st_run * (i as f32 + 1.0);
        let h_i = rise * (i as f32 + 1.0) / steps as f32;
        stair_cols.push((v(st_x - st_w / 2.0, -0.1, ze), v(st_x + st_w / 2.0, h_i, ze + st_run)));
    }
    // stair railing along the open outer edge: posts + two rails, with one collider plane along the slope
    {
        let xr = st_x + st_w / 2.0 - 0.05;
        let slope = (rise / l).atan();
        let n = steps / 3;
        for i in 0..=n {
            let k = i as f32 / n as f32;
            let z = z_top + l - l * k;
            let y = rise * k;
            let _ = (z, y);
        }
        let (pa, pb) = (v(xr, 0.0, z_top + l), v(xr, rise, z_top));
        for i in 0..=4 {
            let k = i as f32 / 4.0;
            let base = pa.lerp(pb, k);
            metal.bevel_box(Xf::pos(base + v(0.0, 0.5, 0.0)), v(0.025, 0.5, 0.025), 0.006);
        }
        metal.rod(pa + v(0.0, 1.0, 0.0), pb + v(0.0, 1.0, 0.0), 0.021, 8);
        metal.rod(pa + v(0.0, 0.55, 0.0), pb + v(0.0, 0.55, 0.0), 0.014, 6);
        let mid = (pa + pb) * 0.5 + v(0.0, 0.5, 0.0);
        let q = glam::Quat::from_rotation_x(-slope);
        let len = (pb - pa).length();
        metal_cols.push((Vec3::ZERO, Vec3::ZERO)); // placeholder replaced below
        metal_cols.pop();
        // axis-aligned approximation of a sloped thin rail: stepped boxes per 3 steps
        let per = 3usize;
        for g in 0..(steps / per + 1) {
            let i0 = g * per;
            let i1 = ((g + 1) * per).min(steps);
            if i0 >= i1 {
                continue;
            }
            let ze1 = z_top + l - st_run * i0 as f32;
            let ze0 = z_top + l - st_run * i1 as f32;
            let h1 = rise * i1 as f32 / steps as f32;
            metal_cols.push((v(xr - 0.04, h1 - 0.1, ze0), v(xr + 0.04, h1 + 1.0, ze1)));
        }
        let _ = (mid, q, len);
    }
    // blast door, swung open against the front wall (left of the opening)
    let door_leaf = {
        let mut p = Part::with(dt);
        p.bevel_box(Xf::ID, v(door_w / 2.0, door_h / 2.0, 0.05), 0.02);
        // raised reinforcement ribs, diagonal brace, bolt lines, kick plate, wheel handle
        for k in 0..4 {
            p.bevel_box(Xf::at(-door_w / 2.0 + 0.25 + k as f32 * 0.33, 0.0, 0.06), v(0.035, door_h / 2.0 - 0.12, 0.015), 0.006);
        }
        p.bevel_box(Xf::at(0.0, 0.0, 0.066).rot_z(FRAC_PI_4 * 0.9), v(0.9, 0.035, 0.012), 0.004);
        p.bevel_box(Xf::at(0.0, -door_h / 2.0 + 0.16, 0.062), v(door_w / 2.0 - 0.06, 0.15, 0.012), 0.005);
        p.torus(Xf::at(door_w / 2.0 - 0.28, 0.0, 0.14).rot_x(FRAC_PI_2), 0.12, 0.012, 20, 6);
        for k in 0..4 {
            p.rod(v(door_w / 2.0 - 0.28, 0.0, 0.12), v(door_w / 2.0 - 0.28 + 0.12 * (k as f32 * FRAC_PI_2).cos(), 0.12 * (k as f32 * FRAC_PI_2).sin(), 0.14), 0.008, 5);
        }
        p.cyl(Xf::at(door_w / 2.0 - 0.28, 0.0, 0.1).rot_x(FRAC_PI_2), 0.035, 0.08, 10, 0.008);
        for k in 0..4 {
            let (a, b) = (v(-door_w / 2.0 + 0.06, -door_h / 2.0 + 0.06, 0.05), v(door_w / 2.0 - 0.06, -door_h / 2.0 + 0.06, 0.05));
            let _ = (a, b, k);
        }
        greeble::bolt_line(&mut p, v(-door_w / 2.0 + 0.07, door_h / 2.0 - 0.07, 0.05), v(door_w / 2.0 - 0.07, door_h / 2.0 - 0.07, 0.05), Vec3::Z, 0.18, 0.012);
        greeble::bolt_line(&mut p, v(-door_w / 2.0 + 0.07, -0.3, 0.05), v(door_w / 2.0 - 0.07, -0.3, 0.05), Vec3::Z, 0.18, 0.012);
        p.finish()
    };
    // hinge on the left jamb, opened outward flat against the wall
    let hinge_pos = v(-door_w / 2.0 - 0.1, y0 + door_h / 2.0, hd + 0.2);
    metal.add(&door_leaf, Xf::pos(hinge_pos).rot_y(PI).mv(-0.0, 0.0, 0.0).mv(door_w / 2.0, 0.0, 0.0));
    for k in 0..3 {
        let y = y0 + 0.35 + k as f32 * (door_h - 0.7) / 2.0;
        greeble::hinge(&mut metal, v(-door_w / 2.0 - 0.08, y, hd + 0.03), Vec3::Y, Vec3::Z, 0.22);
    }
    metal_cols.push((v(-door_w - 0.9, y0, hd + 0.15), v(-0.83, y0 + door_h, hd + 0.25)));
    // door surround & window surrounds
    surround(&mut metal, v(0.0, y0 + door_h / 2.0, hd), Vec3::Z, Vec3::Y, door_w, door_h, 0.07, 0.04);
    for c in [-w * 0.3, w * 0.3] {
        surround(&mut metal, v(c, y0 + 1.635, hd), Vec3::Z, Vec3::Y, 1.4, 0.37, 0.05, 0.03);
    }
    for c in [-w * 0.25, w * 0.25] {
        surround(&mut metal, v(c, y0 + 1.635, -hd), Vec3::NEG_Z, Vec3::Y, 1.4, 0.37, 0.05, 0.03);
    }
    surround(&mut metal, v(-hw, y0 + 1.635, 0.0), Vec3::NEG_X, Vec3::Y, 1.2, 0.37, 0.05, 0.03);
    // caged bulkhead lamp above the door, louvre vents, junction box + conduits, downpipe, scuppers
    let lamp_c = v(0.0, y0 + door_h + 0.45, hd + 0.02);
    metal.bevel_box(Xf::pos(lamp_c + v(0.0, 0.0, 0.1)), v(0.14, 0.08, 0.1), 0.02);
    lamps.bevel_box(Xf::pos(lamp_c + v(0.0, 0.0, 0.21)), v(0.1, 0.05, 0.015), 0.008);
    for k in 0..3 {
        metal.rod(lamp_c + v(-0.12 + k as f32 * 0.12, -0.06, 0.2), lamp_c + v(-0.12 + k as f32 * 0.12, 0.06, 0.2), 0.004, 4);
    }
    greeble::louvre(&mut metal, v(-w * 0.12, y0 + 2.45, hd + 0.01), Vec3::Z, Vec3::Y, 0.6, 0.3, 6);
    greeble::louvre(&mut metal, v(w * 0.12, y0 + 2.45, hd + 0.01), Vec3::Z, Vec3::Y, 0.6, 0.3, 6);
    greeble::access_panel(&mut metal, v(-hw + 0.9, y0 + 1.3, hd + 0.01), Vec3::Z, Vec3::Y, 0.4, 0.5);
    greeble::conduit(&mut metal, &[v(-hw + 0.9, y0 + 1.55, hd + 0.04), v(-hw + 0.9, y0 + 2.7, hd + 0.04), v(-hw + 2.6, y0 + 2.7, hd + 0.04)], 0.018, Vec3::Z);
    greeble::conduit(&mut metal, &[v(hw - 0.7, y0 + 0.2, hd + 0.05), v(hw - 0.7, y0 + 2.8, hd + 0.05)], 0.055, Vec3::Z);
    for x in [-hw + 0.8, hw - 0.8] {
        metal.bevel_box(Xf::at(x, top - 0.05 + 0.0, hd + 0.04), v(0.08, 0.05, 0.12), 0.01); // scupper spouts
    }
    // roof: vent stacks, hatch with hinges, mast with crossbars, roof anchor points
    metal.cyl(Xf::at(-hw + 1.2, top + 0.4, -hd + 1.0), 0.18, 0.8, 16, 0.02);
    metal.cyl(Xf::at(-hw + 1.2, top + 0.85, -hd + 1.0), 0.27, 0.07, 16, 0.02);
    metal.cyl(Xf::at(-hw + 1.2, top + 0.02, -hd + 1.0), 0.24, 0.05, 16, 0.01);
    metal.cyl(Xf::at(-hw + 2.2, top + 0.3, -hd + 1.0), 0.12, 0.6, 12, 0.02);
    metal.add(&uv_sphere(0.13, 12, 5), Xf::at(-hw + 2.2, top + 0.6, -hd + 1.0).scale(v(1.0, 0.5, 1.0)));
    let hatch_c = v(hw - 2.5, top, hd - 1.6);
    metal.bevel_box(Xf::pos(hatch_c + v(0.0, 0.1, 0.0)), v(0.62, 0.1, 0.62), 0.03);
    metal.bevel_box(Xf::pos(hatch_c + v(0.0, 0.215, 0.0)), v(0.56, 0.02, 0.56), 0.01);
    greeble::hinge(&mut metal, hatch_c + v(-0.62, 0.2, 0.0), Vec3::Z, Vec3::X, 0.4);
    greeble::bolt_line(&mut metal, hatch_c + v(-0.5, 0.238, -0.5), hatch_c + v(0.5, 0.238, -0.5), Vec3::Y, 0.25, 0.012);
    greeble::bolt_line(&mut metal, hatch_c + v(-0.5, 0.238, 0.5), hatch_c + v(0.5, 0.238, 0.5), Vec3::Y, 0.25, 0.012);
    let mast = v(hw - 3.2, top, -hd + 1.0);
    metal.cyl(Xf::pos(mast + v(0.0, 0.05, 0.0)), 0.16, 0.1, 12, 0.02);
    metal.rod(mast, mast + v(0.0, 3.2, 0.0), 0.04, 10);
    for (h, ln) in [(2.0f32, 0.55f32), (2.5, 0.42), (3.0, 0.3)] {
        metal.rod(mast + v(-ln, h, 0.0), mast + v(ln, h, 0.0), 0.012, 5);
    }
    for k in 0..4 {
        let a = TAU * k as f32 / 4.0;
        metal.rod(mast + v(0.0, 1.8, 0.0), mast + v(a.cos() * 1.2, 0.0, -a.sin() * 1.2), 0.005, 4);
    }
    // interior: consoles, table, ceiling beams + conduit
    for k in 0..2 {
        let cx = (k as f32 * 2.0 - 1.0) * w * 0.25;
        inner.bevel_box(Xf::at(cx, y0 + 0.4, -hd + t + 0.4), v(1.1, 0.4, 0.35), 0.025);
        inner.bevel_box(Xf::at(cx, y0 + 0.88, -hd + t + 0.34), v(1.12, 0.025, 0.4), 0.01);
        inner.bevel_box(Xf::at(cx, y0 + 1.05, -hd + t + 0.3), v(1.05, 0.14, 0.2), 0.02);
        for s in 0..2 {
            let sx = cx + (s as f32 - 0.5) * 0.9;
            screens.bevel_box(Xf::at(sx, y0 + 1.5, -hd + t + 0.17).rot_x(-0.22), v(0.4, 0.27, 0.012), 0.008);
            inner.bevel_box(Xf::at(sx, y0 + 1.5, -hd + t + 0.15).rot_x(-0.22), v(0.43, 0.3, 0.02), 0.01);
            inner.rod(v(sx, y0 + 1.19, -hd + t + 0.22), v(sx, y0 + 1.3, -hd + t + 0.2), 0.02, 6);
        }
        for q in 0..6 {
            inner.box_(Xf::at(cx - 0.8 + q as f32 * 0.32, y0 + 0.5, -hd + t + 0.76), v(0.14, 0.12, 0.008));
        }
        metal_cols.push((v(cx - 1.1, y0, -hd + t), v(cx + 1.1, y0 + 1.2, -hd + t + 0.75)));
    }
    inner.bevel_box(Xf::at(0.0, y0 + 0.38, 0.5), v(1.4, 0.38, 0.5), 0.025);
    inner.bevel_box(Xf::at(0.0, y0 + 0.78, 0.5), v(1.46, 0.02, 0.55), 0.008);
    metal_cols.push((v(-1.4, y0, 0.0), v(1.4, y0 + 0.8, 1.0)));
    for k in 0..3 {
        let z = -hd + t + 1.0 + k as f32 * ((d - 2.0 * t - 2.0) / 2.0);
        inner.add(&i_beam(w - 2.0 * t - 0.1, 0.2, 0.3, 0.02, 0.012), Xf::at(0.0, y0 + wh - 0.2, z).rot_y(FRAC_PI_2));
    }
    greeble::conduit(&mut inner, &[v(-hw + t + 0.05, y0 + 2.75, -hd + t + 0.05), v(hw - t - 0.05, y0 + 2.75, -hd + t + 0.05)], 0.03, Vec3::Y);
    for k in 0..2 {
        lamps.bevel_box(Xf::at((k as f32 * 2.0 - 1.0) * w * 0.22, y0 + wh - 0.42, 0.0), v(0.8, 0.04, 0.12), 0.01);
        inner.bevel_box(Xf::at((k as f32 * 2.0 - 1.0) * w * 0.22, y0 + wh - 0.38, 0.0), v(0.84, 0.02, 0.16), 0.008);
    }
    // formwork tie holes on the long exterior faces
    tie_holes(&mut dark, v(-hw + 0.5, y0 + 0.7, hd + 0.0), Vec3::X, Vec3::Y, Vec3::Z, w - 1.0, 2.0, 1.5, 1.0);
    tie_holes(&mut dark, v(-hw + 0.5, y0 + 0.7, -hd), Vec3::X, Vec3::Y, Vec3::NEG_Z, w - 1.0, 2.0, 1.5, 1.0);
    let mut conc_mesh = conc.mesh.finish();
    weather(&mut conc_mesh, 0.6, 11);
    conc_mesh.bake_ao(if dt == Detail::High { 10 } else { 5 }, 1.5, 0.85);
    let mut metal_mesh = metal.finish();
    weather(&mut metal_mesh, 0.3, 12);
    let mut dm = dark.finish();
    if dm.tri_count() > 0 {
        dm.fill_color([0.25, 0.24, 0.23, 1.0]);
    }
    let mut p = Piece::new(&format!("bunker_{}x{}", w as i32, d as i32), SurfaceKind::Concrete)
        .mesh("walls", conc_mesh, M::Concrete)
        .mesh("metal", metal_mesh, M::PaintedMetalOlive)
        .mesh("fixtures", inner.finish(), M::PaintedMetalOlive)
        .glow("screens", screens.finish(), M::EmissivePanel, 1.0)
        .glow("lamps", lamps.finish(), M::EmissivePanel, 1.5);
    if dm.tri_count() > 0 {
        p = p.mesh("tieholes", dm, M::ConcreteStained);
    }
    for (a, b) in conc.cols.iter().chain(stair_cols.iter()).chain(metal_cols.iter()) {
        p = p.col_min_max(*a, *b);
    }
    p
}

/// Container colour variants baked into vertex colour (the renderer has no per-instance tint on StaticProp).
pub const CONTAINER_TINTS: [(&str, [f32; 3]); 5] = [
    ("olive", [0.55, 0.78, 0.42]),
    ("rust", [1.5, 0.62, 0.45]),
    ("blue", [0.45, 0.62, 1.1]),
    ("tan", [1.35, 1.12, 0.75]),
    ("grey", [0.95, 0.97, 0.98]),
];

fn container_body(open_ends: bool) -> Mesh {
    let (l, w, h) = (6.06f32, 2.44f32, 2.59f32);
    let (hl, hw) = (l / 2.0, w / 2.0);
    let mut p = Part::new();
    let (pitch, amp, th) = (0.2, 0.028, 0.004);
    let side_h = h - 0.28;
    let side = corrugated_panel(l - 0.3, side_h, pitch, amp, th);
    // long sides: outer face toward +/-Z
    p.add(&side, Xf::at(0.0, h / 2.0, hw - 0.04 - amp));
    p.add(&side, Xf::at(0.0, h / 2.0, -hw + 0.04 + amp).rot_y(PI));
    // roof panels (corrugation runs across the width): rotate panel so waves lie along z
    let roof = corrugated_panel(w - 0.3, l - 0.3, 0.18, 0.02, th);
    p.add(&roof, Xf::at(0.0, h - 0.05, 0.0).rot_x(-FRAC_PI_2).rot_y(FRAC_PI_2).scale(Vec3::ONE));
    // end walls (closed end at -X always, door end at +X unless open)
    let end = corrugated_panel(w - 0.3, side_h, pitch, amp, th);
    p.add(&end, Xf::at(-hl + 0.04 + amp, h / 2.0, 0.0).rot_y(-FRAC_PI_2));
    // frame: corner posts, top/bottom rails
    let post = 0.09;
    for sx in [-1.0f32, 1.0] {
        for sz in [-1.0f32, 1.0] {
            p.box_(Xf::at(sx * (hl - post), h / 2.0, sz * (hw - post)), v(post, h / 2.0 - 0.1, post));
            // corner casting
            for sy in [0.0f32, 1.0] {
                p.bevel_box(Xf::at(sx * (hl - 0.09), 0.08 + sy * (h - 0.16), sz * (hw - 0.09)), v(0.09, 0.08, 0.09), 0.02);
            }
        }
    }
    for sy in [0.0f32, 1.0] {
        let y = 0.08 + sy * (h - 0.16);
        for sz in [-1.0f32, 1.0] {
            p.bevel_box(Xf::at(0.0, y, sz * (hw - 0.05)), v(hl - 0.2, 0.08, 0.05), 0.01);
        }
        for sx in [-1.0f32, 1.0] {
            p.bevel_box(Xf::at(sx * (hl - 0.05), y, 0.0), v(0.05, 0.08, hw - 0.2), 0.01);
        }
    }
    // floor + cross members
    p.box_(Xf::at(0.0, 0.1, 0.0), v(hl - 0.05, 0.04, hw - 0.12));
    for k in 0..7 {
        let x = -hl + 0.5 + k as f32 * (l - 1.0) / 6.0;
        p.box_(Xf::at(x, 0.07, 0.0), v(0.04, 0.07, hw - 0.12));
    }
    if !open_ends {
        // doors: two leaves of corrugated panel, locking rods, cam handles
        let leaf = corrugated_panel((w - 0.3) / 2.0 - 0.02, side_h, pitch, amp, th);
        for s in [-1.0f32, 1.0] {
            p.add(&leaf, Xf::at(hl - 0.04 - amp, h / 2.0, s * (w - 0.3) / 4.0).rot_y(FRAC_PI_2));
            for k in 0..2 {
                let z = s * ((w - 0.3) / 4.0 + (k as f32 - 0.5) * 0.5);
                p.rod(v(hl + 0.01, 0.2, z), v(hl + 0.01, h - 0.2, z), 0.018, 8);
                p.box_(Xf::at(hl + 0.03, 0.55, z), v(0.02, 0.05, 0.03));
                p.box_(Xf::at(hl + 0.03, h - 0.55, z), v(0.02, 0.05, 0.03));
                p.box_(Xf::at(hl + 0.04, 1.05, z + 0.03 * s), v(0.02, 0.012, 0.09));
            }
        }
        p.box_(Xf::at(hl, h / 2.0, 0.0), v(0.025, side_h / 2.0, 0.012));
    }
    let mut m = p.finish();
    m.bake_ao(6, 0.6, 0.7);
    m
}

pub fn container_closed(tint_idx: usize) -> Piece {
    let (name, rgb) = CONTAINER_TINTS[tint_idx % CONTAINER_TINTS.len()];
    let mut body = container_body(false);
    body.tint(rgb);
    weather(&mut body, 0.5, 21 + tint_idx as u32);
    Piece::new(&format!("container_{name}"), SurfaceKind::Metal)
        .mesh("body", body, M::CorrugatedSteel)
        .col(v(0.0, 2.59 / 2.0, 0.0), v(3.03, 2.59 / 2.0, 1.22))
}

/// Open-ended tunnel: both ends open, walk through along x. Walls/roof colliders are 0.2 m thick.
pub fn container_open(tint_idx: usize) -> Piece {
    let (name, rgb) = CONTAINER_TINTS[tint_idx % CONTAINER_TINTS.len()];
    let (hl, hw, h) = (3.03f32, 1.22f32, 2.59f32);
    let mut body = container_body(true);
    // second end wall is a closed wall at -X in container_body; cut it: simply re-build without it
    body = {
        let mut p = Part::new();
        // keep everything but the -X end wall by rebuilding: render the body, then remove triangles inside the end plane
        let m = body;
        let mut out = Mesh::default();
        for t in m.indices.chunks_exact(3) {
            let c = (Vec3::from_array(m.positions[t[0] as usize]) + Vec3::from_array(m.positions[t[1] as usize]) + Vec3::from_array(m.positions[t[2] as usize])) / 3.0;
            let in_end = c.x < -hl + 0.075 && c.x > -hl + 0.0 && c.y > 0.25 && c.y < h - 0.25 && c.z.abs() < hw - 0.17;
            if in_end {
                continue;
            }
            let base = out.positions.len() as u32;
            for &i in t {
                let i = i as usize;
                out.positions.push(m.positions[i]);
                out.normals.push(m.normals[i]);
                out.tangents.push(m.tangents[i]);
                out.uvs.push(m.uvs[i]);
                out.colors.push(m.colors[i]);
            }
            out.indices.extend_from_slice(&[base, base + 1, base + 2]);
        }
        p.add(&out, Xf::ID);
        p.finish()
    };
    body.tint(rgb);
    weather(&mut body, 0.5, 31 + tint_idx as u32);
    Piece::new(&format!("container_open_{name}"), SurfaceKind::Metal)
        .mesh("body", body, M::CorrugatedSteel)
        .col(v(0.0, 0.1, 0.0), v(hl, 0.1, hw))
        .col(v(0.0, h - 0.1, 0.0), v(hl, 0.1, hw))
        .col(v(0.0, h / 2.0, hw - 0.1), v(hl, h / 2.0, 0.1))
        .col(v(0.0, h / 2.0, -hw + 0.1), v(hl, h / 2.0, 0.1))
}

/// Concrete slab (top at y = `top`, bottom at y = top - thick) with V-groove expansion joints every `tile` m.
/// Footprint w (x) by d (z), centred. Joint grooves are modelled (c = 1.2 cm chamfer each side).
pub fn slab_mesh(w: f32, d: f32, thick: f32, tile: f32, top: f32) -> Mesh {
    let c = 0.012f32;
    let lines = |len: f32| -> Vec<(f32, f32)> {
        // (coordinate, depth) pairs for a grid line along one axis
        let n = ((len / tile).round() as usize).max(1);
        let mut v = vec![(-len / 2.0, 0.0)];
        for i in 1..n {
            let b = -len / 2.0 + len * i as f32 / n as f32;
            v.extend([(b - c, 0.0), (b, c), (b + c, 0.0)]);
        }
        v.push((len / 2.0, 0.0));
        v
    };
    let (lx, lz) = (lines(w), lines(d));
    let mut mb = Mb::new();
    let mut ids = vec![0u32; lx.len() * lz.len()];
    for (j, &(z, dz)) in lz.iter().enumerate() {
        for (i, &(x, dx)) in lx.iter().enumerate() {
            let p = Vec3::new(x, top - dx.max(dz), z);
            ids[j * lx.len() + i] = mb.v(p, Vec3::Y, Vec2::new(x, z));
        }
    }
    for j in 0..lz.len() - 1 {
        for i in 0..lx.len() - 1 {
            let (a, b, cc, dd) = (ids[j * lx.len() + i], ids[(j + 1) * lx.len() + i], ids[(j + 1) * lx.len() + i + 1], ids[j * lx.len() + i + 1]);
            mb.quad(a, b, cc, dd);
        }
    }
    let bot = top - thick;
    let (hw, hd) = (w / 2.0, d / 2.0);
    for (a, b, n) in [
        (Vec3::new(-hw, 0.0, hd), Vec3::new(hw, 0.0, hd), Vec3::Z),
        (Vec3::new(hw, 0.0, -hd), Vec3::new(-hw, 0.0, -hd), Vec3::NEG_Z),
        (Vec3::new(hw, 0.0, hd), Vec3::new(hw, 0.0, -hd), Vec3::X),
        (Vec3::new(-hw, 0.0, -hd), Vec3::new(-hw, 0.0, hd), Vec3::NEG_X),
    ] {
        let f = |p: Vec3, y: f32| Vec3::new(p.x, y, p.z);
        let uv = |p: Vec3, y: f32| Vec2::new(p.x + p.z, y);
        let (i0, i1, i2, i3) = (mb.v(f(a, bot), n, uv(a, bot)), mb.v(f(b, bot), n, uv(b, bot)), mb.v(f(b, top - 0.0), n, uv(b, top)), mb.v(f(a, top), n, uv(a, top)));
        mb.quad(i0, i1, i2, i3);
    }
    let mut m = mb.0;
    m.shade_crease(30.0);
    m
}

fn pyramid_frustum(h0: f32, h1: f32, hz0: f32, hz1: f32, h: f32) -> Mesh {
    // flat-shaded frustum with rectangular base (h0,hz0) and top (h1,hz1), base at y=0, closed
    let b = [v(-h0, 0.0, -hz0), v(h0, 0.0, -hz0), v(h0, 0.0, hz0), v(-h0, 0.0, hz0)];
    let t = [v(-h1, h, -hz1), v(h1, h, -hz1), v(h1, h, hz1), v(-h1, h, hz1)];
    let mut mb = Mb::new();
    mb.face(&[b[0], b[1], b[2], b[3]]);
    mb.face(&[t[3], t[2], t[1], t[0]]);
    for i in 0..4 {
        let j = (i + 1) % 4;
        mb.face(&[b[i], t[i], t[j], b[j]]);
    }
    let mut m = mb.finish();
    m.flip_winding();
    m.shade_crease(30.0);
    m
}

/// Open steel stair: two stringers + treads with nosings. `base` = foot centre at ground, `dir` = horizontal climb direction.
pub(crate) fn open_stairs(p: &mut Part, base: Vec3, dir: Vec3, width: f32, rise: f32, run: f32, steps: usize) {
    let side = dir.cross(Vec3::Y).normalize();
    let sr = rise / steps as f32;
    for i in 0..steps {
        let c = base + dir * (run * (i as f32 + 0.5)) + Vec3::Y * (sr * (i as f32 + 1.0) - 0.025);
        let x = greeble::basis(c, side, Vec3::Y);
        p.bevel_box(x, v(width / 2.0, 0.025, run / 2.0 + 0.015), 0.008);
        if p.fine() {
            for k in 0..6 {
                p.box_(x.mv(-width / 2.0 + 0.1 + k as f32 * (width - 0.2) / 5.0, 0.026, run / 2.0 - 0.03), v(0.04, 0.003, 0.004));
            }
        }
    }
    for s in [-1.0f32, 1.0] {
        let a = base + side * s * (width / 2.0 + 0.03);
        let b = a + dir * run * steps as f32 + Vec3::Y * rise;
        p.strut(a - Vec3::Y * 0.08, b - Vec3::Y * 0.08, 0.12);
    }
}

fn leg_obb(a: Vec3, b: Vec3, half: f32) -> (Vec3, Vec3, glam::Quat) {
    let d = b - a;
    (a + d * 0.5, v(half, d.length() / 2.0, half), glam::Quat::from_rotation_arc(Vec3::Y, d.normalize()))
}

/// Watchtower: 5 x 5 m footprint, platform deck at y = 6.0, roof at ~8.6 m, stairs up the +X side.
pub fn watchtower(dt: Detail) -> Piece {
    let mut st = Part::with(dt); // structural steel
    let mut deck = Part::with(dt);
    let mut roof = Part::with(dt);
    let mut lamp = Part::with(dt);
    let mut conc = Part::with(dt);
    let mut cols: Vec<(Vec3, Vec3, glam::Quat)> = vec![];
    let py = 6.0;
    let (b, tp) = (2.3f32, 1.85f32);
    // footings + legs
    let corners = [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
    for (sx, sz) in corners {
        conc.bevel_box(Xf::at(sx * b, 0.12, sz * b), v(0.42, 0.37, 0.42), 0.04);
        let (a, t) = (v(sx * b, 0.5, sz * b), v(sx * tp, py, sz * tp));
        st.strut(a, t, 0.24);
        st.bevel_box(Xf::at(sx * b, 0.5, sz * b), v(0.22, 0.02, 0.22), 0.006);
        for (dx, dz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            greeble::bolt(&mut st, v(sx * b + dx * 0.16, 0.54, sz * b + dz * 0.16), Vec3::Y, 0.015);
        }
        let (c, h, q) = leg_obb(a, t, 0.12);
        cols.push((c, h, q));
        cols.push((v(sx * b, 0.12, sz * b), v(0.42, 0.37, 0.42), glam::Quat::IDENTITY));
    }
    // braces: horizontal rings + X diagonals on each of 4 faces, 3 bays
    let levels = [0.5f32, 1.9, 3.3, 4.7, py - 0.1];
    let at = |sx: f32, sz: f32, y: f32| -> Vec3 {
        let k = (y - 0.5) / (py - 0.5);
        let r = b + (tp - b) * k;
        v(sx * r, y, sz * r)
    };
    for w in levels.windows(2) {
        for i in 0..4 {
            let (c0, c1) = (corners[i], corners[(i + 1) % 4]);
            st.rod(at(c0.0, c0.1, w[0] + 0.1), at(c1.0, c1.1, w[1] - 0.1), 0.028, 6);
            st.rod(at(c1.0, c1.1, w[0] + 0.1), at(c0.0, c0.1, w[1] - 0.1), 0.028, 6);
            // gusset at the crossing
            let m = (at(c0.0, c0.1, w[0] + 0.1) + at(c1.0, c1.1, w[1] - 0.1) + at(c1.0, c1.1, w[0] + 0.1) + at(c0.0, c0.1, w[1] - 0.1)) / 4.0;
            if st.mid() {
                st.box_(Xf::pos(m), v(0.07, 0.07, 0.07));
            }
        }
    }
    for y in levels.iter().skip(1) {
        for i in 0..4 {
            let (c0, c1) = (corners[i], corners[(i + 1) % 4]);
            st.strut(at(c0.0, c0.1, *y), at(c1.0, c1.1, *y), 0.1);
            for (sx, sz) in [c0] {
                if st.mid() {
                    let p = at(sx, sz, *y);
                    st.bevel_box(Xf::pos(p), v(0.15, 0.06, 0.15), 0.01);
                }
            }
        }
    }
    // platform: deck slab + joists + toe boards + underside beams
    deck.bevel_box(Xf::at(0.0, py + 0.09, 0.0), v(2.7, 0.09, 2.7), 0.02);
    for k in 0..9 {
        let x = -2.4 + k as f32 * 0.6;
        st.add(&i_beam(5.2, 0.1, 0.2, 0.012, 0.008), Xf::at(x, py - 0.1, 0.0));
    }
    st.add(&i_beam(5.4, 0.2, 0.3, 0.018, 0.01), Xf::at(-2.5, py - 0.15, 0.0));
    st.add(&i_beam(5.4, 0.2, 0.3, 0.018, 0.01), Xf::at(2.5, py - 0.15, 0.0));
    // diamond-plate strips (modelled ribs) across the deck
    for k in 0..18 {
        deck.box_(Xf::at(-2.55 + k as f32 * 0.3, py + 0.186, 0.0), v(0.008, 0.004, 2.6));
    }
    cols.push((v(0.0, py + 0.09 - 0.0, 0.0), v(2.7, 0.09, 2.7), glam::Quat::IDENTITY));
    // guard panels (corrugated) on -Z, +Z, -X sides, 1.1 m high; railing + open gap on +X
    let guard_h = 1.15;
    for (c, ln, rot, ax) in [(v(0.0, 0.0, -2.62), 5.4, 0.0f32, 'z'), (v(0.0, 0.0, 2.62), 5.4, PI, 'z'), (v(-2.62, 0.0, 0.0), 5.2, -FRAC_PI_2, 'x')] {
        let panel = corrugated_panel(ln, guard_h, 0.25, 0.03, 0.004);
        st.add(&panel, Xf::pos(c + v(0.0, py + 0.18 + guard_h / 2.0, 0.0)).rot_y(rot));
        let (cen, half) = if ax == 'z' { (v(0.0, py + 0.18 + guard_h / 2.0, c.z), v(2.75, guard_h / 2.0, 0.1)) } else { (v(c.x, py + 0.18 + guard_h / 2.0, 0.0), v(0.1, guard_h / 2.0, 2.65)) };
        cols.push((cen, half, glam::Quat::IDENTITY));
        // cap rail
        let capl = if ax == 'z' { v(2.75, 0.03, 0.07) } else { v(0.07, 0.03, 2.65) };
        st.bevel_box(Xf::pos(v(cen.x, py + 0.18 + guard_h + 0.03, cen.z)), capl, 0.01);
    }
    // +X side: railing with a 1.3 m gap at the stair arrival (z in [-2.6,-1.3])
    for k in 0..4 {
        let z = -1.1 + k as f32 * 1.2;
        st.bevel_box(Xf::at(2.6, py + 0.18 + 0.55, z), v(0.03, 0.55, 0.03), 0.006);
    }
    st.rod(v(2.6, py + 0.18 + 1.1, -1.3), v(2.6, py + 0.18 + 1.1, 2.6), 0.025, 8);
    st.rod(v(2.6, py + 0.18 + 0.55, -1.3), v(2.6, py + 0.18 + 0.55, 2.6), 0.016, 6);
    cols.push((v(2.6, py + 0.18 + 0.55, 0.65), v(0.05, 0.55, 1.95), glam::Quat::IDENTITY));
    // stairs: top step meets the deck at the +X edge, rising towards -Z
    let steps = 22usize;
    let (sw, run) = (1.2f32, 0.34f32);
    let l = steps as f32 * run;
    let rise = py + 0.18;
    let sx = 2.7 + sw / 2.0 + 0.0;
    let z_top = -2.6;
    open_stairs(&mut deck, v(sx, 0.0, z_top + l), -Vec3::Z, sw, rise, run, steps);
    for i in 0..steps {
        let ze = z_top + l - run * (i as f32 + 1.0);
        let h_i = rise * (i as f32 + 1.0) / steps as f32;
        cols.push((v(sx, (h_i - 0.1) / 2.0, ze + run / 2.0), v(sw / 2.0, (h_i + 0.1) / 2.0, run / 2.0), glam::Quat::IDENTITY));
    }
    let xr = sx + sw / 2.0 - 0.03;
    for i in 0..=6 {
        let k = i as f32 / 6.0;
        let p = v(xr, rise * k, z_top + l - l * k);
        st.bevel_box(Xf::pos(p + v(0.0, 0.5, 0.0)), v(0.025, 0.5, 0.025), 0.006);
    }
    st.rod(v(xr, 1.0, z_top + l), v(xr, rise + 1.0, z_top), 0.021, 8);
    // roof: 4 posts + shallow pyramid roof with overhang, fascia, vent ridge, lamp
    for (sx, sz) in corners {
        st.bevel_box(Xf::at(sx * 2.45, py + 0.18 + 1.2 + 0.9, sz * 2.45), v(0.06, 1.2, 0.06), 0.01);
    }
    let ry = py + 0.18 + 2.35 + 0.1;
    roof.add(&pyramid_frustum(3.1, 0.45, 3.1, 0.45, 0.8), Xf::at(0.0, ry, 0.0));
    roof.bevel_box(Xf::at(0.0, ry + 0.85, 0.0), v(0.5, 0.06, 0.5), 0.02);
    roof.bevel_box(Xf::at(0.0, ry - 0.05, 0.0), v(3.12, 0.05, 3.12), 0.02);
    if roof.fine() {
        for k in 0..10 {
            let o = -2.7 + k as f32 * 0.6;
            roof.bevel_box(Xf::at(o, ry + 0.4, 0.0).rot_z(0.0), v(0.012, 0.012, 3.05 - k.min(9 - k) as f32 * 0.25 * 0.0), 0.004);
        }
    }
    // searchlight on a post at the platform corner
    st.bevel_box(Xf::at(-2.2, py + 0.5, 2.2), v(0.06, 0.32, 0.06), 0.01);
    st.bevel_box(Xf::at(-2.2, py + 0.9, 2.2), v(0.2, 0.2, 0.28), 0.03);
    lamp.add(&cylinder(0.15, 0.03, 16, 0.0), Xf::at(-2.2, py + 0.9, 2.2 + 0.29).rot_x(FRAC_PI_2));
    for (m, name) in [(&mut st, 0)] {
        let _ = (m, name);
    }
    let mut stm = st.finish();
    weather(&mut stm, 0.3, 41);
    let mut dm = deck.finish();
    weather(&mut dm, 0.4, 42);
    let mut rm = roof.finish();
    weather(&mut rm, 0.2, 43);
    let mut cm = conc.finish();
    weather(&mut cm, 0.6, 44);
    stm.bake_ao(4, 0.8, 0.7);
    let mut p = Piece::new("watchtower", SurfaceKind::Metal)
        .mesh("steel", stm, M::PaintedMetalOlive)
        .mesh("deck", dm, M::Concrete)
        .mesh("roof", rm, M::CorrugatedSteel)
        .mesh("footings", cm, M::Concrete)
        .glow("lamp", lamp.finish(), M::EmissivePanel, 2.0);
    for (c, h, q) in cols {
        p = p.col_obb(c, h, q);
    }
    p
}

/// Hangar: 20 (x) by 14 (z), open +Z front, arched ribbed roof (spring 4.5, crown 7.5).
pub fn hangar(dt: Detail) -> Piece {
    let (hw, hd) = (10.0f32, 7.0f32);
    let (spring, rise) = (4.5f32, 3.0f32);
    let mut shell = Part::with(dt); // corrugated walls
    let mut steel = Part::with(dt); // ribs, columns, crane
    let mut slab = Part::with(dt);
    let mut lamps = Part::with(dt);
    let mut fix = Part::with(dt);
    let mut cols: Vec<(Vec3, Vec3, glam::Quat)> = vec![];
    slab.add(&slab_mesh(hw * 2.0 + 0.8, hd * 2.0 + 1.0, 0.5, 4.0, 0.1), Xf::at(0.0, 0.0, 0.5));
    cols.push((v(0.0, -0.1, 0.5), v(hw + 0.4, 0.2, hd + 0.5), glam::Quat::IDENTITY));
    let wall_t = 0.25;
    let sheet = |len: f32| corrugated_panel(len, spring - 0.6, 0.35, 0.045, 0.005);
    shell.add(&sheet(hw * 2.0), Xf::at(0.0, 0.6 + (spring - 0.6) / 2.0, -hd));
    shell.add(&sheet(hd * 2.0), Xf::at(-hw, 0.6 + (spring - 0.6) / 2.0, 0.0).rot_y(-FRAC_PI_2));
    shell.add(&sheet(hd * 2.0), Xf::at(hw, 0.6 + (spring - 0.6) / 2.0, 0.0).rot_y(FRAC_PI_2));
    // concrete kicker walls under the sheeting
    slab.bevel_box(Xf::at(0.0, 0.1 + 0.25, -hd + 0.1), v(hw, 0.25, 0.15), 0.025);
    slab.bevel_box(Xf::at(-hw + 0.1, 0.35, 0.0), v(0.15, 0.25, hd), 0.025);
    slab.bevel_box(Xf::at(hw - 0.1, 0.35, 0.0), v(0.15, 0.25, hd), 0.025);
    cols.push((v(0.0, spring / 2.0, -hd), v(hw, spring / 2.0, wall_t / 2.0 + 0.1), glam::Quat::IDENTITY));
    cols.push((v(-hw, spring / 2.0, 0.0), v(wall_t / 2.0 + 0.1, spring / 2.0, hd), glam::Quat::IDENTITY));
    cols.push((v(hw, spring / 2.0, 0.0), v(wall_t / 2.0 + 0.1, spring / 2.0, hd), glam::Quat::IDENTITY));
    // columns + ribs
    let nrib = 6;
    let rr = (hw * hw + rise * rise) / (2.0 * rise); // arc radius
    let cy = spring + rise - rr;
    let ang = (hw / rr).asin();
    let arc_pt = |a: f32, r: f32| Vec2::new(r * a.sin(), cy + r * a.cos());
    let nseg = dt.seg(24);
    let band = |r_in: f32, r_out: f32| -> Vec<Vec2> {
        let mut p = vec![];
        for i in 0..=nseg {
            let a = -ang + 2.0 * ang * i as f32 / nseg as f32;
            p.push(arc_pt(a, r_out));
        }
        for i in (0..=nseg).rev() {
            let a = -ang + 2.0 * ang * i as f32 / nseg as f32;
            p.push(arc_pt(a, r_in));
        }
        p
    };
    for k in 0..nrib {
        let z = -hd + 0.15 + k as f32 * (2.0 * hd - 0.3) / (nrib - 1) as f32;
        steel.add(&extrude(&band(rr - 0.45, rr, ), 0.2), Xf::at(0.0, 0.0, z));
        steel.add(&extrude(&band(rr - 0.08, rr + 0.0), 0.5), Xf::at(0.0, 0.0, z));
        for s in [-1.0f32, 1.0] {
            steel.add(&i_beam(spring - 0.1, 0.3, 0.3, 0.02, 0.012), Xf::at(s * (hw - 0.2), (spring - 0.1) / 2.0 + 0.05, z).rot_x(FRAC_PI_2));
            if steel.mid() {
                steel.bevel_box(Xf::at(s * (hw - 0.2), 0.08, z), v(0.3, 0.04, 0.3), 0.01);
                greeble::bolt(&mut steel, v(s * (hw - 0.2) + 0.2, 0.125, z + 0.2), Vec3::Y, 0.02);
                greeble::bolt(&mut steel, v(s * (hw - 0.2) - 0.2, 0.125, z - 0.2), Vec3::Y, 0.02);
            }
        }
    }
    // roof skin: curved sheet (thin arc band, full length) + purlins + ridge/eave trim
    shell.add(&extrude(&band(rr - 0.0, rr + 0.06), hd * 2.0 + 0.6), Xf::at(0.0, 0.0, 0.0));
    for i in 1..9 {
        let a = -ang + 2.0 * ang * i as f32 / 9.0;
        let p = arc_pt(a, rr - 0.12);
        steel.rod(v(p.x, p.y, -hd), v(p.x, p.y, hd), 0.04, 6);
    }
    // roof collider: 6 chords
    for i in 0..6 {
        let (a0, a1) = (-ang + 2.0 * ang * i as f32 / 6.0, -ang + 2.0 * ang * (i + 1) as f32 / 6.0);
        let (p0, p1) = (arc_pt(a0, rr), arc_pt(a1, rr));
        let m = (p0 + p1) * 0.5;
        let d = (p1 - p0).length();
        let q = glam::Quat::from_rotation_z((p1.y - p0.y).atan2(p1.x - p0.x));
        cols.push((v(m.x, m.y - 0.05, 0.0), v(d / 2.0, 0.08, hd + 0.3), q));
    }
    // front header beam spanning the opening at the spring line + two tie rods
    steel.add(&i_beam(hw * 2.0 - 0.2, 0.35, 0.6, 0.03, 0.016), Xf::at(0.0, spring - 0.3, hd - 0.05).rot_y(FRAC_PI_2));
    // gantry crane: two rails along z, a bridge beam across x, hoist block
    for s in [-1.0f32, 1.0] {
        steel.add(&i_beam(hd * 2.0 - 0.6, 0.2, 0.3, 0.02, 0.012), Xf::at(s * (hw - 1.0), spring - 0.55, 0.0));
        for k in 0..5 {
            let kz = -hd + 1.0 + k as f32 * 3.0;
            steel.rod(v(s * (hw - 1.0), spring - 0.4, kz), v(s * (hw - 0.2), spring + 0.2, kz), 0.03, 6);
        }
    }
    steel.add(&i_beam(hw * 2.0 - 2.4, 0.25, 0.4, 0.022, 0.012), Xf::at(0.0, spring - 0.85, -1.5).rot_y(FRAC_PI_2));
    steel.bevel_box(Xf::at(2.0, spring - 1.3, -1.5), v(0.35, 0.25, 0.3), 0.03);
    steel.rod(v(2.0, spring - 1.55, -1.5), v(2.0, spring - 2.5, -1.5), 0.012, 6);
    steel.add(&torus(0.12, 0.018, 16, 6), Xf::at(2.0, spring - 2.62, -1.5).rot_x(FRAC_PI_2));
    // high-bay lamps
    for i in 0..3 {
        for j in 0..2 {
            let p = v(-hw * 0.5 + i as f32 * hw * 0.5, spring + 1.3, -hd * 0.45 + j as f32 * hd * 0.9);
            lamps.add(&cylinder(0.3, 0.04, 16, 0.0), Xf::pos(p + v(0.0, -0.55, 0.0)));
            fix.add(&lathe(&[(0.04, 0.35), (0.38, 0.0), (0.4, -0.03), (0.3, -0.03), (0.04, 0.3)], 18, false, 50.0), Xf::pos(p + v(0.0, -0.45, 0.0)));
            fix.rod(p + v(0.0, 0.0, 0.0), p + v(0.0, -0.1, 0.0), 0.012, 5);
        }
    }
    // workbench + shelving along the back wall (colliders)
    fix.bevel_box(Xf::at(-6.0, 0.45, -hd + 0.8), v(1.6, 0.45, 0.4), 0.02);
    fix.bevel_box(Xf::at(-6.0, 0.93, -hd + 0.8), v(1.65, 0.03, 0.45), 0.012);
    fix.add(&i_beam(2.0, 0.1, 0.1, 0.01, 0.008), Xf::at(-6.0, 1.7, -hd + 0.55).rot_y(FRAC_PI_2));
    cols.push((v(-6.0, 0.5, -hd + 0.8), v(1.65, 0.5, 0.45), glam::Quat::IDENTITY));
    for k in 0..3 {
        let x = 3.0 + k as f32 * 1.4;
        for lvl in 0..4 {
            fix.bevel_box(Xf::at(x, 0.2 + lvl as f32 * 0.55, -hd + 0.45), v(0.65, 0.012, 0.3), 0.006);
        }
        for s in [-1.0f32, 1.0] {
            fix.bevel_box(Xf::at(x + s * 0.64, 1.1, -hd + 0.45), v(0.025, 1.1, 0.025), 0.006);
        }
        cols.push((v(x, 1.1, -hd + 0.45), v(0.67, 1.1, 0.32), glam::Quat::IDENTITY));
    }
    // personnel door in the west wall
    fix.bevel_box(Xf::at(-hw + 0.28, 1.05, 2.0), v(0.04, 1.05, 0.45), 0.01);
    surround(&mut fix, v(-hw + 0.3, 1.05, 2.0), Vec3::X, Vec3::Y, 0.9, 2.1, 0.06, 0.04);
    greeble::louvre(&mut fix, v(hw - 0.3, 3.1, 0.0), Vec3::NEG_X, Vec3::Y, 1.2, 0.5, 8);
    let mut sm = shell.finish();
    weather(&mut sm, 0.4, 51);
    let mut stm = steel.finish();
    weather(&mut stm, 0.3, 52);
    let mut cm = slab.finish();
    weather(&mut cm, 0.7, 53);
    cm.bake_ao(4, 1.0, 0.7);
    let mut p = Piece::new("hangar", SurfaceKind::Metal)
        .mesh("shell", sm, M::CorrugatedSteel)
        .mesh("steel", stm, M::PaintedMetalOlive)
        .mesh("concrete", cm, M::Concrete)
        .mesh("fixtures", fix.finish(), M::PaintedMetalWhite)
        .glow("lamps", lamps.finish(), M::EmissivePanel, 1.5);
    for (c, h, q) in cols {
        p = p.col_obb(c, h, q);
    }
    p
}
