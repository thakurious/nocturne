//! kit::equip: lighting, radar, antenna, tanks, generator, pipework, reels, trailer.

use super::arch::v;
use super::{greeble, weather};
use crate::kit::Piece;
use crate::materials::MaterialKind as M;
use nocturne_procgen::meshkit::*;
use glam::Vec3;
use nocturne_core::SurfaceKind;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, TAU};

/// Light pylon 9 m: tapered pole, base plate, arm with cobra-head luminaire (emissive lens facing down).
/// The arm points toward +X; lamp lens centre is at (1.55, 8.55, 0) (see `LAMP_OFFSET`).
pub const LAMP_OFFSET: Vec3 = Vec3::new(1.55, 8.5, 0.0);
pub fn light_pylon(dt: Detail) -> Piece {
    let mut steel = Part::with(dt);
    let mut lens = Part::with(dt);
    let mut conc = Part::with(dt);
    conc.bevel_box(Xf::at(0.0, 0.2, 0.0), v(0.45, 0.4, 0.45), 0.04);
    // tapered 12-sided pole
    let prof = [(0.0f32, 0.4f32), (0.2, 0.4), (0.19, 0.46), (0.155, 0.5), (0.14, 0.5), (0.135, 4.5), (0.095, 8.8), (0.0, 8.8)];
    steel.add(&lathe(&prof.iter().map(|&(r, y)| (r, y)).collect::<Vec<_>>(), 12, false, 25.0), Xf::ID);
    for k in 0..4 {
        let a = FRAC_PI_2 * k as f32 + FRAC_PI_4;
        let (c, s) = (a.cos(), a.sin());
        steel.cyl(Xf::at(0.3 * c, 0.52, -0.3 * s), 0.025, 0.12, 8, 0.004);
        steel.cyl(Xf::at(0.3 * c, 0.46, -0.3 * s), 0.04, 0.02, 8, 0.0);
    }
    steel.bevel_box(Xf::at(0.0, 0.46, 0.0), v(0.26, 0.025, 0.26), 0.008);
    // hand-hole door + cable gland
    steel.bevel_box(Xf::at(0.0, 1.0, -0.15), v(0.09, 0.2, 0.01), 0.004);
    greeble::bolt_line(&mut steel, v(-0.07, 0.83, -0.162), v(0.07, 0.83, -0.162), Vec3::NEG_Z, 0.07, 0.007);
    // arm: curved tube
    let path = [v(0.0, 8.0, 0.0), v(0.0, 8.7, 0.0), v(0.6, 8.8, 0.0), v(1.5, 8.62, 0.0)];
    steel.pipe(&path, 0.05, 10, 0.5);
    steel.bevel_box(Xf::at(0.0, 8.15, 0.0), v(0.11, 0.1, 0.11), 0.015);
    // luminaire housing: elongated cobra head with cooling fins and a lens frame
    steel.bevel_box(Xf::at(1.62, 8.57, 0.0), v(0.5, 0.075, 0.22), 0.04);
    steel.add(&uv_sphere(0.22, dt.seg(16), 8), Xf::at(1.12, 8.57, 0.0).scale(v(0.3, 0.32, 1.0)));
    if steel.mid() {
        for k in 0..9 {
            steel.bevel_box(Xf::at(1.4 + k as f32 * 0.05, 8.66, 0.0), v(0.006, 0.02, 0.18), 0.002);
        }
    }
    steel.bevel_box(Xf::at(1.62, 8.50, 0.0), v(0.47, 0.012, 0.2), 0.005);
    lens.bevel_box(Xf::at(1.62, 8.485, 0.0), v(0.42, 0.012, 0.16), 0.004);
    greeble::bolt_line(&mut steel, v(1.2, 8.498, 0.19), v(2.0, 8.498, 0.19), Vec3::NEG_Y, 0.2, 0.009);
    let mut m = steel.finish();
    weather(&mut m, 0.4, 81);
    let mut cm = conc.finish();
    weather(&mut cm, 0.6, 82);
    Piece::new("light_pylon", SurfaceKind::Metal)
        .mesh("pole", m, M::GalvanizedSteel)
        .mesh("base", cm, M::Concrete)
        .glow("lens", lens.finish(), M::EmissivePanel, 2.0)
        .col(v(0.0, 0.4, 0.0), v(0.45, 0.4, 0.45))
        .col(v(0.0, 4.4, 0.0), v(0.15, 4.0, 0.15))
}

