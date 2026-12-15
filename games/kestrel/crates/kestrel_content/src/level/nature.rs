//! level::nature: boulders, rubble, pebbles, dead trees and shrubs placed with `scatter::poisson_disc_excluding`.
//! Density rises toward the cliffs and around a few seeded outcrops; nothing lands on pads, roads or building zones.

use super::builder::*;
use super::world::{FENCE_R, RING_R};
use crate::kit::{nature as nk, vnoise};
use crate::materials::MaterialKind;
use nocturne_procgen::meshkit::Detail;
use nocturne_procgen::scatter::{self, Exclusion};
use nocturne_procgen::terrain::FlatPad;
use crate::types::*;
use glam::{Quat, Vec2, Vec3};
use nocturne_core::{Obb, Rng, SurfaceKind, Transform};
use std::f32::consts::TAU;

/// Keep-out zones shared by every scatter pass (and exposed for tests).
pub fn keepout() -> Vec<Exclusion> {
    let c = |x: f32, z: f32, r: f32| Exclusion::Circle { center: Vec2::new(x, z), radius: r };
    let r = |x: f32, z: f32, hx: f32, hz: f32| Exclusion::Rect { center: Vec2::new(x, z), half: Vec2::new(hx, hz), angle: 0.0 };
    vec![
        r(4.0, 12.0, 30.0, 25.0),    // yard + toybox
        c(-42.0, 8.0, 14.0),         // landing pad
        c(0.0, -38.0, 11.0),         // bunkers
        c(-23.0, -34.0, 9.0),
        c(24.0, -35.0, 9.0),
        r(0.0, -28.0, 24.0, 6.0),    // walls + jersey line
        c(-32.0, -66.0, 10.0),       // radar
        c(45.0, -68.0, 8.0),         // antenna
        r(62.0, -12.0, 26.0, 17.0),  // containers
        r(-61.0, -26.0, 12.0, 60.0), // range
        r(-16.0, 58.0, 14.0, 11.0),  // hangar
        r(28.0, 54.0, 15.0, 16.0),   // tanks, generators
        r(-40.0, 40.0, 8.0, 5.0),    // trailer
        c(0.0, 101.0, 14.0),         // gate
        r(0.0, 64.0, 4.5, 28.0),     // spurs
        r(14.0, -53.0, 4.5, 40.0),
        r(62.0, 14.0, 30.0, 4.5),
        c(69.3, -69.3, 9.0),         // towers
        c(-69.3, -69.3, 9.0),
        c(-69.3, 69.3, 9.0),
    ]
}

