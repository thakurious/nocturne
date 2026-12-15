//! kit::site: barriers, low walls, berms, pads, perimeter and the firing-range kit.
//! Length axis is X, origin at ground centre, unless noted.

use super::arch::{slab_mesh, v};
use super::{vnoise, weather};
use crate::kit::Piece;
use crate::materials::MaterialKind as M;
use nocturne_procgen::meshkit::*;
use glam::{Vec2, Vec3};
use nocturne_core::SurfaceKind;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

/// New-Jersey barrier, 0.81 m tall, 0.61 base, 0.15 top, length `len` along X (3.05 standard).
pub fn jersey(len: f32, dt: Detail) -> Piece {
    let hw = [(0.0f32, 0.305f32), (0.075, 0.305), (0.33, 0.19), (0.78, 0.082), (0.81, 0.062)];
    // profile in (z, y): right side up, left side down
    let mut poly: Vec<Vec2> = hw.iter().map(|&(y, z)| Vec2::new(z, y)).collect();
    poly.extend(hw.iter().rev().map(|&(y, z)| Vec2::new(-z, y)));
    let mut p = Part::with(dt);
    let body = extrude_axes(&poly, Vec3::Z, Vec3::Y, len);
    // soften: smooth shade the extrusion's long edges by bevel-ish crease (handled by extrude crease 40)
    p.add(&body, Xf::ID);
    // end connector pins/loops, lifting pin slots on top, amber reflectors on the slope
    if p.mid() {
        for s in [-1.0f32, 1.0] {
            for k in 0..2 {
                p.rod(v(s * (len / 2.0 - 0.03), 0.18 + k as f32 * 0.3, -0.12), v(s * (len / 2.0 + 0.045), 0.18 + k as f32 * 0.3, -0.12), 0.015, 6);
            }
        }
        for s in [-1.0f32, 1.0] {
            p.bevel_box(Xf::at(s * 0.75, 0.805, 0.0), v(0.08, 0.008, 0.045), 0.003);
        }
        p.bevel_box(Xf::at(len / 2.0 - 0.4, 0.5, 0.123).rot_x(-0.25), v(0.045, 0.02, 0.004), 0.002);
        p.bevel_box(Xf::at(-len / 2.0 + 0.4, 0.5, -0.123).rot_x(0.25), v(0.045, 0.02, 0.004), 0.002);
    }
    let mut m = p.finish();
    weather(&mut m, 0.9, 61);
    m.bake_ao(if dt == Detail::High { 6 } else { 3 }, 0.5, 0.7);
    Piece::new("jersey", SurfaceKind::Concrete)
        .mesh("body", m, M::Concrete)
        .col(v(0.0, 0.165, 0.0), v(len / 2.0, 0.165, 0.28))
        .col(v(0.0, 0.57, 0.0), v(len / 2.0, 0.24, 0.13))
}