/// Tripod floodlight: 3 telescoping legs, yoke, lamp head with emissive lens facing +Z. Height ~2.3 m.
pub fn floodlight(dt: Detail) -> Piece {
    let mut p = Part::with(dt);
    let mut lens = Part::with(dt);
    let top = v(0.0, 1.55, 0.0);
    for k in 0..3 {
        let a = TAU * k as f32 / 3.0 + 0.4;
        let foot = v(0.7 * a.cos(), 0.0, -0.7 * a.sin());
        p.rod(top, foot + v(0.0, 0.55, 0.0), 0.022, 8);
        p.rod(foot + v(0.0, 0.55, 0.0), foot, 0.015, 8);
        p.bevel_box(Xf::pos(foot + v(0.0, 0.015, 0.0)), v(0.04, 0.015, 0.05), 0.006);
        p.cyl(Xf::pos(foot + v(0.0, 0.55, 0.0)), 0.03, 0.05, 8, 0.005);
    }
    p.cyl(Xf::pos(top), 0.06, 0.12, 10, 0.01);
    p.cyl(Xf::pos(top + v(0.0, 0.3, 0.0)), 0.03, 0.5, 8, 0.004);
    let head = top + v(0.0, 0.7, 0.0);
    p.bevel_box(Xf::pos(head).rot_x(-0.3), v(0.3, 0.2, 0.09), 0.03);
    p.torus(Xf::pos(head + v(0.0, 0.0, 0.0)).rot_y(FRAC_PI_2), 0.24, 0.012, 20, 6);
    lens.bevel_box(Xf::pos(head).rot_x(-0.3).mv(0.0, 0.0, 0.09), v(0.26, 0.16, 0.008), 0.004);
    p.bevel_box(Xf::pos(head).rot_x(-0.3).mv(0.0, 0.0, -0.17), v(0.2, 0.15, 0.08), 0.02);
    for k in 0..7 {
        p.bevel_box(Xf::pos(head).rot_x(-0.3).mv(-0.18 + k as f32 * 0.06, 0.0, -0.26), v(0.008, 0.12, 0.012), 0.002);
    }
    let mut m = p.finish();
    weather(&mut m, 0.2, 83);
    Piece::new("floodlight", SurfaceKind::Metal)
        .mesh("tripod", m, M::PaintedMetalOrange)
        .glow("lens", lens.finish(), M::EmissivePanel, 2.5)
        .col(v(0.0, 0.9, 0.0), v(0.35, 0.9, 0.35))
}

/// Red obstruction beacon: base can + dome lens (colour baked red). Height 0.5 m.
pub fn beacon(dt: Detail) -> Piece {
    let mut p = Part::with(dt);
    p.cyl(Xf::at(0.0, 0.03, 0.0), 0.16, 0.06, 20, 0.008);
    p.cyl(Xf::at(0.0, 0.12, 0.0), 0.11, 0.12, 20, 0.01);
    for k in 0..4 {
        let a = FRAC_PI_2 * k as f32;
        p.bevel_box(Xf::at(0.14 * a.cos(), 0.08, -0.14 * a.sin()).rot_y(a), v(0.02, 0.07, 0.01), 0.003);
    }
    p.torus(Xf::at(0.0, 0.19, 0.0), 0.105, 0.012, 20, 6);
    let mut dome = Part::with(dt);
    dome.add(&uv_sphere(0.1, dt.seg(20), dt.seg(20) / 2), Xf::at(0.0, 0.19, 0.0).scale(v(1.0, 1.3, 1.0)));
    let mut dm = dome.finish();
    dm.tint([1.0, 0.08, 0.05]);
    Piece::new("beacon", SurfaceKind::Metal)
        .mesh("base", p.finish(), M::PaintedMetalOlive)
        .glow("dome", dm, M::EmissivePanel, 3.0)
        .col(v(0.0, 0.2, 0.0), v(0.16, 0.2, 0.16))
}

