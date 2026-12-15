//! kit::weapons: first-person viewmodels (barrel toward -Z, origin at the grip, real scale), projectiles and debris.
//!
//! VIEWMODELS (all authored with the grip at the origin; +Y up, +X right, barrel along -Z)
//!   vm_rifle      body, barrel (recoils along Z), mag, charging_handle (pulls +Z), sight, sight_lens, cell (emissive)
//!                 sockets: muzzle (0,0.05,-0.70), ejection (0.03,0.06,-0.02), grip (0,0,0)
//!   vm_scattergun body, barrels, pump (slides +Z to rack by ~0.08), stock
//!                 sockets: muzzle (0,0.052,-0.74), ejection (0.03,0.04,-0.05)
//!   vm_launcher   body, drum (rotates about local Z, pivot at drum centre (0,0.075,-0.11)), barrel, sight
//!                 sockets: muzzle (0,0.075,-0.60)
//!   vm_gauntlet   body (bracer+glove), emitter_ring, core (emissive sphere), prong0..2 (hinge pivots on the ring;
//!                 prong i outward = local +Y after the part's roll; open by rotating about local X by +open_angle),
//!                 sockets: emitter (0,0.02,-0.30), grip (0,0,0);  scalars vm_gauntlet.prong_open_max=0.55
//!   vm_fabricator body, dish, emitter (emissive); sockets: emitter (0,0.115,-0.27), grip (0,0,0)
//! PROJECTILES / PICKUPS: "grenade" (part `mesh`), "plasma_bolt" (part `mesh`, emissive, long axis -Z, 0.5 m),
//!   "casing" (brass shell, long axis along Z), debris0..7, plank_piece0..1, splinter0..1 (each: single part `mesh`).

use super::arch::v;
use super::greeble;
use crate::kit::Assembly;
use crate::materials::MaterialKind as M;
use nocturne_procgen::meshkit::*;
use glam::{Vec2, Vec3};
use std::f32::consts::{FRAC_PI_2, TAU};

/// Picatinny-style rail: base + cross slots every 14.5 mm along z in [z0,z1] at (x,y).
fn rail(p: &mut Part, x: f32, y: f32, z0: f32, z1: f32, w: f32) {
    let c = (z0 + z1) / 2.0;
    p.bevel_box(Xf::at(x, y, c), v(w / 2.0, 0.004, (z1 - z0) / 2.0), 0.002);
    if !p.mid() {
        return;
    }
    let n = ((z1 - z0) / 0.0145) as usize;
    for k in 0..n {
        let z = z0 + 0.007 + k as f32 * 0.0145;
        p.box_(Xf::at(x, y + 0.0048, z), v(w / 2.0 + 0.0015, 0.0025, 0.0045));
    }
}

/// M-LOK style slots (dark insets) in a grid on a flat face. `n` = outward normal axis (+-X or Y).
fn slots(dark: &mut Part, origin: Vec3, along: Vec3, across: Vec3, n: Vec3, rows: usize, cols: usize, sl: f32, pitch_a: f32, pitch_b: f32) {
    if !dark.fine() {
        return;
    }
    for r in 0..rows {
        for c in 0..cols {
            let p = origin + along * (c as f32 * pitch_a) + across * (r as f32 * pitch_b);
            let x = greeble::on_surface(p, n, along);
            dark.bevel_box(x.mv(0.0, 0.0008, 0.0), v(sl / 2.0, 0.0008, 0.0021), 0.0004);
        }
    }
}

/// Fine knurling: shallow ridges across a surface.
fn knurl(p: &mut Part, c: Vec3, n: Vec3, along: Vec3, len: f32, wid: f32, pitch: f32) {
    if !p.fine() {
        return;
    }
    let k = (len / pitch) as usize;
    for i in 0..k {
        let o = c - along * (len / 2.0) + along * (i as f32 + 0.5) * pitch;
        let x = greeble::on_surface(o, n, greeble::basis(o, n.any_orthonormal_vector(), n).0.x_axis.truncate().cross(n));
        let _ = x;
        let xx = greeble::on_surface(o, n, along.cross(n));
        p.bevel_box(xx.mv(0.0, 0.0007, 0.0), v(wid / 2.0, 0.0007, pitch * 0.28), 0.0003);
    }
}

