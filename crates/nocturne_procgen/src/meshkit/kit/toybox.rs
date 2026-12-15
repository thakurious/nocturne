//! kit::toybox: the dynamic props, one mesh per `PropKind`, origin at the centre of the collision shape
//! (= centre of mass for the uniform-density assumption). Sized to the `PropShape` they return.
//!
//! | kind            | collision shape (local)                  | density | health | material            |
//! |-----------------|-------------------------------------------|---------|--------|---------------------|
//! | WoodCrate       | Box half 0.5,0.5,0.5                      | 500     | 60     | WoodCrate           |
//! | MetalCrate      | Box half 0.4,0.4,0.4                      | 400     | 160    | PaintedMetalOlive   |
//! | Barrel          | Box half 0.29,0.44,0.29 (stands + stacks) | 250     | 90     | RustedMetal         |
//! | ExplosiveBarrel | Box half 0.29,0.44,0.29                   | 280     | 30     | PlasticRed          |
//! | ConcreteBlock   | Box half 0.3,0.15,0.15                    | 2300    | 500    | Concrete            |
//! | Tire            | Box half 0.31,0.11,0.31 (axis Y, stacks)  | 450     | 200    | Rubber              |
//! | Plank           | Box half 1.2,0.025,0.125 (length along X) | 500     | 40     | WoodPlank           |
//! | Sphere          | Sphere r 0.5 (panelled buoy)              | 150     | 120    | PaintedMetalWhite   |
//! | Cone            | Box half 0.18,0.35,0.18                   | 200     | 60     | PaintedMetalOrange  |
//! | Pallet          | Box half 0.6,0.072,0.4                    | 450     | 50     | WoodPlank           |
//! | GasCanister     | Capsule r 0.1, half_height 0.35 (axis Y)  | 350     | 35     | PaintedMetalOrange  |
//! | TargetDummy     | Box half 0.3,0.86,0.15                    | 300     | 140    | TargetPaint         |
//! Barrel/Tire densities are effective (hollow shell) values, not material densities.
//! Barrels use a box so toybox stacks/pyramids stay stable; a capsule would roll but never stand.

use crate::meshkit::*;
use super::greeble;
use crate::texgen::MaterialKind as M;
use crate::types::{PropKind, PropShape};
use glam::{Vec2, Vec3};
use nocturne_core::SurfaceKind;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, TAU};

#[derive(Clone)]
pub struct DynProp {
    pub kind: PropKind,
    pub mesh: Mesh,
    pub material: M,
    pub shape: PropShape,
    pub density: f32,
    pub surface: SurfaceKind,
    pub health: f32,
    pub explosive: bool,
}

fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn ao(mut m: Mesh, dt: Detail) -> Mesh {
    if dt != Detail::Low {
        m.bake_ao(if dt == Detail::High { 12 } else { 6 }, 0.35, 0.8);
    }
    m
}