/// Radar: concrete pedestal, 5 m mast, yoke, 3.2 m parabolic dish + feed horn on struts. Dish centre ~ (0, 7.6, 0),
/// dish faces +Z, elevated 25 degrees.
pub fn radar(dt: Detail) -> Piece {
    let mut st = Part::with(dt);
    let mut dish = Part::with(dt);
    let mut conc = Part::with(dt);
    conc.bevel_box(Xf::at(0.0, 0.4, 0.0), v(1.6, 0.4, 1.6), 0.05);
    conc.bevel_box(Xf::at(0.0, 1.1, 0.0), v(1.0, 0.3, 1.0), 0.04);
    for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        greeble::bolt(&mut st, v(sx * 0.82, 1.41, sz * 0.82), Vec3::Y, 0.03);
    }
    st.add(&lathe(&[(0.0, 1.4), (0.7, 1.4), (0.66, 1.5), (0.45, 1.7), (0.4, 5.6), (0.0, 5.6)], 20, false, 40.0), Xf::ID);
    for k in 0..4 {
        let a = FRAC_PI_2 * k as f32;
        st.bevel_box(Xf::at(0.55 * a.cos(), 1.75, -0.55 * a.sin()).rot_y(a), v(0.05, 0.25, 0.18), 0.01);
    }
    greeble::access_panel(&mut st, v(0.0, 2.6, 0.405), Vec3::Z, Vec3::Y, 0.5, 0.8);
    // turntable + yoke
    st.add(&cylinder(0.6, 0.3, 24, 0.03), Xf::at(0.0, 5.75, 0.0));
    st.bevel_box(Xf::at(-1.2, 6.85, 0.0), v(0.14, 1.0, 0.25), 0.03);
    st.bevel_box(Xf::at(1.2, 6.85, 0.0), v(0.14, 1.0, 0.25), 0.03);
    st.bevel_box(Xf::at(0.0, 6.0, 0.0), v(1.35, 0.12, 0.3), 0.03);
    st.cyl(Xf::at(-1.32, 7.55, 0.0).rot_z(FRAC_PI_2), 0.2, 0.2, 14, 0.02);
    st.cyl(Xf::at(1.32, 7.55, 0.0).rot_z(FRAC_PI_2), 0.2, 0.2, 14, 0.02);
    // dish: paraboloid shell lathe, rim ring, ribs behind
    let (rd, depth) = (1.6f32, 0.55f32);
    let n = 14;
    let mut prof: Vec<(f32, f32)> = vec![];
    for i in 0..=n {
        let r = rd * i as f32 / n as f32;
        prof.push((r, depth * (r / rd).powi(2)));
    }
    let back: Vec<(f32, f32)> = prof.iter().rev().map(|&(r, y)| (r, y - 0.03)).collect();
    // outer surface goes outward-first: front surface should face +Y (up the axis) => traverse from rim to centre
    let mut full: Vec<(f32, f32)> = prof.iter().rev().cloned().collect();
    full.extend(back.iter().rev().cloned().collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().into_iter().rev());
    let _ = full;
    let mut shell: Vec<(f32, f32)> = vec![(0.0, -0.03)];
    for &(r, y) in prof.iter().skip(1) {
        shell.push((r, y - 0.03));
    }
    shell.push((rd + 0.03, depth - 0.03));
    shell.push((rd + 0.03, depth + 0.01));
    for &(r, y) in prof.iter().rev() {
        shell.push((r, y));
    }
    dish.add(&lathe(&shell, dt.seg(48), false, 60.0), Xf::ID);
    let dish_x = Xf::at(0.0, 7.55, 0.0).rot_x(FRAC_PI_2 - 0.45);
    // rim ring + ribs + feed struts + horn (in dish space, +Y = dish axis)
    dish.torus(Xf::at(0.0, depth, 0.0), rd + 0.03, 0.03, dt.seg(48), 8);
    for k in 0..8 {
        let a = TAU * k as f32 / 8.0;
        dish.add(&bevel_box(v(0.025, 0.04, rd * 0.48), 0.008, 1), Xf::ID.rot_y(a).mv(rd * 0.5, -0.07 + depth * 0.25, 0.0).rot_y(FRAC_PI_2));
    }
    for k in 0..3 {
        let a = TAU * k as f32 / 3.0 + 0.5;
        dish.rod(v((rd * 0.97) * a.cos(), depth, -(rd * 0.97) * a.sin()), v(0.0, 0.95, 0.0) + v(0.1 * a.cos(), 0.0, -0.1 * a.sin()), 0.022, 8);
    }
    dish.cyl(Xf::at(0.0, 0.95, 0.0), 0.11, 0.35, 16, 0.02);
    dish.cyl(Xf::at(0.0, 1.17, 0.0), 0.2, 0.1, 16, 0.02);
    dish.cyl(Xf::at(0.0, -0.1, 0.0), 0.3, 0.2, 16, 0.02);
    let mut dm = dish.finish();
    weather(&mut dm, 0.1, 84);
    let mut sm = st.finish();
    weather(&mut sm, 0.3, 85);
    let dm = dm.transformed(&dish_x.0);
    let mut cm = conc.finish();
    weather(&mut cm, 0.5, 86);
    Piece::new("radar", SurfaceKind::Metal)
        .mesh("mast", sm, M::PaintedMetalWhite)
        .mesh("dish", dm, M::PaintedMetalWhite)
        .mesh("pedestal", cm, M::Concrete)
        .col(v(0.0, 0.4, 0.0), v(1.6, 0.4, 1.6))
        .col(v(0.0, 1.1, 0.0), v(1.0, 0.3, 1.0))
        .col(v(0.0, 3.5, 0.0), v(0.42, 2.1, 0.42))
}