/// Low concrete wall segment 3.0 x 0.4 x 1.0 with coping, expansion joint line, tie holes. `corner` adds a perpendicular arm.
pub fn low_wall(corner: bool, dt: Detail) -> Piece {
    let mut p = Part::with(dt);
    let mut tie = Part::with(dt);
    let (l, t, h) = (3.0f32, 0.4f32, 1.0f32);
    let seg = |p: &mut Part, tie: &mut Part, c: Vec3, rot: f32, len: f32| {
        let x = Xf::pos(c).rot_y(rot);
        p.bevel_box(x.mv(0.0, h / 2.0 - 0.05, 0.0), v(len / 2.0, h / 2.0 - 0.05, t / 2.0), 0.03);
        p.bevel_box(x.mv(0.0, h - 0.025, 0.0), v(len / 2.0 + 0.01, 0.03, t / 2.0 + 0.03), 0.015); // coping
        p.bevel_box(x.mv(0.0, 0.06, 0.0), v(len / 2.0 + 0.01, 0.06, t / 2.0 + 0.02), 0.015); // base
        if p.fine() {
            for s in [-1.0f32, 1.0] {
                for k in 0..((len / 0.9) as usize) {
                    let px = -len / 2.0 + 0.45 + k as f32 * 0.9;
                    for y in [0.35f32, 0.7] {
                        tie.add(&cylinder(0.014, 0.005, 8, 0.0), x.mv(px, y, s * t / 2.0).rot_x(s * FRAC_PI_2));
                    }
                }
            }
        }
    };
    seg(&mut p, &mut tie, Vec3::ZERO, 0.0, l);
    if corner {
        seg(&mut p, &mut tie, v(l / 2.0 - t / 2.0, 0.0, l / 2.0 - t / 2.0 + 0.0), FRAC_PI_2, l - t * 0.0);
    }
    let mut m = p.finish();
    weather(&mut m, 0.7, 62);
    m.bake_ao(4, 0.5, 0.7);
    let mut tm = tie.finish();
    if tm.tri_count() > 0 {
        tm.fill_color([0.22, 0.22, 0.21, 1.0]);
    }
    let mut pc = Piece::new(if corner { "low_wall_corner" } else { "low_wall" }, SurfaceKind::Concrete).mesh("body", m, M::Concrete);
    if tm.tri_count() > 0 {
        pc = pc.mesh("tieholes", tm, M::ConcreteStained);
    }
    pc = pc.col(v(0.0, h / 2.0, 0.0), v(l / 2.0, h / 2.0, t / 2.0));
    if corner {
        pc = pc.col(v(l / 2.0 - t / 2.0, h / 2.0, l / 2.0 - t / 2.0), v(t / 2.0, h / 2.0, l / 2.0 - t / 2.0 + 0.0));
    }
    pc
}

/// Sandbag berm 3.0 long: three staggered courses of stuffed bags.
pub fn sandbag_berm(dt: Detail) -> Piece {
    let mut p = Part::with(dt);
    let bag = {
        let mut m = uv_sphere(1.0, dt.seg(14), dt.seg(14) / 2).transformed(&glam::Mat4::from_scale(v(0.26, 0.095, 0.17)));
        // pinched ends: tie ears
        m = m.displaced(&|pos, _| 0.012 * ((pos.x * 14.0).sin() * (pos.z * 11.0).cos()));
        m
    };
    let mut rng = nocturne_core::Rng::new(77);
    let rows = [(6usize, 0.0f32, 0.0f32), (5, 0.26, 0.095 * 1.85), (4, 0.52, 0.095 * 3.7), (3, 0.78, 0.095 * 5.5)];
    for (n, off, y) in rows {
        for k in 0..n {
            let x = -1.5 + 0.26 + off + k as f32 * 0.5 - (6 - n) as f32 * 0.0;
            let tint = 0.85 + rng.f32() * 0.25;
            p.add_c(&bag, Xf::at(x - (rows[0].0 - n) as f32 * 0.0 - off * 0.0, 0.095 + y, (rng.f32() - 0.5) * 0.03).rot_y((rng.f32() - 0.5) * 0.12), [tint, tint * 0.97, tint * 0.9]);
            // second layer thickness (two bags deep)
            p.add_c(&bag, Xf::at(x + 0.05, 0.095 + y, 0.28 * 0.0 + 0.3 * 0.0).rot_y(0.0 + 0.1), [tint * 0.95, tint * 0.92, tint * 0.85]);
        }
    }
    let mut m = p.finish();
    m.bake_ao(4, 0.3, 0.8);
    Piece::new("sandbag_berm", SurfaceKind::Sand)
        .mesh("bags", m, M::Canvas)
        .col(v(0.0, 0.2, 0.0), v(1.5, 0.2, 0.3))
        .col(v(0.0, 0.5, 0.0), v(1.1, 0.13, 0.25))
}

