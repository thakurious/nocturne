//! Fly camera (free-camera override). Guide: `free-camera-override--amirmushichge-worm-rider`: the free camera is the
//! last writer of the view pose; if the vertical axis aligns with up we clamp pitch so the right vector never flips.

use crate::input::Input;
use glam::{Quat, Vec3};
use nocturne_render::Camera;
use winit::keyboard::KeyCode;

pub struct FlyCamera {
    pub pos: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub fov_deg: f32,
    pub speed: f32,
    pub sensitivity: f32,
}

impl FlyCamera {
    pub fn from_camera(c: &Camera) -> Self {
        let f = c.forward();
        Self { pos: c.pos, yaw: (-f.x).atan2(-f.z), pitch: f.y.clamp(-1.0, 1.0).asin(), fov_deg: c.fov_y.to_degrees(), speed: 6.0, sensitivity: 0.0022 }
    }

    pub fn rotation(&self) -> Quat {
        Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(self.pitch)
    }

    pub fn update(&mut self, input: &Input, dt: f32) {
        if input.mouse_grabbed {
            self.yaw -= input.mouse_delta.0 as f32 * self.sensitivity;
            self.pitch = (self.pitch - input.mouse_delta.1 as f32 * self.sensitivity).clamp(-1.55, 1.55);
        }
        let rot = self.rotation();
        let fwd = rot * Vec3::NEG_Z;
        let right = rot * Vec3::X;
        let mut v = Vec3::ZERO;
        if input.is_down(KeyCode::KeyW) { v += fwd; }
        if input.is_down(KeyCode::KeyS) { v -= fwd; }
        if input.is_down(KeyCode::KeyD) { v += right; }
        if input.is_down(KeyCode::KeyA) { v -= right; }
        if input.is_down(KeyCode::Space) { v += Vec3::Y; }
        if input.is_down(KeyCode::ControlLeft) { v -= Vec3::Y; }
        let fast = if input.is_down(KeyCode::ShiftLeft) { 4.0 } else { 1.0 };
        self.pos += v.normalize_or_zero() * self.speed * fast * dt;
    }

    pub fn camera(&self) -> Camera {
        Camera::new(self.pos, self.rotation(), self.fov_deg.to_radians())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn from_camera_roundtrip() {
        let c = Camera::look_at(Vec3::new(1.0, 2.0, 3.0), Vec3::new(-4.0, 1.0, -9.0), 1.0);
        let f = FlyCamera::from_camera(&c).camera();
        assert!(f.forward().dot(c.forward()) > 0.9999);
    }
}