/// Lattice antenna tower, 36 m, 4 tapered legs, ladder, platforms, dishes, beacon at the top (0, 36.6, 0).
pub fn antenna_tower(dt: Detail) -> Piece {
    let mut p = Part::with(dt);
    let mut conc = Part::with(dt);
    let (b, tp, h) = (2.6f32, 0.55f32, 36.0f32);
    let corners = [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
    let at = |sx: f32, sz: f32, y: f32| -> Vec3 {
        let k = y / h;
        let r = b + (tp - b) * k.powf(0.9);
        v(sx * r, y, sz * r)
    };
    let levels = 9usize;
    let ys: Vec<f32> = (0..=levels).map(|i| 0.4 + (h - 0.4) * (i as f32 / levels as f32)).collect();
    for (sx, sz) in corners {
        conc.bevel_box(Xf::at(sx * b, 0.2, sz * b), v(0.55, 0.45, 0.55), 0.04);
        for w in ys.windows(2) {
            p.strut(at(sx, sz, w[0]), at(sx, sz, w[1]), 0.16);
        }
    }
    for w in ys.windows(2) {
        for i in 0..4 {
            let (c0, c1) = (corners[i], corners[(i + 1) % 4]);
            p.rod(at(c0.0, c0.1, w[0]), at(c1.0, c1.1, w[1]), 0.03, 6);
            p.rod(at(c1.0, c1.1, w[0]), at(c0.0, c0.1, w[1]), 0.03, 6);
            p.rod(at(c0.0, c0.1, w[1]), at(c1.0, c1.1, w[1]), 0.045, 6);
        }
    }
    // joints
    if p.mid() {
        for y in ys.iter() {
            for (sx, sz) in corners {
                p.bevel_box(Xf::pos(at(sx, sz, *y)), v(0.14, 0.05, 0.14), 0.01);
            }
        }
    }
    // ladder on -Z face with cage hoops, platforms at 12/24/36 m
    let ladder_x = 0.0;
    for k in [-1.0f32, 1.0] {
        p.rod(v(ladder_x + k * 0.2, 0.5, -b + 0.08), v(ladder_x + k * 0.2, h - 1.0, -tp + 0.0), 0.02, 6);
    }
    for i in 0..((h - 1.5) / 0.3) as usize {
        let y = 0.7 + i as f32 * 0.3;
        let z = -(b + (tp - b) * (y / h).powf(0.9)) + 0.06;
        p.rod(v(ladder_x - 0.2, y, z), v(ladder_x + 0.2, y, z), 0.012, 4);
    }
    for y in [12.0f32, 24.0, 35.0] {
        let r = b + (tp - b) * (y / h).powf(0.9);
        p.bevel_box(Xf::at(0.0, y, 0.0), v(r + 0.6, 0.04, r + 0.6), 0.01);
        for k in 0..8 {
            let a = TAU * k as f32 / 8.0;
            let rr = (r + 0.6) * 1.0;
            p.rod(v(rr * a.cos().clamp(-1.0, 1.0), y, rr * a.sin()), v(rr * a.cos().clamp(-1.0, 1.0), y + 1.0, rr * a.sin()), 0.015, 4);
        }
    }
    // dishes and panel antennas up the tower
    for (y, a, d) in [(30.0f32, 0.6f32, 1.2f32), (26.0, 2.4, 0.9), (20.0, 4.2, 1.5)] {
        let r = b + (tp - b) * (y / h).powf(0.9);
        let pos = v((r + 0.5) * a.cos(), y, -(r + 0.5) * a.sin());
        let x = Xf::pos(pos).rot_y(a + FRAC_PI_2);
        p.add(&lathe(&[(0.0, -0.02), (d / 2.0, 0.12 * d), (d / 2.0 + 0.02, 0.12 * d), (d / 2.0 - 0.02, 0.1 * d), (0.0, 0.0)].iter().cloned().collect::<Vec<_>>(), 24, false, 60.0), x.rot_x(FRAC_PI_2).mv(0.0, 0.1, 0.0));
        p.rod(pos, v(pos.x - 0.5 * a.cos(), y - 0.5, pos.z + 0.5 * a.sin()), 0.03, 6);
    }
    p.rod(at(0.0, 0.0, h) + v(0.0, 0.0, 0.0), v(0.0, h + 4.0, 0.0), 0.04, 8);
    p.cyl(Xf::at(0.0, h + 0.3, 0.0), 0.12, 0.25, 12, 0.02);
    let mut m = p.finish();
    weather(&mut m, 0.15, 87);
    let mut cm = conc.finish();
    weather(&mut cm, 0.6, 88);
    let mut pc = Piece::new("antenna_tower", SurfaceKind::Metal).mesh("lattice", m, M::PaintedMetalWhite).mesh("footings", cm, M::Concrete);
    for (sx, sz) in corners {
        let (a, bq) = (at(sx, sz, 0.4), at(sx, sz, 12.0));
        let d = bq - a;
        pc = pc.col_obb(a + d * 0.5, v(0.1, d.length() / 2.0, 0.1), glam::Quat::from_rotation_arc(Vec3::Y, d.normalize()));
        pc = pc.col(v(sx * b, 0.35, sz * b), v(0.55, 0.45, 0.55));
    }
    pc
}

/// Horizontal fuel tank on two cradles, 9.0 m x 2.8 m dia, with manway, ladder, catwalk and valve manifold at +X end.
/// Axis along X. Tank axis at y = 1.95.
pub fn fuel_tank(dt: Detail) -> Piece {
    let (l, r) = (9.0f32, 1.4f32);
    let cy = 1.95f32;
    let mut tank = Part::with(dt);
    let mut steel = Part::with(dt);
    let mut conc = Part::with(dt);
    // shell with dished ends: lathe about X: profile in (radius, axial)
    let mut prof: Vec<(f32, f32)> = vec![(0.0, -l / 2.0 - 0.45)];
    for i in 1..=8 {
        let a = FRAC_PI_2 * i as f32 / 8.0;
        prof.push((r * a.sin(), -l / 2.0 - 0.45 + 0.45 * (1.0 - a.cos())));
    }
    for i in 0..=8 {
        // shell is straight; add girth welds as tiny ridges
        let _ = i;
    }
    prof.push((r, -l / 2.0 + 0.05));
    for k in 1..4 {
        let z = -l / 2.0 + k as f32 * l / 4.0;
        prof.push((r, z - 0.04));
        prof.push((r + 0.018, z - 0.02));
        prof.push((r + 0.018, z + 0.02));
        prof.push((r, z + 0.04));
    }
    prof.push((r, l / 2.0 - 0.05));
    for i in (1..=8).rev() {
        let a = FRAC_PI_2 * i as f32 / 8.0;
        prof.push((r * a.sin(), l / 2.0 + 0.45 - 0.45 * (1.0 - a.cos())));
    }
    prof.push((0.0, l / 2.0 + 0.45));
    let sh = lathe(&prof.iter().map(|&(rad, ax)| (rad, ax)).collect::<Vec<_>>(), dt.seg(40), false, 50.0);
    // lathe axis is Y; rotate so axis = X, bottom (-axial) at -X
    tank.add(&sh, Xf::at(0.0, cy, 0.0).rot_z(-FRAC_PI_2));
    // cradles (concrete saddles) + straps
    for s in [-1.0f32, 1.0] {
        let x = s * 2.8;
        conc.bevel_box(Xf::at(x, 0.35, 0.0), v(0.45, 0.35, 1.7), 0.04);
        conc.bevel_box(Xf::at(x, 0.85, 0.0), v(0.35, 0.15, 1.15), 0.04);
        tank.add(&tube(r + 0.05, r + 0.0, 0.2, dt.seg(40), 0.004), Xf::at(x, cy, 0.0).rot_z(FRAC_PI_2));
        for t in [-1.0f32, 1.0] {
            steel.bevel_box(Xf::at(x, 0.8, t * 1.5), v(0.12, 0.15, 0.03), 0.008);
        }
    }
    // manway + hatch, vent stack, gauge, ladder to the top, catwalk
    steel.cyl(Xf::at(-1.0, cy + r + 0.1, 0.0), 0.35, 0.2, 20, 0.02);
    steel.cyl(Xf::at(-1.0, cy + r + 0.22, 0.0), 0.4, 0.04, 20, 0.01);
    for k in 0..12 {
        let a = TAU * k as f32 / 12.0;
        greeble::bolt(&mut steel, v(-1.0 + 0.36 * a.cos(), cy + r + 0.245, -0.36 * a.sin()), Vec3::Y, 0.018);
    }
    steel.cyl(Xf::at(1.8, cy + r + 0.35, 0.0), 0.06, 0.7, 10, 0.01);
    steel.add(&uv_sphere(0.1, 12, 6), Xf::at(1.8, cy + r + 0.75, 0.0).scale(v(1.0, 0.5, 1.0)));
    for z in [-0.35f32, 0.35] {
        steel.rod(v(-2.8, cy + r + 0.42, z), v(2.8, cy + r + 0.42, z), 0.018, 6);
    }
    for k in 0..8 {
        let x = -2.8 + k as f32 * 0.8;
        steel.rod(v(x, cy + r + 0.04, -0.35), v(x, cy + r + 0.42, -0.35), 0.015, 5);
        steel.rod(v(x, cy + r + 0.04, 0.35), v(x, cy + r + 0.42, 0.35), 0.015, 5);
    }
    for k in 0..12 {
        steel.box_(Xf::at(-2.8 + k as f32 * 0.5, cy + r + 0.08, 0.0), v(0.2, 0.008, 0.35));
    }
    let lx = -4.0;
    for z in [-0.2f32, 0.2] {
        steel.rod(v(lx, 0.0, z + 0.0), v(lx, cy + r + 0.2, z * 0.0 + z * 0.9 + 1.1 * 0.0), 0.02, 6);
    }
    for k in 0..9 {
        steel.rod(v(lx, 0.3 + k as f32 * 0.4, -0.2), v(lx, 0.3 + k as f32 * 0.4, 0.2), 0.012, 4);
    }
    // valve manifold at the +X end: header pipe, gate valves with handwheels, flanges
    let hx = l / 2.0 + 0.9;
    steel.pipe(&[v(hx, 0.5, -1.4), v(hx, 0.5, 1.4)], 0.11, 12, 0.3);
    steel.pipe(&[v(hx, 0.5, 0.0), v(hx - 0.5, 0.5, 0.0), v(hx - 0.5, 1.2, 0.0), v(l / 2.0 + 0.3, 1.4, 0.0)], 0.09, 12, 0.25);
    for z in [-1.0f32, 0.0, 1.0] {
        steel.bevel_box(Xf::at(hx, 0.5, z), v(0.19, 0.19, 0.04), 0.01);
        steel.bevel_box(Xf::at(hx, 0.74, z), v(0.1, 0.13, 0.1), 0.015);
        steel.cyl(Xf::at(hx, 1.0, z), 0.02, 0.24, 8, 0.0);
        steel.torus(Xf::at(hx, 1.14, z), 0.13, 0.012, 20, 6);
    }
    steel.bevel_box(Xf::at(hx, 0.15, 0.0), v(0.5, 0.15, 1.6), 0.04);
    let mut tm = tank.finish();
    weather(&mut tm, 0.5, 91);
    tm.bake_ao(3, 1.0, 0.6);
    let mut sm = steel.finish();
    weather(&mut sm, 0.3, 92);
    let mut cm = conc.finish();
    weather(&mut cm, 0.6, 93);
    Piece::new("fuel_tank", SurfaceKind::Metal)
        .mesh("tank", tm, M::PaintedMetalWhite)
        .mesh("fittings", sm, M::GalvanizedSteel)
        .mesh("cradles", cm, M::Concrete)
        .col_cylinder(v(0.0, cy, 0.0), Vec3::X, r - 0.03, l / 2.0)
        .col(v(-2.8, 0.45, 0.0), v(0.45, 0.45, 1.7))
        .col(v(2.8, 0.45, 0.0), v(0.45, 0.45, 1.7))
        .col(v(hx, 0.35, 0.0), v(0.5, 0.35, 1.6))
}

/// Diesel generator / transformer: 2.6 x 1.9 x 1.3 m, cooling fins both sides, three porcelain bushings, control cabinet with indicators.
pub fn generator(dt: Detail) -> Piece {
    let mut p = Part::with(dt);
    let mut panel = Part::with(dt);
    let (hx, hy, hz) = (1.3f32, 0.8f32, 0.6f32);
    p.bevel_box(Xf::at(0.0, 0.1, 0.0), v(hx + 0.15, 0.1, hz + 0.15), 0.02); // skid
    p.bevel_box(Xf::at(0.0, hy + 0.25, 0.0), v(hx - 0.2, hy, hz), 0.03);
    // cooling fins on +Z/-Z sides
    let nf = if dt == Detail::High { 16 } else { 8 };
    for s in [-1.0f32, 1.0] {
        for k in 0..nf {
            let x = -hx + 0.35 + k as f32 * (2.0 * hx - 0.9) / (nf - 1) as f32;
            p.bevel_box(Xf::at(x, hy + 0.25, s * (hz + 0.18)), v(0.012, hy - 0.2, 0.18), 0.004);
        }
        p.bevel_box(Xf::at(0.0, hy + 0.25 + hy - 0.18, s * (hz + 0.1)), v(hx - 0.35, 0.025, 0.12), 0.008);
        p.bevel_box(Xf::at(0.0, 0.55, s * (hz + 0.1)), v(hx - 0.35, 0.025, 0.12), 0.008);
    }
    // top: conservator tank, 3 bushings with shed insulators, lifting lugs
    p.add(&cylinder(0.22, 1.5, 18, 0.02), Xf::at(0.0, 2.1, -0.25).rot_z(FRAC_PI_2));
    for k in 0..3 {
        let x = -0.75 + k as f32 * 0.75;
        let mut prof = vec![(0.0f32, 0.0f32), (0.12, 0.0), (0.12, 0.05)];
        for i in 0..5 {
            let y = 0.1 + i as f32 * 0.09;
            prof.extend([(0.07, y), (0.115, y + 0.02), (0.115, y + 0.045), (0.07, y + 0.065)]);
        }
        prof.extend([(0.05, 0.6), (0.0, 0.6)]);
        p.add(&lathe(&prof, dt.seg(16), false, 45.0), Xf::at(x, 1.65, 0.25));
        p.cyl(Xf::at(x, 2.3, 0.25), 0.03, 0.06, 8, 0.004);
    }
    for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, 1.0)] {
        p.bevel_box(Xf::at(sx * 0.9, 1.67, sz * 0.4), v(0.07, 0.025, 0.07), 0.008);
    }
    // control cabinet on the +X end with louvres, door, handle, indicator strips
    let cx = hx - 0.1;
    p.bevel_box(Xf::at(cx + 0.3, 0.9, 0.0), v(0.28, 0.75, 0.5), 0.025);
    p.bevel_box(Xf::at(cx + 0.585, 0.95, 0.0), v(0.012, 0.62, 0.42), 0.006);
    greeble::louvre(&mut p, v(cx + 0.3, 0.35, 0.0), Vec3::X, Vec3::Y, 0.7, 0.25, 6);
    p.bevel_box(Xf::at(cx + 0.61, 0.95, 0.3), v(0.02, 0.1, 0.012), 0.004);
    for k in 0..5 {
        panel.bevel_box(Xf::at(cx + 0.6, 1.35, -0.3 + k as f32 * 0.14), v(0.008, 0.035, 0.04), 0.003);
    }
    panel.bevel_box(Xf::at(cx + 0.6, 1.1, 0.0), v(0.008, 0.06, 0.22), 0.003);
    // pipes: oil lines with flanges between tank and body
    p.pipe(&[v(-0.8, 2.1, 0.2), v(-0.8, 1.8, 0.2), v(-0.95, 1.65, 0.35)], 0.04, 10, 0.12);
    greeble::conduit(&mut p, &[v(-hx + 0.1, 0.4, hz + 0.02), v(-hx + 0.1, 1.9, hz + 0.02)], 0.03, Vec3::Z);
    greeble::bolt_line(&mut p, v(-hx + 0.3, 0.3, hz + 0.2), v(hx - 0.5, 0.3, hz + 0.2), Vec3::Z, 0.3, 0.012);
    let mut m = p.finish();
    weather(&mut m, 0.5, 95);
    m.bake_ao(5, 0.6, 0.7);
    Piece::new("generator", SurfaceKind::Metal)
        .mesh("body", m, M::PaintedMetalOlive)
        .glow("indicators", panel.finish(), M::EmissivePanel, 2.0)
        .col(v(0.0, 0.9, 0.0), v(hx + 0.2, 0.9, hz + 0.2))
        .col(v(0.0, 1.9, 0.0), v(hx - 0.3, 0.3, hz))
}

