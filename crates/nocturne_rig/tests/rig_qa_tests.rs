//! W7-1B acceptance tests: DQS math, Geodesic Voxel Binding gap isolation,
//! rigid-plate locking, 12-pose deformation QA (humanoid + winged wyvern),
//! clothing transfer, GLB export/round-trip and 20K-tri GVB performance.

use std::collections::BTreeMap;
use std::ops::Range;
use std::time::Instant;

use nocturne_core::{MeshData, Quat, TextureData, TextureKind, Vec3};
use nocturne_rig::{
    bind_geodesic_voxel, export_rigged_glb, transfer_weights_from_body, verify_rig_deformation,
    BindConfig, DeformationQaConfig, DualQuat, GlbPbrMaterial, JointRole, RiggedGlbPart, RigidIslandRule,
    Skeleton, SkinWeights,
};

// =====================================================================================
// Mesh builders
// =====================================================================================

fn finalize_mesh(mesh: &mut MeshData) {
    let n = mesh.positions.len();
    let mut normals = vec![Vec3::ZERO; n];
    for tri in mesh.indices.chunks_exact(3) {
        let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if a >= n || b >= n || c >= n {
            continue;
        }
        let pa = Vec3::from_array(mesh.positions[a]);
        let pb = Vec3::from_array(mesh.positions[b]);
        let pc = Vec3::from_array(mesh.positions[c]);
        let fnrm = (pb - pa).cross(pc - pa);
        normals[a] += fnrm;
        normals[b] += fnrm;
        normals[c] += fnrm;
    }
    mesh.normals = normals
        .iter()
        .map(|v| {
            if v.is_finite() && v.length_squared() > 1e-16 {
                v.normalize().to_array()
            } else {
                [0.0, 1.0, 0.0]
            }
        })
        .collect();
    mesh.tangents = mesh
        .normals
        .iter()
        .map(|n| {
            let nv = Vec3::from_array(*n);
            let mut t = if nv.x.abs() < 0.8 {
                Vec3::X.cross(nv)
            } else {
                Vec3::Y.cross(nv)
            };
            if t.length_squared() < 1e-12 {
                t = Vec3::X;
            }
            let t = t.normalize();
            [t.x, t.y, t.z, 1.0]
        })
        .collect();
    mesh.uvs.resize(n, [0.0, 0.0]);
    mesh.colors = vec![[1.0, 1.0, 1.0, 1.0]; n];
}

fn append_into(dst: &mut MeshData, src: &MeshData) -> Range<usize> {
    let start = dst.positions.len();
    dst.positions.extend_from_slice(&src.positions);
    dst.uvs.extend_from_slice(&src.uvs);
    dst.indices.extend(src.indices.iter().map(|i| i + start as u32));
    start..dst.positions.len()
}

fn make_box_center_half(center: Vec3, half: Vec3) -> MeshData {
    let mut positions = Vec::new();
    for &sy in &[-1.0f32, 1.0] {
        for &sz in &[-1.0f32, 1.0] {
            for &sx in &[-1.0f32, 1.0] {
                positions.push((center + Vec3::new(sx * half.x, sy * half.y, sz * half.z)).to_array());
            }
        }
    }
    // Vertex index = x + 2*z + 4*y.
    let idx = |x: u32, y: u32, z: u32| x + 2 * z + 4 * y;
    let faces: [[u32; 4]; 6] = [
        [idx(0, 0, 0), idx(1, 0, 0), idx(1, 1, 0), idx(0, 1, 0)], // -Z
        [idx(0, 0, 1), idx(0, 1, 1), idx(1, 1, 1), idx(1, 0, 1)], // +Z
        [idx(0, 0, 0), idx(0, 1, 0), idx(0, 1, 1), idx(0, 0, 1)], // -X
        [idx(1, 0, 0), idx(1, 0, 1), idx(1, 1, 1), idx(1, 1, 0)], // +X
        [idx(0, 0, 0), idx(0, 0, 1), idx(1, 0, 1), idx(1, 0, 0)], // -Y
        [idx(0, 1, 0), idx(1, 1, 0), idx(1, 1, 1), idx(0, 1, 1)], // +Y
    ];
    let mut indices = Vec::new();
    for f in faces {
        indices.extend_from_slice(&[f[0], f[1], f[2], f[0], f[2], f[3]]);
    }
    let mut mesh = MeshData { positions, uvs: vec![[0.0, 0.0]; 8], indices, ..Default::default() };
    finalize_mesh(&mut mesh);
    mesh
}

fn make_sphere(center: Vec3, radii: Vec3, slices: usize, stacks: usize) -> MeshData {
    let mut positions = vec![(center + Vec3::new(0.0, radii.y, 0.0)).to_array()];
    for i in 1..stacks {
        let phi = std::f32::consts::PI * i as f32 / stacks as f32;
        let sp = phi.sin();
        let cp = phi.cos();
        for j in 0..slices {
            let theta = std::f32::consts::TAU * j as f32 / slices as f32;
            let p = center + Vec3::new(radii.x * sp * theta.cos(), radii.y * cp, radii.z * sp * theta.sin());
            positions.push(p.to_array());
        }
    }
    let bottom = positions.len() as u32;
    positions.push((center - Vec3::new(0.0, radii.y, 0.0)).to_array());
    let ring = |i: usize, j: usize| -> u32 { 1 + ((i - 1) * slices + (j % slices)) as u32 };
    let mut indices = Vec::new();
    for j in 0..slices {
        indices.extend_from_slice(&[0, ring(1, j + 1), ring(1, j)]);
    }
    for i in 1..stacks - 1 {
        for j in 0..slices {
            let a = ring(i, j);
            let b = ring(i, j + 1);
            let c = ring(i + 1, j + 1);
            let d = ring(i + 1, j);
            indices.extend_from_slice(&[a, b, c, a, c, d]);
        }
    }
    for j in 0..slices {
        indices.extend_from_slice(&[bottom, ring(stacks - 1, j), ring(stacks - 1, j + 1)]);
    }
    let n = positions.len();
    let mut mesh = MeshData { positions, uvs: vec![[0.0, 0.0]; n], indices, ..Default::default() };
    finalize_mesh(&mut mesh);
    mesh
}

/// Closed tube swept along a polyline with parallel-transport frames.
fn make_tube(points: &[Vec3], radii: &[f32], radial: usize, rings: usize) -> MeshData {
    assert!(points.len() >= 2 && points.len() == radii.len());
    assert!(radial >= 3 && rings >= 1);
    let mut cum = vec![0.0f32; points.len()];
    for i in 1..points.len() {
        cum[i] = cum[i - 1] + points[i - 1].distance(points[i]);
    }
    let total = cum[points.len() - 1].max(1e-6);
    let sample = |dist: f32| -> (Vec3, Vec3, f32) {
        let d = dist.clamp(0.0, total);
        let mut seg = 0usize;
        while seg + 2 < points.len() && d > cum[seg + 1] {
            seg += 1;
        }
        let seg_len = (cum[seg + 1] - cum[seg]).max(1e-9);
        let t = ((d - cum[seg]) / seg_len).clamp(0.0, 1.0);
        let pos = points[seg].lerp(points[seg + 1], t);
        let dir = (points[seg + 1] - points[seg]).normalize_or(Vec3::Z);
        let radius = radii[seg] * (1.0 - t) + radii[seg + 1] * t;
        (pos, dir, radius)
    };
    let mut positions = Vec::new();
    let mut uvs = Vec::new();
    let mut prev_u: Option<Vec3> = None;
    for k in 0..=rings {
        let dist = total * k as f32 / rings as f32;
        let (center, tangent, radius) = sample(dist);
        let mut u = match prev_u {
            Some(pu) => pu - tangent * tangent.dot(pu),
            None => {
                if tangent.y.abs() < 0.9 {
                    tangent.cross(Vec3::Y)
                } else {
                    tangent.cross(Vec3::X)
                }
            }
        };
        if u.length_squared() < 1e-10 {
            u = if tangent.y.abs() < 0.9 { tangent.cross(Vec3::Y) } else { tangent.cross(Vec3::X) };
        }
        let u = u.normalize();
        let v = tangent.cross(u).normalize();
        prev_u = Some(u);
        for j in 0..radial {
            let theta = std::f32::consts::TAU * j as f32 / radial as f32;
            let p = center + (u * theta.cos() + v * theta.sin()) * radius;
            positions.push(p.to_array());
            uvs.push([j as f32 / radial as f32, k as f32 / rings as f32]);
        }
    }
    let start_center = positions.len() as u32;
    positions.push(points[0].to_array());
    uvs.push([0.5, 0.0]);
    let end_center = positions.len() as u32;
    positions.push(points[points.len() - 1].to_array());
    uvs.push([0.5, 1.0]);
    let mut indices = Vec::new();
    let ring_idx = |k: usize, j: usize| -> u32 { (k * radial + (j % radial)) as u32 };
    for k in 0..rings {
        for j in 0..radial {
            let a = ring_idx(k, j);
            let b = ring_idx(k, j + 1);
            let c = ring_idx(k + 1, j + 1);
            let d = ring_idx(k + 1, j);
            indices.extend_from_slice(&[a, b, c, a, c, d]);
        }
    }
    for j in 0..radial {
        let r0 = ring_idx(0, j);
        let r1 = ring_idx(0, j + 1);
        indices.extend_from_slice(&[start_center, r1, r0]);
        let e0 = ring_idx(rings, j);
        let e1 = ring_idx(rings, j + 1);
        indices.extend_from_slice(&[end_center, e0, e1]);
    }
    let mut mesh = MeshData { positions, uvs, indices, ..Default::default() };
    finalize_mesh(&mut mesh);
    mesh
}

