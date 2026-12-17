//! Automated mesh topology QA and 12-pose combat deformation stress QA.

use std::collections::BTreeMap;

use nocturne_core::{MeshData, Quat, Transform, Vec3};

use crate::gvb::{seam_clusters, SkinWeights};
use crate::skeleton::{DualQuat, JointRole, Skeleton};

/// Result of [`verify_mesh_topology`].
#[derive(Clone, Debug, Default)]
pub struct MeshQaReport {
    pub consistent: bool,
    pub non_finite_positions: usize,
    pub non_finite_normals: usize,
    pub non_finite_tangents: usize,
    pub non_finite_uvs: usize,
    pub degenerate_triangles: usize,
    pub non_manifold_edges: usize,
    pub boundary_edges: usize,
    pub non_unit_normals: usize,
    pub triangle_count: usize,
    pub triangle_budget: usize,
    pub within_triangle_budget: bool,
    pub passed: bool,
    pub diagnostics: Vec<String>,
}

/// Hard mesh topology QA gate.
pub fn verify_mesh_topology(mesh: &MeshData, max_tris: usize) -> MeshQaReport {
    let n = mesh.positions.len();
    let mut r = MeshQaReport {
        consistent: mesh.is_consistent(),
        triangle_count: mesh.indices.len() / 3,
        triangle_budget: max_tris,
        within_triangle_budget: mesh.indices.len() / 3 <= max_tris,
        ..Default::default()
    };
    if !r.consistent {
        r.diagnostics.push(format!(
            "inconsistent attributes: positions={} normals={} tangents={} uvs={} colors={} indices={}",
            n,
            mesh.normals.len(),
            mesh.tangents.len(),
            mesh.uvs.len(),
            mesh.colors.len(),
            mesh.indices.len()
        ));
    }
    let count_nonfinite = |vals: &[[f32; 3]]| -> usize {
        vals.iter().filter(|v| v.iter().any(|c| !c.is_finite())).count()
    };
    r.non_finite_positions = count_nonfinite(&mesh.positions);
    r.non_finite_normals = count_nonfinite(&mesh.normals);
    r.non_finite_tangents = mesh
        .tangents
        .iter()
        .filter(|t| t.iter().any(|c| !c.is_finite()))
        .count();
    r.non_finite_uvs = mesh.uvs.iter().filter(|u| u.iter().any(|c| !c.is_finite())).count();
    if r.non_finite_positions + r.non_finite_normals + r.non_finite_tangents + r.non_finite_uvs > 0 {
        r.diagnostics.push(format!(
            "non-finite attributes: pos={} nrm={} tan={} uv={}",
            r.non_finite_positions, r.non_finite_normals, r.non_finite_tangents, r.non_finite_uvs
        ));
    }
    for (i, nrm) in mesh.normals.iter().enumerate() {
        let v = Vec3::from_array(*nrm);
        if v.is_finite() && (v.length() - 1.0).abs() > 1e-3 {
            r.non_unit_normals += 1;
            if r.non_unit_normals <= 8 {
                r.diagnostics.push(format!("normal {i} has length {:.5}", v.length()));
            }
        }
    }
    if r.non_unit_normals > 8 {
        r.diagnostics.push(format!("... and {} non-unit normals", r.non_unit_normals - 8));
    }

    // Triangles + edges.
    let mut edges: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    for (ti, tri) in mesh.indices.chunks_exact(3).enumerate() {
        let ids = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
        if ids.iter().any(|&i| i >= n) {
            r.degenerate_triangles += 1;
            if r.degenerate_triangles <= 8 {
                r.diagnostics.push(format!("triangle {ti} has out-of-range index"));
            }
            continue;
        }
        let p0 = Vec3::from_array(mesh.positions[ids[0]]);
        let p1 = Vec3::from_array(mesh.positions[ids[1]]);
        let p2 = Vec3::from_array(mesh.positions[ids[2]]);
        let area2 = (p1 - p0).cross(p2 - p0).length();
        if !area2.is_finite() || area2 <= 1e-10 || ids[0] == ids[1] || ids[1] == ids[2] || ids[0] == ids[2] {
            r.degenerate_triangles += 1;
            if r.degenerate_triangles <= 8 {
                r.diagnostics.push(format!("triangle {ti} is degenerate (double area {area2:.3e})"));
            }
        }
        for e in 0..3 {
            let a = ids[e] as u32;
            let b = ids[(e + 1) % 3] as u32;
            let key = if a < b { (a, b) } else { (b, a) };
            *edges.entry(key).or_insert(0) += 1;
        }
    }
    if r.degenerate_triangles > 8 {
        r.diagnostics.push(format!("... and {} degenerate triangles", r.degenerate_triangles - 8));
    }
    for (&(a, b), &count) in &edges {
        if count > 2 {
            r.non_manifold_edges += 1;
            if r.non_manifold_edges <= 8 {
                r.diagnostics.push(format!("non-manifold edge ({a}, {b}) shared by {count} triangles"));
            }
        } else if count == 1 {
            r.boundary_edges += 1;
        }
    }
    if r.non_manifold_edges > 8 {
        r.diagnostics.push(format!("... and {} non-manifold edges", r.non_manifold_edges - 8));
    }
    if r.boundary_edges > 0 {
        r.diagnostics.push(format!("{} boundary/open edges", r.boundary_edges));
    }
    if !r.within_triangle_budget {
        r.diagnostics.push(format!(
            "triangle budget exceeded: {} > {}",
            r.triangle_count, max_tris
        ));
    }
    r.passed = r.consistent
        && r.non_finite_positions == 0
        && r.non_finite_normals == 0
        && r.non_finite_tangents == 0
        && r.non_finite_uvs == 0
        && r.degenerate_triangles == 0
        && r.non_manifold_edges == 0
        && r.boundary_edges == 0
        && r.non_unit_normals == 0
        && r.within_triangle_budget;
    r
}

/// Thresholds for [`verify_rig_deformation`].
#[derive(Clone, Debug)]
pub struct DeformationQaConfig {
    pub max_organic_area_stretch: f32,
    pub max_rigid_plate_strain: f32,
    pub max_weight_sum_error: f32,
    pub inverted_normal_angle_deg: f32,
    pub max_inverted_triangles: usize,
    pub max_non_finite_vertices: usize,
    /// Maximum allowed rest-coincident UV-seam vertex separation (mm) in any pose.
    pub max_uv_seam_crack_mm: f32,
}

