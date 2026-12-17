//! Universal any-topology skeleton, anatomical swing-twist limits, sockets,
//! and Dual-Quaternion (DQS) math matching the GPU skinning path.

use nocturne_core::{Mat3, Mat4, Quat, Transform, Vec3};

/// Semantic role of a joint. The same role may appear more than once on
/// multi-limbed creatures (e.g. four legs all use `ThighL/R`, `ShinL/R`, ...).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum JointRole {
    Pelvis,
    Spine,
    Chest,
    Neck,
    Head,
    Jaw,
    ClavicleL,
    ClavicleR,
    UpperArmL,
    UpperArmR,
    UpperArmTwistL,
    UpperArmTwistR,
    ForearmL,
    ForearmR,
    ForearmTwistL,
    ForearmTwistR,
    HandL,
    HandR,
    ThighL,
    ThighR,
    ThighTwistL,
    ThighTwistR,
    ShinL,
    ShinR,
    FootL,
    FootR,
    ToeL,
    ToeR,
    WingShoulderL,
    WingShoulderR,
    WingElbowL,
    WingElbowR,
    WingWristL,
    WingWristR,
    WingTipL,
    WingTipR,
    Tail(u8),
    Plume(u8),
    Custom(u16),
}

/// Anatomical swing-twist rotation limit.
///
/// The rotation is decomposed exactly into a twist about `twist_axis` and a
/// swing about the two axes perpendicular to it. Clamping the twist and the
/// two swing components independently prevents shoulders from hyper-twisting
/// and elbows from folding through the joint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwingTwistLimit {
    pub swing_y_rad: f32,
    pub swing_z_rad: f32,
    pub twist_min_rad: f32,
    pub twist_max_rad: f32,
}

impl SwingTwistLimit {
    /// Clamp `local_rot` to this swing-twist limit, given the local twist axis
    /// (the long axis of the bone). Returns a normalized quaternion.
    pub fn clamp_rotation(&self, local_rot: Quat, twist_axis: Vec3) -> Quat {
        let mut q = if local_rot.length_squared() < 1e-12 { Quat::IDENTITY } else { local_rot.normalize() };
        let axis = twist_axis.normalize_or_zero();
        if axis.length_squared() < 0.5 {
            return q;
        }
        // Canonical hemisphere so the extracted angle is in (-pi, pi].
        if q.w < 0.0 {
            q = Quat::from_xyzw(-q.x, -q.y, -q.z, -q.w);
        }

        // Exact twist projection onto `axis`.
        let v = Vec3::new(q.x, q.y, q.z);
        let proj = axis * v.dot(axis);
        let twist_raw = Quat::from_xyzw(proj.x, proj.y, proj.z, q.w);
        let twist_raw_len = twist_raw.length();
        let twist_angle = if twist_raw_len > 1e-8 {
            let unit = twist_raw / twist_raw_len;
            let sin_half = Vec3::new(unit.x, unit.y, unit.z).dot(axis);
            wrap_pi(2.0 * sin_half.atan2(unit.w))
        } else {
            0.0
        };
        let twist_original = Quat::from_axis_angle(axis, twist_angle);
        let twist_clamped = Quat::from_axis_angle(
            axis,
            twist_angle.clamp(
                self.twist_min_rad.min(self.twist_max_rad),
                self.twist_min_rad.max(self.twist_max_rad),
            ),
        );

        // Remove the twist to obtain a pure swing rotation.
        let mut swing = twist_original.conjugate() * q;
        if swing.w < 0.0 {
            swing = Quat::from_xyzw(-swing.x, -swing.y, -swing.z, -swing.w);
        }

        let sv = Vec3::new(swing.x, swing.y, swing.z);
        let s_len = sv.length();
        let swing_clamped = if s_len > 1e-8 {
            let angle = 2.0 * s_len.atan2(swing.w);
            let axis_s = sv / s_len;
            // Canonical perpendicular basis: `u` is as close to Y as possible
            // (swing_y), `v` completes the right-handed frame (swing_z).
            let u = if axis.y.abs() < 0.9 {
                (Vec3::Y - axis * axis.y).normalize()
            } else {
                Vec3::X
            };
            let v = axis.cross(u).normalize();
            let comp_u = (angle * axis_s.dot(u)).clamp(-self.swing_y_rad.abs(), self.swing_y_rad.abs());
            let comp_v = (angle * axis_s.dot(v)).clamp(-self.swing_z_rad.abs(), self.swing_z_rad.abs());
            let clamped_vec = u * comp_u + v * comp_v;
            let clamped_len = clamped_vec.length();
            if clamped_len < 1e-8 {
                Quat::IDENTITY
            } else {
                Quat::from_axis_angle(clamped_vec / clamped_len, clamped_len)
            }
        } else {
            Quat::IDENTITY
        };

        (twist_clamped * swing_clamped).normalize()
    }
}

fn wrap_pi(mut a: f32) -> f32 {
    use std::f32::consts::PI;
    while a > PI {
        a -= 2.0 * PI;
    }
    while a <= -PI {
        a += 2.0 * PI;
    }
    a
}