pub fn rifle(dt: Detail) -> Assembly {
    let mut a = Assembly::new("vm_rifle");
    let mut body = Part::with(dt);
    let mut dark = Part::with(dt);
    // receiver: upper + lower, bevelled, with panel seam and rail
    body.bevel_box(Xf::at(0.0, 0.052, -0.05), v(0.027, 0.04, 0.155), 0.006);
    body.bevel_box(Xf::at(0.0, 0.01, -0.04), v(0.025, 0.025, 0.12), 0.005);
    body.bevel_box(Xf::at(0.0, 0.094, -0.07), v(0.021, 0.008, 0.115), 0.003);
    rail(&mut body, 0.0, 0.102, -0.22, 0.1, 0.021);
    // handguard (long free-float tube-ish), with vents + M-LOK slots + bottom rail stub
    body.bevel_box(Xf::at(0.0, 0.05, -0.325), v(0.029, 0.037, 0.12), 0.009);
    body.bevel_box(Xf::at(0.0, 0.092, -0.325), v(0.0125, 0.004, 0.115), 0.002);
    for k in 0..7 {
        body.bevel_box(Xf::at(0.0, 0.0125, -0.265 - k as f32 * 0.0145), v(0.0105, 0.002, 0.0045), 0.0008);
    }
    body.bevel_box(Xf::at(0.0, 0.05, -0.452), v(0.031, 0.039, 0.008), 0.003); // end cap
    slots(&mut dark, v(-0.0295, 0.032, -0.255), Vec3::NEG_Z, Vec3::Y, Vec3::NEG_X, 2, 8, 0.017, 0.0235, 0.026);
    slots(&mut dark, v(-0.0125, 0.0905, -0.25), Vec3::NEG_Z, Vec3::X, Vec3::Y, 1, 7, 0.01, 0.0235, 0.025);
    // heat vents on the left upper receiver
    for k in 0..6 {
        dark.bevel_box(Xf::at(-0.0283, 0.075, -0.12 + k as f32 * 0.016), v(0.0012, 0.012, 0.0042), 0.0006);
    }
    // ejection port (right) and dust cover seam on the left
    dark.bevel_box(Xf::at(0.0279, 0.06, -0.05), v(0.0012, 0.014, 0.038), 0.0008);
    greeble::seam(&mut body, v(-0.0272, 0.034, -0.2), v(-0.0272, 0.034, 0.1), Vec3::NEG_X, 0.0016, 0.0012);
    greeble::seam(&mut body, v(-0.0272, 0.07, -0.2), v(-0.0272, 0.07, 0.1), Vec3::NEG_X, 0.0016, 0.0012);
    // pistol grip, trigger guard, trigger, grip cap + finger grooves + stippling
    body.bevel_box(Xf::at(0.0, -0.055, 0.025).rot_x(0.3), v(0.0185, 0.068, 0.027), 0.009);
    for k in 0..3 {
        body.bevel_box(Xf::at(0.0, -0.035 - k as f32 * 0.032, -0.0115 - k as f32 * 0.0095).rot_x(0.3), v(0.0175, 0.006, 0.004), 0.002);
    }
    body.bevel_box(Xf::at(0.0, -0.122, 0.052).rot_x(0.3), v(0.02, 0.006, 0.029), 0.004);
    knurl(&mut body, v(-0.0187, -0.07, 0.03), Vec3::NEG_X, Vec3::Y, 0.09, 0.002, 0.0045);
    body.pipe(&[v(0.0, 0.006, -0.085), v(0.0, -0.03, -0.085), v(0.0, -0.036, -0.045), v(0.0, -0.01, -0.01)], 0.0032, 8, 0.012);
    body.bevel_box(Xf::at(0.0, -0.007, -0.052).rot_x(-0.25), v(0.0035, 0.013, 0.004), 0.002);
    // magwell + curved magazine
    body.bevel_box(Xf::at(0.0, -0.003, -0.12), v(0.0225, 0.03, 0.028), 0.005);
    // stock: buffer tube, cheek riser, butt pad, adjuster notches, sling loops
    body.bevel_box(Xf::at(0.0, 0.058, 0.2), v(0.0225, 0.03, 0.115), 0.008);
    body.bevel_box(Xf::at(0.0, 0.092, 0.205), v(0.0185, 0.014, 0.1), 0.006);
    body.bevel_box(Xf::at(0.0, 0.03, 0.31).rot_x(-0.1), v(0.0235, 0.05, 0.02), 0.007);
    body.bevel_box(Xf::at(0.0, 0.018, 0.335).rot_x(-0.14), v(0.0225, 0.062, 0.007), 0.004);
    for k in 0..5 {
        body.bevel_box(Xf::at(-0.0225, 0.05, 0.13 + k as f32 * 0.02), v(0.0008, 0.016, 0.0028), 0.0004);
    }
    body.torus(Xf::at(-0.025, 0.02, 0.28).rot_z(FRAC_PI_2), 0.011, 0.0022, 14, 6);
    body.torus(Xf::at(-0.03, 0.047, -0.43).rot_z(FRAC_PI_2), 0.009, 0.002, 14, 6);
    // selector switch, mag release, bolt catch, fore-end bolts
    body.cyl(Xf::at(-0.0295, 0.03, 0.02).rot_z(FRAC_PI_2), 0.0085, 0.006, 14, 0.001);
    body.bevel_box(Xf::at(-0.0325, 0.036, 0.02).rot_z(0.5), v(0.0015, 0.011, 0.0035), 0.0008);
    body.cyl(Xf::at(-0.0265, 0.0, -0.085).rot_z(FRAC_PI_2), 0.0055, 0.005, 10, 0.001);
    body.bevel_box(Xf::at(-0.028, 0.045, 0.0), v(0.0015, 0.005, 0.012), 0.0008);
    greeble::bolt_line(&mut body, v(-0.0285, 0.088, -0.19), v(-0.0285, 0.088, -0.02), Vec3::NEG_X, 0.04, 0.0035);
    // charging handle (left, rear): slide plate + T-bar + knob
    let mut ch = Part::with(dt);
    ch.bevel_box(Xf::at(-0.025, 0.093, 0.04), v(0.006, 0.0045, 0.02), 0.002);
    ch.bevel_box(Xf::at(-0.04, 0.093, 0.052), v(0.0085, 0.0045, 0.006), 0.002);
    ch.cyl(Xf::at(-0.0495, 0.093, 0.052).rot_z(FRAC_PI_2), 0.0085, 0.012, 14, 0.002);
    ch.bevel_box(Xf::at(-0.0545, 0.093, 0.052), v(0.003, 0.0095, 0.009), 0.0012);
    // barrel: profiled, with gas block, gas tube, flash hider with ports
    let mut barrel = Part::with(dt);
    barrel.cyl(Xf::at(0.0, 0.05, -0.53).rot_x(FRAC_PI_2), 0.0105, 0.25, 18, 0.0);
    barrel.cyl(Xf::at(0.0, 0.05, -0.455).rot_x(FRAC_PI_2), 0.0165, 0.02, 18, 0.002);
    barrel.bevel_box(Xf::at(0.0, 0.066, -0.5), v(0.0085, 0.01, 0.014), 0.002);
    barrel.cyl(Xf::at(0.0, 0.05, -0.605).rot_x(FRAC_PI_2), 0.0155, 0.065, 18, 0.0012);
    barrel.cyl(Xf::at(0.0, 0.05, -0.642).rot_x(FRAC_PI_2), 0.0175, 0.012, 18, 0.0015);
    barrel.tube(Xf::at(0.0, 0.05, -0.66).rot_x(FRAC_PI_2), 0.0172, 0.0085, 0.04, 18, 0.0012);
    for k in 0..3 {
        let ang = TAU * k as f32 / 3.0;
        dark.bevel_box(Xf::at(0.0, 0.05, -0.665).rot_z(ang).mv(0.0, 0.0165, 0.0), v(0.0032, 0.0012, 0.016), 0.0006);
    }
    // magazine: 3 stacked curved segments, ribs, floor plate
    let mut mag = Part::with(dt);
    for k in 0..4 {
        let t = k as f32;
        mag.bevel_box(Xf::at(0.0, -0.046 - t * 0.037, -0.113 - t * 0.0075 - t * t * 0.0012).rot_x(0.1 + t * 0.04), v(0.0138, 0.0215, 0.0235), 0.004);
    }
    mag.bevel_box(Xf::at(0.0, -0.2, -0.148).rot_x(0.26), v(0.0155, 0.004, 0.0255), 0.0025);
    for k in 0..8 {
        mag.bevel_box(Xf::at(-0.0138, -0.06 - k as f32 * 0.0195, -0.116 - k as f32 * 0.0078).rot_x(0.14 + k as f32 * 0.01), v(0.0006, 0.0035, 0.018), 0.0003);
    }
    // sight: red-dot optic with tube, hood, mount, windage knob, + lens parts
    let mut sight = Part::with(dt);
    let mut lens = Part::with(dt);
    sight.bevel_box(Xf::at(0.0, 0.112, -0.1), v(0.0195, 0.007, 0.035), 0.003);
    sight.add(&tube(0.0215, 0.0185, 0.075, dt.seg(24), 0.002), Xf::at(0.0, 0.139, -0.1).rot_x(FRAC_PI_2));
    sight.bevel_box(Xf::at(0.0, 0.126, -0.1), v(0.0105, 0.012, 0.027), 0.003);
    sight.cyl(Xf::at(0.0215, 0.14, -0.092).rot_z(FRAC_PI_2), 0.0055, 0.008, 10, 0.001);
    sight.cyl(Xf::at(0.0, 0.1635, -0.1), 0.0055, 0.008, 10, 0.001);
    sight.add(&tube(0.0226, 0.0208, 0.012, dt.seg(24), 0.001), Xf::at(0.0, 0.139, -0.0645).rot_x(FRAC_PI_2));
    lens.cyl(Xf::at(0.0, 0.139, -0.07).rot_x(FRAC_PI_2), 0.0184, 0.002, 24, 0.0);
    lens.cyl(Xf::at(0.0, 0.139, -0.1335).rot_x(FRAC_PI_2), 0.0184, 0.002, 24, 0.0);
    // iron backup: folding rear sight
    body.bevel_box(Xf::at(0.0, 0.108, 0.075), v(0.011, 0.006, 0.006), 0.002);
    // energy cell window (left side): dark recess + emissive rod + chevron bars
    let mut cell = Part::with(dt);
    dark.bevel_box(Xf::at(-0.0283, 0.052, -0.135), v(0.0012, 0.018, 0.052), 0.0008);
    cell.cyl(Xf::at(-0.0278, 0.052, -0.135).rot_x(FRAC_PI_2), 0.0085, 0.088, 14, 0.002);
    for k in 0..5 {
        cell.bevel_box(Xf::at(-0.0282, 0.052, -0.1 - k as f32 * 0.016), v(0.0008, 0.0135, 0.0026), 0.0004);
    }
    let mut bodym = body.finish();
    bodym.bake_ao(if dt == Detail::High { 8 } else { 3 }, 0.1, 0.7);
    let mut dm = dark.finish();
    dm.fill_color([0.04, 0.04, 0.045, 1.0]);
    let mut bd = Part::with(dt);
    bd.add(&bodym, Xf::ID);
    bd.add(&dm, Xf::ID);
    a.part("body", bd.finish(), M::WeaponPolymer, Xf::ID, 0.0);
    a.part("barrel", barrel.finish(), M::WeaponMetal, Xf::ID, 0.0);
    a.part("mag", mag.finish(), M::WeaponPolymer, Xf::ID, 0.0);
    a.part("charging_handle", ch.finish(), M::WeaponMetal, Xf::ID, 0.0);
    a.part("sight", sight.finish(), M::WeaponMetal, Xf::ID, 0.0);
    a.part("sight_lens", lens.finish(), M::DarkGlass, Xf::ID, 0.0);
    a.part("cell", cell.finish(), M::Plasma, Xf::ID, 2.5);
    a.socket("muzzle", Xf::at(0.0, 0.05, -0.70));
    a.socket("ejection", Xf::at(0.03, 0.06, -0.02));
    a.socket("grip", Xf::ID);
    a.scalar("vm_rifle.length", 1.05);
    a
}