pub fn wood_crate(dt: Detail) -> Mesh {
    let mut p = Part::with(dt);
    let tone = |i: usize| -> [f32; 3] {
        let k = [0.92f32, 1.05, 0.85, 1.0, 0.95, 1.08][i % 6];
        [k, k * 0.98, k * 0.96]
    };
    p.bevel_box(Xf::ID, v(0.46, 0.46, 0.46), 0.005);
    // corner posts + top/bottom frame rails (flush with the 1 m envelope)
    for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        p.box_(Xf::at(sx * 0.45, 0.0, sz * 0.45), v(0.05, 0.5, 0.05));
    }
    for y in [-0.45f32, 0.45] {
        for s in [-1.0f32, 1.0] {
            p.box_(Xf::at(0.0, y, s * 0.45), v(0.4, 0.05, 0.05));
            p.box_(Xf::at(s * 0.45, y, 0.0), v(0.05, 0.05, 0.4));
        }
    }
    // three planks per face with gaps, thicker than the core so relief reads
    let mut n = 0;
    for s in [-1.0f32, 1.0] {
        for k in 0..3 {
            let y = -0.29 + 0.29 * k as f32;
            p.box_c(Xf::at(0.0, y, s * 0.478), v(0.4, 0.135, 0.022), tone(n));
            n += 1;
            p.box_c(Xf::at(s * 0.478, y, 0.0), v(0.022, 0.135, 0.4), tone(n));
            n += 1;
            p.box_c(Xf::at(0.0, s * 0.478, -0.29 + 0.29 * k as f32), v(0.4, 0.022, 0.135), tone(n));
            n += 1;
        }
        // diagonal braces on the four sides, proud of the planks
        let ln = 0.6;
        p.box_c(Xf::at(0.0, 0.0, s * 0.508).rot_z(FRAC_PI_4 * s), v(ln, 0.045, 0.014), [1.1, 1.05, 1.0]);
        p.box_c(Xf::at(s * 0.508, 0.0, 0.0).rot_x(-FRAC_PI_4 * s), v(0.014, 0.045, ln), [1.1, 1.05, 1.0]);
    }
    let mut m = p.finish();
    m.bake_ao(10, 0.25, 0.9);
    m
}

pub fn metal_crate(dt: Detail) -> Mesh {
    let mut p = Part::with(dt);
    p.bevel_box(Xf::ID, v(0.4, 0.4, 0.4), 0.025);
    // ribs: raised horizontal bands on 4 faces + vertical stiffeners
    for s in [-1.0f32, 1.0] {
        for y in [-0.22f32, 0.0, 0.22] {
            p.box_(Xf::at(0.0, y, s * 0.403), v(0.34, 0.03, 0.012));
            p.box_(Xf::at(s * 0.403, y, 0.0), v(0.012, 0.03, 0.34));
        }
        // corner armour caps
        for t in [-1.0f32, 1.0] {
            p.box_(Xf::at(s * 0.4, 0.4 * t, 0.4 * t), v(0.045, 0.045, 0.045));
            p.box_(Xf::at(s * 0.4, 0.4 * t, -0.4 * t), v(0.045, 0.045, 0.045));
        }
        // lid lip
        p.box_(Xf::at(0.0, 0.405, 0.0), v(0.41, 0.012, 0.41));
    }
    // handles on both X sides: two posts + grip bar
    for s in [-1.0f32, 1.0] {
        let x = s * 0.4;
        p.box_(Xf::at(x + s * 0.025, 0.16, -0.11), v(0.03, 0.02, 0.018));
        p.box_(Xf::at(x + s * 0.025, 0.16, 0.11), v(0.03, 0.02, 0.018));
        p.rod(v(x + s * 0.045, 0.16, -0.11), v(x + s * 0.045, 0.16, 0.11), 0.014, 8);
    }
    p.finish()
}

fn drum_profile(r: f32, h: f32, hoops: &[f32], hoop_h: f32, lid_dish: bool) -> Vec<(f32, f32)> {
    let hh = h / 2.0;
    let mut pr = vec![(0.0, -hh), (r - 0.05, -hh), (r - 0.012, -hh + 0.012), (r, -hh + 0.045)];
    for &y in hoops {
        pr.push((r, y - hoop_h * 0.9));
        pr.push((r - 0.012, y - hoop_h * 0.55));
        pr.push((r - 0.012, y + hoop_h * 0.55));
        pr.push((r, y + hoop_h * 0.9));
    }
    pr.push((r, hh - 0.045));
    pr.push((r + 0.004, hh - 0.015));
    pr.push((r + 0.004, hh));
    pr.push((r - 0.018, hh));
    if lid_dish {
        pr.push((r - 0.025, hh - 0.025));
        pr.push((r - 0.07, hh - 0.025));
        pr.push((r - 0.075, hh - 0.015));
    } else {
        pr.push((r - 0.03, hh - 0.012));
    }
    pr.push((0.0, hh - 0.015));
    pr
}