fn joint_pos(skeleton: &Skeleton, name: &str) -> Vec3 {
    let positions = skeleton.bind_positions();
    let idx = skeleton.joint_index(name).unwrap_or_else(|| panic!("missing joint {name}"));
    positions[idx]
}

fn build_gap_test_humanoid(skeleton: &Skeleton) -> (MeshData, Range<usize>, Range<usize>, Range<usize>, Range<usize>, Range<usize>) {
    let mut mesh = MeshData::default();
    // Torso: radius 0.085, bottom at y=0.96 (4 cm gap above legs).
    let torso = make_tube(
        &[Vec3::new(0.0, 0.96, 0.0), Vec3::new(0.0, 1.50, 0.0)],
        &[0.085, 0.085],
        18,
        24,
    );
    let torso_range = append_into(&mut mesh, &torso);
    // Left and right legs: thigh centers at ±0.10, radius 0.08 -> 4 cm gap
    // between the inner surfaces of the two legs.
    let leg_pts = |sx: f32| -> Vec<Vec3> {
        vec![
            Vec3::new(sx * 0.10, 0.92, 0.0),
            Vec3::new(sx * 0.10, 0.50, 0.0),
            Vec3::new(sx * 0.10, 0.09, 0.0),
            Vec3::new(sx * 0.10, 0.025, -0.095),
        ]
    };
    let left_leg = make_tube(&leg_pts(-1.0), &[0.080, 0.075, 0.055, 0.040], 14, 26);
    let right_leg = make_tube(&leg_pts(1.0), &[0.080, 0.075, 0.055, 0.040], 14, 26);
    let left_leg_range = append_into(&mut mesh, &left_leg);
    let right_leg_range = append_into(&mut mesh, &right_leg);
    // Arms: shoulder center ±0.18, radius 0.045 -> inner surface ±0.135;
    // torso surface ±0.085 -> 5 cm armpit gap.
    let arm_pts = |sx: f32| -> Vec<Vec3> {
        vec![
            Vec3::new(sx * 0.18, 1.44, 0.0),
            Vec3::new(sx * 0.48, 1.44, 0.0),
            Vec3::new(sx * 0.76, 1.44, 0.0),
            Vec3::new(sx * 0.90, 1.44, 0.0),
        ]
    };
    let left_arm = make_tube(&arm_pts(-1.0), &[0.045, 0.043, 0.038, 0.033], 12, 22);
    let right_arm = make_tube(&arm_pts(1.0), &[0.045, 0.043, 0.038, 0.033], 12, 22);
    let left_arm_range = append_into(&mut mesh, &left_arm);
    let right_arm_range = append_into(&mut mesh, &right_arm);
    // Head ellipsoid.
    let head = make_sphere(joint_pos(skeleton, "head"), Vec3::new(0.09, 0.11, 0.095), 14, 8);
    let _head_range = append_into(&mut mesh, &head);
    finalize_mesh(&mut mesh);
    (mesh, torso_range, left_leg_range, right_leg_range, left_arm_range, right_arm_range)
}

fn build_dense_humanoid(skeleton: &Skeleton, radial: usize, torso_rings: usize, leg_rings: usize, arm_rings: usize) -> MeshData {
    let mut mesh = MeshData::default();
    let torso = make_tube(
        &[Vec3::new(0.0, 0.92, 0.0), Vec3::new(0.0, 1.50, 0.0)],
        &[0.13, 0.14],
        radial,
        torso_rings,
    );
    append_into(&mut mesh, &torso);
    for sign in [-1.0f32, 1.0] {
        let leg = make_tube(
            &[
                Vec3::new(sign * 0.10, 0.92, 0.0),
                Vec3::new(sign * 0.10, 0.50, 0.0),
                Vec3::new(sign * 0.10, 0.09, 0.0),
                Vec3::new(sign * 0.10, 0.025, -0.095),
            ],
            &[0.085, 0.075, 0.055, 0.042],
            radial,
            leg_rings,
        );
        append_into(&mut mesh, &leg);
        let arm = make_tube(
            &[
                Vec3::new(sign * 0.18, 1.44, 0.0),
                Vec3::new(sign * 0.48, 1.44, 0.0),
                Vec3::new(sign * 0.76, 1.44, 0.0),
                Vec3::new(sign * 0.90, 1.44, 0.0),
            ],
            &[0.050, 0.046, 0.040, 0.034],
            radial,
            arm_rings,
        );
        append_into(&mut mesh, &arm);
    }
    let head = make_sphere(joint_pos(skeleton, "head"), Vec3::new(0.10, 0.12, 0.10), radial, 20);
    append_into(&mut mesh, &head);
    finalize_mesh(&mut mesh);
    mesh
}

fn sum_weights_on(w: &[f32; 4], joints: &[u16; 4], targets: &[usize]) -> f32 {
    let mut s = 0.0;
    for k in 0..4 {
        if targets.contains(&(joints[k] as usize)) {
            s += w[k];
        }
    }
    s
}

fn roles_indices(skeleton: &Skeleton, roles: &[JointRole]) -> Vec<usize> {
    skeleton
        .joints
        .iter()
        .enumerate()
        .filter(|(_, j)| roles.iter().any(|r| *r == j.role))
        .map(|(i, _)| i)
        .collect()
}

fn names_indices(skeleton: &Skeleton, pred: impl Fn(&str) -> bool) -> Vec<usize> {
    skeleton
        .joints
        .iter()
        .enumerate()
        .filter(|(_, j)| pred(&j.name))
        .map(|(i, _)| i)
        .collect()
}

fn check_weights_valid(weights: &SkinWeights, vertex_count: usize, joint_count: usize) {
    assert_eq!(weights.joints.len(), vertex_count);
    assert_eq!(weights.weights.len(), vertex_count);
    assert_eq!(weights.rigid_mask.len(), vertex_count);
    for i in 0..vertex_count {
        let mut sum = 0.0f32;
        for k in 0..4 {
            let w = weights.weights[i][k];
            assert!(w.is_finite() && w >= 0.0, "bad weight {w} at vertex {i}");
            sum += w;
            let j = weights.joints[i][k] as usize;
            if w > 0.0 {
                assert!(j < joint_count, "joint {j} out of range at vertex {i}");
            }
        }
        assert!((sum - 1.0).abs() < 1e-4, "weight sum {sum} at vertex {i}");
    }
}