/// Flat concrete pad (top at 0.1) with expansion joints; footprint w x d, tile joint spacing `tile`.
pub fn slab(w: f32, d: f32, tile: f32) -> Piece {
    let mut m = slab_mesh(w, d, 0.5, tile, 0.1);
    weather(&mut m, 0.2, 71);
    Piece::new("slab", SurfaceKind::Concrete).mesh("slab", m, M::Concrete).col(v(0.0, -0.15, 0.0), v(w / 2.0, 0.25, d / 2.0))
}

/// Circular landing pad of radius r with raised rim, painted H and ring, perimeter lights.
pub fn landing_pad(r: f32, dt: Detail) -> Piece {
    let prof = [(0.0f32, 0.1f32), (r - 1.0, 0.1), (r - 0.9, 0.1), (r - 0.55, 0.28), (r - 0.3, 0.3), (r - 0.05, 0.28), (r, 0.2), (r, -0.3), (0.0, -0.3)];
    // lathe wants bottom-to-top / outward-facing normals: reverse order so top faces up
    let mut pr: Vec<(f32, f32)> = prof.to_vec();
    pr.reverse();
    let mut conc = lathe(&pr, dt.seg(72), false, 35.0);
    weather(&mut conc, 0.1, 72);
    // expansion joint rings and radial joints as raised dark strips would be overlays; keep paint overlays
    let mut paint = Part::with(dt);
    let top = 0.104;
    paint.add(&tube(r - 2.0, r - 2.35, 0.004, dt.seg(72), 0.0), Xf::at(0.0, top, 0.0));
    paint.add(&tube(r * 0.42, r * 0.42 - 0.3, 0.004, dt.seg(64), 0.0), Xf::at(0.0, top, 0.0));
    let hh = r * 0.28;
    paint.box_(Xf::at(-hh * 0.45, top, 0.0), v(0.28, 0.003, hh));
    paint.box_(Xf::at(hh * 0.45, top, 0.0), v(0.28, 0.003, hh));
    paint.box_(Xf::at(0.0, top, 0.0), v(hh * 0.45, 0.003, 0.28));
    let mut warn = Part::with(dt);
    for k in 0..dt.seg(24) {
        let a = TAU * k as f32 / dt.seg(24) as f32;
        warn.bevel_box(Xf::at((r - 0.3) * a.cos(), 0.302, -(r - 0.3) * a.sin()).rot_y(a + FRAC_PI_2), v(0.3, 0.004, 0.12), 0.002);
    }
    let mut lights = Part::with(dt);
    for k in 0..16 {
        let a = TAU * k as f32 / 16.0 + 0.1;
        lights.add(&cylinder(0.09, 0.03, 12, 0.005), Xf::at((r - 0.9) * a.cos(), 0.112, -(r - 0.9) * a.sin()));
    }
    let mut piece = Piece::new("landing_pad", SurfaceKind::Concrete)
        .mesh("slab", conc, M::Concrete)
        .mesh("paint", paint.finish(), M::PaintedMetalWhite)
        .mesh("rim_paint", warn.finish(), M::HazardStripe)
        .glow("lights", lights.finish(), M::EmissivePanel, 0.8);
    piece = piece.col_disc(Vec3::ZERO, r - 0.6, -0.3, 0.1);
    // rim: 16 boxes around the circle
    for k in 0..16 {
        let a = TAU * k as f32 / 16.0;
        let rc = r - 0.3;
        let hl = rc * (PI / 16.0).tan();
        piece = piece.col_obb(v(rc * a.cos(), 0.15, -rc * a.sin()), v(0.25, 0.15, hl), glam::Quat::from_rotation_y(a));
    }
    piece
}

