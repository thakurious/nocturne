//! The Kestrel Range kit: every Kestrel model, built in code on top of `nocturne_procgen::meshkit`.
pub mod toybox;

pub mod arch;
pub mod greeble;
pub mod site;
pub mod equip;
pub mod nature;
pub mod machines;
pub mod weapons;

use crate::materials::MaterialKind;
use nocturne_procgen::meshkit::{Assembly as ProcAssembly, Detail, Mesh, MeshExt, Piece as ProcPiece};
use glam::Vec3;

/// A static Kestrel kit piece with its Kestrel material keys.
pub type Piece = ProcPiece<MaterialKind>;
/// A Kestrel multi-part assembly with its Kestrel material keys.
pub type Assembly = ProcAssembly<MaterialKind>;

fn hash3(x: i32, y: i32, z: i32, s: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E3779B1) ^ (y as u32).wrapping_mul(0x85EBCA77) ^ (z as u32).wrapping_mul(0xC2B2AE3D) ^ s.wrapping_mul(0x27D4EB2F);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A2D39);
    h ^= h >> 15;
    (h >> 8) as f32 / 16777216.0
}

/// Smooth 3D value noise in 0..1.
pub fn vnoise(p: Vec3, seed: u32) -> f32 {
    let (ix, iy, iz) = (p.x.floor(), p.y.floor(), p.z.floor());
    let f = p - Vec3::new(ix, iy, iz);
    let u = f * f * (Vec3::splat(3.0) - 2.0 * f);
    let (ix, iy, iz) = (ix as i32, iy as i32, iz as i32);
    let c = |dx, dy, dz| hash3(ix + dx, iy + dy, iz + dz, seed);
    let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let x00 = l(c(0, 0, 0), c(1, 0, 0), u.x);
    let x10 = l(c(0, 1, 0), c(1, 1, 0), u.x);
    let x01 = l(c(0, 0, 1), c(1, 0, 1), u.x);
    let x11 = l(c(0, 1, 1), c(1, 1, 1), u.x);
    l(l(x00, x10, u.y), l(x01, x11, u.y), u.z)
}

/// Weathering baked into vertex colour: low-frequency tonal variation, dirt splash near the ground (strength
/// `dirt`), and darker vertical streaks. Multiplies existing colour; leaves alpha (AO) untouched.
pub fn weather(m: &mut Mesh, dirt: f32, seed: u32) {
    m.color_fn(&|p, n, c| {
        let low = 0.86 + 0.28 * vnoise(p * 0.45, seed);
        let mid = 0.93 + 0.14 * vnoise(p * 1.9, seed ^ 0x55);
        let streak = 1.0 - 0.14 * (vnoise(Vec3::new(p.x * 3.0 + p.z * 3.0, p.y * 0.12, 0.0), seed ^ 0x99) - 0.35).max(0.0) * 2.0 * (n.y.abs() < 0.5) as i32 as f32;
        let g = (1.0 - dirt * (1.0 - (p.y / 1.3).clamp(0.0, 1.0)).powi(2)).max(0.3);
        let k = low * mid * streak * g;
        [c[0] * k, c[1] * k, c[2] * (k * 0.97), c[3]]
    });
}

/// Every static kit piece (one instance each, default variants). Extended as modules are added.
pub fn all_pieces() -> Vec<Piece> {
    let mut v = vec![];
    v.push(arch::bunker(12.0, 8.0, Detail::High));
    v.push(arch::bunker(8.0, 6.0, Detail::High));
    v.push(arch::container_closed(0));
    v.push(arch::container_open(1));
    v.push(arch::watchtower(Detail::High));
    v.push(arch::hangar(Detail::High));
    let d = Detail::High;
    v.push(site::jersey(3.05, d));
    v.push(site::low_wall(false, d));
    v.push(site::low_wall(true, d));
    v.push(site::sandbag_berm(d));
    v.push(site::slab(8.0, 8.0, 4.0));
    v.push(site::landing_pad(12.0, d));
    v.push(site::fence_panel(d));
    v.push(site::gate(d));
    v.push(site::target_frame(0.9, d));
    v.push(site::bullet_trap(d));
    v.push(equip::light_pylon(d));
    v.push(equip::floodlight(d));
    v.push(equip::beacon(d));
    v.push(equip::radar(d));
    v.push(equip::antenna_tower(d));
    v.push(equip::fuel_tank(d));
    v.push(equip::generator(d));
    v.push(equip::pipe_run(d));
    v.push(equip::cable_reel(d));
    v.push(equip::flatbed_trailer(d));
    v
}

/// All multi-part assemblies (enemies, viewmodels, projectiles, debris) at the given detail.
pub fn all_assemblies(d: Detail) -> Vec<Assembly> {
    let mut v = vec![machines::drone(d), machines::walker(d), machines::turret(d)];
    v.extend(weapons::all(d));
    v
}