// =====================================================================================
// Test 1: DualQuat rigid match + 180-degree twist radius preservation
// =====================================================================================
#[test]
fn dual_quat_matches_rigid_transform_and_avoids_candy_wrapper_pinch() {
    let axis = Vec3::new(0.3, 1.0, -0.2).normalize();
    let rot = Quat::from_axis_angle(axis, 1.234);
    let translation = Vec3::new(0.7, -0.4, 2.1);
    let m_rigid = nocturne_core::Mat4::from_rotation_translation(rot, translation);
    let m_scaled = nocturne_core::Mat4::from_scale_rotation_translation(Vec3::splat(2.5), rot, translation);
    let dq_m = DualQuat::from_mat4(m_scaled);
    let dq_t = DualQuat::from_trs(translation, rot);
    for p in [
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 2.0, 3.0),
        Vec3::new(-0.5, 0.25, 0.75),
        Vec3::new(4.1, -2.2, 0.3),
    ] {
        let expected = m_rigid.transform_point3(p);
        let got_m = dq_m.transform_point(p);
        let got_t = dq_t.transform_point(p);
        assert!((got_m - expected).length() < 1e-4, "from_mat4 mismatch {got_m:?} vs {expected:?}");
        assert!((got_t - expected).length() < 1e-4, "from_trs mismatch {got_t:?} vs {expected:?}");
        let dir = Vec3::new(1.0, -0.5, 0.25);
        let expected_dir = rot * dir;
        assert!((dq_m.transform_dir(dir) - expected_dir).length() < 1e-5);
    }
    // Single-joint blend4 matches the rigid transform exactly.
    let single = DualQuat::blend4(&[dq_t], &[0, 0, 0, 0], &[1.0, 0.0, 0.0, 0.0]);
    let p = Vec3::new(0.4, 1.7, -0.8);
    assert!((single.transform_point(p) - m_rigid.transform_point3(p)).length() < 1e-4);

    // 180-degree twist about Y: DQS vs LBS on a cylinder cross-section ring.
    let r = 0.5f32;
    let q_id = DualQuat::from_trs(Vec3::ZERO, Quat::IDENTITY);
    let q_half = DualQuat::from_trs(Vec3::ZERO, Quat::from_rotation_y(std::f32::consts::PI));
    let dqs = [q_id, q_half];
    let joints = [0u16, 1, 0, 0];
    let weights = [0.5f32, 0.5, 0.0, 0.0];
    let blended = DualQuat::blend4(&dqs, &joints, &weights);
    let m_half = nocturne_core::Mat4::from_rotation_y(std::f32::consts::PI);
    let mut dqs_radius_sum = 0.0f32;
    let mut lbs_radius_sum = 0.0f32;
    let mut dqs_radius_min = f32::INFINITY;
    let samples = 64;
    for i in 0..samples {
        let theta = std::f32::consts::TAU * i as f32 / samples as f32;
        let p = Vec3::new(r * theta.cos(), 0.0, r * theta.sin());
        let out_dq = blended.transform_point(p);
        let rad_dq = (out_dq.x * out_dq.x + out_dq.z * out_dq.z).sqrt();
        dqs_radius_min = dqs_radius_min.min(rad_dq);
        dqs_radius_sum += rad_dq;
        // Linear blend skinning average of the two rigid matrices.
        let out_lbs = (p + m_half.transform_point3(p)) * 0.5;
        let rad_lbs = (out_lbs.x * out_lbs.x + out_lbs.z * out_lbs.z).sqrt();
        lbs_radius_sum += rad_lbs;
    }
    let dqs_mean_radius_frac = (dqs_radius_sum / samples as f32) / r;
    let lbs_mean_radius_frac = (lbs_radius_sum / samples as f32) / r;
    assert!(
        dqs_radius_min / r >= 0.98,
        "DQS twisted ring pinched: min radius fraction {}",
        dqs_radius_min / r
    );
    assert!(
        dqs_mean_radius_frac >= 0.98,
        "DQS mean radius fraction {dqs_mean_radius_frac} < 0.98"
    );
    assert!(
        lbs_mean_radius_frac < 0.05,
        "LBS reference did not collapse: mean radius fraction {lbs_mean_radius_frac}"
    );
    // Hemisphere-aligned blend of a dual quaternion with its negated copy must not cancel.
    let neg = DualQuat { real: -q_half.real, dual: -q_half.dual };
    let aligned = DualQuat::blend4(&[q_id, neg], &joints, &[0.5, 0.5, 0.0, 0.0]);
    let out = aligned.transform_point(Vec3::new(0.0, 0.0, 1.0));
    let rad = (out.x * out.x + out.z * out.z).sqrt();
    assert!(rad > 0.98, "hemisphere alignment failed, radius {rad}");
}

// =====================================================================================
// Test 2: GVB prevents cross-gap thigh / armpit weight leakage
// =====================================================================================
#[test]
fn gvb_prevents_cross_gap_thigh_and_armpit_weight_leakage() {
    let skeleton = Skeleton::humanoid_warrior();
    assert_eq!(skeleton.joints.len(), 58);
    assert!(skeleton.validate().is_ok());
    let (mesh, _torso, left_leg, right_leg, left_arm, right_arm) = build_gap_test_humanoid(&skeleton);
    let weights = bind_geodesic_voxel(&mesh, &skeleton, &BindConfig::default());
    check_weights_valid(&weights, mesh.positions.len(), skeleton.joints.len());

    let right_leg_joints = roles_indices(
        &skeleton,
        &[JointRole::ThighR, JointRole::ThighTwistR, JointRole::ShinR, JointRole::FootR, JointRole::ToeR],
    );
    let left_leg_joints = roles_indices(
        &skeleton,
        &[JointRole::ThighL, JointRole::ThighTwistL, JointRole::ShinL, JointRole::FootL, JointRole::ToeL],
    );
    let ribcage_joints = roles_indices(
        &skeleton,
        &[
            JointRole::Pelvis,
            JointRole::Spine,
            JointRole::Chest,
            JointRole::Neck,
            JointRole::Head,
            JointRole::Jaw,
        ],
    );
    let mut arm_joints = roles_indices(
        &skeleton,
        &[
            JointRole::ClavicleL,
            JointRole::ClavicleR,
            JointRole::UpperArmL,
            JointRole::UpperArmR,
            JointRole::UpperArmTwistL,
            JointRole::UpperArmTwistR,
            JointRole::ForearmL,
            JointRole::ForearmR,
            JointRole::ForearmTwistL,
            JointRole::ForearmTwistR,
            JointRole::HandL,
            JointRole::HandR,
        ],
    );
    arm_joints.extend(names_indices(&skeleton, |n| {
        ["thumb", "index", "middle", "ring", "pinky"].iter().any(|d| n.starts_with(d))
    }));

    // 0% of left-thigh/leg vertices may receive right-leg weights.
    let mut left_leaks = 0usize;
    let mut left_max_leak = 0.0f32;
    for vi in left_leg.clone() {
        let leak = sum_weights_on(&weights.weights[vi], &weights.joints[vi], &right_leg_joints);
        left_max_leak = left_max_leak.max(leak);
        if leak >= 0.01 {
            left_leaks += 1;
        }
    }
    let mut right_leaks = 0usize;
    let mut right_max_leak = 0.0f32;
    for vi in right_leg.clone() {
        let leak = sum_weights_on(&weights.weights[vi], &weights.joints[vi], &left_leg_joints);
        right_max_leak = right_max_leak.max(leak);
        if leak >= 0.01 {
            right_leaks += 1;
        }
    }
    assert_eq!(left_leaks, 0, "left leg leaked onto right leg weights (max {left_max_leak:.4})");
    assert_eq!(right_leaks, 0, "right leg leaked onto left leg weights (max {right_max_leak:.4})");

    // 0% of arm vertices may leak onto ribcage weights.
    let mut arm_rib_leaks = 0usize;
    let mut arm_cross_leaks = 0usize;
    let mut arm_max_rib = 0.0f32;
    for vi in left_arm.clone().chain(right_arm.clone()) {
        let rib = sum_weights_on(&weights.weights[vi], &weights.joints[vi], &ribcage_joints);
        arm_max_rib = arm_max_rib.max(rib);
        if rib >= 0.01 {
            arm_rib_leaks += 1;
        }
        // Arm vertices should be bound to arm-chain joints (clavicle allowed).
        let arm_w = sum_weights_on(&weights.weights[vi], &weights.joints[vi], &arm_joints);
        if arm_w < 0.5 {
            arm_cross_leaks += 1;
        }
    }
    assert_eq!(arm_rib_leaks, 0, "arm vertices leaked onto ribcage (max {arm_max_rib:.4})");
    assert_eq!(arm_cross_leaks, 0, "arm vertices not dominated by arm bones");

    // Sanity: each region actually got weights from its own bones.
    let left_own: f32 = left_leg
        .clone()
        .map(|vi| sum_weights_on(&weights.weights[vi], &weights.joints[vi], &left_leg_joints))
        .sum::<f32>()
        / left_leg.len() as f32;
    let right_own: f32 = right_leg
        .clone()
        .map(|vi| sum_weights_on(&weights.weights[vi], &weights.joints[vi], &right_leg_joints))
        .sum::<f32>()
        / right_leg.len() as f32;
    assert!(left_own > 0.90, "left leg not bound to left leg bones: {left_own}");
    assert!(right_own > 0.90, "right leg not bound to right leg bones: {right_own}");
}

