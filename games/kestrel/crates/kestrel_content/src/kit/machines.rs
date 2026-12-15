//! kit::machines: the three enemy assemblies. Axes everywhere: +Y up, -Z forward (the way the machine faces).
//! Every part's mesh is authored around the part's own pivot (its local origin), so animating a part means
//! rotating about its origin. Part local transforms are in the assembly root frame.
//!
//! DRONE "Wasp" (root = centre of the pod, ~1.16 m across)
//!   pod            static white ceramic armour (shell, plates, struts, ducts, fins)         origin (0,0,0)
//!   frame          static dark mechanics (chassis ribs, actuators, motors, cables)           origin (0,0,0)
//!   rotor0..3      spinning blade discs, spin about local Y; hubs at (+-0.38, 0.065, +-0.30)
//!                  rotor0 = (-x,-z) front-left, rotor1 = (+x,-z) front-right, rotor2 = (-x,+z), rotor3 = (+x,+z)
//!   eye_gimbal     dark sensor housing, pivot at the ball centre (0,-0.085,-0.27); yaw/pitch it to track
//!   eye            emissive lens, same pivot as eye_gimbal, looks along local -Z
//!   gun            under-slung cannon, pivot at its mount (0,-0.155,0.02) (pitch about X), barrel along -Z
//!   sockets        muzzle (0,-0.155,-0.42) facing -Z, eye (0,-0.085,-0.30), rotor0..3
//!   scalars        drone.rotor_radius=0.19  drone.span=1.16  drone.hover_height=1.4
//! WALKER "Tick" (root = body centre at hip height; ground is y = -walker.body_height at rest)
//!   body, frame, head (yaw pivot at (0,0.02,-0.42)), eye (emissive, same pivot as head), abdomen, core (emissive),
//!   mandible_l/mandible_r (pivots at the jaw hinge, close by rotating about local Y),
//!   leg_upper / leg_lower / foot: ONE mesh each, modelled along local -Y from the joint at the origin
//!   sockets        hip0..hip5: position of the hip joint in root space; rotation yaw so local +X points radially
//!                  outward from the body (hip0 front-left, then around: fl, ml, bl, br, mr, fr -> see code), muzzle
//!   scalars        walker.leg_count=6 walker.leg_upper_len=0.55 walker.leg_lower_len=0.78 walker.foot_len=0.1
//!                  walker.rest_stance_radius=0.98 walker.body_height=0.86 walker.body_length=1.2
//! TURRET "Sentry" (root = ground centre under the tripod)
//!   base (static tripod + pedestal), yaw (pivot (0,0.95,0); rotates about Y), pitch (pivot (0,1.30,0); rotates
//!   about X; a child of yaw), sensor (emissive; same pivot as pitch)
//!   sockets        yaw_pivot (0,0.95,0), pitch_pivot (0,1.30,0), muzzle (0,1.30,-1.05) (rest pose, twin barrel midpoint)
//!   scalars        turret.pitch_min=-0.5 turret.pitch_max=1.1 (radians, +pitch looks up)

use super::arch::v;
use super::greeble;
use crate::kit::Assembly;
use crate::materials::MaterialKind as M;
use nocturne_procgen::meshkit::*;
use glam::{Vec2, Vec3};
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

/// Panel-line grooves baked as darker vertex colour near the given axial positions (lathe about Y).
fn seam_paint(m: &mut Mesh, ys: &[f32], width: f32, dark: f32) {
    m.color_fn(&|p, _, c| {
        let near = ys.iter().any(|&y| (p.y - y).abs() < width);
        if near {
            [c[0] * dark, c[1] * dark, c[2] * dark, c[3]]
        } else {
            c
        }
    });
}

/// Lathe profile with narrow groove notches at given axial positions (radius scaled by `depth`).
fn grooved(base: &[(f32, f32)], grooves: &[f32], w: f32, depth: f32) -> Vec<(f32, f32)> {
    let interp = |y: f32| -> f32 {
        for k in 0..base.len() - 1 {
            let (a, b) = (base[k], base[k + 1]);
            if (a.1 <= y && y <= b.1) || (b.1 <= y && y <= a.1) {
                let t = if (b.1 - a.1).abs() < 1e-6 { 0.0 } else { (y - a.1) / (b.1 - a.1) };
                return a.0 + (b.0 - a.0) * t;
            }
        }
        0.0
    };
    let mut pts: Vec<(f32, f32)> = vec![];
    let mut all: Vec<f32> = base.iter().map(|p| p.1).collect();
    for &g in grooves {
        all.extend([g - w, g - w * 0.4, g, g + w * 0.4, g + w]);
    }
    all.sort_by(|a, b| a.partial_cmp(b).unwrap());
    all.dedup_by(|a, b| (*a - *b).abs() < 1e-5);
    for y in all {
        let mut r = interp(y);
        for &g in grooves {
            let d = (y - g).abs();
            if d < w {
                r -= depth * (1.0 - d / w).powf(0.5) * if r > depth { 1.0 } else { 0.0 };
            }
        }
        pts.push((r, y));
    }
    // keep profile orientation (bottom-to-top = increasing y); remove duplicates of the axis
    pts
}

