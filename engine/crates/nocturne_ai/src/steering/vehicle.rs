//! Vector abstraction shared by 2D (walkers, XZ plane) and 3D (drones) steering, plus the
//! vehicle-style kinematic integrator (max speed, max acceleration, max turn rate).

use glam::{Quat, Vec2, Vec3};
use std::ops::{Add, Mul, Neg, Sub};

pub trait Vector: Copy + Add<Output = Self> + Sub<Output = Self> + Mul<f32, Output = Self> + Neg<Output = Self> + PartialEq {
    const ZERO: Self;
    fn dot(self, o: Self) -> f32;
    fn length_squared(self) -> f32 {
        self.dot(self)
    }
    fn length(self) -> f32 {
        self.length_squared().sqrt()
    }
    fn normalize_or_zero(self) -> Self {
        let l = self.length();
        if l > 1e-9 {
            self * (1.0 / l)
        } else {
            Self::ZERO
        }
    }
    fn clamp_length_max(self, m: f32) -> Self {
        let l2 = self.length_squared();
        if l2 > m * m && l2 > 0.0 {
            self * (m / l2.sqrt())
        } else {
            self
        }
    }
    /// Rotate unit vector `self` toward unit vector `target` by at most `max_angle` radians.
    fn turn_toward(self, target: Self, max_angle: f32) -> Self;
}

impl Vector for Vec2 {
    const ZERO: Self = Vec2::ZERO;
    fn dot(self, o: Self) -> f32 {
        Vec2::dot(self, o)
    }
    fn turn_toward(self, target: Self, max_angle: f32) -> Self {
        let a = self.y.atan2(self.x);
        let b = target.y.atan2(target.x);
        let mut d = b - a;
        while d > std::f32::consts::PI {
            d -= std::f32::consts::TAU;
        }
        while d < -std::f32::consts::PI {
            d += std::f32::consts::TAU;
        }
        let d = d.clamp(-max_angle, max_angle);
        Vec2::new((a + d).cos(), (a + d).sin())
    }
}

impl Vector for Vec3 {
    const ZERO: Self = Vec3::ZERO;
    fn dot(self, o: Self) -> f32 {
        Vec3::dot(self, o)
    }
    fn turn_toward(self, target: Self, max_angle: f32) -> Self {
        let c = self.dot(target).clamp(-1.0, 1.0);
        let ang = c.acos();
        if ang <= max_angle {
            return target;
        }
        let mut axis = self.cross(target);
        if axis.length_squared() < 1e-10 {
            axis = self.any_orthonormal_vector();
        }
        Quat::from_axis_angle(axis.normalize(), max_angle) * self
    }
}

/// A point-mass vehicle: acceleration-limited velocity, turn-rate-limited direction.
#[derive(Clone, Copy, Debug)]
pub struct Vehicle<V: Vector> {
    pub pos: V,
    pub vel: V,
    pub max_speed: f32,
    pub max_accel: f32,
    /// Max rotation of the velocity direction in rad/s (INFINITY = unlimited).
    pub turn_rate: f32,
    pub radius: f32,
}

pub type Vehicle2 = Vehicle<Vec2>;
pub type Vehicle3 = Vehicle<Vec3>;

impl<V: Vector> Vehicle<V> {
    pub fn new(pos: V, max_speed: f32, max_accel: f32) -> Self {
        Self { pos, vel: V::ZERO, max_speed, max_accel, turn_rate: f32::INFINITY, radius: 0.4 }
    }
    pub fn with_turn_rate(mut self, r: f32) -> Self {
        self.turn_rate = r;
        self
    }
    pub fn with_radius(mut self, r: f32) -> Self {
        self.radius = r;
        self
    }

    /// Steer toward `desired` velocity for one step and integrate the position.
    pub fn step(&mut self, desired: V, dt: f32) {
        let desired = desired.clamp_length_max(self.max_speed);
        let dv = (desired - self.vel).clamp_length_max(self.max_accel * dt);
        let mut nv = self.vel + dv;
        if self.turn_rate.is_finite() {
            let (old_l, new_l) = (self.vel.length(), nv.length());
            if old_l > 0.05 && new_l > 0.05 {
                let nd = self.vel.normalize_or_zero().turn_toward(nv.normalize_or_zero(), self.turn_rate * dt);
                nv = nd * new_l;
            }
        }
        self.vel = nv.clamp_length_max(self.max_speed);
        self.pos = self.pos + self.vel * dt;
    }

    /// Facing: velocity direction (zero when stopped).
    pub fn heading(&self) -> V {
        self.vel.normalize_or_zero()
    }
}