/// One joint of a [`Skeleton`].
#[derive(Clone, Debug)]
pub struct JointDesc {
    pub name: String,
    pub parent: Option<usize>,
    pub role: JointRole,
    pub bind_local: Transform,
    pub inverse_bind: Mat4,
    pub limit: Option<SwingTwistLimit>,
    pub bone_length: f32,
}

/// Named local attachment point on a joint (weapon grip, cape pin, VFX).
#[derive(Clone, Debug)]
pub struct SocketDesc {
    pub name: String,
    pub parent_joint: usize,
    pub local: Transform,
}

/// Universal any-topology skeleton.
#[derive(Clone, Debug, Default)]
pub struct Skeleton {
    pub joints: Vec<JointDesc>,
    pub sockets: Vec<SocketDesc>,
}

impl Skeleton {
    /// Build a skeleton from joints/sockets, validating parent ordering and
    /// computing exact `inverse_bind` matrices and bone lengths.
    pub fn new(mut joints: Vec<JointDesc>, sockets: Vec<SocketDesc>) -> Result<Self, String> {
        for (i, j) in joints.iter().enumerate() {
            if let Some(p) = j.parent {
                if p >= i {
                    return Err(format!("joint {i} ({}) has parent {p} >= index", j.name));
                }
            }
        }
        for s in &sockets {
            if s.parent_joint >= joints.len() {
                return Err(format!("socket {} parent {} out of range", s.name, s.parent_joint));
            }
        }
        let n = joints.len();
        let mut globals = vec![Mat4::IDENTITY; n];
        for (i, j) in joints.iter().enumerate() {
            let local = j.bind_local.matrix();
            globals[i] = match j.parent {
                Some(p) if p < i => globals[p] * local,
                _ => local,
            };
        }
        let positions: Vec<Vec3> = globals.iter().map(|m| m.w_axis.truncate()).collect();
        let mut lengths = vec![0.0f32; n];
        for (i, j) in joints.iter().enumerate() {
            let mut best = 0.0f32;
            for (c, other) in joints.iter().enumerate() {
                if other.parent == Some(i) {
                    best = best.max(positions[c].distance(positions[i]));
                }
            }
            if best <= 1e-6 {
                if let Some(p) = j.parent {
                    best = positions[i].distance(positions[p]);
                }
            }
            lengths[i] = best;
        }
        for (i, j) in joints.iter_mut().enumerate() {
            j.inverse_bind = globals[i].inverse();
            j.bone_length = lengths[i];
        }
        Ok(Self { joints, sockets })
    }

    /// Returns `Ok(())` when every `parent < index` and sockets are in range.
    pub fn validate(&self) -> Result<(), String> {
        for (i, j) in self.joints.iter().enumerate() {
            if let Some(p) = j.parent {
                if p >= i {
                    return Err(format!("joint {i} ({}) has parent {p} >= index", j.name));
                }
            }
        }
        for s in &self.sockets {
            if s.parent_joint >= self.joints.len() {
                return Err(format!("socket {} parent {} out of range", s.name, s.parent_joint));
            }
        }
        Ok(())
    }

    /// Exact global bind matrices (parent * bind_local), in joint order.
    pub fn bind_globals(&self) -> Vec<Mat4> {
        let mut out = vec![Mat4::IDENTITY; self.joints.len()];
        for (i, j) in self.joints.iter().enumerate() {
            let local = j.bind_local.matrix();
            out[i] = match j.parent {
                Some(p) if p < i => out[p] * local,
                _ => local,
            };
        }
        out
    }

    /// Global bind-space positions of every joint.
    pub fn bind_positions(&self) -> Vec<Vec3> {
        self.bind_globals().iter().map(|m| m.w_axis.truncate()).collect()
    }

    /// Bone segments belonging to each joint for voxel seeding and distance
    /// queries. A joint owns its outgoing segments to child joints (plus its
    /// own pivot point); a leaf joint extends a short stub past its tip. This
    /// is the geometry that moves rigidly with each joint's pivoting transform.
    pub fn bone_segments(&self) -> Vec<Vec<(Vec3, Vec3)>> {
        let positions = self.bind_positions();
        let globals = self.bind_globals();
        let mut jaw_tips = vec![None; self.joints.len()];
        for s in &self.sockets {
            if s.name == "jaw_tip" && s.parent_joint < jaw_tips.len() {
                let world = (globals[s.parent_joint] * s.local.matrix()).w_axis.truncate();
                if world.is_finite() {
                    jaw_tips[s.parent_joint] = Some(world);
                }
            }
        }
        let mut children = vec![Vec::new(); self.joints.len()];
        for (i, j) in self.joints.iter().enumerate() {
            if let Some(p) = j.parent {
                if p < children.len() {
                    children[p].push(i);
                }
            }
        }
        let mut out = Vec::with_capacity(self.joints.len());
        for (i, j) in self.joints.iter().enumerate() {
            let here = positions[i];
            let mut segs = vec![(here, here)];
            if children[i].is_empty() {
                if let Some(p) = j.parent {
                    let d = here - positions[p];
                    let dir = if d.length_squared() > 1e-10 { d.normalize() } else { Vec3::Y };
                    let stub = if d.length() > 1e-5 { d.length() * 0.5 } else { 0.08 };
                    segs.push((here, here + dir * stub));
                }
            } else {
                for &c in &children[i] {
                    segs.push((here, positions[c]));
                }
            }
            // A jaw_tip socket extends the jaw's skinning bone along the full
            // mandible so geodesic binding reaches the chin instead of only the hinge.
            if j.role == JointRole::Jaw {
                if let Some(tip) = jaw_tips[i] {
                    if tip.distance(here) > 1e-4 {
                        segs = vec![(here, tip)];
                    }
                }
            }
            out.push(segs);
        }
        out
    }

