//! Static geometry probing: how far along a ray is solid geometry, and how far a held object intrudes into a wall.
//! Used by first-person weapons (lower and tilt the weapon near walls instead of poking through them), spring-arm
//! cameras (pull the camera in front of walls) and any gameplay code that needs a cheap ray probe without a physics
//! world.
//!
//! Brief: `docs/references/gameplay-ai-feel-level.md` 3.2 item 8 (sphere cast of r = 0.10 m along the view for the weapon
//! length, penetration = depth / length, spring-smoothed with a 2 cm dead band). The probe tests world-space oriented
//! boxes and an optional terrain heightfield; dynamic props are not probed.

use glam::{Quat, Vec3};
use nocturne_core::{Heightfield, Obb};

#[derive(Clone, Debug, Default)]
pub struct StaticProbe {
    obbs: Vec<Obb>,
    radii: Vec<f32>,
    hf: Option<Heightfield>,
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
    /// A probe with no geometry at all (every ray misses).
    pub fn empty() -> Self {
        Self::default()
    }

    /// Build a probe from world-space oriented boxes and an optional terrain heightfield.
    pub fn from_geometry(obbs: Vec<Obb>, heightfield: Option<Heightfield>) -> Self {
        let radii = obbs.iter().map(|b| b.half.length()).collect();
        Self { obbs, radii, hf: heightfield }
    }

    /// Number of oriented boxes in the probe.
    pub fn len(&self) -> usize {
        self.obbs.len()
    }

    /// True when the probe has neither boxes nor a heightfield.
    pub fn is_empty(&self) -> bool {
        self.obbs.is_empty() && self.hf.is_none()
    }

    /// Distance to the first solid along the ray (up to `max`), or None.
    pub fn distance(&self, o: Vec3, d: Vec3, max: f32) -> Option<f32> {
        if !(max > 0.0) || !max.is_finite() {
            return None;
        }
        let mut best: Option<f32> = None;
        for (b, r) in self.obbs.iter().zip(&self.radii) {
            if (b.center - o).length_squared() > (r + max) * (r + max) {
                continue;
            }
            if let Some(t) = ray_obb(o, d, b, best.unwrap_or(max)) {
                best = Some(best.map_or(t, |x: f32| x.min(t)));
            }
        }
        if let Some(hf) = &self.hf {
            let mut t = 0.05;
            while t < best.unwrap_or(max) {
                let p = o + d * t;
                if p.y < hf.height_at(p.x, p.z) {
                    best = Some(t);
                    break;
                }
                t += 0.08;
            }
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

    #[test]
    fn empty_probe_never_hits() {
        let p = StaticProbe::empty();
        assert!(p.is_empty() && p.len() == 0);
        assert!(p.distance(Vec3::ZERO, Vec3::NEG_Z, 100.0).is_none());
        assert_eq!(p.penetration(Vec3::new(0.0, 1.0, 0.0), Vec3::NEG_Z, 0.9), 0.0);
    }

    #[test]
    fn geometry_probe_uses_obbs_and_optional_heightfield() {
        let wall = Obb::axis_aligned(Vec3::new(0.0, 0.0, 3.0), Vec3::new(2.0, 2.0, 0.2));
        let with_hf = StaticProbe::from_geometry(vec![wall], Some(Heightfield::new_flat(4, 4, 1.0, Vec3::new(-2.0, 0.0, -2.0))));
        let hit = with_hf.distance(Vec3::ZERO, Vec3::Z, 10.0).unwrap();
        assert!((hit - 2.8).abs() < 1e-4, "wall face at z=2.8, got {hit}");
        let ground = with_hf.distance(Vec3::new(0.0, 1.0, 0.0), Vec3::NEG_Y, 10.0).unwrap();
        assert!(ground > 0.9 && ground < 1.2, "terrain hit {ground}");
        let without_hf = StaticProbe::from_geometry(vec![wall], None);
        assert!(without_hf.distance(Vec3::new(0.0, 1.0, 0.0), Vec3::NEG_Y, 10.0).is_none());
        // Degenerate queries never panic.
        assert!(with_hf.distance(Vec3::ZERO, Vec3::Z, 0.0).is_none());
        assert!(with_hf.distance(Vec3::ZERO, Vec3::Z, f32::NAN).is_none());
    }
}
