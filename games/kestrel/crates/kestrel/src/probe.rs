//! Kestrel adapter from `nocturne_procgen::LevelDesc` to the generic `nocturne_gameplay::probe::StaticProbe`. The
//! engine probe owns the ray/OBB test and weapon penetration maths; Kestrel only knows how to gather a level's static
//! colliders and terrain heightfield.

use glam::Vec3;
use nocturne_core::Obb;
use nocturne_procgen::LevelDesc;

#[allow(unused_imports)]
pub use nocturne_gameplay::probe::{ray_obb, wall_penetration};

/// Distance probe over Kestrel's static level colliders plus terrain.
#[derive(Clone, Debug)]
pub struct StaticProbe(nocturne_gameplay::probe::StaticProbe);

#[allow(dead_code)]
impl StaticProbe {
    /// Build a probe from a generated level (kept for the shell's existing `StaticProbe::new(&level)` call sites).
    pub fn new(level: &LevelDesc) -> Self {
        Self::from_level(level)
    }

    /// Build a probe from a generated level's static colliders and heightfield.
    pub fn from_level(level: &LevelDesc) -> Self {
        let obbs: Vec<Obb> = level.statics.iter().flat_map(|s| s.colliders.iter().copied()).collect();
        Self(nocturne_gameplay::probe::StaticProbe::from_geometry(obbs, Some(level.heightfield.clone())))
    }

    /// An empty probe with no colliders and no terrain.
    pub fn empty() -> Self {
        Self(nocturne_gameplay::probe::StaticProbe::empty())
    }

    /// The underlying engine probe (for generic gameplay rigs such as `SpringArmCamera`).
    pub fn geometry(&self) -> &nocturne_gameplay::probe::StaticProbe {
        &self.0
    }

    /// Distance to the first solid along the ray (up to `max`), or None.
    pub fn distance(&self, o: Vec3, d: Vec3, max: f32) -> Option<f32> {
        self.0.distance(o, d, max)
    }

    /// Penetration 0..1 of a weapon `length` long held along `dir` from `eye`.
    pub fn penetration(&self, eye: Vec3, dir: Vec3, length: f32) -> f32 {
        self.0.penetration(eye, dir, length)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapter_wraps_engine_probe_methods() {
        let p = StaticProbe::empty();
        assert!(p.geometry().is_empty());
        assert!(p.distance(Vec3::ZERO, Vec3::NEG_Z, 50.0).is_none());
        assert_eq!(p.penetration(Vec3::new(0.0, 1.0, 0.0), Vec3::NEG_Z, 0.9), 0.0);
        let wall = Obb::axis_aligned(Vec3::new(0.0, 0.0, -3.0), Vec3::new(2.0, 2.0, 0.5));
        let t = ray_obb(Vec3::ZERO, Vec3::NEG_Z, &wall, 10.0).unwrap();
        assert!((t - 2.5).abs() < 1e-4);
        assert_eq!(wall_penetration(2.0, 0.9), 0.0);
    }
}