    /// Evaluate global joint matrices from local TRS poses.
    pub fn compute_global_poses(&self, local_poses: &[Transform]) -> Vec<Mat4> {
        let mut out = vec![Mat4::IDENTITY; self.joints.len()];
        for (i, j) in self.joints.iter().enumerate() {
            let local = local_poses.get(i).copied().unwrap_or(j.bind_local).matrix();
            out[i] = match j.parent {
                Some(p) if p < i => out[p] * local,
                _ => local,
            };
        }
        out
    }

    /// Skinning dual-quaternions for a pose: `global_pose[j] * inverse_bind[j]`.
    pub fn compute_skin_dual_quats(&self, local_poses: &[Transform]) -> Vec<DualQuat> {
        let globals = self.compute_global_poses(local_poses);
        globals
            .iter()
            .enumerate()
            .map(|(i, g)| DualQuat::from_mat4(*g * self.joints[i].inverse_bind))
            .collect()
    }

    /// World transform of a socket in a given set of global joint matrices.
    pub fn socket_world_transform(&self, socket_name: &str, global_poses: &[Mat4]) -> Option<Transform> {
        let s = self.sockets.iter().find(|s| s.name == socket_name)?;
        let parent = *global_poses.get(s.parent_joint)?;
        Some(transform_from_mat4(parent * s.local.matrix()))
    }

    /// Index of the first joint with the given role.
    pub fn find_joint(&self, role: JointRole) -> Option<usize> {
        self.joints.iter().position(|j| j.role == role)
    }

    /// Index of the joint with the given name.
    pub fn joint_index(&self, name: &str) -> Option<usize> {
        self.joints.iter().position(|j| j.name == name)
    }