pub fn barrel(dt: Detail) -> Mesh {
    let mut p = Part::with(dt);
    let prof = drum_profile(0.29, 0.88, &[-0.21, 0.21], 0.035, true);
    p.add(&lathe(&prof, dt.seg(36), false, 38.0), Xf::ID);
    // two bungs and a lid seam ring
    p.cyl(Xf::at(0.12, 0.4375, 0.07), 0.036, 0.022, 10, 0.006);
    p.cyl(Xf::at(-0.1, 0.4375, -0.1), 0.026, 0.02, 10, 0.005);
    p.tube(Xf::at(0.0, 0.43, 0.0), 0.2, 0.19, 0.012, 20, 0.0);
    let mut m = p.finish();
    m.gradient_y(-0.44, 0.1, [0.7, 0.62, 0.55, 1.0], [1.0, 1.0, 1.0, 1.0]);
    ao(m, dt)
}

pub fn explosive_barrel(dt: Detail) -> Mesh {
    let mut p = Part::with(dt);
    // plastic drum: more rolled ribs plus a wide hazard band in the middle
    let prof = drum_profile(0.29, 0.88, &[-0.30, -0.19, 0.19, 0.30], 0.03, true);
    p.add(&lathe(&prof, dt.seg(36), false, 38.0), Xf::ID);
    // raised hazard band
    p.lathe(Xf::ID, &[(0.285, -0.095), (0.299, -0.085), (0.299, 0.085), (0.285, 0.095)], 36, false);
    // warning diamond plate on the front (-Z) face
    p.bevel_box(Xf::at(0.0, 0.0, -0.3).rot_z(FRAC_PI_4), v(0.07, 0.07, 0.008), 0.004);
    // screw caps
    p.cyl(Xf::at(0.12, 0.4375, 0.07), 0.04, 0.026, 10, 0.008);
    p.cyl(Xf::at(-0.1, 0.4375, -0.1), 0.028, 0.022, 10, 0.006);
    let mut m = p.finish();
    // band stays bright, rims darker (vertex colour multiplies the red plastic)
    m.color_fn(&|pos, _n, c| {
        if pos.y.abs() < 0.1 {
            [1.5, 1.5, 0.9, c[3]]
        } else if pos.y.abs() > 0.4 {
            [0.8, 0.75, 0.75, c[3]]
        } else {
            c
        }
    });
    ao(m, dt)
}

pub fn concrete_block(dt: Detail) -> Mesh {
    let mut p = Part::with(dt);
    p.bevel_box(Xf::ID, v(0.3, 0.15, 0.15), 0.012);
    // shallow core recesses on top: build the top as a frame
    let mut m = Part::with(dt);
    m.bevel_box(Xf::at(0.0, -0.045, 0.0), v(0.3, 0.105, 0.15), 0.012);
    for (cx, w) in [(-0.2f32, 0.1f32), (0.0, 0.03), (0.2, 0.1)] {
        m.bevel_box(Xf::at(cx, 0.105, 0.0), v(w, 0.045, 0.15), 0.008);
    }
    m.bevel_box(Xf::at(0.0, 0.105, -0.125), v(0.3, 0.045, 0.025), 0.008);
    m.bevel_box(Xf::at(0.0, 0.105, 0.125), v(0.3, 0.045, 0.025), 0.008);
    let mut me = m.finish();
    me.gradient_y(-0.15, 0.0, [0.75, 0.72, 0.7, 1.0], [1.0, 1.0, 1.0, 1.0]);
    ao(me, dt)
}