/// One 3 m perimeter fence panel (security fence with barbed-wire outriggers). Posts at x = -1.5 (shared).
pub fn fence_panel(dt: Detail) -> Piece {
    let mut p = Part::with(dt);
    let h = 2.1f32;
    p.cyl(Xf::at(-1.5, h / 2.0, 0.0), 0.045, h, 10, 0.006);
    p.cyl(Xf::at(-1.5, h + 0.02, 0.0), 0.055, 0.04, 10, 0.006);
    p.bevel_box(Xf::at(-1.5, 0.03, 0.0), v(0.12, 0.03, 0.12), 0.006);
    for y in [0.12f32, 1.0, h - 0.1] {
        p.rod(v(-1.5, y, 0.0), v(1.5, y, 0.0), 0.016, 6);
    }
    let n = if dt == Detail::High { 24 } else if dt == Detail::Medium { 12 } else { 6 };
    for k in 1..n {
        let x = -1.5 + 3.0 * k as f32 / n as f32;
        p.box_(Xf::at(x, h / 2.0 - 0.0, 0.0), v(0.011, (h - 0.2) / 2.0, 0.004));
    }
    if p.mid() {
        // diagonal tension wire + barbed-wire outrigger on top
        p.rod(v(-1.5, 0.2, 0.0), v(1.5, h - 0.25, 0.0), 0.004, 4);
        for s in [0.0f32, 1.0] {
            let x = -1.5 + s * 3.0;
            p.rod(v(x, h, 0.0), v(x, h + 0.35, 0.28), 0.012, 5);
        }
        for k in 0..3 {
            let z = 0.07 + k as f32 * 0.1;
            p.rod(v(-1.5, h + 0.07 + k as f32 * 0.1, z), v(1.5, h + 0.07 + k as f32 * 0.1, z), 0.003, 4);
        }
    }
    let mut m = p.finish();
    weather(&mut m, 0.3, 73);
    Piece::new("fence_panel", SurfaceKind::Metal).mesh("fence", m, M::GalvanizedSteel).col(v(0.0, h / 2.0, 0.0), v(1.5, h / 2.0, 0.1))
}