pub fn drone(dt: Detail) -> Assembly {
    let mut a = Assembly::new("drone");
    let mut pod = Part::with(dt);
    let mut frame = Part::with(dt);
    // --- pod shell: segmented egg, nose toward -Z, flattened 0.82 vertically
    let base = [(0.0f32, -0.31f32), (0.045, -0.31), (0.09, -0.285), (0.135, -0.2), (0.152, -0.08), (0.155, 0.05), (0.145, 0.18), (0.115, 0.28), (0.06, 0.33), (0.0, 0.345)];
    let prof = grooved(&base, &[-0.14, 0.1, 0.22], 0.008, 0.007);
    let mut shell = lathe(&prof, dt.seg(40), false, 40.0);
    seam_paint(&mut shell, &[-0.14, 0.1, 0.22], 0.006, 0.28);
    pod.add(&shell, Xf::ID.scale(v(1.0, 0.82, 1.0)).rot_x(-FRAC_PI_2));
    // armour plates floating 6 mm above the shell: dorsal, flank pair, chin
    pod.bevel_box(Xf::at(0.0, 0.118, -0.02).rot_x(0.04), v(0.085, 0.012, 0.19), 0.01);
    pod.bevel_box(Xf::at(0.0, 0.108, 0.2).rot_x(0.22), v(0.07, 0.01, 0.08), 0.008);
    pod.bevel_box(Xf::at(0.0, 0.104, -0.27).rot_x(-0.34), v(0.06, 0.01, 0.075), 0.008);
    for s in [-1.0f32, 1.0] {
        pod.bevel_box(Xf::at(s * 0.128, 0.03, -0.02).rot_z(-s * 0.95), v(0.012, 0.065, 0.2), 0.008);
        pod.bevel_box(Xf::at(s * 0.098, 0.1, -0.07).rot_z(-s * 0.55), v(0.01, 0.05, 0.13), 0.007);
        pod.bevel_box(Xf::at(s * 0.12, -0.045, 0.1).rot_z(-s * 1.2), v(0.01, 0.045, 0.1), 0.007);
    }
    pod.bevel_box(Xf::at(0.0, -0.098, 0.05), v(0.09, 0.01, 0.17), 0.008);
    // intake slits + sensor mast + antenna
    for s in [-1.0f32, 1.0] {
        for k in 0..4 {
            frame.bevel_box(Xf::at(s * 0.153, 0.03, 0.04 + k as f32 * 0.036), v(0.006, 0.03, 0.007), 0.002);
        }
    }
    pod.rod(v(0.05, 0.11, 0.26), v(0.07, 0.36, 0.3), 0.004, 5);
    pod.add(&uv_sphere(0.008, 8, 4), Xf::at(0.07, 0.36, 0.3));
    for s in [-1.0f32, 1.0] {
        // tail fins (canted)
        pod.bevel_box(Xf::at(s * 0.1, 0.12, 0.31).rot_z(-s * 0.45).rot_x(0.35), v(0.005, 0.07, 0.065), 0.003);
        frame.rod(v(s * 0.06, 0.02, 0.3), v(s * 0.1, 0.09, 0.32), 0.006, 5);
    }
    // --- frame: spine + collars where struts leave the pod
    frame.add(&lathe(&[(0.0, -0.2), (0.12, -0.2), (0.125, 0.15), (0.0, 0.15)], dt.seg(24), false, 40.0), Xf::ID.scale(v(1.0, 0.8, 1.0)).rot_x(-FRAC_PI_2));
    // widen the whole hull so the pod dominates the silhouette (ducts are slim rings)
    {
        let hp = std::mem::take(&mut pod.mesh);
        let hf = std::mem::take(&mut frame.mesh);
        pod.add(&hp, Xf::ID.scale(v(1.3, 1.25, 1.05)));
        frame.add(&hf, Xf::ID.scale(v(1.3, 1.25, 1.05)));
    }
    // --- ducts, rotors, struts
    let hubs = [v(-0.38, 0.065, -0.30), v(0.38, 0.065, -0.30), v(-0.38, 0.065, 0.30), v(0.38, 0.065, 0.30)];
    let duct_prof: Vec<(f32, f32)> = vec![(0.203, -0.04), (0.208, -0.03), (0.208, 0.025), (0.196, 0.05), (0.186, 0.052), (0.185, 0.03), (0.186, -0.02), (0.19, -0.045), (0.197, -0.046)];
    for (i, h) in hubs.iter().enumerate() {
        let sx = if h.x < 0.0 { -1.0f32 } else { 1.0 };
        let sz = if h.z < 0.0 { -1.0f32 } else { 1.0 };
        pod.add(&lathe(&duct_prof, dt.seg(48), true, 28.0), Xf::pos(*h));
        // intake bell lip + grille ring
        pod.add(&torus(0.2, 0.008, dt.seg(40), 6), Xf::pos(*h + v(0.0, 0.05, 0.0)));
        if pod.mid() {
            let mut rings = Part::with(dt);
            for k in 0..3 {
                let a = TAU * k as f32 / 3.0 + 0.5 * i as f32;
                rings.bevel_box(Xf::ID.rot_y(a).mv(0.1, -0.02, 0.0), v(0.085, 0.005, 0.01), 0.002);
            }
            rings.cyl(Xf::at(0.0, -0.02, 0.0), 0.045, 0.045, 14, 0.006);
            frame.add_part(&rings, Xf::pos(*h));
        }
        // strut: armoured sleeve from pod side to duct, dark piston + cable alongside
        let root = v(sx * 0.17, 0.0, sz * 0.14);
        let tip = *h + v(-sx * 0.19, -0.01, -sz * 0.04);
        pod.add(&strut_box(root + v(0.0, 0.03, 0.0), tip + v(0.0, 0.03, 0.0), 0.062), Xf::ID);
        let dir = (tip - root).normalize();
        let side = dir.cross(Vec3::Y).normalize();
        frame.rod(root + side * 0.03 + v(0.0, -0.005, 0.0), tip + side * 0.03 + v(0.0, -0.005, 0.0), 0.011, 8);
        frame.rod(root - side * 0.03 + v(0.0, -0.005, 0.0), tip - side * 0.03 + v(0.0, -0.005, 0.0), 0.007, 6);
        frame.cyl(Xf::between(root, root + dir * 0.09).mv(0.0, 0.045, 0.0), 0.022, 0.09, 12, 0.003);
        // joint knuckle at the duct and the pod
        frame.add(&uv_sphere(0.026, 12, 6), Xf::pos(root + v(0.0, 0.01, 0.0)));
        frame.add(&uv_sphere(0.024, 12, 6), Xf::pos(tip + v(0.0, 0.02, 0.0)));
        greeble::bolt(&mut pod, root + dir * 0.12 + v(0.0, 0.052, 0.0), Vec3::Y, 0.005);
        greeble::bolt(&mut pod, root + dir * 0.2 + v(0.0, 0.052, 0.0), Vec3::Y, 0.005);
        // rotor
        let mut r = Part::with(dt);
        let nb = if dt == Detail::Low { 3 } else { 5 };
        for k in 0..nb {
            let a = TAU * k as f32 / nb as f32;
            let blade = {
                let poly = [Vec2::new(0.025, -0.012), Vec2::new(0.185, -0.006), Vec2::new(0.19, 0.012), Vec2::new(0.025, 0.018)];
                extrude_axes(&poly, Vec3::X, Vec3::Z, 0.0035)
            };
            r.add(&blade, Xf::ID.rot_y(a).rot_x(0.28));
        }
        r.cyl(Xf::at(0.0, 0.0, 0.0), 0.034, 0.03, 14, 0.006);
        r.cyl(Xf::at(0.0, 0.02, 0.0), 0.014, 0.012, 10, 0.003);
        a.part(&format!("rotor{i}"), r.finish(), M::WeaponPolymer, Xf::pos(*h), 0.0);
        a.socket(&format!("rotor{i}"), Xf::pos(*h));
    }
    // --- eye gimbal (front belly)
    let gpos = v(0.0, -0.085, -0.27);
    let mut gim = Part::with(dt);
    gim.add(&uv_sphere(0.068, dt.seg(24), dt.seg(24) / 2), Xf::ID);
    gim.torus(Xf::ID.rot_x(FRAC_PI_2), 0.074, 0.008, dt.seg(28), 6);
    gim.cyl(Xf::at(0.0, 0.0, -0.06).rot_x(FRAC_PI_2), 0.045, 0.045, 20, 0.006);
    gim.cyl(Xf::at(0.0, 0.0, -0.075).rot_x(FRAC_PI_2), 0.052, 0.012, 20, 0.003);
    for k in 0..6 {
        let ang = TAU * k as f32 / 6.0;
        greeble::bolt(&mut gim, v(0.05 * ang.cos(), 0.05 * ang.sin(), -0.082), Vec3::NEG_Z, 0.004);
    }
    let mut lens = Part::with(dt);
    lens.add(&uv_sphere(0.032, 16, 8), Xf::at(0.0, 0.0, -0.075).scale(v(1.0, 1.0, 0.5)));
    // gimbal yoke in the frame
    frame.bevel_box(Xf::pos(gpos + v(0.0, 0.07, 0.0)), v(0.04, 0.02, 0.05), 0.006);
    frame.torus(Xf::pos(gpos).rot_y(FRAC_PI_2), 0.088, 0.007, dt.seg(28), 6);
    // --- gun: pivot at mount
    let mpos = v(0.0, -0.155, 0.02);
    frame.bevel_box(Xf::pos(mpos + v(0.0, 0.03, 0.0)), v(0.055, 0.02, 0.07), 0.008);
    frame.cyl(Xf::pos(mpos + v(0.0, 0.0, 0.0)).rot_z(FRAC_PI_2), 0.016, 0.14, 12, 0.003);
    let mut gun = Part::with(dt);
    gun.bevel_box(Xf::at(0.0, -0.025, 0.0), v(0.03, 0.03, 0.1), 0.007);
    gun.bevel_box(Xf::at(0.0, -0.03, -0.09), v(0.022, 0.025, 0.07), 0.005);
    gun.cyl(Xf::at(0.0, -0.025, -0.25).rot_x(FRAC_PI_2), 0.012, 0.33, 12, 0.002);
    gun.cyl(Xf::at(0.0, -0.025, -0.2).rot_x(FRAC_PI_2), 0.02, 0.17, 14, 0.004); // shroud
    for k in 0..4 {
        gun.bevel_box(Xf::at(0.0, -0.025 + 0.021, -0.16 - k as f32 * 0.03), v(0.011, 0.003, 0.009), 0.001);
    }
    gun.cyl(Xf::at(0.0, -0.025, -0.405).rot_x(FRAC_PI_2), 0.019, 0.045, 12, 0.003); // muzzle brake
    for k in 0..3 {
        gun.bevel_box(Xf::at(0.0, -0.025, -0.395 - k as f32 * 0.012), v(0.021, 0.004, 0.003), 0.001);
    }
    gun.bevel_box(Xf::at(0.045, -0.04, 0.02), v(0.025, 0.035, 0.05), 0.006); // ammo box
    gun.rod(v(0.03, -0.035, -0.02), v(0.035, -0.02, -0.03), 0.006, 5);
    gun.bevel_box(Xf::at(0.0, 0.0, 0.07), v(0.025, 0.012, 0.03), 0.004);
    a.part("pod", { let mut m = pod.finish(); m.bake_ao(4, 0.15, 0.6); m }, M::DroneShell, Xf::ID, 0.0);
    a.part("frame", frame.finish(), M::WeaponMetal, Xf::ID, 0.0);
    a.part("eye_gimbal", gim.finish(), M::WeaponPolymer, Xf::pos(gpos), 0.0);
    a.part("eye", lens.finish(), M::Plasma, Xf::pos(gpos), 3.0);
    a.part("gun", gun.finish(), M::WeaponMetal, Xf::pos(mpos), 0.0);
    a.socket("muzzle", Xf::pos(mpos + v(0.0, -0.025, -0.43)));
    a.socket("eye", Xf::pos(gpos + v(0.0, 0.0, -0.08)));
    a.scalar("drone.rotor_radius", 0.19).scalar("drone.span", 1.16).scalar("drone.hover_height", 1.4);
    a
}

