//! Wall probe for the first-person weapon: how far in front of the eye is solid geometry, so the weapon can be lowered and
//! tilted when the player stands against a wall (a 1.17 m rifle otherwise visibly pokes through it; the viewmodel's
//! compressed depth range only hides the clipping, it does not make the pose believable).
//!
//! Brief: `docs/references/gameplay-ai-feel-level.md` 3.2 item 8 (sphere cast of r = 0.10 m along the view for the weapon
//! length, penetration = depth / length, spring-smoothed with a 2 cm dead band). The snapshot carries no geometry, so the
//! shell tests the level's static colliders (world-space boxes) and the terrain itself. Dynamic props are not probed.

use glam::{Quat, Vec3};
use nocturne_core::{Heightfield, Obb};

pub struct StaticProbe {
    obbs: Vec<Obb>,
    radii: Vec<f32>,
    hf: Heightfield,
}

/// Ray vs oriented box by transforming the ray into the box frame (slab test). Returns the entry distance.
pub fn ray_obb(o: Vec3, d: Vec3, b: &Obb, max: f32) -> Option<f32> {
    let inv = Quat::from_xyzw(b.rot.x, b.rot.y, b.rot.z, b.rot.w).inverse();
    let (lo, ld) = (inv * (o - b.center), inv * d);
    let (mut t0, mut t1) = (0.0f32, max);
    for k in 0..3 {
        if ld[k].abs() < 1e-8 {
            if lo[k].abs() > b.half[k] {
                return None;
            }
        } else {
            let (mut a, mut c) = ((-b.half[k] - lo[k]) / ld[k], (b.half[k] - lo[k]) / ld[k]);
            if a > c {
                std::mem::swap(&mut a, &mut c);
            }
            t0 = t0.max(a);
            t1 = t1.min(c);
            if t0 > t1 {
                return None;
            }
        }
    }
    Some(t0)
}

impl StaticProbe {
    pub fn new(level: &nocturne_procgen::LevelDesc) -> Self {
        let obbs: Vec<Obb> = level.statics.iter().flat_map(|s| s.colliders.iter().copied()).collect();
        let radii = obbs.iter().map(|b| b.half.length()).collect();
        Self { obbs, radii, hf: level.heightfield.clone() }
    }

    /// Distance to the first solid along the ray (up to `max`), or None.
    pub fn distance(&self, o: Vec3, d: Vec3, max: f32) -> Option<f32> {
        let mut best: Option<f32> = None;
        for (b, r) in self.obbs.iter().zip(&self.radii) {
            if (b.center - o).length_squared() > (r + max) * (r + max) {
                continue;
            }
            if let Some(t) = ray_obb(o, d, b, best.unwrap_or(max)) {
                best = Some(best.map_or(t, |x: f32| x.min(t)));
            }
        }
        let mut t = 0.05;
        while t < best.unwrap_or(max) {
            let p = o + d * t;
            if p.y < self.hf.height_at(p.x, p.z) {
                best = Some(t);
                break;
            }
            t += 0.08;
        }
        best
    }

    /// Penetration 0..1 of a weapon `length` long held along `dir` from `eye`: five rays on a 10 cm ring approximate the sphere.
    pub fn penetration(&self, eye: Vec3, dir: Vec3, length: f32) -> f32 {
        let right = dir.cross(Vec3::Y).normalize_or_zero();
        let up = right.cross(dir).normalize_or_zero();
        let mut nearest = length;
        for off in [Vec3::ZERO, right * 0.1, -right * 0.1, up * 0.1, -up * 0.1] {
            if let Some(t) = self.distance(eye + off, dir, length) {
                nearest = nearest.min(t);
            }
        }
        wall_penetration(nearest, length)
    }
}

/// Penetration from a hit distance: 0 beyond the dead band (2 cm), 1 when the wall touches the eye.
pub fn wall_penetration(hit_distance: f32, length: f32) -> f32 {
    ((length - hit_distance - 0.02).max(0.0) / length.max(0.1)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ray_hits_a_rotated_box_and_misses_beside_it() {
        let b = Obb::new(Vec3::new(0.0, 0.0, -5.0), Vec3::new(1.0, 1.0, 0.5), Quat::from_rotation_y(0.0));
        let t = ray_obb(Vec3::ZERO, Vec3::NEG_Z, &b, 20.0).unwrap();
        assert!((t - 4.5).abs() < 1e-4, "{t}");
        assert!(ray_obb(Vec3::new(3.0, 0.0, 0.0), Vec3::NEG_Z, &b, 20.0).is_none());
        let r = Obb::new(Vec3::new(0.0, 0.0, -5.0), Vec3::new(1.0, 1.0, 0.1), Quat::from_rotation_y(std::f32::consts::FRAC_PI_2));
        // rotated 90 degrees about Y: the thin side now faces +-X, so the ray along -Z passes through the 1.0 half-length direction
        let t2 = ray_obb(Vec3::ZERO, Vec3::NEG_Z, &r, 20.0).unwrap();
        assert!((t2 - 4.0).abs() < 1e-3, "{t2}");
        assert!(ray_obb(Vec3::ZERO, Vec3::NEG_Z, &b, 3.0).is_none(), "beyond max");
    }

    #[test]
    fn penetration_has_a_dead_band_and_saturates() {
        assert_eq!(wall_penetration(2.0, 0.9), 0.0);
        assert_eq!(wall_penetration(0.88, 0.9), 0.0, "inside the 2 cm band");
        assert!((wall_penetration(0.45, 0.9) - 0.4778).abs() < 0.01);
        assert!((wall_penetration(0.0, 0.9) - 0.9778).abs() < 1e-3, "touching: nearly 1");
    }
}