impl Default for DeformationQaConfig {
    fn default() -> Self {
        Self {
            max_organic_area_stretch: 2.8,
            max_rigid_plate_strain: 0.01,
            max_weight_sum_error: 1e-4,
            inverted_normal_angle_deg: 110.0,
            max_inverted_triangles: 0,
            max_non_finite_vertices: 0,
            max_uv_seam_crack_mm: 0.05,
        }
    }
}

/// Per-pose QA metrics.
#[derive(Clone, Debug, Default)]
pub struct PoseQaReport {
    pub name: String,
    pub inverted_triangles: usize,
    pub max_organic_area_stretch: f32,
    pub max_edge_stretch: f32,
    pub max_rigid_plate_strain: f32,
    pub non_finite_vertices: usize,
    /// Maximum separation (mm) between rest-coincident UV-seam vertices in this pose.
    pub max_uv_seam_crack_mm: f32,
    pub passed: bool,
}

/// Aggregated 12-pose deformation stress QA report.
#[derive(Clone, Debug, Default)]
pub struct DeformationQaReport {
    /// Worst single-pose inverted triangle count (must be 0).
    pub inverted_triangles: usize,
    pub max_organic_area_stretch: f32,
    /// Worst deformed/rest edge length ratio across all tri edges and poses.
    pub max_edge_stretch: f32,
    pub max_rigid_plate_strain: f32,
    pub max_weight_sum_error: f32,
    pub non_finite_vertices: usize,
    /// Worst UV-seam crack opening (mm) across all poses and rest-coincident vertex pairs.
    pub max_uv_seam_crack_mm: f32,
    pub passed: bool,
    pub diagnostics: Vec<String>,
    pub poses: Vec<PoseQaReport>,
}

struct RestTri {
    ids: [usize; 3],
    area: f32,
    normal: Vec3,
    edges: [f32; 3],
    rigid: bool,
}

