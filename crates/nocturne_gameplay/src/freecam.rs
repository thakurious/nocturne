//! Free camera: a fly camera that overrides the main view while the sim keeps running (so a scene or machine can be
//! inspected mid-fight). Guide: `free-camera-override--amirmushichge-worm-rider` (the free camera is the last writer of
//! the view pose; clamp pitch so the right vector never flips).

use glam::{Quat, Vec3};
use nocturne_render::Camera;

pub struct FreeCam {
    pub pos: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub fov_deg: f32,
    pub speed: f32,
}

#[derive(Clone, Copy, Default)]
pub struct FlyInput {
    /// x right, y up, z forward, each -1..1.
    pub axis: Vec3,
    pub fast: bool,
    pub look: glam::Vec2,
}

impl FreeCam {
    pub fn from_camera(c: &Camera) -> Self {
        let f = c.forward();
        Self { pos: c.pos, yaw: f.x.atan2(-f.z), pitch: f.y.clamp(-1.0, 1.0).asin(), fov_deg: c.fov_y.to_degrees(), speed: 6.0 }
    }
    pub fn rotation(&self) -> Quat {
        crate::interp::camera_rot(self.yaw, self.pitch, 0.0)
    }
    pub fn update(&mut self, inp: FlyInput, dt: f32) {
        self.yaw = crate::interp::wrap_pi(self.yaw + inp.look.x);
        self.pitch = (self.pitch + inp.look.y).clamp(-1.55, 1.55);
        let rot = self.rotation();
        let v = rot * Vec3::new(inp.axis.x, 0.0, -inp.axis.z) + Vec3::Y * inp.axis.y;
        self.pos += v.normalize_or_zero() * self.speed * if inp.fast { 4.0 } else { 1.0 } * dt;
    }
    pub fn camera(&self) -> Camera {
        Camera::new(self.pos, self.rotation(), self.fov_deg.to_radians())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn from_camera_roundtrip_and_forward_motion() {
        let c = Camera::look_at(Vec3::new(1.0, 2.0, 3.0), Vec3::new(-4.0, 1.0, -9.0), 1.0);
        let mut f = FreeCam::from_camera(&c);
        assert!(f.camera().forward().dot(c.forward()) > 0.9999);
        let before = f.pos;
        f.update(FlyInput { axis: Vec3::new(0.0, 0.0, 1.0), ..Default::default() }, 1.0);
        assert!((f.pos - before).normalize().dot(c.forward()) > 0.999, "W moves along the view direction");
    }
}