    /// Humanoid armored-warrior template (~58 joints).
    ///
    /// T-pose convention: +Y up, -Z forward, left = -X, right = +X, arms along
    /// ±X. Includes clavicles, upper-arm/forearm/thigh twist bones, all ten
    /// fingers, toes, a 3-bone helmet plume, cape bones, braid bones and the
    /// standard weapon/cape/VFX sockets.
    pub fn humanoid_warrior() -> Skeleton {
        use JointRole::*;
        let mut b = TemplateBuilder::new();

        let arm_limit = Some(SwingTwistLimit {
            swing_y_rad: 2.6,
            swing_z_rad: 2.2,
            twist_min_rad: -1.2,
            twist_max_rad: 1.2,
        });
        let elbow_limit = Some(SwingTwistLimit {
            swing_y_rad: 0.25,
            swing_z_rad: 2.6,
            twist_min_rad: -1.5,
            twist_max_rad: 1.5,
        });
        let leg_limit = Some(SwingTwistLimit {
            swing_y_rad: 1.8,
            swing_z_rad: 1.2,
            twist_min_rad: -0.75,
            twist_max_rad: 0.75,
        });
        let knee_limit = Some(SwingTwistLimit {
            swing_y_rad: 0.15,
            swing_z_rad: 2.2,
            twist_min_rad: -0.15,
            twist_max_rad: 0.15,
        });
        let spine_limit = Some(SwingTwistLimit {
            swing_y_rad: 0.6,
            swing_z_rad: 0.7,
            twist_min_rad: -0.8,
            twist_max_rad: 0.8,
        });
        let neck_limit = Some(SwingTwistLimit {
            swing_y_rad: 0.8,
            swing_z_rad: 0.8,
            twist_min_rad: -1.1,
            twist_max_rad: 1.1,
        });
        let jaw_limit = Some(SwingTwistLimit {
            swing_y_rad: 0.1,
            swing_z_rad: 0.1,
            twist_min_rad: -0.9,
            twist_max_rad: 0.1,
        });

        let pelvis = b.add("pelvis", None, Pelvis, Vec3::new(0.0, 1.00, 0.0), spine_limit);
        let spine = b.add("spine", Some(pelvis), Spine, Vec3::new(0.0, 1.14, 0.0), spine_limit);
        let chest = b.add("chest", Some(spine), Chest, Vec3::new(0.0, 1.30, 0.0), spine_limit);
        let neck = b.add("neck", Some(chest), Neck, Vec3::new(0.0, 1.52, 0.0), neck_limit);
        let head = b.add("head", Some(neck), Head, Vec3::new(0.0, 1.63, 0.0), neck_limit);
        b.add("jaw", Some(head), Jaw, Vec3::new(0.0, 1.59, -0.065), jaw_limit);

        let clav_l = b.add("clavicle_l", Some(chest), ClavicleL, Vec3::new(-0.045, 1.44, 0.0), arm_limit);
        let clav_r = b.add("clavicle_r", Some(chest), ClavicleR, Vec3::new(0.045, 1.44, 0.0), arm_limit);
        let ua_l = b.add("upperarm_l", Some(clav_l), UpperArmL, Vec3::new(-0.18, 1.44, 0.0), arm_limit);
        let ua_r = b.add("upperarm_r", Some(clav_r), UpperArmR, Vec3::new(0.18, 1.44, 0.0), arm_limit);
        b.add("upperarm_twist_l", Some(ua_l), UpperArmTwistL, Vec3::new(-0.33, 1.44, 0.0), arm_limit);
        b.add("upperarm_twist_r", Some(ua_r), UpperArmTwistR, Vec3::new(0.33, 1.44, 0.0), arm_limit);
        let fa_l = b.add("forearm_l", Some(ua_l), ForearmL, Vec3::new(-0.48, 1.44, 0.0), elbow_limit);
        let fa_r = b.add("forearm_r", Some(ua_r), ForearmR, Vec3::new(0.48, 1.44, 0.0), elbow_limit);
        b.add("forearm_twist_l", Some(fa_l), ForearmTwistL, Vec3::new(-0.63, 1.44, 0.0), elbow_limit);
        b.add("forearm_twist_r", Some(fa_r), ForearmTwistR, Vec3::new(0.63, 1.44, 0.0), elbow_limit);
        let hand_l = b.add("hand_l", Some(fa_l), HandL, Vec3::new(-0.76, 1.44, 0.0), arm_limit);
        let hand_r = b.add("hand_r", Some(fa_r), HandR, Vec3::new(0.76, 1.44, 0.0), arm_limit);

        let thigh_l = b.add("thigh_l", Some(pelvis), ThighL, Vec3::new(-0.10, 0.92, 0.0), leg_limit);
        let thigh_r = b.add("thigh_r", Some(pelvis), ThighR, Vec3::new(0.10, 0.92, 0.0), leg_limit);
        b.add("thigh_twist_l", Some(thigh_l), ThighTwistL, Vec3::new(-0.10, 0.71, 0.0), leg_limit);
        b.add("thigh_twist_r", Some(thigh_r), ThighTwistR, Vec3::new(0.10, 0.71, 0.0), leg_limit);
        let shin_l = b.add("shin_l", Some(thigh_l), ShinL, Vec3::new(-0.10, 0.50, 0.0), knee_limit);
        let shin_r = b.add("shin_r", Some(thigh_r), ShinR, Vec3::new(0.10, 0.50, 0.0), knee_limit);
        let foot_l = b.add("foot_l", Some(shin_l), FootL, Vec3::new(-0.10, 0.09, 0.0), knee_limit);
        let foot_r = b.add("foot_r", Some(shin_r), FootR, Vec3::new(0.10, 0.09, 0.0), knee_limit);
        b.add("toe_l", Some(foot_l), ToeL, Vec3::new(-0.10, 0.025, -0.095), knee_limit);
        b.add("toe_r", Some(foot_r), ToeR, Vec3::new(0.10, 0.025, -0.095), knee_limit);

        // Helmet plume chain.
        let plume0 = b.add("plume_0", Some(head), Plume(0), Vec3::new(0.0, 1.72, 0.02), None);
        let plume1 = b.add("plume_1", Some(plume0), Plume(1), Vec3::new(0.0, 1.79, 0.06), None);
        b.add("plume_2", Some(plume1), Plume(2), Vec3::new(0.0, 1.84, 0.12), None);

        // Fingers: 5 digits x 2 phalanges per hand = 20 joints.
        let finger_names = ["thumb", "index", "middle", "ring", "pinky"];
        let z_offsets = [-0.040, -0.020, 0.0, 0.018, 0.034];
        let y_offsets = [-0.020, -0.004, 0.0, 0.002, -0.004];
        let mut custom_id: u16 = 0;
        for (hand, sign, suffix) in [(hand_l, -1.0f32, "l"), (hand_r, 1.0f32, "r")] {
            for f in 0..5 {
                let base = Vec3::new(sign * 0.80, 1.44 + y_offsets[f], z_offsets[f]);
                let mid = Vec3::new(sign * 0.86, 1.44 + y_offsets[f] * 1.1, z_offsets[f] * 1.15);
                let p1 = b.add(
                    &format!("{}_{:02}_{}", finger_names[f], 1, suffix),
                    Some(hand),
                    Custom(custom_id),
                    base,
                    None,
                );
                custom_id += 1;
                b.add(
                    &format!("{}_{:02}_{}", finger_names[f], 2, suffix),
                    Some(p1),
                    Custom(custom_id),
                    mid,
                    None,
                );
                custom_id += 1;
            }
        }

        // Cape pin chains (2 bones per side) attached to chest.
        let cape_l0 = b.add("cape_l_0", Some(chest), Custom(20), Vec3::new(-0.14, 1.40, 0.10), None);
        b.add("cape_l_1", Some(cape_l0), Custom(21), Vec3::new(-0.16, 1.14, 0.15), None);
        let cape_r0 = b.add("cape_r_0", Some(chest), Custom(22), Vec3::new(0.14, 1.40, 0.10), None);
        b.add("cape_r_1", Some(cape_r0), Custom(23), Vec3::new(0.16, 1.14, 0.15), None);

        // Braid chain behind the head (3 bones) to reach 58 joints.
        let braid0 = b.add("braid_0", Some(head), Custom(24), Vec3::new(0.0, 1.61, 0.10), None);
        let braid1 = b.add("braid_1", Some(braid0), Custom(25), Vec3::new(0.0, 1.48, 0.14), None);
        b.add("braid_2", Some(braid1), Custom(26), Vec3::new(0.0, 1.34, 0.17), None);

        let sockets = vec![
            ("hand_r_grip", hand_r, Vec3::new(0.80, 1.44, 0.0)),
            ("hand_l_grip", hand_l, Vec3::new(-0.80, 1.44, 0.0)),
            ("hilt_secondary", hand_l, Vec3::new(-0.80, 1.40, -0.03)),
            ("blade_base", hand_r, Vec3::new(0.84, 1.44, 0.0)),
            ("blade_tip", hand_r, Vec3::new(0.84, 1.44, -1.15)),
            ("cape_pin_l", chest, Vec3::new(-0.14, 1.40, 0.10)),
            ("cape_pin_r", chest, Vec3::new(0.14, 1.40, 0.10)),
            ("back_sheath", chest, Vec3::new(0.0, 1.28, 0.16)),
            ("mouth_vfx", head, Vec3::new(0.0, 1.56, -0.09)),
        ];
        b.finish(&sockets)
    }