pub fn scattergun(dt: Detail) -> Assembly {
    let mut a = Assembly::new("vm_scattergun");
    let mut body = Part::with(dt);
    let mut dark = Part::with(dt);
    let mut barrels = Part::with(dt);
    let mut pump = Part::with(dt);
    let mut stock = Part::with(dt);
    // receiver: forged block with loading port, shell carrier, top vent rib, side ejection slot
    body.bevel_box(Xf::at(0.0, 0.046, -0.07), v(0.0275, 0.044, 0.145), 0.008);
    body.bevel_box(Xf::at(0.0, 0.094, -0.08), v(0.0185, 0.006, 0.12), 0.003);
    body.bevel_box(Xf::at(0.0, 0.0, -0.06), v(0.024, 0.022, 0.09), 0.006);
    dark.bevel_box(Xf::at(0.0279, 0.055, -0.06), v(0.0012, 0.012, 0.05), 0.0008); // ejection port (right)
    for k in 0..8 {
        dark.bevel_box(Xf::at(-0.0282, 0.068, -0.1 + k as f32 * 0.012), v(0.0011, 0.016, 0.0035), 0.0006);
    }
    greeble::seam(&mut body, v(-0.0278, 0.025, -0.2), v(-0.0278, 0.025, 0.06), Vec3::NEG_X, 0.0018, 0.0012);
    greeble::bolt_line(&mut body, v(-0.0278, 0.085, -0.18), v(-0.0278, 0.085, 0.03), Vec3::NEG_X, 0.03, 0.004);
    rail(&mut body, 0.0, 0.1, -0.19, 0.04, 0.016);
    // side-saddle shell carrier on the left (6 shells with brass bases)
    let mut shells = Part::with(dt);
    for k in 0..6 {
        let z = -0.17 + k as f32 * 0.027;
        shells.cyl(Xf::at(-0.0425, 0.052, z).rot_x(0.0), 0.0105, 0.06, 12, 0.002);
        shells.cyl(Xf::at(-0.0425, 0.017, z), 0.0112, 0.01, 12, 0.001);
        shells.cyl(Xf::at(-0.0425, 0.085, z), 0.0095, 0.01, 12, 0.002);
    }
    body.bevel_box(Xf::at(-0.0345, 0.052, -0.07), v(0.0016, 0.036, 0.1), 0.001);
    body.bevel_box(Xf::at(-0.0425, 0.052, -0.2), v(0.0095, 0.04, 0.004), 0.002);
    body.bevel_box(Xf::at(-0.0425, 0.052, 0.03), v(0.0095, 0.04, 0.004), 0.002);
    // grip, trigger group, thumb safety
    body.bevel_box(Xf::at(0.0, -0.055, 0.028).rot_x(0.28), v(0.019, 0.069, 0.027), 0.009);
    for k in 0..3 {
        body.bevel_box(Xf::at(0.0, -0.035 - k as f32 * 0.03, -0.0095 - k as f32 * 0.008).rot_x(0.28), v(0.0175, 0.005, 0.004), 0.002);
    }
    body.pipe(&[v(0.0, 0.003, -0.095), v(0.0, -0.03, -0.095), v(0.0, -0.036, -0.045), v(0.0, -0.007, -0.012)], 0.0032, 8, 0.012);
    body.bevel_box(Xf::at(0.0, -0.005, -0.052).rot_x(-0.25), v(0.0035, 0.013, 0.004), 0.002);
    body.cyl(Xf::at(-0.0275, 0.088, 0.045).rot_z(FRAC_PI_2), 0.007, 0.006, 12, 0.001);
    knurl(&mut body, v(-0.0187, -0.07, 0.034), Vec3::NEG_X, Vec3::Y, 0.09, 0.002, 0.0045);
    // stock: skeleton polymer stock with cheek riser and recoil pad
    stock.bevel_box(Xf::at(0.0, 0.055, 0.2), v(0.0205, 0.028, 0.08), 0.008);
    stock.bevel_box(Xf::at(0.0, 0.038, 0.31).rot_x(-0.12), v(0.0215, 0.05, 0.03), 0.008);
    stock.bevel_box(Xf::at(0.0, 0.088, 0.22), v(0.015, 0.012, 0.085), 0.005);
    stock.bevel_box(Xf::at(0.0, 0.036, 0.345).rot_x(-0.14), v(0.0225, 0.056, 0.01), 0.005);
    for k in 0..5 {
        stock.bevel_box(Xf::at(-0.0222, 0.05 + 0.0, 0.14 + k as f32 * 0.022), v(0.0008, 0.015, 0.006), 0.0004);
    }
    stock.torus(Xf::at(-0.022, 0.02, 0.25).rot_z(FRAC_PI_2), 0.011, 0.002, 12, 6);
    // barrel + magazine tube + vent heat shield + bead sight + choke/muzzle brake
    barrels.cyl(Xf::at(0.0, 0.07, -0.43).rot_x(FRAC_PI_2), 0.0175, 0.56, dt.seg(22), 0.0);
    barrels.cyl(Xf::at(0.0, 0.03, -0.33).rot_x(FRAC_PI_2), 0.0155, 0.38, dt.seg(20), 0.0);
    barrels.bevel_box(Xf::at(0.0, 0.0905, -0.43), v(0.0065, 0.0035, 0.275), 0.002);
    for k in 0..16 {
        barrels.bevel_box(Xf::at(0.0, 0.0955, -0.16 - k as f32 * 0.032), v(0.0045, 0.0015, 0.007), 0.0006);
    }
    for k in 0..3 {
        barrels.cyl(Xf::at(0.0, 0.05, -0.2 - k as f32 * 0.14).rot_x(FRAC_PI_2), 0.026, 0.012, 16, 0.002); // barrel band clamps
        barrels.bevel_box(Xf::at(0.0, 0.05, -0.2 - k as f32 * 0.14), v(0.005, 0.024, 0.008), 0.002);
    }
    barrels.cyl(Xf::at(0.0, 0.07, -0.69).rot_x(FRAC_PI_2), 0.0235, 0.075, dt.seg(22), 0.003);
    for k in 0..4 {
        dark.bevel_box(Xf::at(0.0, 0.07, -0.69 - 0.03 + k as f32 * 0.02).rot_z(0.0).mv(0.0, 0.0, 0.0), v(0.0242, 0.0015, 0.004), 0.0006);
    }
    barrels.rod(v(0.0, 0.0905, -0.715), v(0.0, 0.1, -0.715), 0.0028, 6);
    barrels.tube(Xf::at(0.0, 0.07, -0.72).rot_x(FRAC_PI_2), 0.0225, 0.0165, 0.008, 20, 0.0012);
    // pump forend: sliding sleeve with ridges, handstop, rails
    pump.bevel_box(Xf::at(0.0, 0.03, -0.355), v(0.031, 0.036, 0.085), 0.012);
    for k in 0..9 {
        pump.bevel_box(Xf::at(0.0, 0.03, -0.285 - k as f32 * 0.0165).rot_x(0.0), v(0.0324, 0.0372, 0.0045), 0.0018);
    }
    pump.bevel_box(Xf::at(0.0, 0.0, -0.355), v(0.025, 0.012, 0.075), 0.004);
    knurl(&mut pump, v(-0.0315, 0.03, -0.35), Vec3::NEG_X, Vec3::NEG_Z, 0.14, 0.003, 0.007);
    pump.bevel_box(Xf::at(0.0, 0.03, -0.44), v(0.034, 0.039, 0.008), 0.004);
    let mut bd = Part::with(dt);
    bd.add(&{ let mut m = body.finish(); m.bake_ao(6, 0.1, 0.7); m }, Xf::ID);
    let mut dm = dark.finish();
    dm.fill_color([0.04, 0.04, 0.045, 1.0]);
    bd.add(&dm, Xf::ID);
    bd.add(&shells.finish().tinted([0.8, 0.12, 0.08]), Xf::ID);
    a.part("body", bd.finish(), M::WeaponMetal, Xf::ID, 0.0);
    a.part("barrels", barrels.finish(), M::WeaponMetal, Xf::ID, 0.0);
    a.part("pump", pump.finish(), M::WeaponPolymer, Xf::ID, 0.0);
    a.part("stock", stock.finish(), M::WeaponPolymer, Xf::ID, 0.0);
    a.socket("muzzle", Xf::at(0.0, 0.07, -0.74));
    a.socket("ejection", Xf::at(0.03, 0.055, -0.06));
    a.socket("grip", Xf::ID);
    a.scalar("vm_scattergun.pump_travel", 0.08);
    a
}

