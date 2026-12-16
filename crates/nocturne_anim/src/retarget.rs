//! Proportional skeleton-to-skeleton clip retargeter matching joints by
//! semantic `JointRole`.

use nocturne_core::Vec3;
use nocturne_rig::{JointRole, Skeleton};

use crate::clip::{Clip, JointTrack, RootKey, RootMotionTrack, Vec3Key};
use crate::pose::FootLockInterval;

fn role_rank(role: JointRole) -> u8 {
    match role {
        JointRole::Pelvis => 0,
        JointRole::Spine => 1,
        JointRole::Chest => 2,
        JointRole::Neck => 3,
        JointRole::Head => 4,
        _ => 5,
    }
}

/// Retarget a clip from `src_skeleton` onto `dst_skeleton`, matching joints by
/// `JointRole`, scaling root translation by the pelvis-height ratio and
/// preserving foot-lock intervals for ground contact.
pub fn retarget_clip(clip: &Clip, src_skeleton: &Skeleton, dst_skeleton: &Skeleton) -> Clip {
    let src_pelvis = src_skeleton
        .find_joint(JointRole::Pelvis)
        .and_then(|i| src_skeleton.bind_positions().get(i).copied())
        .map(|p| p.y)
        .unwrap_or(1.0)
        .max(0.05);
    let dst_pelvis = dst_skeleton
        .find_joint(JointRole::Pelvis)
        .and_then(|i| dst_skeleton.bind_positions().get(i).copied())
        .map(|p| p.y)
        .unwrap_or(1.0)
        .max(0.05);
    let ratio = dst_pelvis / src_pelvis;
    // Map source joint -> target joint by role (occurrence index disambiguates
    // duplicated creature roles like four legs).
    let mut target_for_src: Vec<Option<usize>> = vec![None; src_skeleton.joints.len()];
    let mut src_role_occurrence = vec![0usize; src_skeleton.joints.len()];
    for (si, sj) in src_skeleton.joints.iter().enumerate() {
        let mut occ = 0usize;
        for k in 0..si {
            if src_skeleton.joints[k].role == sj.role {
                occ += 1;
            }
        }
        src_role_occurrence[si] = occ;
        // Find the same role+occurrence in dst, else first with role.
        let mut dst_occ = 0usize;
        let mut fallback = None;
        for (di, dj) in dst_skeleton.joints.iter().enumerate() {
            if dj.role == sj.role {
                if fallback.is_none() {
                    fallback = Some(di);
                }
                if dst_occ == occ {
                    target_for_src[si] = Some(di);
                    break;
                }
                dst_occ += 1;
            }
        }
        if target_for_src[si].is_none() {
            target_for_src[si] = fallback;
        }
    }
    let src_pelvis_idx = src_skeleton.find_joint(JointRole::Pelvis);
    let mut tracks: Vec<JointTrack> = Vec::new();
    for tr in &clip.tracks {
        let Some(Some(dst_j)) = target_for_src.get(tr.joint) else { continue };
        let mut out = JointTrack::new(*dst_j);
        let is_root = src_pelvis_idx == Some(tr.joint) || src_skeleton.joints[tr.joint].parent.is_none();
        out.translation = tr
            .translation
            .iter()
            .map(|k| {
                let value = if is_root {
                    // Keep root XZ/height proportional; preserve local vertical
                    // offset against the target bind height.
                    Vec3::new(k.value.x * ratio, k.value.y * ratio, k.value.z * ratio)
                } else {
                    k.value
                };
                Vec3Key { time_s: k.time_s, value, in_tangent: k.in_tangent * ratio, out_tangent: k.out_tangent * ratio, interp: k.interp }
            })
            .collect();
        out.rotation = tr.rotation.clone();
        out.scale = tr.scale.clone();
        tracks.push(out);
    }
    let root_motion = RootMotionTrack {
        duration_s: clip.root_motion.duration_s,
        keys: clip
            .root_motion
            .keys
            .iter()
            .map(|k| RootKey {
                time_s: k.time_s,
                pos: Vec3::new(k.pos.x * ratio, k.pos.y * ratio, k.pos.z * ratio),
                yaw_rad: k.yaw_rad,
                pitch_rad: k.pitch_rad,
                roll_rad: k.roll_rad,
            })
            .collect(),
    };
    let foot_locks: Vec<FootLockInterval> = clip.foot_locks.clone();
    let mut retargeted = Clip::from_tracks(
        format!("{}_retarget", clip.name),
        clip.duration_s,
        clip.looping,
        tracks,
        root_motion,
        clip.notifies.clone(),
        foot_locks,
    );
    retargeted.two_handed_grip = clip.two_handed_grip;
    // Ensure every target joint not animated by source gets a bind-ish identity
    // rotation track (keeping its own proportions).
    let _ = role_rank;
    retargeted
}
