//! Named camera views (eye + target + fov), used by `--capture <view>` and `--list-views`.
//! Guide: `named-camera-views--starknightt-ink-flight`: a table of descriptive shot names, each with an explicit lens,
//! orientation derived from eye/target, unknown names change nothing. `--capture` also resets temporal history per cut.

use glam::Vec3;
use nocturne_render::Camera;

#[derive(Clone, Copy, Debug)]
pub struct View {
    pub name: &'static str,
    pub eye: Vec3,
    pub target: Vec3,
    pub fov_deg: f32,
    // Read by the catalog tests and kept as the description shown by tooling.
    #[allow(dead_code)]
    pub about: &'static str,
}

pub const VIEWS: &[View] = &[
    View { name: "overview", eye: Vec3::new(0.0, 4.5, 10.0), target: Vec3::new(2.0, 1.0, -6.0), fov_deg: 65.0, about: "start position looking over the whole range" },
    View { name: "materials", eye: Vec3::new(0.0, 5.2, -2.0), target: Vec3::new(0.0, 0.4, -8.0), fov_deg: 55.0, about: "roughness x metallic sphere grid from above" },
    View { name: "lights", eye: Vec3::new(-13.0, 3.0, -2.0), target: Vec3::new(0.0, 1.2, -8.0), fov_deg: 70.0, about: "the coloured point/spot light ring at the grid" },
    View { name: "terrain", eye: Vec3::new(10.0, 5.0, -2.0), target: Vec3::new(20.0, 1.0, -16.0), fov_deg: 60.0, about: "three-layer triplanar terrain mound" },
    View { name: "pillars", eye: Vec3::new(0.0, 1.7, 4.0), target: Vec3::new(3.0, 5.0, -18.0), fov_deg: 70.0, about: "tall pillars (shadow test)" },
    View { name: "field", eye: Vec3::new(-24.0, 3.0, -10.0), target: Vec3::new(-45.0, 0.0, -45.0), fov_deg: 65.0, about: "5,000 instanced cubes" },
    View { name: "viewmodel", eye: Vec3::new(4.0, 1.7, 6.0), target: Vec3::new(4.0, 1.5, -6.0), fov_deg: 75.0, about: "first-person weapon next to world geometry" },
    View { name: "orbit", eye: Vec3::new(-4.0, 2.0, 9.0), target: Vec3::new(-8.0, 1.0, 4.0), fov_deg: 60.0, about: "the orbiting object (velocity)" },
    View { name: "sunset", eye: Vec3::new(0.0, 1.5, 8.0), target: Vec3::new(-6.0, 3.0, -10.0), fov_deg: 75.0, about: "low sun toward the horizon" },
];

pub fn find(name: &str) -> Option<&'static View> {
    VIEWS.iter().find(|v| v.name == name)
}

impl View {
    /// Camera for this view. Rejects coincident eye/target (returns None).
    pub fn camera(&self) -> Option<Camera> {
        if (self.target - self.eye).length_squared() < 1e-6 {
            return None;
        }
        Some(Camera::look_at(self.eye, self.target, self.fov_deg.to_radians()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn target_lands_on_forward_axis() {
        for v in VIEWS {
            let c = v.camera().unwrap();
            let d = (v.target - v.eye).normalize();
            assert!(c.forward().dot(d) > 0.9999, "{}", v.name);
        }
        assert!(find("nope").is_none());
    }
    #[test]
    fn names_are_unique() {
        for (i, a) in VIEWS.iter().enumerate() {
            for b in &VIEWS[i + 1..] {
                assert_ne!(a.name, b.name);
            }
        }
    }
}