trait Tinted {
    fn tinted(self, rgb: [f32; 3]) -> Mesh;
}
impl Tinted for Mesh {
    fn tinted(mut self, rgb: [f32; 3]) -> Mesh {
        self.tint(rgb);
        self
    }
}

pub fn launcher(dt: Detail) -> Assembly {
    let mut a = Assembly::new("vm_launcher");
    let mut body = Part::with(dt);
    let mut dark = Part::with(dt);
    let mut drum = Part::with(dt);
    let mut barrel = Part::with(dt);
    let mut sight = Part::with(dt);
    let dpos = v(0.0, 0.075, -0.11);
    // frame: upper tube housing the drum, lower grip frame, top strap with carry handle, foregrip
    body.bevel_box(Xf::at(0.0, 0.075, 0.04), v(0.033, 0.045, 0.11), 0.01);
    body.bevel_box(Xf::at(0.0, 0.015, -0.01), v(0.027, 0.025, 0.12), 0.007);
    body.bevel_box(Xf::at(0.0, 0.13, -0.11), v(0.014, 0.006, 0.18), 0.004);
    for s in [-1.0f32, 1.0] {
        body.bevel_box(Xf::at(s * 0.05, 0.075, -0.11), v(0.006, 0.062, 0.07), 0.004);
        body.cyl(Xf::at(s * 0.0575, 0.075, -0.11).rot_z(FRAC_PI_2), 0.026, 0.006, dt.seg(20), 0.001);
    }
    body.bevel_box(Xf::at(0.0, 0.14, -0.04), v(0.012, 0.012, 0.012), 0.003);
    // stock tube
    body.bevel_box(Xf::at(0.0, 0.06, 0.2), v(0.025, 0.035, 0.09), 0.01);
    body.bevel_box(Xf::at(0.0, 0.05, 0.3).rot_x(-0.1), v(0.027, 0.06, 0.012), 0.006);
    for k in 0..6 {
        body.bevel_box(Xf::at(-0.0252, 0.06, 0.15 + k as f32 * 0.02), v(0.0008, 0.02, 0.005), 0.0004);
    }
    // grip + trigger group + foregrip
    body.bevel_box(Xf::at(0.0, -0.055, 0.03).rot_x(0.3), v(0.02, 0.07, 0.028), 0.01);
    body.bevel_box(Xf::at(0.0, -0.055, -0.27).rot_x(0.12), v(0.019, 0.065, 0.024), 0.009);
    body.bevel_box(Xf::at(0.0, -0.01, -0.27), v(0.018, 0.02, 0.04), 0.007);
    body.pipe(&[v(0.0, 0.0, -0.09), v(0.0, -0.03, -0.09), v(0.0, -0.036, -0.045), v(0.0, -0.01, -0.01)], 0.0035, 8, 0.012);
    knurl(&mut body, v(-0.0195, -0.06, 0.034), Vec3::NEG_X, Vec3::Y, 0.1, 0.002, 0.0045);
    knurl(&mut body, v(-0.019, -0.06, -0.265), Vec3::NEG_X, Vec3::Y, 0.1, 0.002, 0.0045);
    greeble::bolt_line(&mut body, v(-0.0335, 0.1, -0.05), v(-0.0335, 0.1, 0.14), Vec3::NEG_X, 0.04, 0.0045);
    greeble::access_panel(&mut body, v(-0.0335, 0.07, 0.07), Vec3::NEG_X, Vec3::Y, 0.06, 0.05);
    for k in 0..4 {
        dark.bevel_box(Xf::at(-0.0272, 0.012 + 0.0, -0.06 + k as f32 * 0.02), v(0.0012, 0.01, 0.0045), 0.0006);
    }
    // drum: 6 chambers on a cylinder with ratchet teeth + number plate rings
    drum.cyl(Xf::at(0.0, 0.0, 0.0).rot_x(FRAC_PI_2), 0.048, 0.1, dt.seg(36), 0.004);
    drum.cyl(Xf::at(0.0, 0.0, 0.058).rot_x(FRAC_PI_2), 0.054, 0.014, dt.seg(36), 0.003);
    drum.cyl(Xf::at(0.0, 0.0, -0.058).rot_x(FRAC_PI_2), 0.054, 0.014, dt.seg(36), 0.003);
    for k in 0..6 {
        let ang = TAU * k as f32 / 6.0;
        let (c, s) = (ang.cos(), ang.sin());
        drum.tube(Xf::at(0.03 * c, 0.03 * s, -0.062).rot_x(FRAC_PI_2), 0.0135, 0.0105, 0.012, 16, 0.0015);
        dark.add(&cylinder(0.0105, 0.004, 14, 0.0), Xf::pos(dpos + v(0.03 * c, 0.03 * s, -0.061)).rot_x(FRAC_PI_2));
        drum.bevel_box(Xf::at(0.049 * c, 0.049 * s, 0.0).rot_z(ang), v(0.004, 0.0035, 0.05), 0.001);
        if drum.fine() {
            drum.bevel_box(Xf::at(0.0545 * (ang + 0.5).cos(), 0.0545 * (ang + 0.5).sin(), 0.058).rot_z(ang + 0.5), v(0.006, 0.004, 0.007), 0.001);
        }
    }
    drum.cyl(Xf::at(0.0, 0.0, -0.066).rot_x(FRAC_PI_2), 0.013, 0.01, 14, 0.002);
    // barrel: fat tube with cooling shroud, rings, muzzle brake
    barrel.cyl(Xf::at(0.0, 0.075, -0.36).rot_x(FRAC_PI_2), 0.026, 0.46, dt.seg(26), 0.0);
    barrel.cyl(Xf::at(0.0, 0.075, -0.31).rot_x(FRAC_PI_2), 0.036, 0.26, dt.seg(26), 0.004);
    for k in 0..6 {
        barrel.tube(Xf::at(0.0, 0.075, -0.2 - k as f32 * 0.04).rot_x(FRAC_PI_2), 0.0385, 0.0355, 0.012, 24, 0.0008);
    }
    barrel.cyl(Xf::at(0.0, 0.075, -0.595).rot_x(FRAC_PI_2), 0.034, 0.08, dt.seg(26), 0.004);
    for k in 0..4 {
        barrel.tube(Xf::at(0.0, 0.075, -0.57 - k as f32 * 0.018).rot_x(FRAC_PI_2), 0.0355, 0.0335, 0.008, 24, 0.0008);
    }
    barrel.tube(Xf::at(0.0, 0.075, -0.64).rot_x(FRAC_PI_2), 0.034, 0.024, 0.012, 24, 0.002);
    // leaf sight + front post
    sight.bevel_box(Xf::at(0.0, 0.142, -0.02), v(0.012, 0.016, 0.006), 0.002);
    sight.bevel_box(Xf::at(0.0, 0.16, -0.02).rot_x(-0.3), v(0.0075, 0.012, 0.002), 0.001);
    for k in 0..5 {
        dark.bevel_box(Xf::at(0.0, 0.152 + k as f32 * 0.004, -0.0125 - k as f32 * 0.0012), v(0.005, 0.0003, 0.0003), 0.0001);
    }
    sight.bevel_box(Xf::at(0.0, 0.12, -0.5), v(0.004, 0.012, 0.004), 0.0015);
    let mut bd = Part::with(dt);
    bd.add(&{ let mut m = body.finish(); m.bake_ao(6, 0.1, 0.7); m }, Xf::ID);
    let mut dm = dark.finish();
    dm.fill_color([0.04, 0.04, 0.045, 1.0]);
    bd.add(&dm, Xf::ID);
    a.part("body", bd.finish(), M::WeaponPolymer, Xf::ID, 0.0);
    a.part("drum", drum.finish(), M::WeaponMetal, Xf::pos(dpos), 0.0);
    a.part("barrel", barrel.finish(), M::WeaponMetal, Xf::ID, 0.0);
    a.part("sight", sight.finish(), M::WeaponMetal, Xf::ID, 0.0);
    a.socket("muzzle", Xf::at(0.0, 0.075, -0.65));
    a.socket("grip", Xf::ID);
    a
}