/// Main gate: 8 m opening between concrete pillars, sliding leaf parked open beside it, guard booth, boom barrier stub.
/// Opening along X; front faces +Z (players arrive from +Z side).
pub fn gate(dt: Detail) -> Piece {
    let mut conc = Part::with(dt);
    let mut steel = Part::with(dt);
    let mut lamp = Part::with(dt);
    let mut glass = Part::with(dt);
    let mut cols: Vec<(Vec3, Vec3)> = vec![];
    let half = 4.0f32;
    for s in [-1.0f32, 1.0] {
        let x = s * (half + 0.45);
        conc.bevel_box(Xf::at(x, 1.6, 0.0), v(0.45, 1.6, 0.45), 0.04);
        conc.bevel_box(Xf::at(x, 3.25, 0.0), v(0.55, 0.08, 0.55), 0.03);
        conc.bevel_box(Xf::at(x, 0.2, 0.0), v(0.52, 0.2, 0.52), 0.03);
        lamp.add(&cylinder(0.14, 0.2, 14, 0.02), Xf::at(x, 3.5, 0.0));
        steel.cyl(Xf::at(x, 3.35, 0.0), 0.06, 0.2, 10, 0.01);
        steel.add(&uv_sphere(0.17, 14, 7), Xf::at(x, 3.65, 0.0).scale(v(1.0, 0.45, 1.0)));
        cols.push((v(x - 0.5, 0.0, -0.5), v(x + 0.5, 3.2, 0.5)));
    }
    // sliding leaf parked on the +X side outside the opening (x 4.9 .. 9.3), on a rail
    let (lx0, lw, lh) = (5.1f32, 4.4f32, 2.2f32);
    let lc = lx0 + lw / 2.0;
    steel.bevel_box(Xf::at(lc, lh - 0.05, 0.0), v(lw / 2.0, 0.06, 0.05), 0.012);
    steel.bevel_box(Xf::at(lc, 0.25, 0.0), v(lw / 2.0, 0.05, 0.05), 0.012);
    for k in 0..4 {
        let x = lx0 + 0.05 + k as f32 * (lw - 0.1) / 3.0;
        steel.bevel_box(Xf::at(x, lh / 2.0, 0.0), v(0.045, lh / 2.0, 0.045), 0.01);
    }
    let n = if dt == Detail::High { 26 } else { 10 };
    for k in 0..n {
        steel.box_(Xf::at(lx0 + 0.15 + k as f32 * (lw - 0.3) / (n - 1) as f32, lh / 2.0, 0.0), v(0.012, lh / 2.0 - 0.12, 0.004));
    }
    steel.rod(v(lx0, 0.3, 0.0), v(lx0 + lw, lh - 0.1, 0.0), 0.012, 6);
    for k in 0..6 {
        steel.cyl(Xf::at(lx0 + 0.3 + k as f32 * 0.8, 0.06, 0.0).rot_x(FRAC_PI_2), 0.06, 0.1, 10, 0.005);
    }
    steel.bevel_box(Xf::at(lc, 0.06, 0.0), v(lw / 2.0 + 0.5, 0.025, 0.06), 0.008); // track
    cols.push((v(lx0, 0.0, -0.1), v(lx0 + lw, lh, 0.1)));
    // guard booth on the -X side of the road
    let bc = v(-half - 2.9, 0.0, 1.6);
    conc.bevel_box(Xf::pos(bc + v(0.0, 0.15, 0.0)), v(1.3, 0.15, 1.3), 0.02);
    for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        steel.bevel_box(Xf::pos(bc + v(sx * 1.15, 1.4, sz * 1.15)), v(0.05, 1.25, 0.05), 0.008);
    }
    steel.bevel_box(Xf::pos(bc + v(0.0, 2.7, 0.0)), v(1.45, 0.07, 1.45), 0.02);
    steel.bevel_box(Xf::pos(bc + v(0.0, 2.8, 0.0)), v(1.3, 0.05, 1.3), 0.02);
    // lower wall panels (solid), upper glazing band
    for (c, hx, hz) in [(v(0.0, 0.0, -1.15), 1.1, 0.05), (v(-1.15, 0.0, 0.0), 0.05, 1.1), (v(1.15, 0.0, 0.0), 0.05, 1.1), (v(0.0, 0.0, 1.15), 1.1, 0.05)] {
        steel.bevel_box(Xf::pos(bc + c + v(0.0, 0.8, 0.0)), v(hx, 0.65, hz), 0.012);
        glass.bevel_box(Xf::pos(bc + c + v(0.0, 1.75, 0.0)), v(hx * 0.92, 0.45, hz * 0.4), 0.008);
    }
    cols.push((bc + v(-1.35, 0.0, -1.35), bc + v(1.35, 2.8, 1.35)));
    // boom barrier: housing + striped arm raised (colours baked via tint)
    let bb = v(half - 0.2, 0.0, 2.5);
    steel.bevel_box(Xf::pos(bb + v(0.0, 0.55, 0.0)), v(0.17, 0.55, 0.17), 0.02);
    let mut arm = Part::with(dt);
    arm.bevel_box(Xf::ID, v(2.1, 0.04, 0.03), 0.008);
    let mut am = arm.finish();
    am.color_fn(&|p, _, c| if ((p.x * 2.4).floor() as i32) & 1 == 0 { [1.0, 1.0, 1.0, c[3]] } else { [1.3, 0.15, 0.1, c[3]] });
    steel.add(&am, Xf::pos(bb + v(0.0, 1.0, 0.0)).rot_z(1.25).mv(2.0, 0.0, 0.0));
    cols.push((bb + v(-0.2, 0.0, -0.2), bb + v(0.2, 1.1, 0.2)));
    let mut sm = steel.finish();
    weather(&mut sm, 0.4, 74);
    let mut cm = conc.finish();
    weather(&mut cm, 0.5, 75);
    cm.bake_ao(4, 1.0, 0.8);
    let mut p = Piece::new("gate", SurfaceKind::Metal)
        .mesh("steel", sm, M::PaintedMetalOlive)
        .mesh("concrete", cm, M::Concrete)
        .mesh("glass", glass.finish(), M::DarkGlass)
        .glow("lamps", lamp.finish(), M::EmissivePanel, 1.5);
    for (a, b) in cols {
        p = p.col_min_max(a, b);
    }
    p
}

