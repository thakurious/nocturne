//! Render interpolation between the previous and current simulation state, with correct angle wrapping, plus the
//! "late look" correction that keeps mouse look immediate.
//!
//! Guide: `fixed-timestep-loop--bevyengine-bevy` (render = lerp(previous, current, alpha) with alpha = remainder / step,
//! which shows the world one tick behind real time). The look correction below is ours: the guide is silent on input
//! latency, and a pure one-tick-behind camera adds 8 to 25 ms between the mouse and the picture.

use glam::{Mat4, Quat, Vec2, Vec3};
use kestrel_proto::PlayerView;

/// Wrap an angle to (-pi, pi].
pub fn wrap_pi(a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    let mut r = (a + PI).rem_euclid(TAU) - PI;
    if r <= -PI {
        r += TAU;
    }
    r
}

/// Interpolate angles along the short way round (yaw crossing +-pi must not spin the long way).
pub fn lerp_angle(a: f32, b: f32, t: f32) -> f32 {
    a + wrap_pi(b - a) * t
}

/// Rotation interpolation. Inside [0,1] this is a slerp; outside (extrapolating backwards for the previous-frame
/// pose used by the velocity buffer) it is a normalised lerp, which is stable for the small angles involved.
pub fn rot_lerp(a: Quat, b: Quat, t: f32) -> Quat {
    if (0.0..=1.0).contains(&t) {
        return a.slerp(b, t);
    }
    let b = if a.dot(b) < 0.0 { -b } else { b };
    (a * (1.0 - t) + b * t).normalize()
}

pub fn lerp_pose(p0: Vec3, p1: Vec3, r0: Quat, r1: Quat, t: f32) -> (Vec3, Quat) {
    (p0.lerp(p1, t), rot_lerp(r0, r1, t))
}

pub fn pose_matrix(pos: Vec3, rot: Quat, scale: f32) -> Mat4 {
    Mat4::from_scale_rotation_translation(Vec3::splat(scale), rot, pos)
}

/// Interpolated eye position of the player at frame alpha.
pub fn eye(pv: &PlayerView, alpha: f32) -> Vec3 {
    pv.prev_eye.lerp(pv.eye, alpha)
}

/// Interpolated yaw and pitch (radians) at frame alpha, yaw taking the short way round.
pub fn view_angles(pv: &PlayerView, alpha: f32) -> (f32, f32) {
    (lerp_angle(pv.prev_yaw, pv.yaw, alpha), lerp_angle(pv.prev_pitch, pv.pitch, alpha))
}

/// How much further the view should be turned than the interpolated simulation state, so that mouse look does not
/// lag the hand:
///
/// * the simulation has consumed `last_tick_look` in its latest tick, but interpolation only shows `alpha` of it, so
///   the remaining `(1 - alpha)` is owed;
/// * `pending` is mouse motion collected since the latest tick that no tick has seen yet.
///
/// The result is added to the interpolated yaw/pitch. Sim-owned motion (recoil kick, landing) stays interpolated;
/// only the player's own hand motion is extrapolated to "now". Shots still use the simulation's aim, which is at
/// most one tick (16.7 ms of mouse motion) behind what is drawn.
pub fn late_look(last_tick_look: Vec2, pending: Vec2, alpha: f32) -> Vec2 {
    last_tick_look * (1.0 - alpha.clamp(0.0, 1.0)) + pending
}

pub const PITCH_LIMIT: f32 = 1.553; // just under 89 degrees

/// Final view angles: interpolated sim angles plus the late look, pitch clamped.
pub fn view_angles_late(pv: &PlayerView, alpha: f32, late: Vec2) -> (f32, f32) {
    let (y, p) = view_angles(pv, alpha);
    (wrap_pi(y + late.x), (p + late.y).clamp(-PITCH_LIMIT, PITCH_LIMIT))
}

/// Camera rotation from yaw/pitch/roll (roll about the view axis, positive = clockwise as seen by the player).
pub fn camera_rot(yaw: f32, pitch: f32, roll: f32) -> Quat {
    Quat::from_rotation_y(-yaw) * Quat::from_rotation_x(pitch) * Quat::from_rotation_z(-roll)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    #[test]
    fn wrap_range_and_identity() {
        for k in -20..20 {
            let a = k as f32 * 0.9;
            let w = wrap_pi(a);
            assert!(w > -PI - 1e-5 && w <= PI + 1e-5, "{a} -> {w}");
            assert!((((w - a) / (2.0 * PI)).round() * (2.0 * PI) - (w - a)).abs() < 1e-3);
        }
        assert!((wrap_pi(0.3) - 0.3).abs() < 1e-6);
    }

    #[test]
    fn yaw_crossing_pi_takes_the_short_way() {
        let a = PI - 0.05;
        let b = -PI + 0.05; // 0.1 rad further round, not 6.18 back
        let mid = lerp_angle(a, b, 0.5);
        assert!((wrap_pi(mid - PI)).abs() < 1e-5, "mid {mid}");
        assert!((lerp_angle(a, b, 1.0) - (a + 0.1)).abs() < 1e-5);
    }

    #[test]
    fn rotation_lerp_endpoints_and_extrapolation() {
        let a = Quat::from_rotation_y(0.2);
        let b = Quat::from_rotation_y(0.4);
        assert!(rot_lerp(a, b, 0.0).angle_between(a) < 1e-5);
        assert!(rot_lerp(a, b, 1.0).angle_between(b) < 1e-5);
        let back = rot_lerp(a, b, -0.5); // should be about 0.1
        assert!(back.angle_between(Quat::from_rotation_y(0.1)) < 1e-3);
        // opposite hemisphere quaternion does not make it take the long way
        let neg = -b;
        assert!(rot_lerp(a, neg, 0.5).angle_between(Quat::from_rotation_y(0.3)) < 1e-4);
    }

    #[test]
    fn late_look_makes_the_view_equal_current_state_plus_pending() {
        // sim yaw went 1.00 -> 1.02 in the last tick (all of it mouse), 0.01 of fresh mouse motion is pending.
        let mut pv = PlayerView::default();
        pv.prev_yaw = 1.00;
        pv.yaw = 1.02;
        for alpha in [0.0, 0.3, 0.9] {
            let late = late_look(Vec2::new(0.02, 0.0), Vec2::new(0.01, 0.0), alpha);
            let (y, _) = view_angles_late(&pv, alpha, late);
            assert!((y - 1.03).abs() < 1e-5, "alpha {alpha}: {y}");
        }
    }

    #[test]
    fn late_look_zero_when_no_input() {
        let l = late_look(Vec2::ZERO, Vec2::ZERO, 0.4);
        assert_eq!(l, Vec2::ZERO);
    }

    #[test]
    fn pitch_is_clamped() {
        let mut pv = PlayerView::default();
        pv.pitch = 1.5;
        pv.prev_pitch = 1.5;
        let (_, p) = view_angles_late(&pv, 0.5, Vec2::new(0.0, 0.5));
        assert!(p <= PITCH_LIMIT + 1e-6);
    }

    #[test]
    fn camera_rot_matches_playerview_view_rot_without_roll() {
        let mut pv = PlayerView::default();
        pv.yaw = 0.7;
        pv.pitch = -0.3;
        let a = camera_rot(pv.yaw, pv.pitch, 0.0);
        assert!(a.angle_between(pv.view_rot()) < 1e-5);
        let f = a * Vec3::NEG_Z;
        assert!((f - pv.forward()).length() < 1e-5);
    }
}