pub fn gauntlet(dt: Detail) -> Assembly {
    let mut a = Assembly::new("vm_gauntlet");
    let mut body = Part::with(dt);
    let mut glove = Part::with(dt);
    let mut ring = Part::with(dt);
    let mut core = Part::with(dt);
    // forearm bracer: tapered shell from elbow (z=+0.30) to wrist (z=0.02), plates, straps, cables
    let bracer = lathe(&[(0.0, -0.3), (0.055, -0.3), (0.05, -0.2), (0.042, -0.1), (0.04, -0.02), (0.0, -0.02)], dt.seg(28), false, 40.0);
    // axis along Y -> rotate so +Y -> -Z (wrist forward) : use rot_x(-PI/2) flips; bracer built from -0.3..-0.02 mapping y->z
    body.add(&bracer, Xf::at(0.0, 0.0, 0.0).rot_x(FRAC_PI_2).mv(0.0, 0.0, 0.0).scale(v(1.0, 1.0, 1.0)));
    // outer armour plates (dorsal, side) layered with gaps
    body.bevel_box(Xf::at(0.0, 0.055, 0.14).rot_x(-0.05), v(0.043, 0.01, 0.12), 0.007);
    body.bevel_box(Xf::at(0.0, 0.06, 0.0).rot_x(0.02), v(0.038, 0.01, 0.06), 0.006);
    for s in [-1.0f32, 1.0] {
        body.bevel_box(Xf::at(s * 0.05, 0.015, 0.11).rot_z(-s * 0.25), v(0.008, 0.04, 0.13), 0.005);
        body.bevel_box(Xf::at(s * 0.043, 0.02, -0.01), v(0.007, 0.03, 0.045), 0.004);
    }
    for k in 0..3 {
        body.cyl(Xf::at(0.0, 0.0, 0.05 + k as f32 * 0.085).rot_x(FRAC_PI_2), 0.056 - k as f32 * 0.002, 0.02, dt.seg(28), 0.003);
    }
    body.bevel_box(Xf::at(0.0, 0.0, 0.31), v(0.058, 0.058, 0.012), 0.006);
    greeble::bolt_line(&mut body, v(-0.036, 0.066, 0.06), v(0.036, 0.066, 0.06), Vec3::Y, 0.018, 0.0035);
    greeble::bolt_line(&mut body, v(-0.036, 0.066, 0.22), v(0.036, 0.066, 0.22), Vec3::Y, 0.018, 0.0035);
    greeble::conduit(&mut body, &[v(-0.045, 0.04, 0.3), v(-0.05, 0.05, 0.1), v(-0.042, 0.052, -0.04), v(-0.03, 0.058, -0.1)], 0.006, Vec3::Y);
    greeble::conduit(&mut body, &[v(0.045, 0.04, 0.3), v(0.05, 0.048, 0.12), v(0.04, 0.056, -0.06)], 0.005, Vec3::Y);
    // power pack on the forearm + status vents
    body.bevel_box(Xf::at(-0.06, -0.01, 0.12), v(0.018, 0.03, 0.06), 0.006);
    for k in 0..5 {
        body.bevel_box(Xf::at(-0.0792, -0.01, 0.08 + k as f32 * 0.02), v(0.0008, 0.02, 0.004), 0.0004);
    }
    // glove: palm, back-of-hand plate, thumb, curled finger block with knuckle guard
    glove.bevel_box(Xf::at(0.0, -0.005, -0.065), v(0.043, 0.032, 0.055), 0.014);
    glove.bevel_box(Xf::at(0.0, 0.032, -0.07), v(0.04, 0.008, 0.045), 0.005);
    for k in 0..4 {
        let x = -0.0285 + k as f32 * 0.019;
        glove.add(&capsule(0.0095, 0.04, 12, 4), Xf::at(x, -0.014, -0.135).rot_x(FRAC_PI_2));
        glove.bevel_box(Xf::at(x, 0.0, -0.17), v(0.008, 0.006, 0.014), 0.003);
    }
    glove.add(&capsule(0.011, 0.045, 12, 4), Xf::at(0.057, -0.01, -0.065).rot_y(0.5).rot_x(FRAC_PI_2));
    glove.bevel_box(Xf::at(0.0, 0.02, -0.135), v(0.042, 0.006, 0.012), 0.003); // knuckle guard
    glove.bevel_box(Xf::at(0.0, -0.002, -0.012), v(0.04, 0.03, 0.02), 0.01);
    // emitter ring + housing in front of the knuckles
    let ez = -0.255;
    ring.add(&tube(0.052, 0.036, 0.05, dt.seg(32), 0.004), Xf::at(0.0, 0.02, ez).rot_x(FRAC_PI_2));
    ring.add(&tube(0.058, 0.05, 0.012, dt.seg(32), 0.002), Xf::at(0.0, 0.02, ez + 0.03).rot_x(FRAC_PI_2));
    for k in 0..3 {
        let ang = FRAC_PI_2 + TAU * k as f32 / 3.0;
        ring.bevel_box(Xf::at(0.05 * ang.cos(), 0.02 + 0.05 * ang.sin(), ez).rot_z(ang - FRAC_PI_2), v(0.014, 0.006, 0.02), 0.003);
    }
    for k in 0..6 {
        let ang = TAU * k as f32 / 6.0;
        greeble::bolt(&mut ring, v(0.055 * ang.cos(), 0.02 + 0.055 * ang.sin(), ez + 0.037), Vec3::Z, 0.004);
    }
    ring.cyl(Xf::at(0.0, 0.02, -0.19).rot_x(FRAC_PI_2), 0.04, 0.07, dt.seg(28), 0.004);
    // core: glowing sphere in a cradle
    core.add(&uv_sphere(0.026, 20, 10), Xf::at(0.0, 0.02, ez - 0.005));
    // prongs: tapered claws hinged on the ring, closed pose pointing forward (-Z), outward = +Y after roll
    let prong = {
        let mut p = Part::with(dt);
        p.cyl(Xf::at(0.0, 0.0, 0.0).rot_z(FRAC_PI_2), 0.008, 0.02, 12, 0.002);
        let poly = [Vec2::new(-0.012, 0.0), Vec2::new(0.012, 0.0), Vec2::new(0.0065, -0.12), Vec2::new(0.0, -0.17), Vec2::new(-0.0065, -0.12)];
        p.add(&extrude_axes(&poly, Vec3::X, Vec3::NEG_Z, 0.008).transformed(&glam::Mat4::IDENTITY), Xf::ID);
        p.bevel_box(Xf::at(0.0, 0.0045, -0.06), v(0.0035, 0.0025, 0.05), 0.001);
        p.finish()
    };
    for k in 0..3 {
        let ang = TAU * k as f32 / 3.0;
        // hinge at the front of the ring, rolled around Z so local +Y points radially out at angle ang+90deg
        let hinge = v(0.0, 0.02, ez - 0.03) + v(-0.04 * ang.sin(), 0.04 * ang.cos(), 0.0);
        a.part(&format!("prong{k}"), prong.clone(), M::WeaponMetal, Xf::pos(hinge).rot_z(ang), 0.0);
    }
    let mut bd = body.finish();
    bd.bake_ao(4, 0.12, 0.7);
    a.part("body", bd, M::WeaponPolymer, Xf::ID, 0.0);
    a.part("glove", glove.finish(), M::Rubber, Xf::ID, 0.0);
    a.part("emitter_ring", ring.finish(), M::WeaponMetal, Xf::ID, 0.0);
    a.part("core", core.finish(), M::Plasma, Xf::ID, 3.0);
    a.socket("emitter", Xf::at(0.0, 0.02, -0.30));
    a.socket("grip", Xf::ID);
    a.scalar("vm_gauntlet.prong_open_max", 0.55);
    a
}