    /// Winged quadruped Stag-Wyvern template (~72 joints): 5 spine, 3 neck,
    /// head+jaw, 4 digitigrade legs, 2x5-bone wings, 8-bone whip tail.
    pub fn winged_quadruped_wyvern() -> Skeleton {
        use JointRole::*;
        let mut b = TemplateBuilder::new();

        let spine_limit = Some(SwingTwistLimit {
            swing_y_rad: 0.7,
            swing_z_rad: 0.7,
            twist_min_rad: -0.9,
            twist_max_rad: 0.9,
        });
        let neck_limit = Some(SwingTwistLimit {
            swing_y_rad: 1.0,
            swing_z_rad: 1.0,
            twist_min_rad: -1.2,
            twist_max_rad: 1.2,
        });
        let leg_limit = Some(SwingTwistLimit {
            swing_y_rad: 1.9,
            swing_z_rad: 1.2,
            twist_min_rad: -0.8,
            twist_max_rad: 0.8,
        });
        let knee_limit = Some(SwingTwistLimit {
            swing_y_rad: 0.2,
            swing_z_rad: 2.2,
            twist_min_rad: -0.2,
            twist_max_rad: 0.2,
        });
        let wing_limit = Some(SwingTwistLimit {
            swing_y_rad: 2.2,
            swing_z_rad: 2.2,
            twist_min_rad: -1.4,
            twist_max_rad: 1.4,
        });
        let tail_limit = Some(SwingTwistLimit {
            swing_y_rad: 1.2,
            swing_z_rad: 1.2,
            twist_min_rad: -0.7,
            twist_max_rad: 0.7,
        });

        let pelvis = b.add("pelvis", None, Pelvis, Vec3::new(0.0, 1.00, 0.62), spine_limit);
        let sp0 = b.add("spine_0", Some(pelvis), Spine, Vec3::new(0.0, 1.02, 0.42), spine_limit);
        let sp1 = b.add("spine_1", Some(sp0), Spine, Vec3::new(0.0, 1.04, 0.22), spine_limit);
        let sp2 = b.add("spine_2", Some(sp1), Spine, Vec3::new(0.0, 1.06, 0.02), spine_limit);
        let chest = b.add("chest", Some(sp2), Chest, Vec3::new(0.0, 1.08, -0.18), spine_limit);

        let neck0 = b.add("neck_0", Some(chest), Neck, Vec3::new(0.0, 1.16, -0.36), neck_limit);
        let neck1 = b.add("neck_1", Some(neck0), Neck, Vec3::new(0.0, 1.30, -0.55), neck_limit);
        let neck2 = b.add("neck_2", Some(neck1), Neck, Vec3::new(0.0, 1.44, -0.74), neck_limit);
        let head = b.add("head", Some(neck2), Head, Vec3::new(0.0, 1.56, -0.94), neck_limit);
        let jaw = b.add("jaw", Some(head), Jaw, Vec3::new(0.0, 1.47, -1.07), neck_limit);

        struct LegDef {
            label: &'static str,
            parent: usize,
            sign: f32,
            hip: Vec3,
            knee: Vec3,
            hock: Vec3,
            ball: Vec3,
            toe: Vec3,
        }
        let leg_defs = [
            LegDef {
                label: "hind_l",
                parent: pelvis,
                sign: -1.0,
                hip: Vec3::new(-0.18, 0.93, 0.55),
                knee: Vec3::new(-0.20, 0.66, 0.42),
                hock: Vec3::new(-0.20, 0.36, 0.62),
                ball: Vec3::new(-0.20, 0.11, 0.48),
                toe: Vec3::new(-0.20, 0.05, 0.34),
            },
            LegDef {
                label: "hind_r",
                parent: pelvis,
                sign: 1.0,
                hip: Vec3::new(0.18, 0.93, 0.55),
                knee: Vec3::new(0.20, 0.66, 0.42),
                hock: Vec3::new(0.20, 0.36, 0.62),
                ball: Vec3::new(0.20, 0.11, 0.48),
                toe: Vec3::new(0.20, 0.05, 0.34),
            },
            LegDef {
                label: "front_l",
                parent: chest,
                sign: -1.0,
                hip: Vec3::new(-0.17, 0.91, -0.24),
                knee: Vec3::new(-0.19, 0.66, -0.14),
                hock: Vec3::new(-0.19, 0.38, -0.34),
                ball: Vec3::new(-0.19, 0.12, -0.24),
                toe: Vec3::new(-0.19, 0.06, -0.40),
            },
            LegDef {
                label: "front_r",
                parent: chest,
                sign: 1.0,
                hip: Vec3::new(0.17, 0.91, -0.24),
                knee: Vec3::new(0.19, 0.66, -0.14),
                hock: Vec3::new(0.19, 0.38, -0.34),
                ball: Vec3::new(0.19, 0.12, -0.24),
                toe: Vec3::new(0.19, 0.06, -0.40),
            },
        ];
        for (li, leg) in leg_defs.iter().enumerate() {
            let (thigh_role, thigh_twist_role, shin_role, foot_role, toe_role) = if leg.sign < 0.0 {
                (ThighL, ThighTwistL, ShinL, FootL, ToeL)
            } else {
                (ThighR, ThighTwistR, ShinR, FootR, ToeR)
            };
            let thigh = b.add(&format!("thigh_{}", leg.label), Some(leg.parent), thigh_role, leg.hip, leg_limit);
            b.add(
                &format!("thigh_twist_{}", leg.label),
                Some(thigh),
                thigh_twist_role,
                leg.hip.lerp(leg.knee, 0.5),
                leg_limit,
            );
            let shin = b.add(&format!("shin_{}", leg.label), Some(thigh), shin_role, leg.knee, knee_limit);
            b.add(
                &format!("shin_twist_{}", leg.label),
                Some(shin),
                Custom(200 + li as u16 * 4),
                leg.knee.lerp(leg.hock, 0.5),
                knee_limit,
            );
            let foot = b.add(&format!("foot_{}", leg.label), Some(shin), foot_role, leg.hock, knee_limit);
            let toe = b.add(&format!("toe_{}", leg.label), Some(foot), toe_role, leg.ball, knee_limit);
            b.add(
                &format!("claw_{}", leg.label),
                Some(toe),
                Custom(201 + li as u16 * 4),
                leg.toe,
                None,
            );
        }

        // Wings: 5 bones per side (shoulder, elbow, wrist, tip, claw-tip).
        for (sign, label) in [(-1.0f32, "l"), (1.0f32, "r")] {
            let (r0, r1, r2, r3, r4) = if sign < 0.0 {
                (WingShoulderL, WingElbowL, WingWristL, WingTipL, Custom(100))
            } else {
                (WingShoulderR, WingElbowR, WingWristR, WingTipR, Custom(101))
            };
            let shoulder_pos = Vec3::new(sign * 0.22, 1.12, -0.08);
            let elbow_pos = Vec3::new(sign * 0.55, 1.27, 0.02);
            let wrist_pos = Vec3::new(sign * 0.85, 1.22, -0.05);
            let tip_pos = Vec3::new(sign * 1.15, 1.12, 0.02);
            let claw_pos = Vec3::new(sign * 1.35, 1.04, 0.06);
            let wa = b.add(&format!("wing_shoulder_{label}"), Some(chest), r0, shoulder_pos, wing_limit);
            let wb = b.add(&format!("wing_elbow_{label}"), Some(wa), r1, elbow_pos, wing_limit);
            let wc = b.add(&format!("wing_wrist_{label}"), Some(wb), r2, wrist_pos, wing_limit);
            let wd = b.add(&format!("wing_tip_{label}"), Some(wc), r3, tip_pos, wing_limit);
            b.add(&format!("wing_claw_{label}"), Some(wd), r4, claw_pos, wing_limit);

            // Two wing membrane ribs attached to the elbow.
            let rib1 = b.add(
                &format!("wing_rib_1_{label}"),
                Some(wb),
                Custom(if sign < 0.0 { 102 } else { 103 }),
                elbow_pos + Vec3::new(sign * 0.12, -0.14, 0.18),
                wing_limit,
            );
            b.add(
                &format!("wing_rib_2_{label}"),
                Some(rib1),
                Custom(if sign < 0.0 { 104 } else { 105 }),
                elbow_pos + Vec3::new(sign * 0.22, -0.28, 0.34),
                wing_limit,
            );
        }

        // 8-bone whip tail extending backwards (+Z).
        let mut tail_prev = pelvis;
        let tail_base = Vec3::new(0.0, 0.98, 0.70);
        for t in 0..8u8 {
            let p = tail_base + Vec3::new(0.0, -0.03 * t as f32, 0.16 * t as f32);
            let idx = b.add(&format!("tail_{t}"), Some(tail_prev), Tail(t), p, tail_limit);
            tail_prev = idx;
        }

        // Horns (2 per side), ears, mandibles and a 4-bone mane ridge bring the
        // template to ~72 joints.
        for (sign, label) in [(-1.0f32, "l"), (1.0f32, "r")] {
            let h0 = b.add(
                &format!("horn_0_{label}"),
                Some(head),
                Custom(if sign < 0.0 { 110 } else { 111 }),
                Vec3::new(sign * 0.10, 1.66, -0.88),
                None,
            );
            b.add(
                &format!("horn_1_{label}"),
                Some(h0),
                Custom(if sign < 0.0 { 112 } else { 113 }),
                Vec3::new(sign * 0.21, 1.92, -0.68),
                None,
            );
            b.add(
                &format!("ear_{label}"),
                Some(head),
                Custom(if sign < 0.0 { 114 } else { 115 }),
                Vec3::new(sign * 0.12, 1.60, -0.82),
                None,
            );
            b.add(
                &format!("mandible_{label}"),
                Some(head),
                Custom(if sign < 0.0 { 116 } else { 117 }),
                Vec3::new(sign * 0.06, 1.46, -1.02),
                None,
            );
        }
        for m in 0..4u16 {
            b.add(
                &format!("mane_{m}"),
                Some(neck2),
                Custom(120 + m),
                Vec3::new(0.0, 1.58 + 0.02 * m as f32, -0.75 + 0.22 * m as f32),
                None,
            );
        }
        for k in 0..2u16 {
            b.add(
                &format!("tail_fin_{k}"),
                Some(tail_prev),
                Custom(130 + k),
                Vec3::new(if k == 0 { 0.05 } else { -0.05 }, 0.74, 1.82),
                None,
            );
        }

        let wing_tip_l = b.joint_named("wing_tip_l");
        let wing_tip_r = b.joint_named("wing_tip_r");
        let sockets = vec![
            ("mouth_vfx", head, Vec3::new(0.0, 1.44, -1.12)),
            ("saddle", chest, Vec3::new(0.0, 1.24, 0.10)),
            ("tail_tip", tail_prev, Vec3::new(0.0, 0.76, 1.86)),
            ("wing_tip_l", wing_tip_l, Vec3::new(-1.15, 1.12, 0.02)),
            ("wing_tip_r", wing_tip_r, Vec3::new(1.15, 1.12, 0.02)),
            ("jaw_tip", jaw, Vec3::new(0.0, 1.30, -1.25)),
        ];
        b.finish(&sockets)
    }
}

