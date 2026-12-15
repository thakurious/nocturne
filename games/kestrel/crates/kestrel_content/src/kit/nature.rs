//! kit::nature: boulders (faceted, strata-stepped), dead trees (procedural branching), dry shrub tufts, pebbles.
//! Tree growth follows the "attach children along the parent curve at u = (i+0.5+0.32 j)/count with golden-angle
//! azimuth, parent-transported frames, tapered radii" recipe from the procedural-tree-growth guide, without leaf cards.

use super::vnoise;
use crate::kit::Piece;
use crate::materials::MaterialKind as M;
use nocturne_procgen::meshkit::*;
use glam::{Quat, Vec2, Vec3};
use nocturne_core::{Rng, SurfaceKind};
use std::f32::consts::TAU;

pub struct Rock {
    pub name: String,
    pub mesh: Mesh,
    pub material: M,
    /// Inscribed box (centre, half) for a unit-scale rock, for the big-boulder collider.
    pub box_center: Vec3,
    pub box_half: Vec3,
}

/// Boulder variant 0..4, ~1 m radius at scale 1 (level scales uniformly 0.5..6).
pub fn rock(variant: usize, dt: Detail) -> Rock {
    let subdiv = match dt {
        Detail::High => 4,
        Detail::Medium => 3,
        Detail::Low => 2,
    };
    let mut rng = Rng::new(1000 + variant as u64 * 77);
    let base = icosphere(1.0, subdiv);
    // per-variant proportions and strata strength
    let (sx, sy, sz, strata, planes) = match variant % 5 {
        0 => (1.15, 0.8, 0.95, 0.07, 4),
        1 => (0.9, 1.1, 1.0, 0.04, 6),
        2 => (1.3, 0.6, 0.9, 0.09, 3),
        3 => (1.0, 0.9, 1.1, 0.05, 5),
        _ => (0.85, 1.25, 0.8, 0.06, 5),
    };
    let mut pl: Vec<(Vec3, f32)> = vec![];
    for _ in 0..planes {
        let n = rng.unit_sphere();
        pl.push((n, rng.range(0.62, 0.86)));
    }
    let seed = variant as u32 * 13 + 3;
    let mut m = base.clone();
    for i in 0..m.positions.len() {
        let mut p = Vec3::from_array(m.positions[i]);
        let dirp = p.normalize();
        let low = vnoise(dirp * 1.7 + Vec3::splat(seed as f32), seed) - 0.5;
        let mid = vnoise(dirp * 4.3 + Vec3::splat(seed as f32 * 0.7), seed ^ 1) - 0.5;
        let hi = vnoise(dirp * 11.0, seed ^ 2) - 0.5;
        let mut r = 1.0 + low * 0.45 + mid * 0.18 + hi * 0.05;
        // strata ledges
        let h = dirp.y * 3.4 + low * 2.0;
        let ledge = (h.fract() - 0.5).abs() * 2.0; // triangle wave
        r += (ledge - 0.5) * strata;
        p = dirp * r;
        // squash
        p = Vec3::new(p.x * sx, p.y * sy, p.z * sz);
        for (n, d) in &pl {
            let t = p.dot(*n) - d * sx.max(sz);
            if t > 0.0 {
                p -= *n * t;
            }
        }
        // flatten the bottom so it sits on the ground
        if p.y < -0.55 * sy {
            p.y = -0.55 * sy + (p.y + 0.55 * sy) * 0.05;
        }
        m.positions[i] = p.to_array();
    }
    m.shade_crease(if dt == Detail::Low { 70.0 } else { 52.0 });
    m.uv_box(0.5);
    m.fill_color([1.0; 4]);
    let seedf = seed as f32;
    m.color_fn(&|p, n, c| {
        let band = 0.9 + 0.1 * ((p.y * 7.0 + vnoise(p * 1.5, 9) * 3.0).sin());
        let top = 1.0 + 0.12 * n.y.max(0.0);
        let k = band * top * (0.9 + 0.2 * vnoise(p * 3.0 + Vec3::splat(seedf), 4));
        [c[0] * k, c[1] * k * 0.98, c[2] * k * 0.95, c[3]]
    });
    m.ao_ground(-0.6, 0.15, 0.6);
    if dt != Detail::Low {
        m.bake_ao(6, 0.9, 0.55);
    }
    let bb = m.bounds();
    let c = bb.center();
    let he = bb.half_extents();
    Rock { name: format!("boulder{variant}"), mesh: m, material: M::DesertRock, box_center: Vec3::new(c.x, c.y - he.y * 0.1, c.z), box_half: he * Vec3::new(0.62, 0.72, 0.62) }
}