/// Evaluate 12 extreme stress poses through CPU Dual-Quaternion skinning and
/// enforce zero inverted triangles, bounded organic stretch and near-zero
/// rigid-plate strain.
pub fn verify_rig_deformation(
    mesh: &MeshData,
    skeleton: &Skeleton,
    weights: &SkinWeights,
    config: &DeformationQaConfig,
) -> DeformationQaReport {
    let n = mesh.positions.len();
    let j_count = skeleton.joints.len();
    let mut diagnostics: Vec<String> = Vec::new();
    let mut structural_ok = true;

    if weights.joints.len() != n || weights.weights.len() != n || weights.rigid_mask.len() != n {
        structural_ok = false;
        diagnostics.push(format!(
            "weights length mismatch: mesh has {n} vertices, joints={} weights={} rigid_mask={}",
            weights.joints.len(),
            weights.weights.len(),
            weights.rigid_mask.len()
        ));
    }
    if j_count == 0 {
        structural_ok = false;
        diagnostics.push("skeleton has no joints".into());
    }

    let joints: Vec<[u16; 4]> = (0..n)
        .map(|i| weights.joints.get(i).copied().unwrap_or([0; 4]))
        .collect();
    let wts: Vec<[f32; 4]> = (0..n)
        .map(|i| weights.weights.get(i).copied().unwrap_or([1.0, 0.0, 0.0, 0.0]))
        .collect();
    let rigid: Vec<bool> = (0..n).map(|i| weights.rigid_mask.get(i).copied().unwrap_or(false)).collect();

    let mut max_weight_sum_error = 0.0f32;
    let mut bad_weight_verts = 0usize;
    let mut invalid_joint_verts = 0usize;
    for v in 0..n {
        let mut sum = 0.0f32;
        let mut bad = false;
        for k in 0..4 {
            let w = wts[v][k];
            if !w.is_finite() {
                bad = true;
                sum = f32::NAN;
                break;
            }
            sum += w;
            let j = joints[v][k] as usize;
            if j >= j_count && w > 0.0 {
                invalid_joint_verts += 1;
            }
        }
        let err = if sum.is_finite() { (sum - 1.0).abs() } else { f32::INFINITY };
        if !err.is_finite() || err > max_weight_sum_error {
            max_weight_sum_error = err;
        }
        if bad || !err.is_finite() || err > config.max_weight_sum_error {
            bad_weight_verts += 1;
        }
    }
    if bad_weight_verts > 0 {
        diagnostics.push(format!(
            "{} vertices have weight sum error > {:.1e} (max {:.3e})",
            bad_weight_verts, config.max_weight_sum_error, max_weight_sum_error
        ));
    }
    if invalid_joint_verts > 0 {
        structural_ok = false;
        diagnostics.push(format!("{invalid_joint_verts} weight entries reference out-of-range joints"));
    }

    // Rest triangles.
    let mut tris: Vec<RestTri> = Vec::new();
    for tri in mesh.indices.chunks_exact(3) {
        let ids = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
        if ids.iter().any(|&i| i >= n) {
            continue;
        }
        let p0 = Vec3::from_array(mesh.positions[ids[0]]);
        let p1 = Vec3::from_array(mesh.positions[ids[1]]);
        let p2 = Vec3::from_array(mesh.positions[ids[2]]);
        let cross = (p1 - p0).cross(p2 - p0);
        let area = 0.5 * cross.length();
        if !area.is_finite() || area <= 1e-12 {
            continue;
        }
        let is_rigid = rigid[ids[0]] && rigid[ids[1]] && rigid[ids[2]];
        tris.push(RestTri {
            ids,
            area,
            normal: cross.normalize_or_zero(),
            edges: [p0.distance(p1), p1.distance(p2), p2.distance(p0)],
            rigid: is_rigid,
        });
    }

    let all_roles_has_creature = skeleton.joints.iter().any(|j| {
        matches!(
            j.role,
            JointRole::Tail(_)
                | JointRole::WingShoulderL
                | JointRole::WingShoulderR
                | JointRole::WingElbowL
                | JointRole::WingElbowR
                | JointRole::WingWristL
                | JointRole::WingWristR
                | JointRole::WingTipL
                | JointRole::WingTipR
        )
    });
    let poses = if all_roles_has_creature {
        creature_poses(skeleton)
    } else {
        humanoid_poses(skeleton)
    };

    let cos_limit = config.inverted_normal_angle_deg.to_radians().cos();
    let rest_positions: Vec<Vec3> = mesh.positions.iter().map(|p| Vec3::from_array(*p)).collect();
    // Every pair of vertices that coincide (< 1e-4 m) in the rest pose must stay
    // coincident through deformation; separation is a UV-seam skin tear.
    let clusters = seam_clusters(mesh);
    let mut coincident_pairs: Vec<(usize, usize)> = Vec::new();
    for members in &clusters.members {
        if members.len() < 2 {
            continue;
        }
        for a in 0..members.len() {
            for b in a + 1..members.len() {
                let ia = members[a];
                let ib = members[b];
                let pa = rest_positions[ia];
                let pb = rest_positions[ib];
                if pa.is_finite() && pb.is_finite() && pa.distance(pb) < 1e-4 {
                    coincident_pairs.push((ia, ib));
                }
            }
        }
    }
    let mut pose_reports: Vec<PoseQaReport> = Vec::with_capacity(poses.len());
    let mut worst_inverted = 0usize;
    let mut worst_organic = 0.0f32;
    let mut worst_edge_stretch = 0.0f32;
    let mut worst_rigid = 0.0f32;
    let mut worst_nonfinite = 0usize;
    let mut worst_seam_crack_mm = 0.0f32;
    let mut all_poses_passed = true;

    for (pose_name, deltas) in &poses {
        let mut local_poses: Vec<Transform> = Vec::with_capacity(j_count);
        for (i, j) in skeleton.joints.iter().enumerate() {
            let delta = deltas.get(i).copied().unwrap_or(Quat::IDENTITY);
            let rot = if delta.length_squared() < 1e-12 {
                j.bind_local.rot
            } else {
                (j.bind_local.rot * delta).normalize()
            };
            local_poses.push(Transform { pos: j.bind_local.pos, rot, scale: j.bind_local.scale });
        }
        let dqs = skeleton.compute_skin_dual_quats(&local_poses);
        let mut deformed: Vec<Vec3> = vec![Vec3::ZERO; n];
        let mut blended_rot: Vec<Quat> = vec![Quat::IDENTITY; n];
        let mut non_finite_vertices = 0usize;
        for v in 0..n {
            let dq = DualQuat::blend4(&dqs, &joints[v], &wts[v]);
            let p = rest_positions[v];
            let out = dq.transform_point(p);
            if !out.is_finite() || !p.is_finite() {
                non_finite_vertices += 1;
            }
            deformed[v] = out;
            blended_rot[v] = dq.real;
        }

        let mut inverted_triangles = 0usize;
        let mut max_organic = 0.0f32;
        let mut max_edge_stretch = 0.0f32;
        let mut max_rigid = 0.0f32;
        let mut max_uv_seam_crack_mm = 0.0f32;
        for &(a, b) in &coincident_pairs {
            let d = deformed[a].distance(deformed[b]) * 1000.0;
            if !d.is_finite() {
                max_uv_seam_crack_mm = f32::INFINITY;
                break;
            }
            if d > max_uv_seam_crack_mm {
                max_uv_seam_crack_mm = d;
            }
        }
        for (ti, tri) in tris.iter().enumerate() {
            let [a, b, c] = tri.ids;
            let pa = deformed[a];
            let pb = deformed[b];
            let pc = deformed[c];
            let cross = (pb - pa).cross(pc - pa);
            let len = cross.length();
            let area = 0.5 * len;
            let def_edges = [pa.distance(pb), pb.distance(pc), pc.distance(pa)];
            for e in 0..3 {
                let rest_len = tri.edges[e];
                if rest_len > 1e-9 && def_edges[e].is_finite() {
                    let stretch = def_edges[e] / rest_len;
                    if stretch > max_edge_stretch {
                        max_edge_stretch = stretch;
                    }
                }
            }
            let mut inverted = false;
            if !area.is_finite() || len <= 1e-10 {
                inverted = true;
            } else {
                // Expected normal: blend of the three vertices' DQS rotations.
                let r0 = blended_rot[a];
                let mut sr = r0;
                let r1 = blended_rot[b];
                sr = sr + if r0.dot(r1) < 0.0 { -r1 } else { r1 };
                let r2 = blended_rot[c];
                sr = sr + if r0.dot(r2) < 0.0 { -r2 } else { r2 };
                let expected_rot = if sr.length_squared() > 1e-12 { sr.normalize() } else { r0 };
                let expected_normal = expected_rot * tri.normal;
                let def_normal = cross / len;
                if def_normal.dot(expected_normal) < cos_limit {
                    inverted = true;
                }
            }
            if inverted {
                inverted_triangles += 1;
                // Report every failing triangle so QA-feedback weight
                // stabilization can repair them all in one pass.
                if inverted_triangles <= 100_000 {
                    diagnostics.push(format!(
                        "pose '{}': triangle {ti} inverted (normal flipped > {:.0} deg)",
                        pose_name, config.inverted_normal_angle_deg
                    ));
                }
            }
            if tri.rigid {
                let edges_def = [pa.distance(pb), pb.distance(pc), pc.distance(pa)];
                for e in 0..3 {
                    let rest_len = tri.edges[e];
                    if rest_len > 1e-9 {
                        let strain = (edges_def[e] - rest_len).abs() / rest_len;
                        if strain.is_finite() && strain > max_rigid {
                            max_rigid = strain;
                        }
                        if strain > config.max_rigid_plate_strain && max_rigid <= strain {
                            diagnostics.push(format!(
                                "pose '{}': rigid triangle {ti} edge {e} strain {:.5} > {:.5}",
                                pose_name, strain, config.max_rigid_plate_strain
                            ));
                        }
                    }
                }
            } else if area.is_finite() {
                let ratio = area / tri.area;
                if ratio > max_organic {
                    max_organic = ratio;
                }
                if ratio > config.max_organic_area_stretch {
                    diagnostics.push(format!(
                        "pose '{}': organic triangle {ti} area stretch {:.3}x > {:.3}x",
                        pose_name, ratio, config.max_organic_area_stretch
                    ));
                }
            }
        }
        if non_finite_vertices > config.max_non_finite_vertices {
            diagnostics.push(format!(
                "pose '{}': {non_finite_vertices} non-finite vertices",
                pose_name
            ));
        }
        if max_uv_seam_crack_mm > config.max_uv_seam_crack_mm {
            diagnostics.push(format!(
                "pose '{}': UV-seam crack {:.4} mm > {:.4} mm",
                pose_name, max_uv_seam_crack_mm, config.max_uv_seam_crack_mm
            ));
        }
        let passed = inverted_triangles <= config.max_inverted_triangles
            && max_organic <= config.max_organic_area_stretch
            && max_rigid <= config.max_rigid_plate_strain
            && non_finite_vertices <= config.max_non_finite_vertices
            && max_uv_seam_crack_mm <= config.max_uv_seam_crack_mm;
        if !passed {
            all_poses_passed = false;
            diagnostics.push(format!(
                "pose '{}' FAILED: inverted={} organic_stretch={:.3}x rigid_strain={:.5} non_finite={} seam_crack={:.4}mm",
                pose_name,
                inverted_triangles,
                max_organic,
                max_rigid,
                non_finite_vertices,
                max_uv_seam_crack_mm
            ));
        }
        worst_inverted = worst_inverted.max(inverted_triangles);
        worst_organic = worst_organic.max(max_organic);
        worst_edge_stretch = worst_edge_stretch.max(max_edge_stretch);
        worst_rigid = worst_rigid.max(max_rigid);
        worst_nonfinite = worst_nonfinite.max(non_finite_vertices);
        if max_uv_seam_crack_mm > worst_seam_crack_mm || max_uv_seam_crack_mm.is_nan() {
            worst_seam_crack_mm = max_uv_seam_crack_mm;
        }
        pose_reports.push(PoseQaReport {
            name: pose_name.clone(),
            inverted_triangles,
            max_organic_area_stretch: max_organic,
            max_edge_stretch,
            max_rigid_plate_strain: max_rigid,
            non_finite_vertices,
            max_uv_seam_crack_mm,
            passed,
        });
    }

    let weight_ok = max_weight_sum_error <= config.max_weight_sum_error && bad_weight_verts == 0;
    let passed = all_poses_passed
        && structural_ok
        && weight_ok
        && worst_inverted <= config.max_inverted_triangles
        && worst_organic <= config.max_organic_area_stretch
        && worst_rigid <= config.max_rigid_plate_strain
        && worst_nonfinite <= config.max_non_finite_vertices
        && worst_seam_crack_mm <= config.max_uv_seam_crack_mm;
    DeformationQaReport {
        inverted_triangles: worst_inverted,
        max_organic_area_stretch: worst_organic,
        max_edge_stretch: worst_edge_stretch,
        max_rigid_plate_strain: worst_rigid,
        max_weight_sum_error,
        non_finite_vertices: worst_nonfinite,
        max_uv_seam_crack_mm: worst_seam_crack_mm,
        passed,
        diagnostics,
        poses: pose_reports,
    }
}