/// Pipe run 6 m long on supports, 0.45 m dia, with flanges, a gate valve and an expansion loop. Along X.
pub fn pipe_run(dt: Detail) -> Piece {
    let mut p = Part::with(dt);
    let (r, y) = (0.22f32, 0.9f32);
    p.pipe(&[v(-3.0, y, 0.0), v(-0.9, y, 0.0), v(-0.9, y, 0.9), v(0.9, y, 0.9), v(0.9, y, 0.0), v(3.0, y, 0.0)], r, 18, 0.4);
    for x in [-3.0f32, -1.6, 1.6, 3.0] {
        p.cyl(Xf::at(x, y, 0.0).rot_z(FRAC_PI_2), r + 0.07, 0.05, 20, 0.006);
        for k in 0..8 {
            let a = TAU * k as f32 / 8.0;
            greeble::bolt(&mut p, v(x + 0.03, y + (r + 0.045) * a.cos(), (r + 0.045) * a.sin()), Vec3::X, 0.012);
        }
    }
    // gate valve at x = 2.2
    p.bevel_box(Xf::at(2.2, y, 0.0), v(0.18, 0.17, 0.17), 0.03);
    p.cyl(Xf::at(2.2, y + 0.4, 0.0), 0.03, 0.5, 10, 0.004);
    p.torus(Xf::at(2.2, y + 0.68, 0.0), 0.17, 0.014, 20, 6);
    for k in 0..4 {
        let a = FRAC_PI_2 * k as f32;
        p.rod(v(2.2, y + 0.68, 0.0), v(2.2 + 0.17 * a.cos(), y + 0.68, 0.17 * a.sin()), 0.01, 5);
    }
    // supports (H frames) with saddle clamps
    for x in [-2.4f32, -0.0, 2.6] {
        for z in [0.0f32, if x.abs() < 1.0 { 0.9 } else { 0.0 }] {
            let _ = z;
        }
        p.bevel_box(Xf::at(x, 0.35, 0.0), v(0.07, 0.35, 0.07), 0.01);
        p.bevel_box(Xf::at(x, 0.06, 0.0), v(0.22, 0.03, 0.22), 0.008);
        p.bevel_box(Xf::at(x, y - r - 0.03, 0.0), v(0.1, 0.03, 0.15), 0.008);
    }
    for x in [-0.9f32, 0.9] {
        p.bevel_box(Xf::at(x, 0.35, 0.9), v(0.07, 0.35, 0.07), 0.01);
        p.bevel_box(Xf::at(x, 0.06, 0.9), v(0.22, 0.03, 0.22), 0.008);
    }
    let mut m = p.finish();
    weather(&mut m, 0.5, 96);
    Piece::new("pipe_run", SurfaceKind::Metal)
        .mesh("pipes", m, M::PaintedMetalOrange)
        .col(v(0.0, y, 0.0), v(3.0, r, r))
        .col(v(0.0, y, 0.9), v(0.95, r, r))
        .col(v(-0.9, y, 0.45), v(r, r, 0.5))
        .col(v(0.9, y, 0.45), v(r, r, 0.5))
}