struct TemplateBuilder {
    names: Vec<String>,
    parents: Vec<Option<usize>>,
    roles: Vec<JointRole>,
    positions: Vec<Vec3>,
    limits: Vec<Option<SwingTwistLimit>>,
}

impl TemplateBuilder {
    fn new() -> Self {
        Self { names: Vec::new(), parents: Vec::new(), roles: Vec::new(), positions: Vec::new(), limits: Vec::new() }
    }

    fn add(
        &mut self,
        name: &str,
        parent: Option<usize>,
        role: JointRole,
        world_pos: Vec3,
        limit: Option<SwingTwistLimit>,
    ) -> usize {
        let idx = self.names.len();
        self.names.push(name.to_string());
        self.parents.push(parent);
        self.roles.push(role);
        self.positions.push(world_pos);
        self.limits.push(limit);
        idx
    }

    fn joint_named(&self, name: &str) -> usize {
        self.names.iter().position(|n| n == name).unwrap_or(0)
    }

    fn finish(self, sockets_spec: &[(&str, usize, Vec3)]) -> Skeleton {
        let mut joints = Vec::with_capacity(self.names.len());
        for i in 0..self.names.len() {
            let local_pos = match self.parents[i] {
                Some(p) => self.positions[i] - self.positions[p],
                None => self.positions[i],
            };
            joints.push(JointDesc {
                name: self.names[i].clone(),
                parent: self.parents[i],
                role: self.roles[i],
                bind_local: Transform::from_pos(local_pos),
                inverse_bind: Mat4::IDENTITY,
                limit: self.limits[i],
                bone_length: 0.0,
            });
        }
        let sockets = sockets_spec
            .iter()
            .map(|(name, parent_joint, world)| {
                let local_pos = *world - self.positions[*parent_joint];
                SocketDesc { name: (*name).to_string(), parent_joint: *parent_joint, local: Transform::from_pos(local_pos) }
            })
            .collect();
        Skeleton::new(joints, sockets).expect("template skeleton must be valid")
    }
}