// =====================================================================================
// Test 3: rigid plate locking keeps steel armor at zero strain across 12 poses
// =====================================================================================
#[test]
fn rigid_plate_locking_keeps_steel_armor_zero_strain_under_12_poses() {
    let skeleton = Skeleton::humanoid_warrior();
    let (mut mesh, torso_range, _ll, _rl, _la, _ra) = build_gap_test_humanoid(&skeleton);

    // Rigid shoulder pauldrons + breastplate islands.
    let pauldron_l = make_sphere(Vec3::new(-0.21, 1.50, 0.0), Vec3::new(0.085, 0.07, 0.095), 12, 7);
    let pauldron_r = make_sphere(Vec3::new(0.21, 1.50, 0.0), Vec3::new(0.085, 0.07, 0.095), 12, 7);
    let breastplate = make_box_center_half(Vec3::new(0.0, 1.31, -0.075), Vec3::new(0.095, 0.16, 0.035));
    let pauldron_l_range = append_into(&mut mesh, &pauldron_l);
    let pauldron_r_range = append_into(&mut mesh, &pauldron_r);
    let breastplate_range = append_into(&mut mesh, &breastplate);
    finalize_mesh(&mut mesh);

    let clav_l = skeleton.joint_index("clavicle_l").unwrap();
    let clav_r = skeleton.joint_index("clavicle_r").unwrap();
    let chest = skeleton.joint_index("chest").unwrap();
    let mut config = BindConfig::default();
    config.rigid_islands = vec![
        RigidIslandRule {
            name: "pauldron_l".into(),
            anchor_joint: Some(clav_l),
            anchor_role: None,
            vertices: pauldron_l_range.clone().collect(),
            bounds: None,
        },
        RigidIslandRule {
            name: "pauldron_r".into(),
            anchor_joint: Some(clav_r),
            anchor_role: None,
            vertices: pauldron_r_range.clone().collect(),
            bounds: None,
        },
        RigidIslandRule {
            name: "breastplate".into(),
            anchor_joint: None,
            anchor_role: Some(JointRole::Chest),
            vertices: breastplate_range.clone().collect(),
            bounds: None,
        },
    ];
    let weights = bind_geodesic_voxel(&mesh, &skeleton, &config);
    check_weights_valid(&weights, mesh.positions.len(), skeleton.joints.len());

    // Plate vertices locked 100% to their anchor; organic body is not rigid.
    for (range, anchor) in [
        (&pauldron_l_range, clav_l),
        (&pauldron_r_range, clav_r),
        (&breastplate_range, chest),
    ] {
        for vi in range.clone() {
            assert!(weights.rigid_mask[vi], "plate vertex {vi} not locked rigid");
            assert_eq!(weights.joints[vi], [anchor as u16, 0, 0, 0]);
            assert_eq!(weights.weights[vi], [1.0, 0.0, 0.0, 0.0]);
        }
    }
    for vi in torso_range.clone() {
        assert!(!weights.rigid_mask[vi], "organic torso vertex {vi} wrongly marked rigid");
    }
    // Rigid rule with bounds also works (breastplate matched by centroid, no vertex list).
    let mut config_bounds = config.clone();
    config_bounds.rigid_islands = vec![RigidIslandRule {
        name: "breastplate_by_bounds".into(),
        anchor_joint: Some(chest),
        anchor_role: None,
        vertices: Vec::new(),
        bounds: Some(nocturne_core::Aabb::from_center_half(
            Vec3::new(0.0, 1.31, -0.075),
            Vec3::new(0.05, 0.05, 0.05),
        )),
    }];
    let w_bounds = bind_geodesic_voxel(&mesh, &skeleton, &config_bounds);
    assert!(breastplate_range.clone().all(|vi| w_bounds.rigid_mask[vi]));
    assert!(torso_range.clone().all(|vi| !w_bounds.rigid_mask[vi]));

    let report = verify_rig_deformation(&mesh, &skeleton, &weights, &DeformationQaConfig::default());
    eprintln!(
        "W7-1B humanoid rigid-plate QA: passed={} poses={} inverted={} organic_stretch={:.4} rigid_strain={:.6} weight_sum_err={:.2e} non_finite={}",
        report.passed,
        report.poses.len(),
        report.inverted_triangles,
        report.max_organic_area_stretch,
        report.max_rigid_plate_strain,
        report.max_weight_sum_error,
        report.non_finite_vertices
    );
    for p in &report.poses {
        eprintln!(
            "  pose {:<36} inv={} organic={:.4} rigid={:.6}",
            p.name, p.inverted_triangles, p.max_organic_area_stretch, p.max_rigid_plate_strain
        );
    }
    assert!(
        report.passed,
        "humanoid rigid-plate deformation QA failed: {}",
        report.diagnostics.join("\n")
    );
    assert_eq!(report.poses.len(), 12);
    assert_eq!(report.inverted_triangles, 0);
    assert!(report.max_rigid_plate_strain < 0.001, "rigid strain {}", report.max_rigid_plate_strain);
    assert!(report.max_organic_area_stretch < 2.8);
    assert_eq!(report.non_finite_vertices, 0);
    assert!(report.max_weight_sum_error < 1e-4);
}