pub fn fabricator(dt: Detail) -> Assembly {
    let mut a = Assembly::new("vm_fabricator");
    let mut body = Part::with(dt);
    let mut dark = Part::with(dt);
    let mut dish = Part::with(dt);
    let mut em = Part::with(dt);
    // handheld tool: rounded chassis, grip, top display panel, rear battery, side vents, front mount for dish
    body.bevel_box(Xf::at(0.0, 0.06, -0.06), v(0.038, 0.04, 0.12), 0.012);
    body.bevel_box(Xf::at(0.0, 0.0, 0.0), v(0.028, 0.03, 0.05), 0.008);
    body.bevel_box(Xf::at(0.0, 0.1, -0.03), v(0.028, 0.006, 0.08), 0.004);
    body.bevel_box(Xf::at(0.0, -0.055, 0.03).rot_x(0.28), v(0.019, 0.068, 0.027), 0.009);
    for k in 0..3 {
        body.bevel_box(Xf::at(0.0, -0.035 - k as f32 * 0.03, -0.0095 - k as f32 * 0.008).rot_x(0.28), v(0.0175, 0.005, 0.004), 0.002);
    }
    body.bevel_box(Xf::at(0.0, 0.07, 0.12), v(0.03, 0.035, 0.035), 0.01);
    body.pipe(&[v(0.0, 0.0, -0.09), v(0.0, -0.03, -0.09), v(0.0, -0.036, -0.045), v(0.0, -0.01, -0.01)], 0.0035, 8, 0.012);
    // display screen (dark glass inset) with bezel on the angled top
    body.bevel_box(Xf::at(0.0, 0.105, -0.02).rot_x(-0.18), v(0.024, 0.0035, 0.034), 0.003);
    dark.bevel_box(Xf::at(0.0, 0.1085, -0.021).rot_x(-0.18), v(0.02, 0.001, 0.029), 0.0005);
    for k in 0..4 {
        dark.bevel_box(Xf::at(-0.0388, 0.05 + 0.0, -0.1 + k as f32 * 0.02), v(0.001, 0.02, 0.005), 0.0005);
    }
    greeble::bolt_line(&mut body, v(-0.039, 0.095, -0.15), v(-0.039, 0.095, -0.02), Vec3::NEG_X, 0.03, 0.004);
    body.cyl(Xf::at(0.0412, 0.065, -0.02).rot_z(FRAC_PI_2), 0.008, 0.006, 12, 0.001);
    knurl(&mut body, v(-0.0187, -0.07, 0.034), Vec3::NEG_X, Vec3::Y, 0.09, 0.002, 0.0045);
    // dish on an articulated arm
    body.bevel_box(Xf::at(0.0, 0.09, -0.19), v(0.015, 0.03, 0.03), 0.006);
    body.rod(v(0.0, 0.1, -0.19), v(0.0, 0.14, -0.25), 0.007, 8);
    let rd = 0.058f32;
    let mut prof: Vec<(f32, f32)> = vec![(0.0, 0.0)];
    for i in 1..=8 {
        let r = rd * i as f32 / 8.0;
        prof.push((r, 0.028 * (r / rd).powi(2)));
    }
    let mut shell: Vec<(f32, f32)> = vec![(0.0, -0.003)];
    for &(r, y) in prof.iter().skip(1) {
        shell.push((r, y - 0.003));
    }
    shell.push((rd + 0.002, 0.026));
    shell.push((rd + 0.002, 0.03));
    for &(r, y) in prof.iter().rev() {
        shell.push((r, y));
    }
    let dd = lathe(&shell, dt.seg(32), false, 60.0);
    dish.add(&dd, Xf::at(0.0, 0.14, -0.265).rot_x(-FRAC_PI_2 + 0.25).mv(0.0, 0.0, 0.0));
    dish.torus(Xf::at(0.0, 0.14, -0.265).rot_x(-FRAC_PI_2 + 0.25).mv(0.0, 0.03, 0.0), rd + 0.003, 0.003, dt.seg(30), 6);
    for k in 0..3 {
        let ang = TAU * k as f32 / 3.0;
        let base = v(0.0, 0.14, -0.265);
        let _ = (ang, base);
    }
    // feed horn / projector on struts
    let axis = glam::Quat::from_rotation_x(-FRAC_PI_2 + 0.25) * Vec3::Y;
    let focus = v(0.0, 0.14, -0.265) + axis * 0.045;
    for k in 0..3 {
        let ang = TAU * k as f32 / 3.0;
        let side = glam::Quat::from_axis_angle(axis, ang) * (glam::Quat::from_rotation_x(-FRAC_PI_2 + 0.25) * Vec3::X);
        dish.rod(v(0.0, 0.14, -0.265) + axis * 0.026 + side * (rd * 0.9), focus + side * 0.006, 0.0018, 5);
    }
    dish.cyl(Xf::pos(focus + axis * 0.0).quat(glam::Quat::from_rotation_arc(Vec3::Y, axis)), 0.007, 0.014, 12, 0.002);
    em.add(&uv_sphere(0.0085, 14, 7), Xf::pos(focus + axis * 0.012));
    let mut bd = Part::with(dt);
    bd.add(&{ let mut m = body.finish(); m.bake_ao(6, 0.1, 0.7); m }, Xf::ID);
    let mut dm = dark.finish();
    dm.fill_color([0.04, 0.05, 0.06, 1.0]);
    bd.add(&dm, Xf::ID);
    a.part("body", bd.finish(), M::WeaponPolymer, Xf::ID, 0.0);
    a.part("dish", dish.finish(), M::WeaponMetal, Xf::ID, 0.0);
    a.part("emitter", em.finish(), M::Plasma, Xf::ID, 3.0);
    a.socket("emitter", Xf::pos(focus + axis * 0.012));
    a.socket("grip", Xf::ID);
    a
}

