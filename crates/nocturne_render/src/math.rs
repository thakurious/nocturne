//! Thin wrappers over glam 0.34's camera module (its old `Mat4::look_at_rh`-style constructors moved).
//! All matrices follow the engine convention: right-handed, +Y up, view looks down -Z, clip z in [0,1].

use glam::{Mat4, Vec3};

pub fn look_at_rh(eye: Vec3, center: Vec3, up: Vec3) -> Mat4 {
    glam::camera::rh::view::look_at_mat4(eye, center, up)
}

/// Reverse-Z infinite perspective: near plane -> depth 1, infinity -> depth 0. Y-up NDC.
pub fn perspective_infinite_reverse_rh(fov_y: f32, aspect: f32, near: f32) -> Mat4 {
    glam::camera::rh::proj::directx::perspective_infinite_reverse(fov_y, aspect, near)
}

/// Orthographic, z in [0,1] (near -> 0, far -> 1).
pub fn orthographic_rh(left: f32, right: f32, bottom: f32, top: f32, near: f32, far: f32) -> Mat4 {
    glam::camera::rh::proj::directx::orthographic(left, right, bottom, top, near, far)
}