// =====================================================================================
// Test 4: winged quadruped creature binds cleanly and passes 12-pose stress QA
// =====================================================================================
#[test]
fn winged_quadruped_creature_binds_and_passes_12_pose_stress_qa() {
    let skeleton = Skeleton::winged_quadruped_wyvern();
    assert_eq!(skeleton.joints.len(), 74);
    assert!(skeleton.validate().is_ok());
    let mut mesh = MeshData::default();

    // Torso + neck + head continuous tube.
    let torso_pts = [
        joint_pos(&skeleton, "pelvis"),
        joint_pos(&skeleton, "spine_0"),
        joint_pos(&skeleton, "spine_1"),
        joint_pos(&skeleton, "spine_2"),
        joint_pos(&skeleton, "chest"),
        joint_pos(&skeleton, "neck_0"),
        joint_pos(&skeleton, "neck_1"),
        joint_pos(&skeleton, "neck_2"),
        joint_pos(&skeleton, "head"),
        joint_pos(&skeleton, "head") + Vec3::new(0.0, -0.05, -0.17),
    ];
    let torso = make_tube(
        &torso_pts,
        &[0.080, 0.080, 0.082, 0.080, 0.078, 0.070, 0.060, 0.055, 0.065, 0.035],
        20,
        36,
    );
    let torso_range = append_into(&mut mesh, &torso);

    let leg_defs = [
        ("thigh_hind_l", ["thigh_hind_l", "shin_hind_l", "foot_hind_l", "toe_hind_l"]),
        ("thigh_hind_r", ["thigh_hind_r", "shin_hind_r", "foot_hind_r", "toe_hind_r"]),
        ("thigh_front_l", ["thigh_front_l", "shin_front_l", "foot_front_l", "toe_front_l"]),
        ("thigh_front_r", ["thigh_front_r", "shin_front_r", "foot_front_r", "toe_front_r"]),
    ];
    let mut leg_ranges = Vec::new();
    for (_, names) in leg_defs {
        let hip = joint_pos(&skeleton, names[0]);
        let knee = joint_pos(&skeleton, names[1]);
        let pts = vec![
            hip.lerp(knee, 0.35),
            knee,
            joint_pos(&skeleton, names[2]),
            joint_pos(&skeleton, names[3]),
            joint_pos(&skeleton, names[3]) + Vec3::new(0.0, -0.01, -0.08),
        ];
        let leg = make_tube(&pts, &[0.042, 0.040, 0.032, 0.035, 0.022], 10, 14);
        leg_ranges.push(append_into(&mut mesh, &leg));
    }
    let mut wing_ranges = Vec::new();
    for suffix in ["l", "r"] {
        let shoulder = joint_pos(&skeleton, &format!("wing_shoulder_{suffix}"));
        let elbow = joint_pos(&skeleton, &format!("wing_elbow_{suffix}"));
        let pts = vec![
            shoulder.lerp(elbow, 0.35),
            elbow,
            joint_pos(&skeleton, &format!("wing_wrist_{suffix}")),
            joint_pos(&skeleton, &format!("wing_tip_{suffix}")),
            joint_pos(&skeleton, &format!("wing_claw_{suffix}")),
            joint_pos(&skeleton, &format!("wing_claw_{suffix}")) + Vec3::new(0.0, -0.02, 0.04),
        ];
        let wing = make_tube(&pts, &[0.032, 0.030, 0.025, 0.022, 0.018, 0.012], 10, 24);
        wing_ranges.push(append_into(&mut mesh, &wing));
    }
    let tail_pts: Vec<Vec3> = (0..8).map(|i| joint_pos(&skeleton, &format!("tail_{i}"))).collect();
    let mut tail_pts_ext = vec![tail_pts[0].lerp(tail_pts[1], 0.35)];
    tail_pts_ext.extend_from_slice(&tail_pts[1..]);
    tail_pts_ext.push(tail_pts[7] + Vec3::new(0.0, 0.02, 0.12));
    let tail = make_tube(
        &tail_pts_ext,
        &[0.045, 0.042, 0.038, 0.034, 0.030, 0.025, 0.021, 0.018, 0.010],
        10,
        30,
    );
    let tail_range = append_into(&mut mesh, &tail);
    finalize_mesh(&mut mesh);

    let weights = bind_geodesic_voxel(&mesh, &skeleton, &BindConfig::default());
    check_weights_valid(&weights, mesh.positions.len(), skeleton.joints.len());

    let wing_joints = names_indices(&skeleton, |n| n.starts_with("wing_"));
    let mut leg_joints = roles_indices(
        &skeleton,
        &[
            JointRole::ThighL,
            JointRole::ThighR,
            JointRole::ThighTwistL,
            JointRole::ThighTwistR,
            JointRole::ShinL,
            JointRole::ShinR,
            JointRole::FootL,
            JointRole::FootR,
            JointRole::ToeL,
            JointRole::ToeR,
        ],
    );
    leg_joints.extend(names_indices(&skeleton, |n| {
        n.starts_with("shin_twist_") || n.starts_with("claw_")
    }));
    leg_joints.sort_unstable();
    leg_joints.dedup();
    let tail_joints = names_indices(&skeleton, |n| n.starts_with("tail_"));
    let mut torso_joints = roles_indices(
        &skeleton,
        &[
            JointRole::Pelvis,
            JointRole::Spine,
            JointRole::Chest,
            JointRole::Neck,
            JointRole::Head,
            JointRole::Jaw,
        ],
    );
    torso_joints.extend(names_indices(&skeleton, |n| {
        n.starts_with("horn_") || n.starts_with("ear_") || n.starts_with("mandible_") || n.starts_with("mane_")
    }));
    torso_joints.sort_unstable();
    torso_joints.dedup();

    // Clean separation: wings only wing bones; tail only tail bones; legs only
    // leg bones; torso dominated by torso core bones.
    for r in &wing_ranges {
        for vi in r.clone() {
            let own = sum_weights_on(&weights.weights[vi], &weights.joints[vi], &wing_joints);
            let other = sum_weights_on(&weights.weights[vi], &weights.joints[vi], &leg_joints)
                + sum_weights_on(&weights.weights[vi], &weights.joints[vi], &tail_joints)
                + sum_weights_on(&weights.weights[vi], &weights.joints[vi], &torso_joints);
            assert!(own > 0.90, "wing vertex {vi} own weight {own}");
            assert!(other < 0.01, "wing vertex {vi} leaked {other} onto torso/legs/tail");
        }
    }
    let mut tail_own_frac = 0.0f32;
    let mut tail_torso_leak_max = 0.0f32;
    let mut tail_other_leak_max = 0.0f32;
    for vi in tail_range.clone() {
        let own = sum_weights_on(&weights.weights[vi], &weights.joints[vi], &tail_joints);
        let torso = sum_weights_on(&weights.weights[vi], &weights.joints[vi], &torso_joints);
        let other = sum_weights_on(&weights.weights[vi], &weights.joints[vi], &wing_joints)
            + sum_weights_on(&weights.weights[vi], &weights.joints[vi], &leg_joints);
        tail_own_frac += own;
        tail_torso_leak_max = tail_torso_leak_max.max(torso);
        tail_other_leak_max = tail_other_leak_max.max(other);
    }
    let tail_own_frac = tail_own_frac / tail_range.len() as f32;
    assert!(tail_own_frac > 0.85, "tail average own weight only {tail_own_frac}");
    assert!(tail_other_leak_max < 0.01, "tail leaked onto wings/legs {tail_other_leak_max}");
    assert!(tail_torso_leak_max < 0.25, "tail leaked onto torso {tail_torso_leak_max}");
    for r in &leg_ranges {
        let mut own_sum = 0.0f32;
        for vi in r.clone() {
            let own = sum_weights_on(&weights.weights[vi], &weights.joints[vi], &leg_joints);
            let other = sum_weights_on(&weights.weights[vi], &weights.joints[vi], &wing_joints)
                + sum_weights_on(&weights.weights[vi], &weights.joints[vi], &tail_joints);
            own_sum += own;
            assert!(own > 0.85, "leg vertex {vi} own weight {own}");
            assert!(other < 0.01, "leg vertex {vi} leaked onto wing/tail {other}");
        }
        assert!(own_sum / r.len() as f32 > 0.95);
    }
    for vi in torso_range.clone() {
        let own = sum_weights_on(&weights.weights[vi], &weights.joints[vi], &torso_joints);
        let other = sum_weights_on(&weights.weights[vi], &weights.joints[vi], &wing_joints)
            + sum_weights_on(&weights.weights[vi], &weights.joints[vi], &leg_joints)
            + sum_weights_on(&weights.weights[vi], &weights.joints[vi], &tail_joints);
        assert!(own > 0.88, "torso vertex {vi} own weight {own}");
        assert!(other < 0.02, "torso vertex {vi} leaked onto wing/leg/tail {other}");
    }

    let report = verify_rig_deformation(&mesh, &skeleton, &weights, &DeformationQaConfig::default());
    eprintln!(
        "W7-1B wyvern 12-pose QA: passed={} poses={} inverted={} organic_stretch={:.4} rigid_strain={:.6} weight_sum_err={:.2e} non_finite={} tail_avg_own={:.3} tail_max_torso_leak={:.3}",
        report.passed,
        report.poses.len(),
        report.inverted_triangles,
        report.max_organic_area_stretch,
        report.max_rigid_plate_strain,
        report.max_weight_sum_error,
        report.non_finite_vertices,
        tail_own_frac,
        tail_torso_leak_max
    );
    for p in &report.poses {
        eprintln!(
            "  pose {:<36} inv={} organic={:.4} rigid={:.6}",
            p.name, p.inverted_triangles, p.max_organic_area_stretch, p.max_rigid_plate_strain
        );
    }
    assert!(
        report.passed,
        "wyvern deformation QA failed: {}",
        report.diagnostics.join("\n")
    );
    assert_eq!(report.poses.len(), 12);
    assert_eq!(report.inverted_triangles, 0);
    assert_eq!(report.non_finite_vertices, 0);
}

// =====================================================================================
// Test 5: clothing weight transfer handles layered garments
// =====================================================================================
#[test]
fn clothing_weight_transfer_handles_layered_garments() {
    let skeleton = Skeleton::humanoid_warrior();
    let body = make_tube(
        &[Vec3::new(0.0, 0.95, 0.0), Vec3::new(0.0, 1.48, 0.0)],
        &[0.10, 0.12],
        20,
        24,
    );
    let body_weights = bind_geodesic_voxel(&body, &skeleton, &BindConfig::default());
    check_weights_valid(&body_weights, body.positions.len(), skeleton.joints.len());

    // Draped tunic shell: slightly larger tube wrapping the torso, plus a skirt
    // flare below the waist.
    let garment = make_tube(
        &[
            Vec3::new(0.0, 0.80, 0.0),
            Vec3::new(0.0, 1.00, 0.0),
            Vec3::new(0.0, 1.24, 0.0),
            Vec3::new(0.0, 1.50, 0.0),
        ],
        &[0.145, 0.135, 0.140, 0.135],
        20,
        28,
    );
    let gw = transfer_weights_from_body(&garment, &body, &body_weights);
    check_weights_valid(&gw, garment.positions.len(), skeleton.joints.len());
    assert_eq!(gw.rigid_mask.len(), garment.positions.len());
    assert!(gw.rigid_mask.iter().all(|r| !*r));
    // Transferred weights must be smooth across garment edges too.
    let mut edges: Vec<(usize, usize)> = Vec::new();
    for tri in garment.indices.chunks_exact(3) {
        for e in 0..3 {
            let a = tri[e] as usize;
            let b = tri[(e + 1) % 3] as usize;
            edges.push(if a < b { (a, b) } else { (b, a) });
        }
    }
    edges.sort_unstable();
    edges.dedup();
    let mut sum_l1 = 0.0f32;
    for &(a, b) in &edges {
        let mut map: BTreeMap<u16, f32> = BTreeMap::new();
        for k in 0..4 {
            *map.entry(gw.joints[a][k]).or_insert(0.0) += gw.weights[a][k];
            *map.entry(gw.joints[b][k]).or_insert(0.0) -= gw.weights[b][k];
        }
        let dense_l1: f32 = map.values().map(|v| v.abs()).sum::<f32>() * 0.5;
        sum_l1 += dense_l1;
    }
    let avg_diff = sum_l1 / edges.len().max(1) as f32;
    eprintln!(
        "W7-1B clothing transfer: garment_verts={} edges={} avg_edge_weight_l1={:.4}",
        garment.positions.len(),
        edges.len(),
        avg_diff
    );
    assert!(avg_diff < 0.25, "garment weights not smooth: avg edge L1 {avg_diff}");
    // The garment must carry real multi-joint weights across its length.
    let multi = gw
        .weights
        .iter()
        .filter(|w| w.iter().filter(|x| **x > 0.01).count() >= 2)
        .count();
    assert!(multi > 0, "transferred garment has no blended multi-joint weights");
}