fn single(name: &str, mesh: Mesh, mat: M, emissive: f32) -> Assembly {
    let mut a = Assembly::new(name);
    a.part("mesh", mesh, mat, Xf::ID, emissive);
    a
}

pub fn grenade(dt: Detail) -> Assembly {
    // fragmentation grenade: segmented ribbed body 0.06 dia x 0.095, fuse, safety lever, ring pin; long axis Y
    let mut p = Part::with(dt);
    let mut prof: Vec<(f32, f32)> = vec![(0.0, -0.048)];
    for i in 1..=6 {
        let t = i as f32 / 6.0;
        let ang = FRAC_PI_2 * t;
        prof.push((0.03 * ang.sin(), -0.048 + 0.03 * (1.0 - ang.cos())));
    }
    prof.push((0.03, 0.025));
    for i in 1..=5 {
        let ang = FRAC_PI_2 * i as f32 / 5.0;
        prof.push((0.03 * ang.cos() * 0.9 + 0.003, 0.025 + 0.02 * ang.sin()));
    }
    prof.push((0.0, 0.046));
    let body = lathe(&prof, dt.seg(24), false, 40.0);
    p.add(&body, Xf::ID);
    // fragmentation grooves
    for k in 0..4 {
        p.torus(Xf::at(0.0, -0.025 + k as f32 * 0.018, 0.0), 0.0302, 0.0012, dt.seg(24), 4);
    }
    p.cyl(Xf::at(0.0, 0.052, 0.0), 0.011, 0.016, 12, 0.002);
    p.bevel_box(Xf::at(0.018, 0.03, 0.0), v(0.004, 0.026, 0.009), 0.002);
    p.torus(Xf::at(-0.012, 0.058, 0.0).rot_x(FRAC_PI_2), 0.009, 0.0013, 12, 5);
    p.cyl(Xf::at(0.0, -0.047, 0.0), 0.012, 0.004, 10, 0.001);
    let mut m = p.finish();
    m.color_fn(&|pos, _, c| if pos.y > 0.04 { [1.1, 0.9, 0.3, c[3]] } else { c });
    single("grenade", m, M::PaintedMetalOlive, 0.0)
}

pub fn plasma_bolt() -> Assembly {
    // elongated teardrop, long axis -Z, 0.5 m long, with a spiralling tail ribbon
    let prof: Vec<(f32, f32)> = vec![(0.0, -0.5), (0.02, -0.44), (0.045, -0.36), (0.06, -0.25), (0.055, -0.1), (0.04, 0.0), (0.02, 0.06), (0.0, 0.12)];
    // lathe axis Y with +Y = tail; rotate so the head leads toward -Z
    let m = lathe(&prof, 16, false, 60.0).transformed(&Xf::ID.rot_x(-FRAC_PI_2).0);
    let mut m = m.transformed(&Xf::at(0.0, 0.0, 0.2).0);
    m.fill_color([1.0; 4]);
    single("plasma_bolt", m, M::Plasma, 4.0)
}

pub fn casing() -> Assembly {
    // 5.56-ish brass case: 0.045 long, 0.0095 dia, axis Z, rim + neck
    let prof: Vec<(f32, f32)> = vec![(0.0, -0.0225), (0.0085, -0.0225), (0.0095, -0.0215), (0.0095, -0.019), (0.0072, -0.018), (0.0078, 0.01), (0.0075, 0.016), (0.0047, 0.019), (0.0047, 0.0225), (0.0036, 0.0225), (0.0036, 0.0)];
    let m = lathe(&prof, 14, false, 50.0).transformed(&Xf::ID.rot_x(FRAC_PI_2).0);
    single("casing", m, M::BareMetal, 0.0)
}