/// Round target on a frame: `dia` plate diameter. Frame faces +Z (shooter side). Origin ground centre.
pub fn target_frame(dia: f32, dt: Detail) -> Piece {
    let h = dia + 1.4;
    let mut steel = Part::with(dt);
    let mut plate = Part::with(dt);
    let pc = v(0.0, 0.9 + dia / 2.0, 0.0);
    let (px, pr) = (dia / 2.0 + 0.25, 0.07);
    for s in [-1.0f32, 1.0] {
        steel.add(&i_beam(h, 0.14, 0.14, 0.012, 0.01), Xf::at(s * px, h / 2.0, 0.0).rot_x(FRAC_PI_2));
        steel.bevel_box(Xf::at(s * px, 0.03, 0.0), v(0.18, 0.03, 0.25), 0.008);
    }
    steel.add(&i_beam(px * 2.0 + 0.14, 0.12, 0.12, 0.01, 0.008), Xf::at(0.0, h - 0.06, 0.0).rot_y(FRAC_PI_2));
    // hanging chains / hinge brackets and the plate
    for s in [-0.3f32, 0.3] {
        steel.rod(v(s * dia, h - 0.1, 0.02), v(s * dia * 0.8, pc.y + dia * 0.45, 0.02), 0.006, 4);
    }
    let rings: Vec<(f32, f32)> = {
        let mut r = vec![(0.0, 0.025)];
        for k in 1..=5 {
            let rr = dia / 2.0 * k as f32 / 5.0;
            r.push((rr - 0.004, 0.025));
            r.push((rr, 0.025));
        }
        r.push((dia / 2.0, 0.0));
        r.push((0.0, 0.0));
        r
    };
    let _ = rings;
    plate.add(&cylinder(dia / 2.0, 0.045, 48, 0.006), Xf::pos(pc).rot_x(FRAC_PI_2));
    let mut pm = plate.finish();
    pm.color_fn(&|p, _, c| {
        let d = (p.x * p.x + (p.y - pc.y).powi(2)).sqrt() / (dia / 2.0);
        let k = ((d * 5.0).floor() as i32) & 1;
        let ring_edge = ((d * 5.0).fract() < 0.04) as i32;
        let v = if d < 0.2 { [0.9, 0.12, 0.08] } else if k == 0 { [0.95, 0.95, 0.9] } else { [0.2, 0.2, 0.22] };
        let e = if ring_edge == 1 { 0.5 } else { 1.0 };
        [v[0] * e, v[1] * e, v[2] * e, c[3]]
    });
    let mut sm = steel.finish();
    weather(&mut sm, 0.3, 76);
    let _ = pr;
    Piece::new(&format!("target_frame_{}", (dia * 100.0) as i32), SurfaceKind::Metal)
        .mesh("frame", sm, M::PaintedMetalOlive)
        .mesh("plate", pm, M::TargetPaint)
        .col(v(-px, h / 2.0, 0.0), v(0.07, h / 2.0, 0.07))
        .col(v(px, h / 2.0, 0.0), v(0.07, h / 2.0, 0.07))
        .col(pc, v(dia * 0.35, dia * 0.35, 0.025))
}