/// Dual quaternion `real + eps * dual`. Matches the GPU DQS skinning math:
/// unit real part, dual part orthogonalized to the real part.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DualQuat {
    pub real: Quat,
    pub dual: Quat,
}

impl DualQuat {
    pub const IDENTITY: Self = Self { real: Quat::IDENTITY, dual: Quat::from_xyzw(0.0, 0.0, 0.0, 0.0) };

    pub fn identity() -> Self {
        Self::IDENTITY
    }

    /// Rigid dual quaternion from a rotation and translation.
    pub fn from_trs(translation: Vec3, rotation: Quat) -> Self {
        let r = if rotation.length_squared() < 1e-12 { Quat::IDENTITY } else { rotation.normalize() };
        let t_quat = Quat::from_xyzw(translation.x, translation.y, translation.z, 0.0);
        let dual = (t_quat * r) * 0.5;
        Self { real: r, dual }
    }

    /// Rigid dual quaternion from a 4x4 transform (scale is ignored).
    pub fn from_mat4(m: Mat4) -> Self {
        let t = m.w_axis.truncate();
        let c0 = m.x_axis.truncate();
        let c1 = m.y_axis.truncate();
        let c2 = m.z_axis.truncate();
        let l0 = c0.length();
        let l1 = c1.length();
        let l2 = c2.length();
        let rot = if l0 < 1e-8 || l1 < 1e-8 || l2 < 1e-8 {
            Quat::IDENTITY
        } else {
            let r0 = c0 / l0;
            let r1 = c1 / l1;
            let mut r2 = c2 / l2;
            if r0.cross(r1).dot(r2) < 0.0 {
                r2 = -r2;
            }
            let mat = Mat3::from_cols(r0, r1, r2);
            Quat::from_mat3(&mat).normalize()
        };
        Self::from_trs(t, rot)
    }