fn rx(deg: f32) -> Quat {
    Quat::from_rotation_x(deg.to_radians())
}
fn ry(deg: f32) -> Quat {
    Quat::from_rotation_y(deg.to_radians())
}
fn rz(deg: f32) -> Quat {
    Quat::from_rotation_z(deg.to_radians())
}
fn add_role(d: &mut [Quat], skeleton: &Skeleton, role: JointRole, rot: Quat) {
    for (i, j) in skeleton.joints.iter().enumerate() {
        if j.role == role {
            d[i] = (rot * d[i]).normalize();
        }
    }
}
fn add_name(d: &mut [Quat], skeleton: &Skeleton, name: &str, rot: Quat) {
    if let Some(i) = skeleton.joint_index(name) {
        d[i] = (rot * d[i]).normalize();
    }
}

fn humanoid_poses(skeleton: &Skeleton) -> Vec<(String, Vec<Quat>)> {
    use JointRole::*;
    let n = skeleton.joints.len();
    let fresh = || vec![Quat::IDENTITY; n];
    let mut out: Vec<(String, Vec<Quat>)> = Vec::with_capacity(12);

    // 1. Bind T-pose.
    out.push(("t_pose_bind_rest".into(), fresh()));

    // 2. Overhead greatsword raise (155 degrees).
    {
        let mut d = fresh();
        add_role(&mut d, skeleton, ClavicleL, rz(-20.0));
        add_role(&mut d, skeleton, ClavicleR, rz(20.0));
        add_role(&mut d, skeleton, UpperArmL, rz(-155.0));
        add_role(&mut d, skeleton, UpperArmR, rz(155.0));
        add_role(&mut d, skeleton, ForearmL, ry(-35.0));
        add_role(&mut d, skeleton, ForearmR, ry(35.0));
        add_role(&mut d, skeleton, Spine, rx(-8.0));
        add_role(&mut d, skeleton, Chest, rx(-8.0));
        add_role(&mut d, skeleton, Neck, rx(8.0));
        add_role(&mut d, skeleton, Head, rx(8.0));
        add_role(&mut d, skeleton, ThighL, rx(8.0));
        add_role(&mut d, skeleton, ThighR, rx(8.0));
        add_role(&mut d, skeleton, ShinL, rx(-16.0));
        add_role(&mut d, skeleton, ShinR, rx(-16.0));
        out.push(("overhead_greatsword_raise_155".into(), d));
    }

    // 3. Cross-body slash with torso coil.
    {
        let mut d = fresh();
        add_role(&mut d, skeleton, Pelvis, rz(-8.0));
        add_role(&mut d, skeleton, Spine, ry(25.0));
        add_role(&mut d, skeleton, Chest, ry(25.0));
        add_role(&mut d, skeleton, UpperArmR, ry(80.0));
        add_role(&mut d, skeleton, UpperArmR, rz(-35.0));
        add_role(&mut d, skeleton, ForearmR, ry(110.0));
        add_role(&mut d, skeleton, UpperArmL, ry(-35.0));
        add_role(&mut d, skeleton, UpperArmL, rz(25.0));
        add_role(&mut d, skeleton, ForearmL, ry(-70.0));
        add_role(&mut d, skeleton, Neck, ry(-18.0));
        add_role(&mut d, skeleton, Head, ry(-18.0));
        add_role(&mut d, skeleton, ThighL, rx(18.0));
        add_role(&mut d, skeleton, ThighR, rx(-12.0));
        add_role(&mut d, skeleton, ShinL, rx(-35.0));
        add_role(&mut d, skeleton, ShinR, rx(-15.0));
        out.push(("cross_body_slash".into(), d));
    }

    // 4. 180-degree forearm/wrist twist.
    {
        let mut d = fresh();
        add_role(&mut d, skeleton, UpperArmL, rz(-15.0));
        add_role(&mut d, skeleton, UpperArmR, rz(15.0));
        add_role(&mut d, skeleton, ForearmL, rx(-90.0));
        add_role(&mut d, skeleton, ForearmR, rx(90.0));
        add_role(&mut d, skeleton, ForearmTwistL, rx(-90.0));
        add_role(&mut d, skeleton, ForearmTwistR, rx(90.0));
        add_role(&mut d, skeleton, HandL, rx(-90.0));
        add_role(&mut d, skeleton, HandR, rx(90.0));
        add_role(&mut d, skeleton, Spine, ry(10.0));
        add_role(&mut d, skeleton, Chest, ry(-10.0));
        add_role(&mut d, skeleton, ThighL, rx(10.0));
        add_role(&mut d, skeleton, ThighR, rx(-10.0));
        add_role(&mut d, skeleton, ShinL, rx(-20.0));
        add_role(&mut d, skeleton, ShinR, rx(-20.0));
        out.push(("forearm_wrist_twist_180".into(), d));
    }

    // 5. Deep squat with 125-degree knee flex.
    {
        let mut d = fresh();
        add_role(&mut d, skeleton, ThighL, rx(70.0));
        add_role(&mut d, skeleton, ThighR, rx(70.0));
        add_role(&mut d, skeleton, ShinL, rx(-125.0));
        add_role(&mut d, skeleton, ShinR, rx(-125.0));
        add_role(&mut d, skeleton, FootL, rx(45.0));
        add_role(&mut d, skeleton, FootR, rx(45.0));
        add_role(&mut d, skeleton, ToeL, rx(10.0));
        add_role(&mut d, skeleton, ToeR, rx(10.0));
        add_role(&mut d, skeleton, Spine, rx(20.0));
        add_role(&mut d, skeleton, Chest, rx(15.0));
        add_role(&mut d, skeleton, Neck, rx(-15.0));
        add_role(&mut d, skeleton, Head, rx(-10.0));
        add_role(&mut d, skeleton, ClavicleL, rz(-10.0));
        add_role(&mut d, skeleton, ClavicleR, rz(10.0));
        add_role(&mut d, skeleton, UpperArmL, ry(-45.0));
        add_role(&mut d, skeleton, UpperArmL, rz(-25.0));
        add_role(&mut d, skeleton, UpperArmR, ry(45.0));
        add_role(&mut d, skeleton, UpperArmR, rz(25.0));
        add_role(&mut d, skeleton, ForearmL, ry(-55.0));
        add_role(&mut d, skeleton, ForearmR, ry(55.0));
        out.push(("deep_squat_knee_flex_125".into(), d));
    }

    // 6. Torso coil (60 degrees total).
    {
        let mut d = fresh();
        add_role(&mut d, skeleton, Pelvis, ry(-12.0));
        add_role(&mut d, skeleton, Spine, ry(30.0));
        add_role(&mut d, skeleton, Chest, ry(30.0));
        add_role(&mut d, skeleton, Neck, ry(-18.0));
        add_role(&mut d, skeleton, Head, ry(-20.0));
        add_role(&mut d, skeleton, UpperArmR, ry(55.0));
        add_role(&mut d, skeleton, UpperArmR, rz(-20.0));
        add_role(&mut d, skeleton, ForearmR, ry(75.0));
        add_role(&mut d, skeleton, UpperArmL, ry(-35.0));
        add_role(&mut d, skeleton, UpperArmL, rz(15.0));
        add_role(&mut d, skeleton, ForearmL, ry(-55.0));
        add_role(&mut d, skeleton, ThighL, rx(15.0));
        add_role(&mut d, skeleton, ThighR, rx(-15.0));
        add_role(&mut d, skeleton, ShinL, rx(-25.0));
        add_role(&mut d, skeleton, ShinR, rx(-25.0));
        out.push(("torso_coil_60".into(), d));
    }

    // 7. Lunge split.
    {
        let mut d = fresh();
        add_role(&mut d, skeleton, Pelvis, rx(15.0));
        add_role(&mut d, skeleton, ThighL, rx(75.0));
        add_role(&mut d, skeleton, ThighR, rx(-55.0));
        add_role(&mut d, skeleton, ShinL, rx(-70.0));
        add_role(&mut d, skeleton, ShinR, rx(-25.0));
        add_role(&mut d, skeleton, FootL, rx(10.0));
        add_role(&mut d, skeleton, FootR, rx(25.0));
        add_role(&mut d, skeleton, Spine, ry(18.0));
        add_role(&mut d, skeleton, Chest, ry(12.0));
        add_role(&mut d, skeleton, Neck, ry(-12.0));
        add_role(&mut d, skeleton, UpperArmR, ry(70.0));
        add_role(&mut d, skeleton, ForearmR, ry(65.0));
        add_role(&mut d, skeleton, UpperArmL, ry(-50.0));
        add_role(&mut d, skeleton, ForearmL, ry(-45.0));
        out.push(("lunge_split".into(), d));
    }

    // 8. Shoulder extreme back swing.
    {
        let mut d = fresh();
        add_role(&mut d, skeleton, ClavicleL, ry(20.0));
        add_role(&mut d, skeleton, ClavicleR, ry(-20.0));
        add_role(&mut d, skeleton, UpperArmL, ry(80.0));
        add_role(&mut d, skeleton, UpperArmR, ry(-80.0));
        add_role(&mut d, skeleton, ForearmL, ry(-100.0));
        add_role(&mut d, skeleton, ForearmR, ry(100.0));
        add_role(&mut d, skeleton, Spine, rx(-10.0));
        add_role(&mut d, skeleton, Chest, rx(-8.0));
        add_role(&mut d, skeleton, Neck, rx(8.0));
        add_role(&mut d, skeleton, Head, rx(6.0));
        add_role(&mut d, skeleton, ThighL, rx(12.0));
        add_role(&mut d, skeleton, ThighR, rx(-12.0));
        add_role(&mut d, skeleton, ShinL, rx(-20.0));
        add_role(&mut d, skeleton, ShinR, rx(-20.0));
        out.push(("shoulder_extreme_back_swing".into(), d));
    }

    // 9. Side bend stretch (moderate 30 degrees total on the test body).
    {
        let mut d = fresh();
        add_role(&mut d, skeleton, Spine, rz(15.0));
        add_role(&mut d, skeleton, Chest, rz(15.0));
        add_role(&mut d, skeleton, Neck, rz(-10.0));
        add_role(&mut d, skeleton, Head, rz(-15.0));
        add_role(&mut d, skeleton, UpperArmL, rz(-35.0));
        add_role(&mut d, skeleton, UpperArmR, rz(25.0));
        add_role(&mut d, skeleton, ForearmL, ry(-35.0));
        add_role(&mut d, skeleton, ForearmR, ry(35.0));
        add_role(&mut d, skeleton, ThighL, rz(8.0));
        add_role(&mut d, skeleton, ThighR, rz(12.0));
        add_role(&mut d, skeleton, ShinL, rx(-20.0));
        add_role(&mut d, skeleton, ShinR, rx(-20.0));
        out.push(("side_bend_stretch_30".into(), d));
    }

    // 10. Wide hip rotation with 90-degree knees.
    {
        let mut d = fresh();
        add_role(&mut d, skeleton, Pelvis, rx(10.0));
        add_role(&mut d, skeleton, ThighL, rz(-45.0));
        add_role(&mut d, skeleton, ThighL, ry(10.0));
        add_role(&mut d, skeleton, ThighR, rz(45.0));
        add_role(&mut d, skeleton, ThighR, ry(-10.0));
        add_role(&mut d, skeleton, ShinL, rx(-90.0));
        add_role(&mut d, skeleton, ShinR, rx(-90.0));
        add_role(&mut d, skeleton, FootL, rx(35.0));
        add_role(&mut d, skeleton, FootR, rx(35.0));
        add_role(&mut d, skeleton, Spine, ry(20.0));
        add_role(&mut d, skeleton, Chest, ry(-10.0));
        add_role(&mut d, skeleton, UpperArmL, rz(-20.0));
        add_role(&mut d, skeleton, UpperArmR, rz(20.0));
        add_role(&mut d, skeleton, ForearmL, ry(-80.0));
        add_role(&mut d, skeleton, ForearmR, ry(80.0));
        out.push(("wide_hip_rotation_90".into(), d));
    }

    // 11. Guard crouch twist.
    {
        let mut d = fresh();
        add_role(&mut d, skeleton, ThighL, rx(55.0));
        add_role(&mut d, skeleton, ThighL, rz(-12.0));
        add_role(&mut d, skeleton, ThighR, rx(55.0));
        add_role(&mut d, skeleton, ThighR, rz(12.0));
        add_role(&mut d, skeleton, ShinL, rx(-95.0));
        add_role(&mut d, skeleton, ShinR, rx(-95.0));
        add_role(&mut d, skeleton, FootL, rx(38.0));
        add_role(&mut d, skeleton, FootR, rx(38.0));
        add_role(&mut d, skeleton, Spine, rx(15.0));
        add_role(&mut d, skeleton, Spine, ry(20.0));
        add_role(&mut d, skeleton, Chest, ry(25.0));
        add_role(&mut d, skeleton, Chest, rx(10.0));
        add_role(&mut d, skeleton, Neck, ry(-15.0));
        add_role(&mut d, skeleton, Head, ry(-20.0));
        add_role(&mut d, skeleton, Head, rx(-8.0));
        add_role(&mut d, skeleton, UpperArmR, ry(70.0));
        add_role(&mut d, skeleton, UpperArmR, rz(-20.0));
        add_role(&mut d, skeleton, ForearmR, ry(110.0));
        add_role(&mut d, skeleton, UpperArmL, ry(-40.0));
        add_role(&mut d, skeleton, UpperArmL, rz(-15.0));
        add_role(&mut d, skeleton, ForearmL, ry(-90.0));
        out.push(("guard_crouch_twist".into(), d));
    }

    // 12. Extreme combined overhead twist and tuck.
    {
        let mut d = fresh();
        add_role(&mut d, skeleton, Pelvis, ry(-20.0));
        add_role(&mut d, skeleton, Pelvis, rx(8.0));
        add_role(&mut d, skeleton, Spine, ry(30.0));
        add_role(&mut d, skeleton, Spine, rz(15.0));
        add_role(&mut d, skeleton, Chest, ry(35.0));
        add_role(&mut d, skeleton, Chest, rz(15.0));
        add_role(&mut d, skeleton, Neck, ry(-22.0));
        add_role(&mut d, skeleton, Head, rx(10.0));
        add_role(&mut d, skeleton, Head, ry(-15.0));
        add_role(&mut d, skeleton, ClavicleL, rz(-15.0));
        add_role(&mut d, skeleton, ClavicleR, rz(15.0));
        add_role(&mut d, skeleton, UpperArmL, rz(-150.0));
        add_role(&mut d, skeleton, UpperArmL, ry(25.0));
        add_role(&mut d, skeleton, UpperArmR, rz(150.0));
        add_role(&mut d, skeleton, UpperArmR, ry(-25.0));
        add_role(&mut d, skeleton, ForearmL, ry(-80.0));
        add_role(&mut d, skeleton, ForearmR, ry(80.0));
        add_role(&mut d, skeleton, HandL, rx(-60.0));
        add_role(&mut d, skeleton, HandR, rx(60.0));
        add_role(&mut d, skeleton, ThighL, rx(80.0));
        add_role(&mut d, skeleton, ThighL, ry(-10.0));
        add_role(&mut d, skeleton, ThighR, rx(60.0));
        add_role(&mut d, skeleton, ThighR, ry(10.0));
        add_role(&mut d, skeleton, ShinL, rx(-115.0));
        add_role(&mut d, skeleton, ShinR, rx(-110.0));
        add_role(&mut d, skeleton, FootL, rx(35.0));
        add_role(&mut d, skeleton, FootR, rx(35.0));
        out.push(("extreme_combo_overhead_twist_tuck".into(), d));
    }

    out
}