/// Terraced earth berm with concrete retaining wall: bullet trap, 36 m wide (x), slope faces +Z.
pub fn bullet_trap(dt: Detail) -> Piece {
    let (w, d, h) = (36.0f32, 12.0f32, 6.0f32);
    let (nx, nz) = if dt == Detail::High { (96usize, 36usize) } else if dt == Detail::Medium { (48, 18) } else { (24, 9) };
    // height profile: three terraces
    let prof = |z: f32| -> f32 {
        // z from +d/2 (front, low) to -d/2 (back, high)
        let t = (d / 2.0 - z) / d; // 0 front .. 1 back
        let step = |a: f32, b: f32, hh: f32| -> f32 { hh * ((t - a) / (b - a)).clamp(0.0, 1.0).powf(1.0) };
        let s = |x: f32| x * x * (3.0 - 2.0 * x);
        0.0 + s(step(0.12, 0.26, 1.0)) * 2.0 + s(step(0.42, 0.56, 1.0)) * 2.0 + s(step(0.72, 0.86, 1.0)) * (h - 4.0) + t * 0.1
    };
    let mut mb = Mb::new();
    let mut ids = vec![];
    for j in 0..=nz {
        for i in 0..=nx {
            let x = -w / 2.0 + w * i as f32 / nx as f32;
            let z = -d / 2.0 + d * j as f32 / nz as f32;
            let edge = ((w / 2.0 - x.abs()) / 4.0).clamp(0.0, 1.0);
            let e2 = edge * edge * (3.0 - 2.0 * edge);
            let nse = (vnoise(v(x * 0.35, 0.0, z * 0.35), 5) - 0.5) * 0.5 + (vnoise(v(x * 1.7, 0.0, z * 1.7), 6) - 0.5) * 0.14;
            let y = (prof(z) + nse) * (0.25 + 0.75 * e2) - 0.0;
            let y = y.max(-0.2);
            ids.push(mb.v(v(x, y, z), Vec3::Y, Vec2::new(x, z)));
        }
    }
    for j in 0..nz {
        for i in 0..nx {
            let (a, b, c, dd) = (ids[j * (nx + 1) + i], ids[(j + 1) * (nx + 1) + i], ids[(j + 1) * (nx + 1) + i + 1], ids[j * (nx + 1) + i + 1]);
            mb.quad(a, b, c, dd);
        }
    }
    let mut earth = mb.0;
    earth.shade_smooth();
    earth.color_fn(&|p, n, c| {
        let k = 0.8 + 0.4 * vnoise(p * 0.8, 9);
        let steep = (1.0 - n.y).clamp(0.0, 1.0);
        [c[0] * k * (1.0 - steep * 0.3), c[1] * k * (1.0 - steep * 0.35), c[2] * k * (1.0 - steep * 0.5), c[3]]
    });
    let mut wall = Part::with(dt);
    wall.bevel_box(Xf::at(0.0, 3.5, -d / 2.0 - 0.4), v(w / 2.0, 3.5, 0.4), 0.05);
    wall.bevel_box(Xf::at(0.0, 7.15, -d / 2.0 - 0.4), v(w / 2.0 + 0.1, 0.15, 0.5), 0.04);
    for k in 0..12 {
        wall.bevel_box(Xf::at(-w / 2.0 + 1.5 + k as f32 * 3.0, 3.5, -d / 2.0 - 0.0), v(0.18, 3.5, 0.06), 0.015);
    }
    let mut wm = wall.finish();
    weather(&mut wm, 0.5, 77);
    // collider tiers sit just below the visual terraces (inside the mesh)
    let tiers = [(0.00f32, 0.24f32, 1.7f32), (0.26, 0.55, 3.6), (0.58, 0.86, h - 0.5)];
    let mut p = Piece::new("bullet_trap", SurfaceKind::Sand).mesh("earth", earth, M::Sand).mesh("wall", wm, M::Concrete);
    for (a, b, hh) in tiers {
        let z0 = d / 2.0 - b * d;
        let z1 = d / 2.0 - a * d;
        let _ = z1;
        p = p.col_min_max(v(-w / 2.0 + 4.0, -0.2, -d / 2.0), v(w / 2.0 - 4.0, hh, z0));
    }
    p.col(v(0.0, 3.5, -d / 2.0 - 0.4), v(w / 2.0, 3.5, 0.4))
}