pub fn tire(dt: Detail) -> Mesh {
    // lathe around +Y: tread radius 0.34, width 0.22, rim hole radius 0.19
    let prof: Vec<(f32, f32)> = vec![
        (0.19, -0.075), (0.21, -0.11), (0.27, -0.112), (0.315, -0.095), (0.34, -0.06), (0.343, -0.02), (0.343, 0.02), (0.34, 0.06),
        (0.315, 0.095), (0.27, 0.112), (0.21, 0.11), (0.19, 0.075), (0.18, 0.03), (0.18, -0.03),
    ];
    let mut m = lathe(&prof, dt.seg(48), true, 40.0);
    // tread blocks: displace the outer surface in a repeating pattern
    m = m.displaced(&|p, n| {
        let r = (p.x * p.x + p.z * p.z).sqrt();
        if r > 0.325 && n.y.abs() < 0.8 {
            let a = (-p.z).atan2(p.x);
            let g = ((a * 14.0).sin() * 0.5 + 0.5).powf(0.5) * 0.012;
            let side = (1.0 - (p.y.abs() / 0.1)).clamp(0.0, 1.0);
            -g * side
        } else {
            0.0
        }
    });
    m.fill_color([1.0; 4]);
    ao(m, dt)
}

pub fn plank(dt: Detail) -> Mesh {
    let mut p = Part::with(dt);
    p.bevel_box(Xf::ID, v(1.2, 0.025, 0.125), 0.008);
    for s in [-1.0f32, 1.0] {
        p.cyl(Xf::at(s * 1.12, 0.025, 0.07), 0.009, 0.006, 8, 0.0);
        p.cyl(Xf::at(s * 1.12, 0.025, -0.07), 0.009, 0.006, 8, 0.0);
    }
    let mut m = p.finish();
    m.color_fn(&|pos, _, c| {
        let w = 0.92 + 0.08 * (pos.x * 7.0).sin();
        [c[0] * w, c[1] * w, c[2] * w, c[3]]
    });
    m
}

pub fn buoy_sphere(dt: Detail) -> Mesh {
    let base = uv_sphere(0.5, dt.seg(48), dt.seg(48) / 2);
    let mut m = base.displaced(&|p, _| {
        let a = (-p.z).atan2(p.x);
        let gore = ((a * 4.0).sin().abs()).min(0.12) / 0.12; // 0 at gore seam
        let eq = (p.y.abs() / 0.03).min(1.0);
        -0.012 * (1.0 - gore.min(eq).min(1.0)) * 0.0 - 0.012 * (1.0 - gore) - 0.012 * (1.0 - eq)
    });
    m.color_fn(&|p, _, c| {
        let a = (-p.z).atan2(p.x);
        let gore = (a / (std::f32::consts::PI / 4.0)).floor() as i32;
        if (gore & 1) == 0 && p.y.abs() < 0.46 {
            [1.0, 0.45, 0.18, c[3]]
        } else {
            [1.0, 1.0, 1.0, c[3]]
        }
    });
    // top fitting
    let mut p = Part::with(dt);
    p.add(&m, Xf::ID);
    p.torus(Xf::at(0.0, 0.5, 0.0).rot_x(0.0), 0.05, 0.012, 12, 6);
    p.finish()
}

pub fn traffic_cone(dt: Detail) -> Mesh {
    let mut p = Part::with(dt);
    p.bevel_box(Xf::at(0.0, -0.335, 0.0), v(0.18, 0.015, 0.18), 0.008);
    p.add(&frustum(0.145, 0.03, 0.64, dt.seg(32), 0.0), Xf::at(0.0, -0.015, 0.0));
    p.cyl(Xf::at(0.0, 0.31, 0.0), 0.03, 0.04, 12, 0.006);
    let mut m = p.finish();
    m.color_fn(&|pos, _, c| {
        let y = pos.y;
        if (y > -0.06 && y < 0.07) || (y > 0.09 && y < 0.14) {
            [1.0, 1.7, 3.2, c[3]] // retro-reflective collars: pale
        } else if y < -0.3 {
            [0.5, 0.5, 0.5, c[3]]
        } else {
            c
        }
    });
    ao(m, dt)
}