    /// Blend up to 4 dual quaternions with hemisphere alignment, exact
    /// normalization and dual-part orthogonalization (GPU-equivalent).
    pub fn blend4(dqs: &[DualQuat], joints: &[u16; 4], weights: &[f32; 4]) -> DualQuat {
        let mut acc_r = Quat::from_xyzw(0.0, 0.0, 0.0, 0.0);
        let mut acc_d = Quat::from_xyzw(0.0, 0.0, 0.0, 0.0);
        let mut have_ref = false;
        let mut ref_real = Quat::IDENTITY;
        for k in 0..4 {
            let w = weights[k];
            if !w.is_finite() || w <= 0.0 {
                continue;
            }
            let Some(dq) = dqs.get(joints[k] as usize) else { continue };
            let sign = if !have_ref {
                have_ref = true;
                ref_real = dq.real;
                1.0
            } else if ref_real.dot(dq.real) < 0.0 {
                -1.0
            } else {
                1.0
            };
            let sw = w * sign;
            acc_r = acc_r + dq.real * sw;
            acc_d = acc_d + dq.dual * sw;
        }
        if !have_ref {
            return Self::IDENTITY;
        }
        let len = acc_r.length();
        if len < 1e-8 || !len.is_finite() {
            return Self::IDENTITY;
        }
        let inv_len = 1.0 / len;
        let real = acc_r * inv_len;
        let mut dual = acc_d * inv_len;
        dual = dual - real * real.dot(dual);
        Self { real, dual }
    }

    /// Transform a point by this rigid dual quaternion.
    pub fn transform_point(&self, p: Vec3) -> Vec3 {
        let tq = self.dual * self.real.conjugate();
        let translation = Vec3::new(tq.x, tq.y, tq.z) * 2.0;
        self.real * p + translation
    }

    /// Transform a direction (rotation only, no translation).
    pub fn transform_dir(&self, d: Vec3) -> Vec3 {
        self.real * d
    }
}

fn transform_from_mat4(m: Mat4) -> Transform {
    let t = m.w_axis.truncate();
    let c0 = m.x_axis.truncate();
    let c1 = m.y_axis.truncate();
    let c2 = m.z_axis.truncate();
    let mut sx = c0.length();
    let sy = c1.length();
    let sz = c2.length();
    if m.determinant() < 0.0 {
        sx = -sx;
    }
    let rot = if sx.abs() < 1e-8 || sy < 1e-8 || sz < 1e-8 {
        Quat::IDENTITY
    } else {
        let rm = Mat3::from_cols(c0 / sx, c1 / sy, c2 / sz);
        Quat::from_mat3(&rm).normalize()
    };
    Transform { pos: t, rot, scale: Vec3::new(sx, sy, sz) }
}