/// Cable drum lying on its side (axis along Z): 1.5 m flanges, 0.9 m wide, wound cable, timber battens.
pub fn cable_reel(dt: Detail) -> Piece {
    let mut p = Part::with(dt);
    let mut cable = Part::with(dt);
    let (rf, w) = (0.75f32, 0.9f32);
    for s in [-1.0f32, 1.0] {
        p.cyl(Xf::at(0.0, 0.0 + rf, s * (w / 2.0)).rot_x(FRAC_PI_2), rf, 0.06, dt.seg(40), 0.01);
        p.tube(Xf::at(0.0, rf, s * (w / 2.0 + 0.0)).rot_x(FRAC_PI_2).mv(0.0, 0.0, 0.0), rf, rf - 0.02, 0.07, 32, 0.005);
        // spokes boards
        for k in 0..8 {
            let a = TAU * k as f32 / 8.0;
            p.bevel_box(Xf::at(0.0, rf, s * (w / 2.0 + s * 0.035)).rot_z(a).mv(0.0, rf * 0.5, 0.0), v(0.03, rf * 0.5, 0.008), 0.003);
        }
        p.cyl(Xf::at(0.0, rf, s * (w / 2.0 + s * 0.04)).rot_x(FRAC_PI_2), 0.1, 0.02, 16, 0.004);
    }
    p.cyl(Xf::at(0.0, rf, 0.0).rot_x(FRAC_PI_2), 0.28, w, 24, 0.01);
    // wound cable with visible turns
    cable.add(&cylinder(0.5, w - 0.12, dt.seg(36), 0.0), Xf::at(0.0, rf, 0.0).rot_x(FRAC_PI_2));
    let mut cm = cable.finish();
    cm.color_fn(&|pos, _, c| {
        let turn = ((pos.z * 28.0).sin() * 0.5 + 0.5) * 0.25;
        [c[0] * (0.7 + turn), c[1] * (0.7 + turn), c[2] * (0.7 + turn), c[3]]
    });
    let mut m = p.finish();
    weather(&mut m, 0.5, 97);
    Piece::new("cable_reel", SurfaceKind::Wood)
        .mesh("flanges", m, M::WoodPlank)
        .mesh("cable", cm, M::Rubber)
        .col(v(0.0, rf, 0.0), v(rf * 0.95, rf, w / 2.0 + 0.05))
}