/// Small rubble / pebble (≈ 0.5 m at scale 1), 80..300 triangles.
pub fn pebble(variant: usize) -> Mesh {
    let mut m = icosphere(0.5, if variant % 2 == 0 { 1 } else { 2 });
    let seed = 500 + variant as u32;
    for i in 0..m.positions.len() {
        let p = Vec3::from_array(m.positions[i]);
        let d = p.normalize();
        let r = 0.5 * (1.0 + (vnoise(d * 2.4, seed) - 0.5) * 0.6);
        m.positions[i] = (Vec3::new(d.x * 1.15, d.y * 0.7, d.z) * r).to_array();
    }
    m.shade_crease(55.0);
    m.uv_box(1.0);
    m.fill_color([1.0; 4]);
    m.ao_ground(-0.3, 0.0, 0.5);
    m
}

struct Grow<'a> {
    rng: &'a mut Rng,
    out: Mesh,
    sides: [usize; 4],
    droop: f32,
}

impl<'a> Grow<'a> {
    fn branch(&mut self, start: Vec3, dir: Vec3, len: f32, r0: f32, depth: usize, bend: f32) {
        let steps = (6 - depth).max(3) + 1;
        let mut pts = vec![start];
        let mut d = dir.normalize();
        let seg = len / steps as f32;
        for _ in 0..steps {
            let axis = self.rng.unit_sphere();
            let axis = (axis - d * d.dot(axis)).normalize_or_zero();
            let q = Quat::from_axis_angle(axis, self.rng.range(0.4, 1.0) * bend);
            d = (q * d + Vec3::new(0.0, -self.droop * 0.05, 0.0)).normalize();
            pts.push(*pts.last().unwrap() + d * seg);
        }
        let sides = self.sides[depth.min(3)];
        let r1 = r0 * 0.22;
        let rt = |t: f32| -> f32 { (1.0 - t * (1.0 - r1 / r0)) * (1.0 + 0.12 * (t * 9.0).sin()) };
        let t0 = (pts[1] - pts[0]).normalize();
        let a = if t0.y.abs() < 0.95 { Vec3::Y } else { Vec3::X };
        let b0 = (a - t0 * t0.dot(a)).normalize();
        let n0 = b0.cross(t0);
        let m = sweep(&circle_pts(r0, sides), &pts, n0, b0, &rt, true, 60.0);
        self.out.merge(&m);
        if depth >= 3 {
            return;
        }
        let count = match depth {
            0 => 6 + self.rng.index(4),
            1 => 3 + self.rng.index(3),
            _ => 2 + self.rng.index(2),
        };
        for i in 0..count {
            let j = self.rng.range(-1.0, 1.0);
            let u = ((i as f32 + 0.5 + 0.32 * j) / count as f32 * 0.8 + 0.18).clamp(0.12, 0.95);
            let fi = u * steps as f32;
            let k = (fi.floor() as usize).min(pts.len() - 2);
            let pos = pts[k].lerp(pts[k + 1], fi - k as f32);
            let tan = (pts[k + 1] - pts[k]).normalize();
            let helper = if tan.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
            let rad = tan.cross(helper).normalize();
            let az = 2.39996 * (i as f32 + depth as f32 * 1.7) + self.rng.range(-0.4, 0.4);
            let rot = Quat::from_axis_angle(tan, az);
            let polar = self.rng.range(0.5, 1.15);
            let dir2 = (tan * polar.cos() + (rot * rad) * polar.sin() + Vec3::Y * 0.15).normalize();
            let broken = self.rng.chance(0.25);
            let l2 = len * self.rng.range(0.42, 0.75) * (1.0 - u * 0.45) * if broken { 0.5 } else { 1.0 };
            self.branch(pos, dir2, l2, r0 * rt(u) * 0.62, depth + 1, bend * 1.15);
        }
    }
}