// =====================================================================================
// Minimal JSON parser for direct GLB schema verification in Test 6
// =====================================================================================
#[derive(Debug, Clone)]
enum J {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(BTreeMap<String, J>),
}

impl J {
    fn get(&self, k: &str) -> Option<&J> {
        match self {
            J::Obj(m) => m.get(k),
            _ => None,
        }
    }
    fn arr(&self) -> &[J] {
        match self {
            J::Arr(a) => a,
            _ => panic!("expected JSON array, got {self:?}"),
        }
    }
    fn obj(&self) -> &BTreeMap<String, J> {
        match self {
            J::Obj(m) => m,
            _ => panic!("expected JSON object, got {self:?}"),
        }
    }
    fn str(&self) -> &str {
        match self {
            J::Str(s) => s,
            _ => panic!("expected JSON string, got {self:?}"),
        }
    }
    fn f64(&self) -> f64 {
        match self {
            J::Num(n) => *n,
            _ => panic!("expected JSON number, got {self:?}"),
        }
    }
    fn u64(&self) -> u64 {
        self.f64() as u64
    }
    fn bool(&self) -> bool {
        match self {
            J::Bool(b) => *b,
            _ => panic!("expected JSON bool, got {self:?}"),
        }
    }
}

struct JsonParser<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> JsonParser<'a> {
    fn parse(s: &'a str) -> Result<J, String> {
        let mut p = Self { b: s.as_bytes(), i: 0 };
        let v = p.value()?;
        p.ws();
        if p.i != p.b.len() {
            return Err(format!("trailing bytes at {}", p.i));
        }
        Ok(v)
    }
    fn ws(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\n' | b'\r' | b'\t') {
            self.i += 1;
        }
    }
    fn value(&mut self) -> Result<J, String> {
        self.ws();
        if self.i >= self.b.len() {
            return Err("unexpected end".into());
        }
        match self.b[self.i] {
            b'{' => self.object(),
            b'[' => self.array(),
            b'"' => self.string().map(J::Str),
            b't' => {
                self.lit("true")?;
                Ok(J::Bool(true))
            }
            b'f' => {
                self.lit("false")?;
                Ok(J::Bool(false))
            }
            b'n' => {
                self.lit("null")?;
                Ok(J::Null)
            }
            _ => self.number(),
        }
    }
    fn lit(&mut self, s: &str) -> Result<(), String> {
        if self.b[self.i..].starts_with(s.as_bytes()) {
            self.i += s.len();
            Ok(())
        } else {
            Err(format!("bad literal at {}", self.i))
        }
    }
    fn object(&mut self) -> Result<J, String> {
        self.i += 1;
        let mut m = BTreeMap::new();
        self.ws();
        if self.i < self.b.len() && self.b[self.i] == b'}' {
            self.i += 1;
            return Ok(J::Obj(m));
        }
        loop {
            self.ws();
            let k = self.string()?;
            self.ws();
            if self.i >= self.b.len() || self.b[self.i] != b':' {
                return Err(format!("expected ':' at {}", self.i));
            }
            self.i += 1;
            let v = self.value()?;
            m.insert(k, v);
            self.ws();
            if self.i >= self.b.len() {
                return Err("unterminated object".into());
            }
            match self.b[self.i] {
                b',' => self.i += 1,
                b'}' => {
                    self.i += 1;
                    return Ok(J::Obj(m));
                }
                _ => return Err(format!("expected ',' or '}}' at {}", self.i)),
            }
        }
    }
    fn array(&mut self) -> Result<J, String> {
        self.i += 1;
        self.ws();
        let mut a = Vec::new();
        if self.i < self.b.len() && self.b[self.i] == b']' {
            self.i += 1;
            return Ok(J::Arr(a));
        }
        loop {
            let v = self.value()?;
            a.push(v);
            self.ws();
            if self.i >= self.b.len() {
                return Err("unterminated array".into());
            }
            match self.b[self.i] {
                b',' => self.i += 1,
                b']' => {
                    self.i += 1;
                    return Ok(J::Arr(a));
                }
                _ => return Err(format!("expected ',' or ']' at {}", self.i)),
            }
        }
    }
    fn string(&mut self) -> Result<String, String> {
        if self.i >= self.b.len() || self.b[self.i] != b'"' {
            return Err(format!("expected string at {}", self.i));
        }
        self.i += 1;
        let mut s = String::new();
        while self.i < self.b.len() {
            let c = self.b[self.i];
            self.i += 1;
            match c {
                b'"' => return Ok(s),
                b'\\' => {
                    if self.i >= self.b.len() {
                        return Err("bad escape".into());
                    }
                    let e = self.b[self.i];
                    self.i += 1;
                    match e {
                        b'"' => s.push('"'),
                        b'\\' => s.push('\\'),
                        b'/' => s.push('/'),
                        b'n' => s.push('\n'),
                        b'r' => s.push('\r'),
                        b't' => s.push('\t'),
                        b'u' => {
                            let hex = std::str::from_utf8(&self.b[self.i..self.i + 4]).map_err(|e| e.to_string())?;
                            let cp = u32::from_str_radix(hex, 16).map_err(|e| e.to_string())?;
                            s.push(char::from_u32(cp).unwrap_or('?'));
                            self.i += 4;
                        }
                        _ => return Err(format!("bad escape \\{}", e as char)),
                    }
                }
                _ => s.push(c as char),
            }
        }
        Err("unterminated string".into())
    }
    fn number(&mut self) -> Result<J, String> {
        let start = self.i;
        while self.i < self.b.len()
            && matches!(self.b[self.i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
        {
            self.i += 1;
        }
        let text = std::str::from_utf8(&self.b[start..self.i]).map_err(|e| e.to_string())?;
        text.parse::<f64>().map(J::Num).map_err(|e| format!("bad number {text}: {e}"))
    }
}

fn parse_glb(bytes: &[u8]) -> (u32, J, Vec<u8>) {
    assert!(bytes.len() >= 20, "glb too short");
    let u32_at = |at: usize| -> u32 { u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) };
    assert_eq!(&bytes[0..4], b"glTF");
    let version = u32_at(4);
    assert_eq!(version, 2);
    let declared = u32_at(8) as usize;
    assert_eq!(declared, bytes.len(), "glb length header mismatch");
    let json_len = u32_at(12) as usize;
    assert_eq!(u32_at(16), 0x4E4F534A);
    assert_eq!(json_len % 4, 0, "json chunk not 4-byte aligned");
    let json_raw = &bytes[20..20 + json_len];
    let json_str = std::str::from_utf8(json_raw).expect("json chunk utf8");
    let json = JsonParser::parse(json_str.trim_end_matches([' ', '\0'])).expect("valid JSON chunk");
    let off = 20 + json_len;
    assert!(off + 8 <= bytes.len(), "missing BIN chunk");
    let bin_len = u32_at(off) as usize;
    assert_eq!(u32_at(off + 4), 0x004E4942);
    assert_eq!(bin_len % 4, 0, "bin chunk not 4-byte aligned");
    let bin = bytes[off + 8..off + 8 + bin_len].to_vec();
    assert_eq!(off + 8 + bin_len, bytes.len(), "trailing bytes after BIN chunk");
    (version, json, bin)
}

fn accessor_slice<'a>(doc: &'a J, bin: &'a [u8], acc_idx: u64) -> (&'a [u8], &'a J, &'a J) {
    let acc = &doc.get("accessors").unwrap().arr()[acc_idx as usize];
    let view_idx = acc.get("bufferView").unwrap().u64() as usize;
    let view = &doc.get("bufferViews").unwrap().arr()[view_idx];
    let offset = view.get("byteOffset").map(|v| v.u64() as usize).unwrap_or(0)
        + acc.get("byteOffset").map(|v| v.u64() as usize).unwrap_or(0);
    let comp_size = match acc.get("componentType").unwrap().u64() {
        5120 | 5121 => 1,
        5122 | 5123 => 2,
        5125 | 5126 => 4,
        other => panic!("unexpected componentType {other}"),
    };
    let comps = match acc.get("type").unwrap().str() {
        "SCALAR" => 1,
        "VEC2" => 2,
        "VEC3" => 3,
        "VEC4" => 4,
        "MAT4" => 16,
        other => panic!("unexpected type {other}"),
    };
    let count = acc.get("count").unwrap().u64() as usize;
    let len = count * comps * comp_size;
    let bytes = &bin[offset..offset + len];
    assert_eq!(view.get("buffer").unwrap().u64(), 0);
    (bytes, acc, view)
}

fn read_acc_f32s(doc: &J, bin: &[u8], idx: u64) -> Vec<f32> {
    let (bytes, _, _) = accessor_slice(doc, bin, idx);
    bytes.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect()
}