fn blocked(zones: &[Exclusion], p: Vec2) -> bool {
    let r = p.length();
    if r > FENCE_R - 3.0 {
        return true;
    }
    if (r - RING_R).abs() < 6.5 {
        return true;
    }
    scatter::excluded(zones, p, 2.0)
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn populate(b: &mut Builder, rng: &mut Rng, _pads: &[FlatPad]) -> Vec<ScatterBatch> {
    let zones = keepout();
    let rock_mat = mat_index(MaterialKind::DesertRock);
    // ---- meshes: big boulders (High with LODs), rubble (Low), pebbles, shrubs
    let mut rocks = vec![];
    for v in 0..5 {
        let hi = nk::rock(v, Detail::High);
        let mi = b.add_mesh(&format!("boulder{v}"), hi.mesh.clone());
        b.add_mesh(&format!("boulder{v}#lod1"), nk::rock(v, Detail::Medium).mesh);
        b.add_mesh(&format!("boulder{v}#lod2"), nk::rock(v, Detail::Low).mesh);
        rocks.push((mi, hi));
    }
    let rubble_mesh: Vec<usize> = (0..5).map(|v| b.add_mesh(&format!("rubble{v}"), nk::rock(v, Detail::Low).mesh)).collect();
    let pebble_mesh: Vec<usize> = (0..3).map(|v| b.add_mesh(&format!("pebble{v}"), nk::pebble(v))).collect();
    let shrub_mesh: Vec<usize> = (0..3)
        .map(|v| {
            let hi = nk::shrub(v, Detail::High);
            let mi = b.add_mesh(&format!("shrub{v}"), hi);
            b.add_mesh(&format!("shrub{v}#lod1"), nk::shrub(v, Detail::Medium));
            b.add_mesh(&format!("shrub{v}#lod2"), nk::shrub(v, Detail::Low));
            mi
        })
        .collect();
    // outcrops: a handful of seeded centres in the outer part of the basin
    let mut outcrops = vec![];
    for _ in 0..7 {
        let a = rng.f32() * TAU;
        let r = rng.range(60.0, 118.0);
        outcrops.push(Vec2::new(r * a.cos(), r * a.sin()));
    }
    let outcrop = |p: Vec2| -> f32 { outcrops.iter().map(|c| (-(p.distance(*c) / 16.0).powi(2)).exp()).fold(0.0, f32::max) };
    let cliff = |p: Vec2| -> f32 { smoothstep(70.0, 122.0, p.length()) };
    let m = 124.0;
    let (mn, mx) = (Vec2::splat(-m), Vec2::splat(m));

    // ---- boulders
    let pts = scatter::poisson_disc(
        rng,
        mn,
        mx,
        &|p| {
            if blocked(&zones, p) {
                return None;
            }
            let d = 0.12 + 0.55 * cliff(p) + 0.9 * outcrop(p) + 0.18 * vnoise(Vec3::new(p.x * 0.04, 0.0, p.y * 0.04), 3);
            Some(15.0 / d.min(1.6).sqrt())
        },
        700,
    );
    let mut small: Vec<Vec<Transform>> = vec![vec![]; 5];
    let mut nbig = 0;
    let mut big_circles: Vec<Exclusion> = vec![];
    for p in &pts {
        let k = rng.index(5);
        let size = {
            let u = rng.f32();
            let boost = 0.6 * outcrop(*p) + 0.4 * cliff(*p);
            if u < 0.55 - boost * 0.3 { rng.range(0.5, 1.3) } else if u < 0.88 - boost * 0.2 { rng.range(1.5, 3.0) } else { rng.range(3.5, 6.0) }
        };
        let y = b.ground(p.x, p.y);
        let yaw = rng.f32() * TAU;
        let rot = Quat::from_rotation_y(yaw);
        if size < 1.45 {
            small[k].push(Transform { pos: Vec3::new(p.x, y - 0.08 * size, p.y), rot, scale: Vec3::splat(size) });
        } else {
            nbig += 1;
            if nbig > 70 {
                continue;
            }
            big_circles.push(Exclusion::Circle { center: *p, radius: size * 1.0 });
            let (mi, r) = &rocks[k];
            let pos = Vec3::new(p.x, y - 0.12 * size, p.y);
            let mut c = pos + rot * (r.box_center * size);
            let mut half = r.box_half * size;
            // never let the buried part of the box dig deeper than 0.6 m below the lowest terrain under it
            let gmin = [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0), (0.0, 0.0)].iter().map(|&(sx, sz)| b.ground(p.x + sx * half.x * 0.7, p.y + sz * half.z * 0.7)).fold(f32::MAX, f32::min);
            let (top, bot) = (c.y + half.y, (c.y - half.y).max(gmin - 0.6));
            c.y = (top + bot) * 0.5;
            half.y = ((top - bot) * 0.5).max(0.3);
            let col = Obb::new(c, half, rot);
            b.statics.push(StaticProp { mesh: *mi, material: rock_mat, transform: Transform { pos, rot, scale: Vec3::splat(size) }, colliders: vec![col], surface: SurfaceKind::Rock, casts_shadow: true, is_terrain: false });
        }
        // rubble apron around large rocks
        if size > 2.5 {
            for _ in 0..4 {
                let off = rng.in_circle() * size * 1.1;
                let q = *p + off;
                if !blocked(&zones, q) {
                    small[rng.index(5)].push(Transform { pos: Vec3::new(q.x, b.ground(q.x, q.y) - 0.04, q.y), rot: Quat::from_rotation_y(rng.f32() * TAU), scale: Vec3::splat(rng.range(0.4, 0.9)) });
                }
            }
        }
    }
    let mut out = vec![];
    for (k, t) in small.into_iter().enumerate() {
        if !t.is_empty() {
            out.push(ScatterBatch { mesh: rubble_mesh[k], material: rock_mat, transforms: t, casts_shadow: true, wind: false });
        }
    }

    // ---- pebbles (thousands): two Poisson passes with different densities
    let mut pp = vec![];
    for (base_r, cap) in [(1.15f32, 4200usize), (1.5, 3000), (2.0, 3000)] {
        pp.extend(scatter::poisson_disc(
            rng,
            mn,
            mx,
            &|p| {
                if blocked(&zones, p) {
                    return None;
                }
                let d = 0.25 + 0.7 * cliff(p) + 0.6 * outcrop(p);
                Some(base_r / d.min(1.5).sqrt())
            },
            cap,
        ));
    }
    let mut peb: Vec<Vec<Transform>> = vec![vec![]; 3];
    for p in &pp {
        let s = rng.range(0.12, 0.5);
        peb[rng.index(3)].push(Transform { pos: Vec3::new(p.x, b.ground(p.x, p.y) - 0.015, p.y), rot: Quat::from_euler(glam::EulerRot::YXZ, rng.f32() * TAU, rng.range(-0.3, 0.3), rng.range(-0.3, 0.3)), scale: Vec3::splat(s) });
    }
    for (k, t) in peb.into_iter().enumerate() {
        out.push(ScatterBatch { mesh: pebble_mesh[k], material: rock_mat, transforms: t, casts_shadow: false, wind: false });
    }

    // ---- shrubs (wind-swayed)
    let sp = scatter::poisson_disc(
        rng,
        mn,
        mx,
        &|p| {
            if blocked(&zones, p) {
                return None;
            }
            let wet = vnoise(Vec3::new(p.x * 0.03, 0.0, p.y * 0.03), 11);
            Some(7.5 / (0.2 + 0.8 * wet).sqrt())
        },
        420,
    );
    let mut sh: Vec<Vec<Transform>> = vec![vec![]; 3];
    for p in &sp {
        sh[rng.index(3)].push(Transform { pos: Vec3::new(p.x, b.ground(p.x, p.y) - 0.02, p.y), rot: Quat::from_rotation_y(rng.f32() * TAU), scale: Vec3::splat(rng.range(0.7, 1.6)) });
    }
    for (k, t) in sh.into_iter().enumerate() {
        out.push(ScatterBatch { mesh: shrub_mesh[k], material: mat_index(MaterialKind::DryFoliage), transforms: t, casts_shadow: false, wind: true });
    }

    // ---- dead trees (static, trunk collider); keep clear of the big boulders
    let mut tzones = zones.clone();
    tzones.extend(big_circles);
    let tp = scatter::poisson_disc(
        rng,
        mn,
        mx,
        &|p| if blocked(&tzones, p) { None } else { Some(26.0 / (0.3 + 0.7 * cliff(p) + 0.4 * outcrop(p)).sqrt()) },
        26,
    );
    for (i, p) in tp.iter().enumerate() {
        let v = i % 3;
        let key = b.piece(&format!("dead_tree{v}"), &move |d| nk::dead_tree(v, d));
        let s = rng.range(0.85, 1.3);
        b.place(&key, Vec3::new(p.x, b.ground(p.x, p.y), p.y), rng.f32() * TAU, s);
    }
    out
}