pub fn pallet(dt: Detail) -> Mesh {
    let mut p = Part::with(dt);
    let (hl, hw) = (0.6, 0.4);
    // top deck: 5 boards (1.2 m long, along X)
    for i in 0..5 {
        let z = -hw + 0.0725 + i as f32 * (2.0 * hw - 0.145) / 4.0;
        let w = if i == 0 || i == 4 { 0.0725 } else { 0.05 };
        p.box_(Xf::at(0.0, 0.0605, z), v(hl, 0.011, w));
    }
    // 9 blocks
    for ix in 0..3 {
        for iz in 0..3 {
            let x = -hl + 0.0725 + ix as f32 * (hl - 0.0725);
            let z = -hw + 0.0725 + iz as f32 * (hw - 0.0725);
            p.box_(Xf::at(x, 0.0, z), v(0.0725, 0.038, 0.0725));
        }
    }
    // 3 bottom boards
    for iz in 0..3 {
        let z = -hw + 0.0725 + iz as f32 * (hw - 0.0725);
        p.box_(Xf::at(0.0, -0.0605, z), v(hl, 0.011, 0.0725 * if iz == 1 { 0.7 } else { 1.0 }));
    }
    let mut m = p.finish();
    m.color_fn(&|pos, _, c| {
        let w = 0.85 + 0.15 * (pos.z * 31.0 + pos.x * 3.0).sin();
        [c[0] * w, c[1] * w, c[2] * w, c[3]]
    });
    ao(m, dt)
}

pub fn gas_canister(dt: Detail) -> Mesh {
    // capsule-like gas bottle: total height 0.9, radius 0.1 -> straight section 0.7 with domed shoulders
    let r = 0.1;
    let mut pr: Vec<(f32, f32)> = vec![(0.0, -0.44), (0.07, -0.44), (0.085, -0.435), (0.09, -0.41), (0.1, -0.37)];
    pr.push((r, 0.26));
    for i in 1..=5 {
        let a = FRAC_PI_2 * i as f32 / 5.0;
        pr.push((r * a.cos().max(0.05), 0.26 + 0.14 * a.sin()));
    }
    pr.push((0.0, 0.4));
    let mut p = Part::with(dt);
    p.add(&lathe(&pr, dt.seg(32), false, 50.0), Xf::ID);
    // collar, valve, guard ring
    p.cyl(Xf::at(0.0, 0.42, 0.0), 0.028, 0.05, 10, 0.006);
    p.cyl(Xf::at(0.0, 0.465, 0.0), 0.02, 0.04, 8, 0.005);
    p.rod(v(-0.04, 0.46, 0.0), v(0.04, 0.46, 0.0), 0.01, 6);
    p.torus(Xf::at(0.0, 0.33, 0.0), 0.075, 0.008, 14, 5);
    for k in 0..3 {
        let a = TAU * k as f32 / 3.0;
        p.rod(v(0.07 * a.cos(), 0.3, -0.07 * a.sin()), v(0.075 * a.cos(), 0.335, -0.075 * a.sin()), 0.007, 5);
    }
    // foot ring
    p.tube(Xf::at(0.0, -0.4175, 0.0), 0.09, 0.075, 0.05, 14, 0.0);
    let mut m = p.finish();
    m.color_fn(&|pos, _, c| if pos.y > 0.3 { [0.6, 0.6, 0.6, c[3]] } else { c });
    // geometry spans y -0.44..0.485; capsule half-extent is 0.45: centre it
    m = m.transformed(&Xf::at(0.0, -0.02, 0.0).0);
    ao(m, dt)
}