/// 8 generic machine debris chunks: bent plate, strut, gear, shard, curved armour, pipe elbow, circuit board, piston.
pub fn debris(dt: Detail) -> Vec<Assembly> {
    let mut out = vec![];
    let mut rng = nocturne_core::Rng::new(5150);
    // 0 bent plate
    {
        let mut p = Part::with(dt);
        let poly = [Vec2::new(-0.14, -0.09), Vec2::new(0.1, -0.1), Vec2::new(0.15, 0.02), Vec2::new(0.05, 0.1), Vec2::new(-0.1, 0.08)];
        p.add(&extrude(&poly, 0.012), Xf::ID.rot_y(0.0).rot_x(0.0));
        let mut m = p.finish();
        // bend: displace z by x^2
        for i in 0..m.positions.len() {
            let q = &mut m.positions[i];
            q[2] += (q[0] * 3.0).powi(2) * 0.25 + q[1] * 0.2;
        }
        m.shade_crease(50.0);
        out.push(single("debris0", m, M::WalkerShell, 0.0));
    }
    // 1 bent strut
    {
        let mut p = Part::with(dt);
        p.pipe(&[v(-0.25, 0.0, 0.0), v(0.02, 0.0, 0.0), v(0.17, 0.07, 0.07)], 0.014, 10, 0.07);
        p.cyl(Xf::at(-0.25, 0.0, 0.0).rot_z(FRAC_PI_2), 0.02, 0.02, 12, 0.003);
        out.push(single("debris1", p.finish(), M::WeaponMetal, 0.0));
    }
    // 2 gear
    {
        let n = 14;
        let mut poly = vec![];
        for i in 0..n * 4 {
            let a = TAU * i as f32 / (n * 4) as f32;
            let r = if (i % 4) < 2 { 0.07 } else { 0.056 };
            poly.push(Vec2::new(r * a.cos(), r * a.sin()));
        }
        let mut p = Part::with(dt);
        p.add(&extrude(&poly, 0.022), Xf::ID);
        p.tube(Xf::ID.rot_x(FRAC_PI_2), 0.022, 0.014, 0.04, 14, 0.002);
        out.push(single("debris2", p.finish(), M::BareMetal, 0.0));
    }
    // 3 shard
    {
        let pts = [Vec2::new(-0.02, -0.12), Vec2::new(0.035, -0.02), Vec2::new(0.012, 0.13), Vec2::new(-0.03, 0.02)];
        let mut m = extrude(&pts, 0.008);
        m.fill_color([1.0; 4]);
        out.push(single("debris3", m, M::DroneShell, 0.0));
    }
    // 4 curved armour piece
    {
        let mut m = Mesh::default();
        let prof = lathe(&[(0.18, -0.06), (0.19, -0.06), (0.19, 0.06), (0.18, 0.06)], 24, true, 40.0);
        // keep only a 100 degree wedge of the ring
        let mut keep = Mesh::default();
        for t in prof.indices.chunks_exact(3) {
            let c = (Vec3::from_array(prof.positions[t[0] as usize]) + Vec3::from_array(prof.positions[t[1] as usize]) + Vec3::from_array(prof.positions[t[2] as usize])) / 3.0;
            if c.x > 0.1 && c.z.abs() < 0.1 {
                let base = keep.positions.len() as u32;
                for &i in t {
                    keep.positions.push(prof.positions[i as usize]);
                    keep.normals.push(prof.normals[i as usize]);
                    keep.tangents.push(prof.tangents[i as usize]);
                    keep.uvs.push(prof.uvs[i as usize]);
                    keep.colors.push(prof.colors[i as usize]);
                }
                keep.indices.extend_from_slice(&[base, base + 1, base + 2]);
            }
        }
        m.merge(&keep);
        out.push(single("debris4", m.transformed(&Xf::at(-0.18, 0.0, 0.0).0), M::DroneShell, 0.0));
    }
    // 5 pipe elbow with flange
    {
        let mut p = Part::with(dt);
        p.pipe(&[v(0.0, 0.0, 0.0), v(0.12, 0.0, 0.0), v(0.12, 0.12, 0.0)], 0.022, 12, 0.05);
        p.cyl(Xf::at(0.0, 0.0, 0.0).rot_z(FRAC_PI_2), 0.04, 0.012, 14, 0.002);
        out.push(single("debris5", p.finish(), M::WeaponMetal, 0.0));
    }
    // 6 circuit board with components
    {
        let mut p = Part::with(dt);
        p.bevel_box(Xf::ID, v(0.07, 0.003, 0.05), 0.001);
        for _ in 0..9 {
            p.bevel_box(Xf::at(rng.range(-0.055, 0.055), 0.008, rng.range(-0.04, 0.04)), v(rng.range(0.004, 0.012), 0.005, rng.range(0.004, 0.01)), 0.001);
        }
        out.push(single("debris6", p.finish(), M::PaintedMetalOlive, 0.0));
    }
    // 7 piston / actuator
    {
        let mut p = Part::with(dt);
        p.cyl(Xf::at(0.0, 0.0, 0.0).rot_z(FRAC_PI_2), 0.026, 0.16, 14, 0.003);
        p.rod(v(0.07, 0.0, 0.0), v(0.2, 0.0, 0.0), 0.009, 8);
        p.bevel_box(Xf::at(-0.085, 0.0, 0.0), v(0.012, 0.03, 0.03), 0.004);
        p.cyl(Xf::at(0.205, 0.0, 0.0).rot_z(FRAC_PI_2), 0.016, 0.012, 10, 0.002);
        out.push(single("debris7", p.finish(), M::WeaponMetal, 0.0));
    }
    out
}

/// Broken wood: two jagged plank pieces and two splinters.
pub fn wood_debris() -> Vec<Assembly> {
    let mut out = vec![];
    let mut rng = nocturne_core::Rng::new(8080);
    for k in 0..2 {
        let len = 0.5 + 0.2 * k as f32;
        let poly = [
            Vec2::new(-len / 2.0, -0.06), Vec2::new(len / 2.0 - 0.08, -0.06), Vec2::new(len / 2.0 + rng.range(0.0, 0.05), -0.02), Vec2::new(len / 2.0 - 0.06, 0.02),
            Vec2::new(len / 2.0 + 0.02, 0.06), Vec2::new(-len / 2.0, 0.06),
        ];
        let mut m = extrude(&poly, 0.035);
        m.color_fn(&|p, _, c| { let w = 0.85 + 0.15 * (p.x * 20.0).sin(); [c[0] * w, c[1] * w, c[2] * w, c[3]] });
        out.push(single(&format!("plank_piece{k}"), m, M::WoodPlank, 0.0));
    }
    for k in 0..2 {
        let poly = [Vec2::new(-0.18, -0.008), Vec2::new(0.16, -0.012), Vec2::new(0.22, 0.0), Vec2::new(0.15, 0.012), Vec2::new(-0.18, 0.01)];
        let m = extrude(&poly, 0.02 + 0.01 * k as f32);
        out.push(single(&format!("splinter{k}"), m, M::WoodPlank, 0.0));
    }
    out
}

pub fn all(dt: Detail) -> Vec<Assembly> {
    let mut v = vec![rifle(dt), scattergun(dt), launcher(dt), gauntlet(dt), fabricator(dt), grenade(dt), plasma_bolt(), casing()];
    v.extend(debris(dt));
    v.extend(wood_debris());
    v
}
