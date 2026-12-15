//! Kestrel's `PlayerView`-specific render interpolation glue on top of the generic helpers in
//! `nocturne_gameplay::interp` (angle wrapping, rotation/pose interpolation, camera rotation and the late-look
//! correction). Keep this module thin: anything that does not mention `PlayerView` belongs in the engine crate.

use glam::{Vec2, Vec3};
use kestrel_proto::PlayerView;

pub use nocturne_gameplay::interp::{camera_rot, late_look, lerp_angle, lerp_pose, pose_matrix, rot_lerp, wrap_pi};

/// Interpolated eye position of the player at frame alpha.
pub fn eye(pv: &PlayerView, alpha: f32) -> Vec3 {
    pv.prev_eye.lerp(pv.eye, alpha)
}

/// Interpolated yaw and pitch (radians) at frame alpha, yaw taking the short way round.
pub fn view_angles(pv: &PlayerView, alpha: f32) -> (f32, f32) {
    (lerp_angle(pv.prev_yaw, pv.yaw, alpha), lerp_angle(pv.prev_pitch, pv.pitch, alpha))
}

pub const PITCH_LIMIT: f32 = 1.553; // just under 89 degrees

/// Final view angles: interpolated sim angles plus the late look, pitch clamped.
pub fn view_angles_late(pv: &PlayerView, alpha: f32, late: Vec2) -> (f32, f32) {
    let (y, p) = view_angles(pv, alpha);
    (wrap_pi(y + late.x), (p + late.y).clamp(-PITCH_LIMIT, PITCH_LIMIT))
}

#[cfg(test)]
mod tests {
    use super::*;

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