pub fn target_dummy(dt: Detail) -> Mesh {
    let sil: Vec<Vec2> = [
        (-0.20, 0.40), (0.20, 0.40), (0.24, 0.9), (0.30, 1.25), (0.18, 1.38), (0.07, 1.42), (0.11, 1.50), (0.12, 1.62), (0.06, 1.72),
        (-0.06, 1.72), (-0.12, 1.62), (-0.11, 1.50), (-0.07, 1.42), (-0.18, 1.38), (-0.30, 1.25), (-0.24, 0.9),
    ]
    .iter()
    .map(|&(x, y)| Vec2::new(x, y))
    .collect();
    let mut p = Part::with(dt);
    p.add(&extrude(&sil, 0.035), Xf::at(0.0, 0.0, 0.0));
    // post, base foot, support braces
    p.bevel_box(Xf::at(0.0, 0.25, -0.04), v(0.03, 0.25, 0.03), 0.006);
    p.bevel_box(Xf::at(0.0, 0.03, -0.04), v(0.28, 0.03, 0.15), 0.01);
    p.box_(Xf::at(0.0, 1.0, -0.03), v(0.025, 0.55, 0.012));
    let mut m = p.finish();
    m.color_fn(&|pos, _, c| {
        if pos.y < 0.45 && pos.z < -0.02 || pos.y < 0.07 {
            [0.35, 0.33, 0.3, c[3]]
        } else {
            // scoring rings on the torso, fading to a dark edge
            let d = ((pos.x * pos.x) + (pos.y - 1.05).powi(2)).sqrt();
            let ring = if (d % 0.12) < 0.012 { 0.5 } else { 1.0 };
            [ring, ring, ring, c[3]]
        }
    });
    m = m.transformed(&Xf::at(0.0, -0.86, 0.0).0);
    ao(m, dt)
}

pub fn all(dt: Detail) -> Vec<DynProp> {
    let mk = |kind, mesh, material, shape, density, surface, health, explosive| DynProp { kind, mesh, material, shape, density, surface, health, explosive };
    vec![
        mk(PropKind::WoodCrate, wood_crate(dt), M::WoodCrate, PropShape::Box { half: v(0.5, 0.5, 0.5) }, 500.0, SurfaceKind::Wood, 60.0, false),
        mk(PropKind::MetalCrate, metal_crate(dt), M::PaintedMetalOlive, PropShape::Box { half: v(0.4, 0.4, 0.4) }, 400.0, SurfaceKind::Metal, 160.0, false),
        mk(PropKind::Barrel, barrel(dt), M::RustedMetal, PropShape::Box { half: v(0.29, 0.44, 0.29) }, 250.0, SurfaceKind::Metal, 90.0, false),
        mk(PropKind::ExplosiveBarrel, explosive_barrel(dt), M::PlasticRed, PropShape::Box { half: v(0.29, 0.44, 0.29) }, 280.0, SurfaceKind::Metal, 30.0, true),
        mk(PropKind::ConcreteBlock, concrete_block(dt), M::Concrete, PropShape::Box { half: v(0.3, 0.15, 0.15) }, 2300.0, SurfaceKind::Concrete, 500.0, false),
        mk(PropKind::Tire, tire(dt), M::Rubber, PropShape::Box { half: v(0.31, 0.11, 0.31) }, 450.0, SurfaceKind::Rubber, 200.0, false),
        mk(PropKind::Plank, plank(dt), M::WoodPlank, PropShape::Box { half: v(1.2, 0.025, 0.125) }, 500.0, SurfaceKind::Wood, 40.0, false),
        mk(PropKind::Sphere, buoy_sphere(dt), M::PaintedMetalWhite, PropShape::Sphere { radius: 0.5 }, 150.0, SurfaceKind::Rubber, 120.0, false),
        mk(PropKind::Cone, traffic_cone(dt), M::PaintedMetalOrange, PropShape::Box { half: v(0.18, 0.35, 0.18) }, 200.0, SurfaceKind::Rubber, 60.0, false),
        mk(PropKind::Pallet, pallet(dt), M::WoodPlank, PropShape::Box { half: v(0.6, 0.072, 0.4) }, 450.0, SurfaceKind::Wood, 50.0, false),
        mk(PropKind::GasCanister, gas_canister(dt), M::PaintedMetalOrange, PropShape::Capsule { radius: 0.1, half_height: 0.35 }, 350.0, SurfaceKind::Metal, 35.0, true),
        mk(PropKind::TargetDummy, target_dummy(dt), M::TargetPaint, PropShape::Box { half: v(0.3, 0.86, 0.15) }, 300.0, SurfaceKind::Wood, 140.0, false),
    ]
}