fn creature_poses(skeleton: &Skeleton) -> Vec<(String, Vec<Quat>)> {
    use JointRole::*;
    let n = skeleton.joints.len();
    let fresh = || vec![Quat::IDENTITY; n];
    let mut out: Vec<(String, Vec<Quat>)> = Vec::with_capacity(12);
    let tail_all = |d: &mut Vec<Quat>, rot: Quat| {
        for i in 0..8u8 {
            add_role(d, skeleton, Tail(i), rot);
        }
    };
    let leg_role = |d: &mut Vec<Quat>, rot: Quat, which: u8| {
        // which: 0 = thigh, 1 = shin, 2 = foot, 3 = toe
        let roles = match which {
            0 => [ThighL, ThighR],
            1 => [ShinL, ShinR],
            2 => [FootL, FootR],
            _ => [ToeL, ToeR],
        };
        add_role(d, skeleton, roles[0], rot);
        add_role(d, skeleton, roles[1], rot);
    };

    // 1. Bind rest.
    out.push(("bind_rest".into(), fresh()));

    // 2. Prowl crouch.
    {
        let mut d = fresh();
        add_role(&mut d, skeleton, Spine, rx(10.0));
        add_role(&mut d, skeleton, Chest, rx(8.0));
        add_role(&mut d, skeleton, Neck, rx(-8.0));
        add_role(&mut d, skeleton, Head, rx(5.0));
        leg_role(&mut d, rx(35.0), 0);
        leg_role(&mut d, rx(-70.0), 1);
        leg_role(&mut d, rx(45.0), 2);
        leg_role(&mut d, rx(15.0), 3);
        add_role(&mut d, skeleton, WingShoulderL, rz(10.0));
        add_role(&mut d, skeleton, WingShoulderR, rz(-10.0));
        add_role(&mut d, skeleton, WingElbowL, ry(35.0));
        add_role(&mut d, skeleton, WingElbowR, ry(-35.0));
        add_role(&mut d, skeleton, WingWristL, ry(25.0));
        add_role(&mut d, skeleton, WingWristR, ry(-25.0));
        tail_all(&mut d, rx(4.0));
        out.push(("prowl_crouch".into(), d));
    }

    // 3. Full rear-up (70 degrees through the spine).
    {
        let mut d = fresh();
        add_role(&mut d, skeleton, Spine, rx(17.5));
        add_role(&mut d, skeleton, Chest, rx(17.5));
        add_role(&mut d, skeleton, Neck, rx(6.0));
        add_role(&mut d, skeleton, Head, rx(-8.0));
        leg_role(&mut d, rx(25.0), 0);
        leg_role(&mut d, rx(-50.0), 1);
        leg_role(&mut d, rx(35.0), 2);
        leg_role(&mut d, rx(10.0), 3);
        add_role(&mut d, skeleton, WingShoulderL, rz(-20.0));
        add_role(&mut d, skeleton, WingShoulderR, rz(20.0));
        add_role(&mut d, skeleton, WingElbowL, rz(-8.0));
        add_role(&mut d, skeleton, WingElbowR, rz(8.0));
        tail_all(&mut d, rx(5.0));
        out.push(("rear_up_70".into(), d));
    }

    // 4. Wing full spread.
    {
        let mut d = fresh();
        add_role(&mut d, skeleton, WingShoulderL, rz(-28.0));
        add_role(&mut d, skeleton, WingShoulderR, rz(28.0));
        add_role(&mut d, skeleton, WingElbowL, rz(-12.0));
        add_role(&mut d, skeleton, WingElbowR, rz(12.0));
        add_role(&mut d, skeleton, WingWristL, rz(8.0));
        add_role(&mut d, skeleton, WingWristR, rz(-8.0));
        add_role(&mut d, skeleton, WingTipL, rz(-5.0));
        add_role(&mut d, skeleton, WingTipR, rz(5.0));
        add_name(&mut d, skeleton, "wing_claw_l", ry(8.0));
        add_name(&mut d, skeleton, "wing_claw_r", ry(-8.0));
        add_name(&mut d, skeleton, "wing_rib_1_l", ry(10.0));
        add_name(&mut d, skeleton, "wing_rib_1_r", ry(-10.0));
        add_role(&mut d, skeleton, Spine, rx(5.0));
        add_role(&mut d, skeleton, Neck, rx(5.0));
        out.push(("wing_full_spread".into(), d));
    }

    // 5. Wing fold.
    {
        let mut d = fresh();
        add_role(&mut d, skeleton, WingShoulderL, rz(15.0));
        add_role(&mut d, skeleton, WingShoulderR, rz(-15.0));
        add_role(&mut d, skeleton, WingElbowL, ry(95.0));
        add_role(&mut d, skeleton, WingElbowR, ry(-95.0));
        add_role(&mut d, skeleton, WingWristL, ry(85.0));
        add_role(&mut d, skeleton, WingWristR, ry(-85.0));
        add_role(&mut d, skeleton, WingTipL, ry(40.0));
        add_role(&mut d, skeleton, WingTipR, ry(-40.0));
        add_name(&mut d, skeleton, "wing_claw_l", ry(20.0));
        add_name(&mut d, skeleton, "wing_claw_r", ry(-20.0));
        add_role(&mut d, skeleton, Neck, rx(-6.0));
        add_role(&mut d, skeleton, Head, rx(4.0));
        tail_all(&mut d, ry(4.0));
        out.push(("wing_fold".into(), d));
    }

    // 6. Wing downstroke.
    {
        let mut d = fresh();
        add_role(&mut d, skeleton, WingShoulderL, rz(40.0));
        add_role(&mut d, skeleton, WingShoulderR, rz(-40.0));
        add_role(&mut d, skeleton, WingElbowL, ry(25.0));
        add_role(&mut d, skeleton, WingElbowR, ry(-25.0));
        add_role(&mut d, skeleton, WingWristL, ry(20.0));
        add_role(&mut d, skeleton, WingWristR, ry(-20.0));
        add_role(&mut d, skeleton, WingTipL, rz(15.0));
        add_role(&mut d, skeleton, WingTipR, rz(-15.0));
        add_role(&mut d, skeleton, Spine, rx(8.0));
        add_role(&mut d, skeleton, Chest, rx(5.0));
        leg_role(&mut d, rx(20.0), 0);
        leg_role(&mut d, rx(-40.0), 1);
        leg_role(&mut d, rx(25.0), 2);
        out.push(("wing_downstroke".into(), d));
    }

    // 7. 270-degree coiled tail whip.
    {
        let mut d = fresh();
        for i in 0..8u8 {
            add_role(&mut d, skeleton, Tail(i), ry(33.75));
        }
        add_role(&mut d, skeleton, Spine, ry(10.0));
        add_role(&mut d, skeleton, Chest, ry(8.0));
        add_role(&mut d, skeleton, WingShoulderL, rz(-15.0));
        add_role(&mut d, skeleton, WingShoulderR, rz(15.0));
        add_role(&mut d, skeleton, WingElbowL, ry(20.0));
        add_role(&mut d, skeleton, WingElbowR, ry(-20.0));
        leg_role(&mut d, rx(15.0), 0);
        leg_role(&mut d, rx(-25.0), 1);
        leg_role(&mut d, rx(15.0), 2);
        out.push(("tail_coil_270".into(), d));
    }

    // 8. Jaw wide open (50 degrees).
    {
        let mut d = fresh();
        add_role(&mut d, skeleton, Jaw, rx(-50.0));
        add_role(&mut d, skeleton, Neck, rx(12.0));
        add_role(&mut d, skeleton, Head, rx(5.0));
        add_role(&mut d, skeleton, Spine, rx(-5.0));
        add_role(&mut d, skeleton, Chest, rx(-5.0));
        add_role(&mut d, skeleton, WingShoulderL, rz(-12.0));
        add_role(&mut d, skeleton, WingShoulderR, rz(12.0));
        add_role(&mut d, skeleton, WingElbowL, ry(15.0));
        add_role(&mut d, skeleton, WingElbowR, ry(-15.0));
        tail_all(&mut d, rx(5.0));
        out.push(("jaw_wide_open_50".into(), d));
    }

    // 9. Pounce landing compression.
    {
        let mut d = fresh();
        add_role(&mut d, skeleton, Spine, rx(10.0));
        add_role(&mut d, skeleton, Chest, rx(8.0));
        add_role(&mut d, skeleton, Neck, rx(-12.0));
        add_role(&mut d, skeleton, Head, rx(8.0));
        leg_role(&mut d, rx(45.0), 0);
        leg_role(&mut d, rx(-85.0), 1);
        leg_role(&mut d, rx(45.0), 2);
        leg_role(&mut d, rx(15.0), 3);
        add_role(&mut d, skeleton, WingShoulderL, ry(30.0));
        add_role(&mut d, skeleton, WingShoulderR, ry(-30.0));
        add_role(&mut d, skeleton, WingElbowL, ry(55.0));
        add_role(&mut d, skeleton, WingElbowR, ry(-55.0));
        add_role(&mut d, skeleton, WingWristL, ry(45.0));
        add_role(&mut d, skeleton, WingWristR, ry(-45.0));
        add_role(&mut d, skeleton, WingTipL, ry(20.0));
        add_role(&mut d, skeleton, WingTipR, ry(-20.0));
        tail_all(&mut d, rx(10.0));
        out.push(("pounce_landing_compression".into(), d));
    }

    // 10. Neck bite lunge.
    {
        let mut d = fresh();
        add_role(&mut d, skeleton, Neck, rx(-15.0));
        add_role(&mut d, skeleton, Head, rx(-8.0));
        add_role(&mut d, skeleton, Jaw, rx(-40.0));
        add_role(&mut d, skeleton, Spine, ry(12.0));
        add_role(&mut d, skeleton, Chest, ry(10.0));
        leg_role(&mut d, rx(30.0), 0);
        leg_role(&mut d, rx(-60.0), 1);
        leg_role(&mut d, rx(40.0), 2);
        add_role(&mut d, skeleton, WingShoulderL, ry(20.0));
        add_role(&mut d, skeleton, WingShoulderR, ry(-20.0));
        add_role(&mut d, skeleton, WingElbowL, ry(30.0));
        add_role(&mut d, skeleton, WingElbowR, ry(-30.0));
        tail_all(&mut d, ry(-10.0));
        out.push(("neck_bite_lunge".into(), d));
    }

    // 11. Vertical tail whip wave.
    {
        let mut d = fresh();
        let wave = [-20.0, 35.0, -35.0, 35.0, -35.0, 30.0, -30.0, 25.0];
        for (i, &a) in wave.iter().enumerate() {
            add_role(&mut d, skeleton, Tail(i as u8), rx(a));
        }
        add_role(&mut d, skeleton, Spine, rx(6.0));
        add_role(&mut d, skeleton, Chest, rx(4.0));
        add_role(&mut d, skeleton, WingShoulderL, rz(-18.0));
        add_role(&mut d, skeleton, WingShoulderR, rz(18.0));
        add_role(&mut d, skeleton, WingElbowL, rz(-8.0));
        add_role(&mut d, skeleton, WingElbowR, rz(8.0));
        leg_role(&mut d, rx(25.0), 0);
        leg_role(&mut d, rx(-50.0), 1);
        leg_role(&mut d, rx(35.0), 2);
        out.push(("tail_vertical_whip".into(), d));
    }

    // 12. Full roar and wing spread.
    {
        let mut d = fresh();
        add_role(&mut d, skeleton, WingShoulderL, rz(-26.0));
        add_role(&mut d, skeleton, WingShoulderR, rz(26.0));
        add_role(&mut d, skeleton, WingElbowL, rz(-10.0));
        add_role(&mut d, skeleton, WingElbowR, rz(10.0));
        add_role(&mut d, skeleton, WingWristL, rz(6.0));
        add_role(&mut d, skeleton, WingWristR, rz(-6.0));
        add_role(&mut d, skeleton, WingTipL, rz(-4.0));
        add_role(&mut d, skeleton, WingTipR, rz(4.0));
        add_role(&mut d, skeleton, Neck, rx(14.0));
        add_role(&mut d, skeleton, Head, rx(-8.0));
        add_role(&mut d, skeleton, Jaw, rx(-50.0));
        add_role(&mut d, skeleton, Spine, rx(-6.0));
        add_role(&mut d, skeleton, Chest, rx(-6.0));
        tail_all(&mut d, ry(15.0));
        tail_all(&mut d, rx(4.0));
        leg_role(&mut d, rx(20.0), 0);
        leg_role(&mut d, rx(-35.0), 1);
        leg_role(&mut d, rx(22.0), 2);
        out.push(("full_roar_spread".into(), d));
    }

    out
}