/// Dead desert tree variant 0..2. Trunk base at origin; heights 3.5 to 5.5 m.
pub fn dead_tree(variant: usize, dt: Detail) -> Piece {
    let mut rng = Rng::new(4242 + variant as u64 * 31);
    let sides = match dt {
        Detail::High => [9, 7, 5, 4],
        Detail::Medium => [7, 5, 4, 3],
        Detail::Low => [5, 4, 3, 3],
    };
    let mut g = Grow { rng: &mut rng, out: Mesh::default(), sides, droop: 0.7 };
    let (len, r0, bend) = match variant % 3 {
        0 => (3.8, 0.24, 0.22),
        1 => (2.6, 0.2, 0.42),
        _ => (3.0, 0.3, 0.18),
    };
    g.branch(Vec3::new(0.0, -0.1, 0.0), Vec3::new(0.06, 1.0, 0.03), len, r0, 0, bend);
    if variant % 3 == 1 {
        // multi-stem: two more leaders
        g.branch(Vec3::new(0.05, -0.1, 0.0), Vec3::new(0.7, 0.8, 0.2), len * 0.8, r0 * 0.8, 0, bend);
        g.branch(Vec3::new(-0.05, -0.1, 0.0), Vec3::new(-0.6, 0.9, -0.3), len * 0.7, r0 * 0.75, 0, bend);
    }
    // root flare
    for k in 0..5 {
        let a = TAU * k as f32 / 5.0 + 0.3;
        let dir = Vec3::new(a.cos(), -0.15, -a.sin());
        g.branch(Vec3::new(0.0, 0.3, 0.0), dir, 0.9 + 0.3 * (k % 2) as f32, r0 * 0.55, 3, 0.2);
    }
    let mut m = g.out;
    m.fill_color([1.0; 4]);
    m.color_fn(&|p, _, c| {
        let k = 0.8 + 0.35 * vnoise(p * 2.0, 6) * (0.6 + 0.4 * (p.y / 4.0).clamp(0.0, 1.0));
        [c[0] * k, c[1] * k, c[2] * k, 1.0]
    });
    m.ao_ground(0.0, 1.2, 0.5);
    let h = m.bounds().max.y;
    Piece::new(&format!("dead_tree{variant}"), SurfaceKind::Wood)
        .mesh("tree", m, M::DryBark)
        .col(Vec3::new(0.0, h * 0.35, 0.0), Vec3::new(r0 * 0.8, h * 0.35, r0 * 0.8))
}

/// Dry shrub: tuft of thin curved blades + woody twigs; vertex alpha = wind weight (0 at root, 1 at tips).
pub fn shrub(variant: usize, dt: Detail) -> Mesh {
    let mut rng = Rng::new(9100 + variant as u64 * 13);
    let blades = match dt {
        Detail::High => 90,
        Detail::Medium => 50,
        Detail::Low => 24,
    };
    let mut mb = Mb::new();
    let h0 = 0.55 + 0.2 * variant as f32;
    for i in 0..blades {
        let a = rng.f32() * TAU;
        let r0 = rng.range(0.0, 0.14);
        let base = Vec3::new(r0 * a.cos(), 0.0, -r0 * a.sin());
        let out = Vec3::new(a.cos(), 0.0, -a.sin());
        let h = h0 * rng.range(0.55, 1.15);
        let lean = rng.range(0.25, 0.85);
        let width = rng.range(0.014, 0.026);
        let side = Vec3::Y.cross(out).normalize();
        let tint = rng.range(0.75, 1.2);
        let col = [0.9 * tint, 0.78 * tint, 0.42 * tint];
        let n = 4;
        let pts: Vec<Vec3> = (0..=n)
            .map(|k| {
                let t = k as f32 / n as f32;
                base + out * (lean * h * t * t) + Vec3::Y * (h * (1.0 - 0.25 * t * t) * t)
            })
            .collect();
        let mut rows = vec![];
        for k in 0..=n {
            let t = k as f32 / n as f32;
            let w = width * (1.0 - t * 0.92);
            let nrm = (Vec3::Y * 0.8 + out * 0.2).normalize();
            let wind = t;
            let c = Vec2::new(0.0, t * h);
            let l = mb.v(pts[k] - side * w, nrm, Vec2::new(0.0, c.y));
            let r = mb.v(pts[k] + side * w, nrm, Vec2::new(0.05, c.y));
            mb.0.colors[l as usize] = [col[0], col[1], col[2], wind];
            mb.0.colors[r as usize] = [col[0], col[1], col[2], wind];
            rows.push((l, r));
        }
        for k in 0..n {
            let (l0, r0i) = rows[k];
            let (l1, r1) = rows[k + 1];
            mb.quad(l0, r0i, r1, l1);
            mb.quad(r0i, l0, l1, r1); // back face
        }
        let _ = i;
    }
    let mut m = mb.finish();
    // woody twigs at the crown
    if dt != Detail::Low {
        let mut tw = Part::with(dt);
        for k in 0..6 {
            let a = TAU * k as f32 / 6.0;
            tw.rod(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.22 * a.cos(), 0.28 + 0.05 * k as f32 % 0.1, -0.22 * a.sin()), 0.008, 5);
        }
        let mut t = tw.finish();
        t.fill_color([0.35, 0.27, 0.2, 0.15]);
        m.merge(&t);
    }
    m
}