fn tapered_leg(len: f32, r0: f32, r1: f32, dt: Detail) -> Mesh {
    // armoured tapered sleeve: octagonal frustum + flats, along -Y from 0 to -len
    let mut p = Part::with(dt);
    p.add(&frustum(r1, r0, len, dt.seg(10), 0.0), Xf::at(0.0, -len / 2.0, 0.0));
    p.finish()
}

pub fn walker(dt: Detail) -> Assembly {
    let mut a = Assembly::new("walker");
    let upper = 0.55f32;
    let lower = 0.78f32;
    let (bh, rest_r) = (0.86f32, 0.98f32);
    // ---------------- legs (shared meshes)
    let mut lu = Part::with(dt);
    // hip knuckle (axis Z), armoured upper sleeve (front plate), dark piston alongside, cable
    lu.cyl(Xf::at(0.0, 0.0, 0.0).rot_x(FRAC_PI_2), 0.062, 0.14, dt.seg(20), 0.008);
    lu.add(&tapered_leg(upper, 0.05, 0.036, dt), Xf::ID);
    lu.bevel_box(Xf::at(0.0, -0.27, -0.045), v(0.05, 0.2, 0.012), 0.006);
    lu.bevel_box(Xf::at(0.0, -0.27, 0.045), v(0.05, 0.2, 0.012), 0.006);
    lu.cyl(Xf::at(0.0, -upper, 0.0).rot_x(FRAC_PI_2), 0.052, 0.12, dt.seg(20), 0.006);
    lu.bevel_box(Xf::at(0.07, -0.18, 0.0), v(0.012, 0.15, 0.03), 0.004); // actuator bracket
    if lu.mid() {
        lu.rod(v(0.08, -0.05, 0.0), v(0.08, -upper + 0.08, 0.0), 0.013, 8); // piston rod
        lu.cyl(Xf::at(0.08, -0.14, 0.0), 0.022, 0.2, 12, 0.003); // cylinder
        lu.pipe(&[v(-0.06, -0.04, 0.0), v(-0.07, -0.25, 0.0), v(-0.045, -upper + 0.05, 0.0)], 0.01, 6, 0.05);
    }
    greeble::bolt_line(&mut lu, v(-0.03, -0.1, -0.058), v(-0.03, -0.45, -0.058), Vec3::NEG_Z, 0.1, 0.007);
    let mut ll = Part::with(dt);
    ll.cyl(Xf::at(0.0, 0.0, 0.0).rot_x(FRAC_PI_2), 0.048, 0.1, dt.seg(18), 0.006);
    ll.add(&tapered_leg(lower, 0.04, 0.018, dt), Xf::ID);
    ll.bevel_box(Xf::at(0.0, -0.22, -0.03), v(0.034, 0.17, 0.008), 0.004);
    ll.bevel_box(Xf::at(0.0, -0.22, 0.03), v(0.034, 0.17, 0.008), 0.004);
    ll.cyl(Xf::at(0.0, -lower, 0.0).rot_x(FRAC_PI_2), 0.032, 0.08, dt.seg(16), 0.004);
    if ll.mid() {
        ll.rod(v(0.045, -0.05, 0.0), v(0.045, -0.45, 0.0), 0.009, 6);
        ll.pipe(&[v(-0.04, -0.03, 0.0), v(-0.045, -0.4, 0.0), v(-0.02, -lower + 0.1, 0.0)], 0.007, 6, 0.04);
    }
    let mut ft = Part::with(dt);
    ft.add(&uv_sphere(0.04, dt.seg(14), 7), Xf::ID);
    ft.add(&cone(0.03, 0.09, dt.seg(12)), Xf::at(0.0, -0.045, 0.0).rot_x(PI));
    ft.add(&cone(0.03, 0.09, dt.seg(12)), Xf::at(0.0, -0.045, 0.0));
    ft.cyl(Xf::at(0.0, -0.085, 0.0), 0.016, 0.03, 8, 0.003);
    let mut foot = ft.finish();
    // rubber toe-tip: darker vertex colour
    foot.color_fn(&|p, _, c| if p.y < -0.06 { [0.2, 0.2, 0.2, c[3]] } else { c });
    // body: glacis plate, deck plates, skirts, 6 hip pods
    let mut body = Part::with(dt);
    let mut frame = Part::with(dt);
    body.bevel_box(Xf::at(0.0, 0.03, 0.02), v(0.3, 0.085, 0.48), 0.03);
    body.bevel_box(Xf::at(0.0, 0.135, 0.06), v(0.22, 0.03, 0.34), 0.02);
    body.bevel_box(Xf::at(0.0, 0.1, -0.5).rot_x(0.55), v(0.27, 0.025, 0.12), 0.015);
    body.bevel_box(Xf::at(0.0, 0.14, 0.4).rot_x(-0.25), v(0.18, 0.025, 0.12), 0.015);
    for s in [-1.0f32, 1.0] {
        body.bevel_box(Xf::at(s * 0.33, 0.0, 0.0).rot_z(s * 0.15), v(0.025, 0.075, 0.4), 0.012);
        body.bevel_box(Xf::at(s * 0.26, 0.15, -0.1).rot_z(-s * 0.25), v(0.04, 0.012, 0.2), 0.006);
        for k in 0..5 {
            frame.bevel_box(Xf::at(s * 0.31, 0.0, -0.3 + k as f32 * 0.14), v(0.006, 0.03, 0.012), 0.002);
        }
    }
    frame.bevel_box(Xf::at(0.0, -0.06, 0.0), v(0.27, 0.06, 0.44), 0.02);
    frame.bevel_box(Xf::at(0.0, 0.0, 0.0), v(0.21, 0.07, 0.5), 0.02);
    // hip pods + sockets: 3 per side
    let zs = [-0.32f32, 0.0, 0.34];
    let mut hips: Vec<(Vec3, f32)> = vec![];
    for (i, &(sx, z)) in [(-1.0f32, zs[0]), (-1.0, zs[1]), (-1.0, zs[2]), (1.0, zs[2]), (1.0, zs[1]), (1.0, zs[0])].iter().enumerate() {
        let hp = v(sx * 0.4, -0.02, z);
        // local +X outward: yaw so +X maps to (sx, 0, ~z*0.8)
        let out = Vec3::new(sx, 0.0, z * 1.1).normalize();
        let yaw = (-out.z).atan2(out.x);
        hips.push((hp, yaw));
        body.cyl(Xf::pos(hp + v(sx * -0.04, 0.0, 0.0)).rot_x(FRAC_PI_2).rot_z(0.0), 0.09, 0.18, dt.seg(20), 0.012);
        body.cyl(Xf::pos(hp).rot_y(yaw).rot_x(FRAC_PI_2), 0.075, 0.2, dt.seg(20), 0.01);
        frame.add(&uv_sphere(0.07, 12, 6), Xf::pos(hp));
        a.socket(&format!("hip{i}"), Xf::pos(hp).rot_y(yaw));
        greeble::bolt(&mut body, hp + v(0.0, 0.1, 0.0), Vec3::Y, 0.008);
    }
    // vents + sensor bar + belly cannons
    greeble::louvre(&mut body, v(0.0, 0.16, 0.2), Vec3::Y, Vec3::NEG_Z, 0.3, 0.18, 6);
    frame.bevel_box(Xf::at(0.0, -0.13, -0.3), v(0.1, 0.03, 0.12), 0.01);
    // abdomen: segmented bulb at the rear with glowing core inside
    let abd_prof = grooved(&[(0.0, -0.3), (0.12, -0.28), (0.21, -0.15), (0.24, 0.0), (0.2, 0.15), (0.12, 0.25), (0.0, 0.3)], &[-0.08, 0.08], 0.012, 0.012);
    let mut abd = lathe(&abd_prof, dt.seg(32), false, 40.0);
    seam_paint(&mut abd, &[-0.08, 0.08], 0.01, 0.3);
    let mut abdp = Part::with(dt);
    abdp.add(&abd, Xf::at(0.0, 0.1, 0.62).scale(v(1.0, 0.75, 1.0)).rot_x(-FRAC_PI_2 + 0.15));
    for s in [-1.0f32, 1.0] {
        abdp.bevel_box(Xf::at(s * 0.14, 0.15, 0.62).rot_z(-s * 0.9).rot_x(0.15), v(0.012, 0.09, 0.2), 0.008);
    }
    let mut core = Part::with(dt);
    core.add(&uv_sphere(0.075, 18, 9), Xf::at(0.0, 0.1, 0.68));
    for k in 0..4 {
        let ang = TAU * k as f32 / 4.0 + FRAC_PI_4;
        core.bevel_box(Xf::at(0.12 * ang.cos(), 0.1 + 0.12 * ang.sin(), 0.64), v(0.012, 0.012, 0.06), 0.003);
    }
    // head turret: wedge with eye, sensor spikes, mandibles
    let hp = v(0.0, 0.02, -0.46);
    let mut head = Part::with(dt);
    head.bevel_box(Xf::at(0.0, 0.0, -0.08), v(0.16, 0.08, 0.16), 0.025);
    head.bevel_box(Xf::at(0.0, 0.07, -0.05), v(0.12, 0.025, 0.1), 0.012);
    head.bevel_box(Xf::at(0.0, -0.01, -0.22).rot_x(-0.25), v(0.1, 0.05, 0.05), 0.012);
    for s in [-1.0f32, 1.0] {
        head.bevel_box(Xf::at(s * 0.14, 0.02, -0.1).rot_y(s * 0.3), v(0.012, 0.06, 0.12), 0.006);
        head.rod(v(s * 0.1, 0.09, -0.08), v(s * 0.18, 0.2, -0.2), 0.006, 5);
    }
    head.cyl(Xf::at(0.0, 0.0, -0.245).rot_x(FRAC_PI_2), 0.055, 0.03, 18, 0.006);
    let mut eye = Part::with(dt);
    eye.add(&uv_sphere(0.042, 16, 8), Xf::at(0.0, 0.0, -0.255).scale(v(1.0, 1.0, 0.55)));
    let mut mandible = Part::with(dt);
    mandible.add(&extrude(&[Vec2::new(0.0, 0.02), Vec2::new(0.02, 0.0), Vec2::new(0.025, -0.14), Vec2::new(-0.03, -0.22), Vec2::new(-0.015, -0.12)], 0.018), Xf::ID.rot_x(FRAC_PI_2));
    mandible.cyl(Xf::at(0.0, 0.0, 0.0), 0.022, 0.04, 12, 0.004);
    let mand = mandible.finish();
    a.part("body", { let mut m = body.finish(); m.bake_ao(3, 0.25, 0.6); m }, M::WalkerShell, Xf::ID, 0.0);
    a.part("frame", frame.finish(), M::WeaponMetal, Xf::ID, 0.0);
    a.part("abdomen", abdp.finish(), M::WalkerShell, Xf::ID, 0.0);
    a.part("core", core.finish(), M::Plasma, Xf::ID, 2.5);
    a.part("head", head.finish(), M::WalkerShell, Xf::pos(hp), 0.0);
    a.part("eye", eye.finish(), M::Plasma, Xf::pos(hp), 3.0);
    a.part("mandible_l", mand.clone(), M::WeaponMetal, Xf::pos(hp + v(-0.07, -0.05, -0.27)), 0.0);
    a.part("mandible_r", mand.mirrored(0), M::WeaponMetal, Xf::pos(hp + v(0.07, -0.05, -0.27)), 0.0);
    a.part("leg_upper", lu.finish(), M::WalkerShell, Xf::ID, 0.0);
    a.part("leg_lower", ll.finish(), M::WalkerShell, Xf::ID, 0.0);
    a.part("foot", foot, M::WeaponPolymer, Xf::ID, 0.0);
    a.socket("muzzle", Xf::pos(hp + v(0.0, 0.0, -0.3)));
    a.scalar("walker.leg_count", 6.0)
        .scalar("walker.leg_upper_len", upper)
        .scalar("walker.leg_lower_len", lower)
        .scalar("walker.foot_len", 0.1)
        .scalar("walker.rest_stance_radius", rest_r)
        .scalar("walker.body_height", bh)
        .scalar("walker.body_length", 1.2);
    a
}