/// Flatbed trailer parked on landing legs: 2.5 x 9.0 deck at 1.25 m, tandem axles, tyres, gooseneck, twist-lock rails. Length along X.
pub fn flatbed_trailer(dt: Detail) -> Piece {
    let mut p = Part::with(dt);
    let mut tyres = Part::with(dt);
    let mut deck = Part::with(dt);
    let (l, w) = (9.0f32, 2.5f32);
    let dy = 1.15f32;
    // main I-beam rails, cross members
    for z in [-0.55f32, 0.55] {
        p.add(&i_beam(l, 0.16, 0.45, 0.025, 0.014), Xf::at(0.0, dy - 0.2, z).rot_y(FRAC_PI_2));
    }
    for k in 0..14 {
        let x = -l / 2.0 + 0.3 + k as f32 * (l - 0.6) / 13.0;
        p.add(&i_beam(w - 0.1, 0.08, 0.12, 0.01, 0.008), Xf::at(x, dy - 0.02, 0.0));
    }
    // deck planks (timber) + steel edge rail with stake pockets
    for k in 0..30 {
        let x = -l / 2.0 + 0.15 + k as f32 * (l - 0.3) / 29.0;
        deck.bevel_box(Xf::at(x, dy + 0.055, 0.0), v(0.14, 0.04, w / 2.0 - 0.05), 0.004);
    }
    for z in [-1.0f32, 1.0] {
        p.add(&channel(l, 0.1, 0.18, 0.012), Xf::at(0.0, dy + 0.02, z * (w / 2.0 - 0.05)).rot_y(FRAC_PI_2));
        for k in 0..9 {
            p.bevel_box(Xf::at(-l / 2.0 + 0.4 + k as f32 * (l - 0.8) / 8.0, dy + 0.13, z * (w / 2.0 - 0.07)), v(0.04, 0.05, 0.04), 0.006);
        }
    }
    // gooseneck at -X end: kingpin plate, hump, landing legs
    p.bevel_box(Xf::at(-l / 2.0 + 0.8, dy + 0.12, 0.0), v(0.9, 0.12, 0.9), 0.03);
    p.bevel_box(Xf::at(-l / 2.0 + 0.8, dy - 0.05, 0.0), v(0.5, 0.05, 0.5), 0.02);
    p.cyl(Xf::at(-l / 2.0 + 0.6, dy - 0.12, 0.0), 0.03, 0.12, 10, 0.004);
    for z in [-0.9f32, 0.9] {
        p.bevel_box(Xf::at(-l / 2.0 + 1.5, 0.6, z), v(0.07, 0.55, 0.07), 0.01);
        p.bevel_box(Xf::at(-l / 2.0 + 1.5, 0.03, z), v(0.17, 0.03, 0.17), 0.01);
    }
    p.rod(v(-l / 2.0 + 1.5, 0.6, -0.9), v(-l / 2.0 + 1.5, 0.6, 0.9), 0.02, 6);
    // tandem axles at +X end with leaf springs and 8 wheels (tyre torus-lathe + hub)
    for ax in [l / 2.0 - 1.6, l / 2.0 - 3.0] {
        p.rod(v(ax, 0.5, -1.05), v(ax, 0.5, 1.05), 0.055, 12);
        for z in [-1.0f32, 1.0] {
            p.bevel_box(Xf::at(ax, 0.72, z * 0.7), v(0.62, 0.035, 0.07), 0.008);
            p.bevel_box(Xf::at(ax, 0.62, z * 0.7), v(0.5, 0.03, 0.065), 0.008);
            for side in [0.0f32, 1.0] {
                let zz = z * (0.97 + side * 0.28);
                let wheel = {
                    let mut t = Part::with(dt);
                    let prof: Vec<(f32, f32)> = vec![(0.2, -0.13), (0.32, -0.135), (0.46, -0.12), (0.5, -0.08), (0.505, 0.0), (0.5, 0.08), (0.46, 0.12), (0.32, 0.135), (0.2, 0.13), (0.19, 0.0)];
                    t.add(&lathe(&prof, 32, true, 45.0), Xf::ID);
                    t.finish()
                };
                tyres.add(&wheel, Xf::at(ax, 0.5, zz).rot_x(FRAC_PI_2));
                p.cyl(Xf::at(ax, 0.5, zz + z * 0.1).rot_x(FRAC_PI_2), 0.16, 0.06, 16, 0.008);
                for k in 0..6 {
                    let a = TAU * k as f32 / 6.0;
                    greeble::bolt(&mut p, v(ax + 0.11 * a.cos(), 0.5 + 0.11 * a.sin(), zz + z * 0.131), Vec3::Z * z, 0.016);
                }
            }
        }
    }
    // tail lights bar + mud flaps
    p.bevel_box(Xf::at(l / 2.0 + 0.02, dy - 0.05, 0.0), v(0.03, 0.06, 1.1), 0.008);
    let mut m = p.finish();
    weather(&mut m, 0.5, 98);
    let mut dm = deck.finish();
    weather(&mut dm, 0.6, 99);
    let mut tm = tyres.finish();
    tm.ao_ground(0.0, 0.4, 0.5);
    Piece::new("flatbed_trailer", SurfaceKind::Metal)
        .mesh("chassis", m, M::PaintedMetalOlive)
        .mesh("deck", dm, M::WoodPlank)
        .mesh("tyres", tm, M::Rubber)
        .col(v(0.0, dy + 0.02, 0.0), v(l / 2.0, 0.2, w / 2.0))
        .col(v(l / 2.0 - 2.3, 0.5, 1.15), v(1.0, 0.5, 0.3))
        .col(v(l / 2.0 - 2.3, 0.5, -1.15), v(1.0, 0.5, 0.3))
        .col(v(-l / 2.0 + 1.5, 0.6, 0.0), v(0.2, 0.6, 0.95))
}