fn read_acc_u16s(doc: &J, bin: &[u8], idx: u64) -> Vec<u16> {
    let (bytes, _, _) = accessor_slice(doc, bin, idx);
    bytes.chunks_exact(2).map(|c| u16::from_le_bytes(c.try_into().unwrap())).collect()
}

fn read_acc_u32s(doc: &J, bin: &[u8], idx: u64) -> Vec<u32> {
    let (bytes, _, _) = accessor_slice(doc, bin, idx);
    bytes.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect()
}

// =====================================================================================
// Test 6: GLB export round-trips cleanly
// =====================================================================================
#[test]
fn export_rigged_glb_roundtrips_cleanly() {
    let skeleton = Skeleton::humanoid_warrior();
    let mesh1 = make_tube(
        &[Vec3::new(0.0, 0.98, 0.0), Vec3::new(0.0, 1.46, 0.0)],
        &[0.10, 0.13],
        12,
        10,
    );
    let weights1 = bind_geodesic_voxel(&mesh1, &skeleton, &BindConfig::default());
    check_weights_valid(&weights1, mesh1.positions.len(), skeleton.joints.len());
    let mesh2 = make_tube(
        &[
            Vec3::new(0.18, 1.44, 0.0),
            Vec3::new(0.48, 1.44, 0.0),
            Vec3::new(0.76, 1.44, 0.0),
        ],
        &[0.045, 0.042, 0.036],
        10,
        10,
    );
    let weights2 = bind_geodesic_voxel(&mesh2, &skeleton, &BindConfig::default());
    check_weights_valid(&weights2, mesh2.positions.len(), skeleton.joints.len());

    let tex_albedo = TextureData::solid(4, 4, TextureKind::Srgb, [170, 120, 80, 255]);
    let tex_normal = TextureData::solid(4, 4, TextureKind::Linear, [128, 128, 255, 255]);
    let tex_orm = TextureData::solid(4, 4, TextureKind::Linear, [255, 170, 220, 128]);
    let mat1 = GlbPbrMaterial {
        name: "warrior_steel".into(),
        base_color: [0.62, 0.6, 0.55, 1.0],
        metallic: 0.9,
        roughness: 0.35,
        emissive: [0.02, 0.01, 0.0],
        albedo: Some(tex_albedo),
        normal: Some(tex_normal),
        orm: Some(tex_orm),
        double_sided: false,
    };
    let mat2 = GlbPbrMaterial {
        name: "warrior_cloth".into(),
        base_color: [0.3, 0.1, 0.08, 1.0],
        metallic: 0.0,
        roughness: 0.85,
        emissive: [0.0, 0.0, 0.0],
        albedo: None,
        normal: None,
        orm: None,
        double_sided: true,
    };
    let parts = vec![
        RiggedGlbPart { name: "torso".into(), mesh: mesh1.clone(), weights: weights1.clone(), material: mat1 },
        RiggedGlbPart { name: "arm_r".into(), mesh: mesh2.clone(), weights: weights2.clone(), material: mat2 },
    ];
    let bytes = export_rigged_glb("test_warrior", &parts, &skeleton);

    // --- Binary container + JSON schema direct verification -------------------
    let (version, doc, bin) = parse_glb(&bytes);
    assert_eq!(version, 2);
    assert_eq!(doc.get("asset").unwrap().get("version").unwrap().str(), "2.0");
    assert_eq!(doc.get("scenes").unwrap().arr().len(), 1);
    assert_eq!(doc.get("skins").unwrap().arr().len(), 1);
    let skin = &doc.get("skins").unwrap().arr()[0];
    let skin_joints = skin.get("joints").unwrap().arr();
    assert_eq!(skin_joints.len(), skeleton.joints.len());
    for (i, jn) in skin_joints.iter().enumerate() {
        assert_eq!(jn.u64() as usize, i);
    }
    let ibm_acc_idx = skin.get("inverseBindMatrices").unwrap().u64();
    let ibm_vals = read_acc_f32s(&doc, &bin, ibm_acc_idx);
    assert_eq!(ibm_vals.len(), skeleton.joints.len() * 16);
    for (ji, joint) in skeleton.joints.iter().enumerate() {
        let expected = joint.inverse_bind.to_cols_array();
        for k in 0..16 {
            assert!(
                (ibm_vals[ji * 16 + k] - expected[k]).abs() < 1e-5,
                "inverse bind mismatch joint {ji} component {k}"
            );
        }
    }

    // Nodes: joint hierarchy + sockets + mesh nodes.
    let node_count = skeleton.joints.len() + skeleton.sockets.len() + parts.len();
    let nodes = doc.get("nodes").unwrap().arr();
    assert_eq!(nodes.len(), node_count);
    for (ji, joint) in skeleton.joints.iter().enumerate() {
        assert_eq!(nodes[ji].get("name").unwrap().str(), joint.name);
        let kids = nodes[ji].get("children").map(|c| c.arr()).unwrap_or(&[]);
        for socket_idx in 0..skeleton.sockets.len() {
            let s = &skeleton.sockets[socket_idx];
            if s.parent_joint == ji {
                let node_id = skeleton.joints.len() + socket_idx;
                assert!(kids.iter().any(|k| k.u64() as usize == node_id), "socket not child of joint");
                let sn = &nodes[node_id];
                assert_eq!(sn.get("name").unwrap().str(), s.name);
                assert!(sn.get("extras").unwrap().get("nocturne_socket").unwrap().bool());
                let tr = sn.get("translation").unwrap().arr();
                assert!((tr[0].f64() as f32 - s.local.pos.x).abs() < 1e-5);
                assert!((tr[1].f64() as f32 - s.local.pos.y).abs() < 1e-5);
                assert!((tr[2].f64() as f32 - s.local.pos.z).abs() < 1e-5);
            }
        }
        if let Some(parent) = joint.parent {
            let pk = nodes[parent].get("children").unwrap().arr();
            assert!(pk.iter().any(|k| k.u64() as usize == ji), "joint {ji} not in parent {parent} children");
        }
    }
    let socket_count = skeleton.sockets.iter().filter(|s| s.name.starts_with("cape_pin")).count();
    assert_eq!(socket_count, 2);
    assert_eq!(
        skeleton.sockets.iter().filter(|s| s.name.contains("blade")).count(),
        2
    );
    // Socket world transform after evaluating the bind pose matches the bind
    // global matrix * socket local.
    let bind_globals = skeleton.bind_globals();
    let blade_tip = skeleton.socket_world_transform("blade_tip", &bind_globals).unwrap();
    assert!((blade_tip.pos.z - (-1.15)).abs() < 1e-4);

    // Meshes + accessors.
    let meshes = doc.get("meshes").unwrap().arr();
    assert_eq!(meshes.len(), parts.len());
    for (pi, part) in parts.iter().enumerate() {
        let mesh_j = &meshes[pi];
        let prims = mesh_j.get("primitives").unwrap().arr();
        assert_eq!(prims.len(), 1);
        let prim = &prims[0];
        let attrs = prim.get("attributes").unwrap().obj();
        for key in ["POSITION", "NORMAL", "TANGENT", "TEXCOORD_0", "JOINTS_0", "WEIGHTS_0"] {
            assert!(attrs.contains_key(key), "missing attribute {key}");
        }
        let n = part.mesh.positions.len();
        let pos_acc = attrs["POSITION"].u64();
        let (_, acc_pos, _) = accessor_slice(&doc, &bin, pos_acc);
        assert_eq!(acc_pos.get("componentType").unwrap().u64(), 5126);
        assert_eq!(acc_pos.get("type").unwrap().str(), "VEC3");
        assert_eq!(acc_pos.get("count").unwrap().u64() as usize, n);
        assert!(acc_pos.get("min").is_some() && acc_pos.get("max").is_some());
        let joints_acc = attrs["JOINTS_0"].u64();
        let (_, acc_j, _) = accessor_slice(&doc, &bin, joints_acc);
        assert_eq!(acc_j.get("componentType").unwrap().u64(), 5123);
        assert_eq!(acc_j.get("type").unwrap().str(), "VEC4");
        assert_eq!(acc_j.get("count").unwrap().u64() as usize, n);
        let weights_acc = attrs["WEIGHTS_0"].u64();
        let (_, acc_w, _) = accessor_slice(&doc, &bin, weights_acc);
        assert_eq!(acc_w.get("componentType").unwrap().u64(), 5126);
        assert_eq!(acc_w.get("type").unwrap().str(), "VEC4");
        let u16s = read_acc_u16s(&doc, &bin, joints_acc);
        let f32s = read_acc_f32s(&doc, &bin, weights_acc);
        assert_eq!(u16s.len(), n * 4);
        assert_eq!(f32s.len(), n * 4);
        for vi in 0..n {
            let mut sum = 0.0f32;
            for k in 0..4 {
                assert_eq!(u16s[vi * 4 + k] as usize, part.weights.joints[vi][k] as usize);
                assert!((f32s[vi * 4 + k] - part.weights.weights[vi][k]).abs() < 1e-5);
                sum += f32s[vi * 4 + k];
            }
            assert!((sum - 1.0).abs() < 1e-4);
        }
        let idx_acc = prim.get("indices").unwrap().u64();
        let idxs = read_acc_u32s(&doc, &bin, idx_acc);
        assert!(!idxs.is_empty() && idxs.len() % 3 == 0);
        assert!(idxs.iter().all(|&i| (i as usize) < n));
        assert_eq!(idxs.len() / 3, part.mesh.indices.len() / 3);
        assert_eq!(prim.get("mode").map(|m| m.u64()).unwrap_or(4), 4);
        assert_eq!(prim.get("material").unwrap().u64() as usize, pi);
    }

    // Materials + PNG images.
    let materials = doc.get("materials").unwrap().arr();
    assert_eq!(materials.len(), 2);
    let m0 = &materials[0];
    assert_eq!(m0.get("name").unwrap().str(), "warrior_steel");
    assert_eq!(m0.get("pbrMetallicRoughness").unwrap().get("metallicFactor").unwrap().f64(), 0.9);
    let images = doc.get("images").unwrap().arr();
    assert_eq!(images.len(), 3); // albedo + normal + ORM on part 0
    let textures = doc.get("textures").unwrap().arr();
    assert_eq!(textures.len(), 3);
    for img in images {
        assert_eq!(img.get("mimeType").unwrap().str(), "image/png");
        let view_idx = img.get("bufferView").unwrap().u64() as usize;
        let view = &doc.get("bufferViews").unwrap().arr()[view_idx];
        let off = view.get("byteOffset").unwrap().u64() as usize;
        let len = view.get("byteLength").unwrap().u64() as usize;
        let png = &bin[off..off + len];
        assert_eq!(&png[..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
        assert_eq!(&png[12..16], b"IHDR");
    }

    // --- Existing stable nocturne_asset::load_glb fields ----------------------
    let model = nocturne_asset::load_glb("test_warrior", &bytes).expect("load_glb roundtrip failed");
    assert_eq!(model.parts.len(), parts.len());
    assert_eq!(model.materials.len(), 2);
    for (pi, part) in parts.iter().enumerate() {
        let loaded = &model.parts[pi];
        assert_eq!(loaded.name, part.name);
        assert_eq!(loaded.mesh.positions.len(), part.mesh.positions.len());
        assert_eq!(loaded.mesh.indices.len(), part.mesh.indices.len());
        assert_eq!(loaded.material, pi);
        assert!(loaded.local.pos.length() < 1e-5);
    }
    assert!(model.warnings.is_empty(), "unexpected load_glb warnings: {:?}", model.warnings);
    let lm0 = &model.materials[0];
    assert_eq!(lm0.name, "warrior_steel");
    assert!((lm0.metallic - 0.9).abs() < 1e-5);
    assert!((lm0.roughness - 0.35).abs() < 1e-5);
    assert!(lm0.albedo.is_some());
    assert!(lm0.normal.is_some());
    assert!(lm0.orm.is_some());
    let lm1 = &model.materials[1];
    assert_eq!(lm1.name, "warrior_cloth");
    assert!(lm1.albedo.is_none());
    assert!(lm1.double_sided);
    // Verify decoded albedo pixels round-tripped through our pure-Rust PNG encoder.
    let albedo = lm0.albedo.as_ref().unwrap();
    assert_eq!((albedo.width, albedo.height), (4, 4));
    assert_eq!(&albedo.pixels[0..4], &[170, 120, 80, 255]);
}

// =====================================================================================
// Test 7: Geodesic Voxel Binding 20K-triangle performance budget
// =====================================================================================
#[test]
fn gvb_perf_budget_20k_tris() {
    let skeleton = Skeleton::humanoid_warrior();
    // Tune ring densities to land near 20,000 triangles.
    let mesh = build_dense_humanoid(&skeleton, 28, 44, 72, 70);
    let tris = mesh.indices.len() / 3;
    assert!(tris >= 18_000 && tris <= 22_000, "expected ~20K triangles, got {tris}");
    let config = BindConfig::default();
    assert_eq!(config.voxel_resolution, 96);
    let t0 = Instant::now();
    let weights = bind_geodesic_voxel(&mesh, &skeleton, &config);
    let elapsed = t0.elapsed();
    eprintln!(
        "W7-1B GVB perf: tris={} verts={} voxel_res={} time_ms={:.2}",
        tris,
        mesh.positions.len(),
        config.voxel_resolution,
        elapsed.as_secs_f64() * 1000.0
    );
    check_weights_valid(&weights, mesh.positions.len(), skeleton.joints.len());
    assert!(
        elapsed.as_secs_f64() < 2.5,
        "GVB 20K-tri bind took {:.3}s (budget 2.5s)",
        elapsed.as_secs_f64()
    );
    // Every vertex should have a real closest-bone influence, not an empty fallback.
    assert!(weights.weights.iter().all(|w| w[0] > 0.0));
}

/// Duplicate the tube's longitudinal UV-seam ring so the two sides of the seam
/// only touch through coincident 3D positions (distinct vertex indices).
fn split_tube_uv_seam(tube: &MeshData, radial: usize, rings: usize) -> MeshData {
    let mut mesh = tube.clone();
    let n0 = mesh.positions.len();
    for k in 0..=rings {
        let src = k * radial;
        mesh.positions.push(tube.positions[src]);
        mesh.uvs.push(tube.uvs[src]);
    }
    let ring_idx = |k: usize, j: usize| -> u32 { (k * radial + (j % radial)) as u32 };
    let seam_idx = |k: usize| -> u32 { (n0 + k) as u32 };
    let mut indices = Vec::new();
    for k in 0..rings {
        for j in 0..radial {
            let a = ring_idx(k, j);
            let d = ring_idx(k + 1, j);
            let (b, c) = if j + 1 == radial {
                (seam_idx(k), seam_idx(k + 1))
            } else {
                (ring_idx(k, j + 1), ring_idx(k + 1, j + 1))
            };
            indices.extend_from_slice(&[a, b, c, a, c, d]);
        }
    }
    let start_center = ((rings + 1) * radial) as u32;
    let end_center = start_center + 1;
    for j in 0..radial {
        let r0 = ring_idx(0, j);
        let r1 = if j + 1 == radial { seam_idx(0) } else { ring_idx(0, j + 1) };
        indices.extend_from_slice(&[start_center, r1, r0]);
        let e0 = ring_idx(rings, j);
        let e1 = if j + 1 == radial { seam_idx(rings) } else { ring_idx(rings, j + 1) };
        indices.extend_from_slice(&[end_center, e0, e1]);
    }
    mesh.indices = indices;
    finalize_mesh(&mut mesh);
    mesh
}

// =====================================================================================
// Test 8: UV-seam duplicate vertices bind identically and never crack
// =====================================================================================
#[test]
fn uv_seam_split_mesh_has_zero_deformation_cracks() {
    let skeleton = Skeleton::humanoid_warrior();
    let radial = 16usize;
    let rings = 12usize;
    let tube = make_tube(
        &[
            Vec3::new(0.0, 0.95, 0.0),
            Vec3::new(0.0, 1.30, 0.0),
            Vec3::new(0.0, 1.48, 0.0),
        ],
        &[0.12, 0.14, 0.11],
        radial,
        rings,
    );
    let mesh = split_tube_uv_seam(&tube, radial, rings);
    assert_eq!(mesh.positions.len(), tube.positions.len() + rings + 1);
    let weights = bind_geodesic_voxel(&mesh, &skeleton, &BindConfig::default());
    check_weights_valid(&weights, mesh.positions.len(), skeleton.joints.len());

    // Every seam duplicate must be bit-identical to its original counterpart.
    let dup_base = mesh.positions.len() - (rings + 1);
    for k in 0..=rings {
        let orig = k * radial;
        let dup = dup_base + k;
        assert_eq!(weights.joints[orig], weights.joints[dup], "joints differ at seam ring {k}");
        assert_eq!(weights.weights[orig], weights.weights[dup], "weights differ at seam ring {k}");
    }

    let report = verify_rig_deformation(&mesh, &skeleton, &weights, &DeformationQaConfig::default());
    assert!(
        report.max_uv_seam_crack_mm < 1e-3,
        "UV-seam cracked open by {:.6} mm",
        report.max_uv_seam_crack_mm
    );
    assert!(
        report.poses.iter().all(|p| p.max_uv_seam_crack_mm < 1e-3),
        "some pose opened the UV seam"
    );
}