pub fn turret(dt: Detail) -> Assembly {
    let mut a = Assembly::new("turret");
    let mut base = Part::with(dt);
    let ypiv = v(0.0, 0.95, 0.0);
    let ppiv = v(0.0, 1.30, 0.0);
    // tripod base: three legs with footpads, braces, central pedestal, slewing ring
    for k in 0..3 {
        let ang = TAU * k as f32 / 3.0 + FRAC_PI_2;
        let foot = v(0.85 * ang.cos(), 0.0, -0.85 * ang.sin());
        let knee = v(0.5 * ang.cos(), 0.42, -0.5 * ang.sin());
        let top = v(0.14 * ang.cos(), 0.8, -0.14 * ang.sin());
        base.strut(foot + v(0.0, 0.05, 0.0), knee, 0.075);
        base.strut(knee, top, 0.065);
        base.bevel_box(Xf::pos(foot + v(0.0, 0.025, 0.0)).rot_y(ang), v(0.13, 0.025, 0.1), 0.01);
        base.cyl(Xf::pos(foot + v(0.0, 0.07, 0.0)), 0.035, 0.05, 10, 0.005);
        base.add(&uv_sphere(0.05, 12, 6), Xf::pos(knee));
        // spike + sandbag weight tray
        base.cone(Xf::pos(foot + v(0.0, -0.03, 0.0)).rot_x(PI), 0.025, 0.08, 8);
        greeble::bolt_line(&mut base, foot + v(-0.08, 0.052, 0.0), foot + v(0.08, 0.052, 0.0), Vec3::Y, 0.08, 0.008);
        base.rod(knee, v(0.0, 0.3, 0.0), 0.02, 6);
    }
    base.cyl(Xf::at(0.0, 0.55, 0.0), 0.16, 0.5, dt.seg(24), 0.02);
    base.cyl(Xf::at(0.0, 0.82, 0.0), 0.22, 0.1, dt.seg(28), 0.015);
    base.tube(Xf::at(0.0, 0.9, 0.0), 0.255, 0.2, 0.06, dt.seg(32), 0.008);
    for k in 0..12 {
        let ang = TAU * k as f32 / 12.0;
        greeble::bolt(&mut base, v(0.235 * ang.cos(), 0.935, -0.235 * ang.sin()), Vec3::Y, 0.009);
    }
    greeble::conduit(&mut base, &[v(0.17, 0.4, 0.0), v(0.17, 0.85, 0.0)], 0.014, Vec3::X);
    greeble::access_panel(&mut base, v(0.0, 0.55, 0.166), Vec3::Z, Vec3::Y, 0.14, 0.22);
    // yaw: drum, armoured skirt, shoulders (fork) holding the pitch trunnions
    let mut yaw = Part::with(dt);
    yaw.cyl(Xf::at(0.0, 0.06, 0.0), 0.28, 0.12, dt.seg(36), 0.02);
    yaw.cyl(Xf::at(0.0, 0.15, 0.0), 0.22, 0.14, dt.seg(32), 0.02);
    for s in [-1.0f32, 1.0] {
        yaw.bevel_box(Xf::at(s * 0.24, 0.32, 0.02), v(0.05, 0.2, 0.2), 0.02);
        yaw.bevel_box(Xf::at(s * 0.28, 0.33, 0.02), v(0.012, 0.17, 0.17), 0.008);
        yaw.cyl(Xf::at(s * 0.3, 0.35, 0.02).rot_z(FRAC_PI_2), 0.075, 0.04, dt.seg(20), 0.006);
        yaw.cyl(Xf::at(s * 0.215, 0.35, 0.02).rot_z(FRAC_PI_2), 0.05, 0.04, dt.seg(20), 0.006);
        for k in 0..5 {
            greeble::bolt(&mut yaw, v(s * 0.312 + s * 0.0, 0.35 + 0.05 * (k as f32 * TAU / 5.0).cos(), 0.02 + 0.05 * (k as f32 * TAU / 5.0).sin()), Vec3::X * s, 0.007);
        }
    }
    yaw.bevel_box(Xf::at(0.0, 0.2, 0.2), v(0.25, 0.09, 0.05), 0.015);
    yaw.bevel_box(Xf::at(0.0, 0.2, -0.22), v(0.2, 0.1, 0.04), 0.015);
    for k in 0..6 {
        yaw.bevel_box(Xf::at(-0.17 + k as f32 * 0.068, 0.2, 0.25), v(0.012, 0.055, 0.004), 0.002);
    }
    // pitch: gun cradle (box housing), twin barrels with shrouds and brakes, ammo boxes + feed belts, laser rail
    let mut pitch = Part::with(dt);
    pitch.bevel_box(Xf::at(0.0, 0.0, 0.0), v(0.17, 0.14, 0.3), 0.03);
    pitch.bevel_box(Xf::at(0.0, 0.1, -0.04), v(0.14, 0.03, 0.22), 0.015);
    pitch.bevel_box(Xf::at(0.0, 0.0, -0.33).rot_x(0.0), v(0.14, 0.11, 0.05), 0.02);
    pitch.cyl(Xf::at(-0.215, 0.0, 0.0).rot_z(FRAC_PI_2), 0.05, 0.06, 16, 0.006);
    pitch.cyl(Xf::at(0.215, 0.0, 0.0).rot_z(FRAC_PI_2), 0.05, 0.06, 16, 0.006);
    for s in [-1.0f32, 1.0] {
        let x = s * 0.075;
        pitch.cyl(Xf::at(x, -0.01, -0.62).rot_x(FRAC_PI_2), 0.017, 0.58, 14, 0.002);
        pitch.cyl(Xf::at(x, -0.01, -0.5).rot_x(FRAC_PI_2), 0.036, 0.34, dt.seg(18), 0.008);
        for k in 0..5 {
            pitch.bevel_box(Xf::at(x, -0.01 + 0.04, -0.4 - k as f32 * 0.055), v(0.014, 0.003, 0.012), 0.001);
        }
        pitch.cyl(Xf::at(x, -0.01, -0.9).rot_x(FRAC_PI_2), 0.03, 0.11, 16, 0.005);
        for k in 0..3 {
            pitch.bevel_box(Xf::at(x, -0.01, -0.87 - k as f32 * 0.025), v(0.032, 0.006, 0.004), 0.001);
            pitch.bevel_box(Xf::at(x, -0.01, -0.87 - k as f32 * 0.025), v(0.006, 0.032, 0.004), 0.001);
        }
        // ammo box and belt
        pitch.bevel_box(Xf::at(s * 0.27, -0.04, 0.12), v(0.07, 0.1, 0.14), 0.015);
        pitch.pipe(&[v(s * 0.2, 0.02, 0.12), v(s * 0.14, 0.04, 0.05), v(s * 0.1, 0.0, -0.1)], 0.018, 8, 0.05);
    }
    pitch.bevel_box(Xf::at(0.0, 0.17, -0.1), v(0.03, 0.025, 0.12), 0.008); // laser/sensor rail
    greeble::bolt_line(&mut pitch, v(-0.12, 0.118, -0.2), v(0.12, 0.118, -0.2), Vec3::Y, 0.06, 0.008);
    let mut sensor = Part::with(dt);
    sensor.bevel_box(Xf::at(0.0, 0.215, -0.12), v(0.065, 0.045, 0.07), 0.012);
    let mut sens_lens = Part::with(dt);
    sens_lens.cyl(Xf::at(0.0, 0.215, -0.195).rot_x(FRAC_PI_2), 0.034, 0.016, 18, 0.003);
    sens_lens.add(&uv_sphere(0.02, 12, 6), Xf::at(-0.045, 0.2, -0.19).scale(v(1.0, 1.0, 0.6)));
    let mut basem = base.finish();
    basem.bake_ao(3, 0.3, 0.6);
    a.part("base", basem, M::TurretShell, Xf::ID, 0.0);
    a.part("yaw", yaw.finish(), M::TurretShell, Xf::pos(ypiv), 0.0);
    let mut pm = pitch.finish();
    pm.bake_ao(3, 0.2, 0.55);
    a.part("pitch", pm, M::TurretShell, Xf::pos(ppiv), 0.0);
    a.part("sensor_body", sensor.finish(), M::WeaponMetal, Xf::pos(ppiv), 0.0);
    a.part("sensor", sens_lens.finish(), M::Plasma, Xf::pos(ppiv), 3.0);
    a.socket("yaw_pivot", Xf::pos(ypiv));
    a.socket("pitch_pivot", Xf::pos(ppiv));
    a.socket("muzzle", Xf::pos(ppiv + v(0.0, -0.01, -0.96)));
    a.socket("muzzle_l", Xf::pos(ppiv + v(-0.075, -0.01, -0.96)));
    a.socket("muzzle_r", Xf::pos(ppiv + v(0.075, -0.01, -0.96)));
    a.scalar("turret.pitch_min", -0.5).scalar("turret.pitch_max", 1.1).scalar("turret.height", 1.6);
    a
}
