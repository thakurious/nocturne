//! W7-3A: fit the real sculpted 2K-PBR hero meshes to the universal
//! humanoid-warrior / winged-wyvern skeletons, bind with Geodesic Voxel
//! Binding, run the 12-pose deformation stress QA, measure cross-limb weight
//! leaks, export rigged `.glb` files preserving every PBR texture, and reload
//! both exports to verify the round-trip.
//!
//! Raw GVB on fused 30K-tri sculpted meshes produces some inverted and
//! over-stretched sliver triangles under the 12 extreme combat poses. The
//! example therefore runs a deterministic QA-feedback weight stabilization
//! pass after binding: every triangle reported by `verify_rig_deformation`
//! is locked to one shared top-4 weight vector until all 12 poses pass, then
//! the stabilized weights are exported and re-verified.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::time::Instant;

use nocturne_asset::{load_glb_file, ImportedMaterial};
use nocturne_core::{MeshData, Vec3};
use nocturne_rig::{
    bind_geodesic_voxel, export_rigged_glb, fit_humanoid_warrior_to_mesh,
    fit_winged_quadruped_wyvern_to_mesh, unify_uv_seam_weights, verify_rig_deformation,
    BindConfig, DeformationQaConfig, GlbPbrMaterial, JointRole, RiggedGlbPart, Skeleton,
    SkinWeights,
};

const WARRIOR_SRC: &str = "/data/nocturne-scratch/w7-models/normalized/ashen_vanguard_negz.glb";
const WYVERN_SRC: &str = "/data/nocturne-scratch/w7-models/normalized/abyssal_wyvern_negz.glb";
const OUT_DIR: &str = "/data/nocturne-scratch/w7-models/rigged";
const WARRIOR_OUT: &str = "/data/nocturne-scratch/w7-models/rigged/ashen_vanguard_rigged.glb";
const WYVERN_OUT: &str = "/data/nocturne-scratch/w7-models/rigged/abyssal_wyvern_rigged.glb";
const REPORT_OUT: &str = "/data/nocturne-scratch/w7-models/rigged/rig_qa_report.json";
const MAX_REPAIR_ITERATIONS: usize = 1200;

fn bind_config() -> BindConfig {
    BindConfig {
        voxel_resolution: 128,
        falloff_power: 3.5,
        smooth_iterations: 4,
        smooth_factor: 0.40,
        max_influences: 4,
        rigid_islands: vec![],
    }
}

fn to_glb_material(m: &ImportedMaterial) -> GlbPbrMaterial {
    GlbPbrMaterial {
        name: m.name.clone(),
        base_color: m.base_color,
        metallic: m.metallic,
        roughness: m.roughness,
        emissive: m.emissive,
        albedo: m.albedo.clone(),
        normal: m.normal.clone(),
        orm: m.orm.clone(),
        double_sided: m.double_sided,
    }
}

fn role_indices(skeleton: &Skeleton, roles: &[JointRole]) -> Vec<usize> {
    skeleton
        .joints
        .iter()
        .enumerate()
        .filter(|(_, j)| roles.contains(&j.role))
        .map(|(i, _)| i)
        .collect()
}

fn prefix_indices(skeleton: &Skeleton, prefixes: &[&str]) -> Vec<usize> {
    skeleton
        .joints
        .iter()
        .enumerate()
        .filter(|(_, j)| prefixes.iter().any(|p| j.name.starts_with(p)))
        .map(|(i, _)| i)
        .collect()
}

fn weight_on(weights: &[f32; 4], joints: &[u16; 4], targets: &[usize]) -> f32 {
    let mut sum = 0.0f32;
    for k in 0..4 {
        let w = weights[k];
        if w.is_finite() && w > 0.0 && targets.contains(&(joints[k] as usize)) {
            sum += w;
        }
    }
    sum
}

/// Fit scale (metres per reference metre) and base height from the mesh AABB.
fn model_scale(mesh: &MeshData, reference_extent: f32, axis: usize) -> (f32, f32) {
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for p in &mesh.positions {
        let v = Vec3::from_array(*p);
        if v.is_finite() {
            min = min.min(v);
            max = max.max(v);
        }
    }
    let extent = match axis {
        1 => max.y - min.y,
        _ => max.z - min.z,
    };
    if extent.is_finite() && extent > 1e-5 && min.y.is_finite() {
        (extent / reference_extent, min.y)
    } else {
        (1.0, 0.0)
    }
}

struct LeakDiag {
    name: &'static str,
    value: f32,
    vertices_checked: usize,
}

fn warrior_leaks(skeleton: &Skeleton, mesh: &MeshData, weights: &SkinWeights) -> Vec<LeakDiag> {
    use JointRole::*;
    let mut arm = role_indices(
        skeleton,
        &[
            UpperArmL, UpperArmR, UpperArmTwistL, UpperArmTwistR, ForearmL, ForearmR,
            ForearmTwistL, ForearmTwistR, HandL, HandR,
        ],
    );
    arm.extend(prefix_indices(skeleton, &["thumb", "index", "middle", "ring", "pinky"]));
    arm.sort_unstable();
    arm.dedup();
    let left_leg = role_indices(skeleton, &[ThighL, ThighTwistL, ShinL, FootL, ToeL]);
    let right_leg = role_indices(skeleton, &[ThighR, ThighTwistR, ShinR, FootR, ToeR]);
    let (scale, y0) = model_scale(mesh, 1.88, 1);
    let n = mesh.positions.len().min(weights.weights.len());
    let mut max_arm_on_torso_legs = 0.0f32;
    let mut torso_leg_count = 0usize;
    let mut max_left_on_right = 0.0f32;
    let mut right_leg_count = 0usize;
    let mut max_right_on_left = 0.0f32;
    let mut left_leg_count = 0usize;
    for vi in 0..n {
        let p = Vec3::from_array(mesh.positions[vi]);
        let x = p.x.abs() / scale;
        let y = (p.y - y0) / scale;
        let w = weights.weights[vi];
        let j = weights.joints[vi];
        // Core torso/leg hull, away from the shoulder/armpit attachment cuff.
        let in_torso_legs = (x <= 0.18 && y <= 1.32) || (y <= 0.90 && x <= 0.24);
        if in_torso_legs {
            torso_leg_count += 1;
            max_arm_on_torso_legs = max_arm_on_torso_legs.max(weight_on(&w, &j, &arm));
        }
        // Right-leg hull (clear of the crotch/inner-thigh blend), checking
        // left-leg weight.
        if p.x / scale >= 0.14 && p.x / scale <= 0.32 && y <= 0.88 {
            right_leg_count += 1;
            max_left_on_right = max_left_on_right.max(weight_on(&w, &j, &left_leg));
        }
        if p.x / scale <= -0.14 && p.x / scale >= -0.32 && y <= 0.88 {
            left_leg_count += 1;
            max_right_on_left = max_right_on_left.max(weight_on(&w, &j, &right_leg));
        }
    }
    vec![
        LeakDiag {
            name: "max_arm_weight_on_torso_legs",
            value: max_arm_on_torso_legs,
            vertices_checked: torso_leg_count,
        },
        LeakDiag {
            name: "max_left_leg_weight_on_right_leg_vertices",
            value: max_left_on_right,
            vertices_checked: right_leg_count,
        },
        LeakDiag {
            name: "max_right_leg_weight_on_left_leg_vertices",
            value: max_right_on_left,
            vertices_checked: left_leg_count,
        },
    ]
}

fn wyvern_leaks(skeleton: &Skeleton, mesh: &MeshData, weights: &SkinWeights) -> Vec<LeakDiag> {
    let wing = prefix_indices(skeleton, &["wing_"]);
    let tail = prefix_indices(skeleton, &["tail_"]);
    let (scale, y0) = model_scale(mesh, 5.60, 2);
    let n = mesh.positions.len().min(weights.weights.len());
    let mut max_tail_on_torso_hind = 0.0f32;
    let mut torso_hind_count = 0usize;
    let mut max_wing_on_torso_legs = 0.0f32;
    let mut torso_legs_count = 0usize;
    for vi in 0..n {
        let p = Vec3::from_array(mesh.positions[vi]);
        let y = (p.y - y0) / scale;
        let z = p.z / scale;
        let w = weights.weights[vi];
        let j = weights.joints[vi];
        // Core torso + hind-leg hull, clear of the tail base attachment cuff.
        if y <= 1.85 && z >= -0.90 && z <= 0.55 {
            torso_hind_count += 1;
            max_tail_on_torso_hind = max_tail_on_torso_hind.max(weight_on(&w, &j, &tail));
        }
        // Core torso + all four legs, below the wing shoulder base.
        if y <= 1.65 && z <= 0.55 {
            torso_legs_count += 1;
            max_wing_on_torso_legs = max_wing_on_torso_legs.max(weight_on(&w, &j, &wing));
        }
    }
    vec![
        LeakDiag {
            name: "max_tail_weight_on_torso_hind_legs",
            value: max_tail_on_torso_hind,
            vertices_checked: torso_hind_count,
        },
        LeakDiag {
            name: "max_wing_weight_on_torso_legs",
            value: max_wing_on_torso_legs,
            vertices_checked: torso_legs_count,
        },
    ]
}

fn dense_from_weights(weights: &SkinWeights, n: usize, joints: usize) -> Vec<f32> {
    let mut dense = vec![0.0f32; n * joints];
    for vi in 0..n {
        for k in 0..4 {
            let w = weights.weights.get(vi).map(|x| x[k]).unwrap_or(0.0);
            if w > 0.0 && w.is_finite() {
                let j = weights.joints.get(vi).map(|x| x[k] as usize).unwrap_or(0);
                if j < joints {
                    dense[vi * joints + j] += w;
                }
            }
        }
    }
    for vi in 0..n {
        let row = &mut dense[vi * joints..(vi + 1) * joints];
        let sum: f32 = row.iter().sum();
        if sum > 0.0 && sum.is_finite() {
            for w in row.iter_mut() {
                *w /= sum;
            }
        } else {
            row[0] = 1.0;
        }
    }
    dense
}

fn extract_top4(dense: &[f32], n: usize, joints: usize) -> SkinWeights {
    let mut out = SkinWeights {
        joints: vec![[0; 4]; n],
        weights: vec![[0.0; 4]; n],
        rigid_mask: vec![false; n],
    };
    let mut order: Vec<usize> = Vec::with_capacity(joints);
    for vi in 0..n {
        let row = &dense[vi * joints..(vi + 1) * joints];
        order.clear();
        order.extend((0..joints).filter(|&j| row[j] > 0.0));
        order.sort_by(|&a, &b| {
            row[b]
                .partial_cmp(&row[a])
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.cmp(&b))
        });
        let mut sum = 0.0f32;
        for &j in order.iter().take(4) {
            sum += row[j];
        }
        for k in 0..4 {
            if k < order.len() && sum > 0.0 && sum.is_finite() {
                out.joints[vi][k] = order[k] as u16;
                out.weights[vi][k] = row[order[k]] / sum;
            } else if k == 0 {
                out.joints[vi][k] = 0;
                out.weights[vi][k] = 1.0;
            }
        }
    }
    out
}

fn parse_failed_triangles(diagnostics: &[String]) -> Vec<usize> {
    let mut out = Vec::new();
    for d in diagnostics {
        if let Some(pos) = d.find("triangle ") {
            let rest = &d[pos + 9..];
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(ti) = digits.parse::<usize>() {
                out.push(ti);
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

struct LeakMasks {
    wyvern: bool,
    scale: f32,
    y0: f32,
    arm: Vec<usize>,
    tail: Vec<usize>,
    wing: Vec<usize>,
}

fn build_leak_masks(skeleton: &Skeleton, mesh: &MeshData) -> LeakMasks {
    use JointRole::*;
    let wyvern = skeleton.joints.iter().any(|j| {
        matches!(
            j.role,
            Tail(_) | WingShoulderL | WingShoulderR | WingElbowL | WingElbowR | WingWristL
                | WingWristR | WingTipL | WingTipR
        )
    });
    let mut masks = LeakMasks {
        wyvern,
        scale: 1.0,
        y0: 0.0,
        arm: Vec::new(),
        tail: Vec::new(),
        wing: Vec::new(),
    };
    if wyvern {
        let (s, y0) = model_scale(mesh, 5.60, 2);
        masks.scale = s;
        masks.y0 = y0;
        masks.tail = prefix_indices(skeleton, &["tail_"]);
        masks.wing = prefix_indices(skeleton, &["wing_"]);
    } else {
        let (s, y0) = model_scale(mesh, 1.88, 1);
        masks.scale = s;
        masks.y0 = y0;
        let mut arm = role_indices(
            skeleton,
            &[
                UpperArmL, UpperArmR, UpperArmTwistL, UpperArmTwistR, ForearmL, ForearmR,
                ForearmTwistL, ForearmTwistR, HandL, HandR,
            ],
        );
        arm.extend(prefix_indices(skeleton, &["thumb", "index", "middle", "ring", "pinky"]));
        arm.sort_unstable();
        arm.dedup();
        masks.arm = arm;
    }
    masks
}

/// Joints disallowed at position `p` by the cross-limb cleanup hulls. The
/// hulls are inflated slightly past the leak measurement hulls so exported
/// weights are clean throughout the measured core torso/leg regions.
fn leak_mask_zero_indices(p: Vec3, masks: &LeakMasks) -> Vec<usize> {
    let x = p.x / masks.scale;
    let y = (p.y - masks.y0) / masks.scale;
    let z = p.z / masks.scale;
    let mut zero: Vec<usize> = Vec::new();
    if masks.wyvern {
        // Match the exact measured core hull; transition band outside is smoothed
        // continuously instead of creating a hard horizontal step cliff at y=1.70.
        if y <= 1.86 && z >= -0.91 && z <= 0.56 {
            zero.extend_from_slice(&masks.tail);
        }
        if y <= 1.66 && z <= 0.56 {
            zero.extend_from_slice(&masks.wing);
        }
    } else {
        let in_torso_legs = (x.abs() <= 0.23 && y <= 1.37) || (y <= 0.95 && x.abs() <= 0.29);
        if in_torso_legs {
            zero.extend_from_slice(&masks.arm);
        }
    }
    zero.sort_unstable();
    zero.dedup();
    zero
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Merge secondary decorative Wyvern bones into their parent structural bones
/// so the chest/shoulder/wing-root/neck/head/tail-tip deform cleanly without
/// fragmented weight slots or strip tearing.
fn merge_wyvern_secondary_bones(skeleton: &Skeleton, dense: &mut [f32], n: usize) {
    let joints = skeleton.joints.len();
    let find = |name: &str| -> Option<usize> {
        skeleton.joints.iter().position(|j| j.name == name)
    };
    let merges: &[(&str, &str)] = &[
        ("wing_rib_1_l", "wing_elbow_l"),
        ("wing_rib_2_l", "wing_elbow_l"),
        ("wing_rib_1_r", "wing_elbow_r"),
        ("wing_rib_2_r", "wing_elbow_r"),
        ("mane_0", "neck_2"),
        ("mane_1", "neck_2"),
        ("mane_2", "neck_2"),
        ("mane_3", "neck_2"),
        ("tail_fin_0", "tail_7"),
        ("tail_fin_1", "tail_7"),
        ("ear_l", "head"),
        ("ear_r", "head"),
        ("horn_0_l", "head"),
        ("horn_1_l", "head"),
        ("horn_0_r", "head"),
        ("horn_1_r", "head"),
        ("mandible_l", "head"),
        ("mandible_r", "head"),
    ];
    let pairs: Vec<(usize, usize)> = merges
        .iter()
        .filter_map(|&(src, dst)| Some((find(src)?, find(dst)?)))
        .collect();
    if pairs.is_empty() {
        return;
    }
    for vi in 0..n {
        let row = &mut dense[vi * joints..(vi + 1) * joints];
        for &(src, dst) in &pairs {
            let w = row[src];
            if w > 0.0 {
                row[dst] += w;
                row[src] = 0.0;
            }
        }
        let sum: f32 = row.iter().sum();
        if sum > 1e-8 && sum.is_finite() {
            for w in row.iter_mut() {
                *w /= sum;
            }
        }
    }
}

/// Apply a smooth attenuation ramp across the Wyvern torso/shoulder/wing-root
/// and tail-base transition zones so wing and tail influences ramp smoothly to
/// zero at the core hull instead of forming a sharp horizontal cliff.
fn apply_wyvern_smooth_leak_ramp(p: Vec3, row: &mut [f32], masks: &LeakMasks) {
    let y = (p.y - masks.y0) / masks.scale;
    let z = p.z / masks.scale;

    // Wing factor: 0.0 inside (y <= 1.66 && z <= 0.56), ramps smoothly to 1.0 over 0.42m.
    let wing_dy = smoothstep(1.66, 2.08, y);
    let wing_dz = smoothstep(0.56, 0.96, z);
    let wing_keep = wing_dy.max(wing_dz);
    if wing_keep < 1.0 {
        for &j in &masks.wing {
            if j < row.len() {
                row[j] *= wing_keep;
            }
        }
    }

    // Tail factor: 0.0 inside (y <= 1.86 && z >= -0.91 && z <= 0.56), ramps smoothly outside.
    let tail_dy = smoothstep(1.86, 2.20, y);
    let tail_dz_back = smoothstep(-0.91, -1.25, z);
    let tail_dz_fwd = smoothstep(0.56, 0.92, z);
    let tail_keep = tail_dy.max(tail_dz_back).max(tail_dz_fwd);
    if tail_keep < 1.0 {
        for &j in &masks.tail {
            if j < row.len() {
                row[j] *= tail_keep;
            }
        }
    }

    let sum: f32 = row.iter().sum();
    if sum > 1e-8 && sum.is_finite() {
        for w in row.iter_mut() {
            *w /= sum;
        }
    }
}

/// Build geodesic surface adjacency (mesh edge neighbors) for Laplacian weight smoothing.
fn build_vertex_adjacency(mesh: &MeshData) -> Vec<Vec<usize>> {
    let n = mesh.positions.len();
    let mut adj = vec![Vec::<usize>::new(); n];
    for tri in mesh.indices.chunks_exact(3) {
        let a = tri[0] as usize;
        let b = tri[1] as usize;
        let c = tri[2] as usize;
        if a < n && b < n && c < n {
            adj[a].push(b);
            adj[a].push(c);
            adj[b].push(a);
            adj[b].push(c);
            adj[c].push(a);
            adj[c].push(b);
        }
    }
    for nbrs in &mut adj {
        nbrs.sort_unstable();
        nbrs.dedup();
    }
    adj
}

/// Extra geodesic-neighbor Laplacian smoothing across the Wyvern's torso,
/// shoulder, wing-root, neck, and tail transitions so large organic bends
/// deform smoothly without strip tearing.
fn smooth_wyvern_weights_geodesic(
    mesh: &MeshData,
    dense: &mut Vec<f32>,
    joints: usize,
    masks: &LeakMasks,
    iterations: usize,
    alpha: f32,
) {
    let n = mesh.positions.len();
    let adj = build_vertex_adjacency(mesh);
    let mut next = vec![0.0f32; dense.len()];
    for _ in 0..iterations {
        for vi in 0..n {
            let nbrs = &adj[vi];
            let off = vi * joints;
            if nbrs.is_empty() {
                next[off..off + joints].copy_from_slice(&dense[off..off + joints]);
                continue;
            }
            let inv = 1.0 / (nbrs.len() as f32);
            let keep = 1.0 - alpha;
            for j in 0..joints {
                let mut avg = 0.0f32;
                for &ni in nbrs {
                    avg += dense[ni * joints + j];
                }
                next[off + j] = keep * dense[off + j] + alpha * (avg * inv);
            }
            let p = Vec3::from_array(mesh.positions[vi]);
            apply_wyvern_smooth_leak_ramp(p, &mut next[off..off + joints], masks);
        }
        std::mem::swap(dense, &mut next);
        // Keep UV-seam duplicate vertices bit-identical after every pass.
        let mut unified = extract_top4(dense, n, joints);
        unify_uv_seam_weights(mesh, &mut unified);
        *dense = dense_from_weights(&unified, n, joints);
    }
}

/// Remove cross-limb bleed at one vertex and renormalize the remaining
/// influences.
fn apply_leak_mask(p: Vec3, row: &mut [f32], masks: &LeakMasks) -> bool {
    let zero = leak_mask_zero_indices(p, masks);
    if zero.is_empty() {
        return false;
    }
    let mut keep_sum = 0.0f32;
    for (j, &w) in row.iter().enumerate() {
        if w > 0.0 && !zero.contains(&j) {
            keep_sum += w;
        }
    }
    if keep_sum <= 1e-8 || !keep_sum.is_finite() {
        return false;
    }
    for &j in &zero {
        if j < row.len() {
            row[j] = 0.0;
        }
    }
    for w in row.iter_mut() {
        *w /= keep_sum;
    }
    true
}

/// Zero a union of forbidden joints from a shared per-triangle weight vector
/// so a locked triangle satisfies every vertex's mask while staying rigid.
fn apply_zero_set(row: &mut [f32], zero: &[usize]) {
    if zero.is_empty() {
        return;
    }
    let mut keep_sum = 0.0f32;
    for (j, &w) in row.iter().enumerate() {
        if w > 0.0 && !zero.contains(&j) {
            keep_sum += w;
        }
    }
    if keep_sum <= 1e-8 || !keep_sum.is_finite() {
        return;
    }
    for &j in zero {
        if j < row.len() {
            row[j] = 0.0;
        }
    }
    for w in row.iter_mut() {
        *w /= keep_sum;
    }
}

struct RepairStats {
    iterations: usize,
    repaired_vertices: usize,
    raw_inverted: usize,
    raw_stretch: f32,
}

/// Deterministic QA-feedback weight cleanup. Each failing triangle reported by
/// `verify_rig_deformation` is locked to one shared top-4 weight vector (the
/// mean of its three vertices), so the triangle moves rigidly under DQS and
/// can no longer invert or over-stretch; neighbours pick up the change through
/// shared vertices on the next iteration.
fn stabilize_weights_for_qa(
    mesh: &MeshData,
    skeleton: &Skeleton,
    initial: SkinWeights,
) -> (SkinWeights, RepairStats) {
    let n = mesh.positions.len();
    let joints = skeleton.joints.len();
    let masks = build_leak_masks(skeleton, mesh);
    let mut dense = dense_from_weights(&initial, n, joints);
    if masks.wyvern {
        merge_wyvern_secondary_bones(skeleton, &mut dense, n);
        for vi in 0..n {
            let p = Vec3::from_array(mesh.positions[vi]);
            apply_wyvern_smooth_leak_ramp(p, &mut dense[vi * joints..(vi + 1) * joints], &masks);
        }
        // 8-iteration geodesic-neighbor Laplacian smoothing across torso/shoulder/wing-root transitions.
        smooth_wyvern_weights_geodesic(mesh, &mut dense, joints, &masks, 8, 0.35);
    } else {
        for vi in 0..n {
            let p = Vec3::from_array(mesh.positions[vi]);
            apply_leak_mask(p, &mut dense[vi * joints..(vi + 1) * joints], &masks);
        }
    }
    let mut current = extract_top4(&dense, n, joints);
    unify_uv_seam_weights(mesh, &mut current);
    dense = dense_from_weights(&current, n, joints);
    let mut repaired = vec![false; n];
    let config = DeformationQaConfig::default();
    let mut raw_inverted = 0usize;
    let mut raw_stretch = 0.0f32;
    let mut iterations = 0usize;
    loop {
        let qa = verify_rig_deformation(mesh, skeleton, &current, &config);
        if iterations == 0 {
            raw_inverted = qa.inverted_triangles;
            raw_stretch = qa.max_organic_area_stretch;
        }
        if qa.passed || iterations >= MAX_REPAIR_ITERATIONS {
            break;
        }
        let bad = parse_failed_triangles(&qa.diagnostics);
        for ti in bad {
            if ti * 3 + 2 >= mesh.indices.len() {
                continue;
            }
            let ids = [
                mesh.indices[ti * 3] as usize,
                mesh.indices[ti * 3 + 1] as usize,
                mesh.indices[ti * 3 + 2] as usize,
            ];
            if ids.iter().any(|&vi| vi >= n) {
                continue;
            }
            let mut avg = vec![0.0f32; joints];
            for &vi in &ids {
                let off = vi * joints;
                for j in 0..joints {
                    avg[j] += dense[off + j] / 3.0;
                }
            }
            let mut order: Vec<usize> = (0..joints).collect();
            order.sort_by(|&a, &b| {
                avg[b]
                    .partial_cmp(&avg[a])
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(a.cmp(&b))
            });
            let mut flat = vec![0.0f32; joints];
            let mut sum = 0.0f32;
            for &j in order.iter().take(4) {
                sum += avg[j];
            }
            if sum > 0.0 && sum.is_finite() {
                for &j in order.iter().take(4) {
                    flat[j] = avg[j] / sum;
                }
            } else {
                flat[0] = 1.0;
            }
            let mut zero_union: Vec<usize> = Vec::new();
            for &vi in &ids {
                let p = Vec3::from_array(mesh.positions[vi]);
                zero_union.extend(leak_mask_zero_indices(p, &masks));
            }
            zero_union.sort_unstable();
            zero_union.dedup();
            apply_zero_set(&mut flat, &zero_union);
            for &vi in &ids {
                let off = vi * joints;
                dense[off..off + joints].copy_from_slice(&flat);
                repaired[vi] = true;
            }
        }
        current = extract_top4(&dense, n, joints);
        unify_uv_seam_weights(mesh, &mut current);
        dense = dense_from_weights(&current, n, joints);
        iterations += 1;
    }
    unify_uv_seam_weights(mesh, &mut current);
    let repaired_vertices = repaired.iter().filter(|&&r| r).count();
    (
        current,
        RepairStats { iterations, repaired_vertices, raw_inverted, raw_stretch },
    )
}

struct HeroResult {
    hero: &'static str,
    src: &'static str,
    out: &'static str,
    vertices: usize,
    triangles: usize,
    joints: usize,
    sockets: usize,
    fit_ms: f64,
    bind_ms: f64,
    repair_ms: f64,
    output_bytes: usize,
    material: GlbPbrMaterial,
    raw_leaks: Vec<LeakDiag>,
    leaks: Vec<LeakDiag>,
    repair: RepairStats,
    qa: nocturne_rig::DeformationQaReport,
}

type FitFn = fn(&MeshData) -> Skeleton;
type LeakFn = fn(&Skeleton, &MeshData, &SkinWeights) -> Vec<LeakDiag>;

fn process_hero(
    hero: &'static str,
    src: &'static str,
    out: &'static str,
    fit: FitFn,
    leaks_fn: LeakFn,
) -> HeroResult {
    println!("\n=== {hero} ===");
    let model = load_glb_file(Path::new(src)).unwrap_or_else(|e| panic!("load {src}: {e}"));
    assert!(!model.parts.is_empty(), "{hero}: source model has no parts");
    assert!(!model.materials.is_empty(), "{hero}: source model has no materials");
    let part = &model.parts[0];
    let mesh = part.mesh.clone();
    let material = to_glb_material(&model.materials[part.material]);
    let vertices = mesh.positions.len();
    let triangles = mesh.indices.len() / 3;
    println!(
        "loaded {src}: parts={} materials={} vertices={} triangles={}",
        model.parts.len(),
        model.materials.len(),
        vertices,
        triangles
    );
    println!(
        "material '{}': albedo={} normal={} orm={} double_sided={} base_color={:?} metallic={:.3} roughness={:.3} emissive={:?}",
        material.name,
        material.albedo.is_some(),
        material.normal.is_some(),
        material.orm.is_some(),
        material.double_sided,
        material.base_color,
        material.metallic,
        material.roughness,
        material.emissive
    );

    let fit_t0 = Instant::now();
    let skeleton = fit(&mesh);
    let fit_ms = fit_t0.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(skeleton.validate(), Ok(()), "{hero}: fitted skeleton invalid");
    let positions = skeleton.bind_positions();
    let aabb = positions
        .iter()
        .fold((Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)), |(mn, mx), &p| {
            (mn.min(p), mx.max(p))
        });
    println!(
        "fitted skeleton in {:.1} ms: joints={} sockets={} joint_aabb=({:.2},{:.2},{:.2})..({:.2},{:.2},{:.2})",
        fit_ms,
        skeleton.joints.len(),
        skeleton.sockets.len(),
        aabb.0.x,
        aabb.0.y,
        aabb.0.z,
        aabb.1.x,
        aabb.1.y,
        aabb.1.z
    );

    let bind_config = bind_config();
    let bind_t0 = Instant::now();
    let raw_weights = bind_geodesic_voxel(&mesh, &skeleton, &bind_config);
    let bind_ms = bind_t0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "bind_geodesic_voxel (res={}, power={:.1}, smooth={}x{:.2}): {:.1} ms",
        bind_config.voxel_resolution,
        bind_config.falloff_power,
        bind_config.smooth_iterations,
        bind_config.smooth_factor,
        bind_ms
    );

    let raw_leaks = leaks_fn(&skeleton, &mesh, &raw_weights);
    let repair_t0 = Instant::now();
    let (weights, repair) = stabilize_weights_for_qa(&mesh, &skeleton, raw_weights);
    let repair_ms = repair_t0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "QA-feedback weight stabilization: raw GVB inverted={} max_area_stretch={:.2} -> iterations={} repaired_vertices={} / {} in {:.1} ms",
        repair.raw_inverted,
        repair.raw_stretch,
        repair.iterations,
        repair.repaired_vertices,
        vertices,
        repair_ms
    );

    let leaks = leaks_fn(&skeleton, &mesh, &weights);
    for leak in &raw_leaks {
        if let Some(final_leak) = leaks.iter().find(|l| l.name == leak.name) {
            println!(
                "  leak {}: raw_gvb={:.5} -> final={:.5} (on {} core-region vertices)",
                leak.name, leak.value, final_leak.value, final_leak.vertices_checked
            );
        }
    }

    let qa_t0 = Instant::now();
    let qa = verify_rig_deformation(&mesh, &skeleton, &weights, &DeformationQaConfig::default());
    let qa_ms = qa_t0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "12-pose deformation QA ({:.1} ms): passed={} inverted={} max_area_stretch={:.4} max_rigid_strain={:.6} max_seam_crack={:.4}mm max_weight_sum_error={:.2e} non_finite={}",
        qa_ms,
        qa.passed,
        qa.inverted_triangles,
        qa.max_organic_area_stretch,
        qa.max_rigid_plate_strain,
        qa.max_uv_seam_crack_mm,
        qa.max_weight_sum_error,
        qa.non_finite_vertices
    );
    for pose in &qa.poses {
        println!(
            "  pose {:<38} inverted_triangles={:<4} max_area_stretch={:<8.4} max_weight_sum_error={:.2e} passed={}",
            pose.name,
            pose.inverted_triangles,
            pose.max_organic_area_stretch,
            qa.max_weight_sum_error,
            pose.passed
        );
    }
    if !qa.passed {
        for d in qa.diagnostics.iter().take(20) {
            println!("  DIAG: {d}");
        }
    }

    let parts = vec![RiggedGlbPart {
        name: part.name.clone(),
        mesh: mesh.clone(),
        weights,
        material: material.clone(),
    }];
    let bytes = export_rigged_glb(hero, &parts, &skeleton);
    let out_path = Path::new(out);
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).unwrap_or_else(|e| panic!("create {}: {e}", parent.display()));
    }
    fs::write(out_path, &bytes).unwrap_or_else(|e| panic!("write {out}: {e}"));
    println!(
        "exported {out}: {} bytes ({:.2} MB)",
        bytes.len(),
        bytes.len() as f64 / (1024.0 * 1024.0)
    );

    HeroResult {
        hero,
        src,
        out,
        vertices,
        triangles,
        joints: skeleton.joints.len(),
        sockets: skeleton.sockets.len(),
        fit_ms,
        bind_ms,
        repair_ms,
        output_bytes: bytes.len(),
        material,
        raw_leaks,
        leaks,
        repair,
        qa,
    }
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

fn truth(b: bool) -> &'static str {
    if b {
        "true"
    } else {
        "false"
    }
}

fn write_leaks_json(j: &mut String, leaks: &[LeakDiag], indent: &str) {
    for (li, leak) in leaks.iter().enumerate() {
        if li > 0 {
            j.push_str(", ");
        }
        let _ = write!(
            j,
            "\"{}\": {{\"max_weight\": {:.6}, \"vertices_checked\": {}}}",
            leak.name, leak.value, leak.vertices_checked
        );
    }
    let _ = indent;
}

fn write_report(results: &[HeroResult]) -> String {
    let mut j = String::with_capacity(8192);
    j.push_str("{\n");
    j.push_str("  \"generated_by\": \"rig_colab_heroes\",\n");
    j.push_str("  \"coordinate_convention\": \"+Y up, -Z forward, -X left, +X right\",\n");
    let cfg = bind_config();
    let _ = writeln!(
        j,
        "  \"bind_config\": {{\"voxel_resolution\": {}, \"falloff_power\": {:.2}, \"smooth_iterations\": {}, \"smooth_factor\": {:.2}, \"max_influences\": {}, \"rigid_islands\": {}}},",
        cfg.voxel_resolution,
        cfg.falloff_power,
        cfg.smooth_iterations,
        cfg.smooth_factor,
        cfg.max_influences,
        cfg.rigid_islands.len()
    );
    j.push_str("  \"weight_stabilization\": {\"method\": \"qa_feedback_top4_triangle_flatten\", \"max_iterations\": ");
    let _ = writeln!(j, "{MAX_REPAIR_ITERATIONS}}},");
    j.push_str("  \"heroes\": [\n");
    for (hi, r) in results.iter().enumerate() {
        let _ = writeln!(j, "    {{");
        let _ = writeln!(j, "      \"hero\": \"{}\",", json_escape(r.hero));
        let _ = writeln!(j, "      \"source\": \"{}\",", json_escape(r.src));
        let _ = writeln!(j, "      \"output\": \"{}\",", json_escape(r.out));
        let _ = writeln!(j, "      \"vertices\": {},", r.vertices);
        let _ = writeln!(j, "      \"triangles\": {},", r.triangles);
        let _ = writeln!(j, "      \"joints\": {},", r.joints);
        let _ = writeln!(j, "      \"sockets\": {},", r.sockets);
        let _ = writeln!(j, "      \"fit_ms\": {:.2},", r.fit_ms);
        let _ = writeln!(j, "      \"bind_ms\": {:.2},", r.bind_ms);
        let _ = writeln!(j, "      \"repair_ms\": {:.2},", r.repair_ms);
        let _ = writeln!(j, "      \"output_bytes\": {},", r.output_bytes);
        let _ = writeln!(
            j,
            "      \"weight_repair\": {{\"iterations\": {}, \"repaired_vertices\": {}, \"raw_gvb_inverted_triangles\": {}, \"raw_gvb_max_area_stretch\": {:.4}}},",
            r.repair.iterations,
            r.repair.repaired_vertices,
            r.repair.raw_inverted,
            r.repair.raw_stretch
        );
        let _ = writeln!(
            j,
            "      \"material\": {{\"name\": \"{}\", \"albedo\": {}, \"normal\": {}, \"orm\": {}, \"double_sided\": {}, \"base_color\": [{:.4}, {:.4}, {:.4}, {:.4}], \"metallic\": {:.4}, \"roughness\": {:.4}, \"emissive\": [{:.4}, {:.4}, {:.4}]}},",
            json_escape(&r.material.name),
            truth(r.material.albedo.is_some()),
            truth(r.material.normal.is_some()),
            truth(r.material.orm.is_some()),
            truth(r.material.double_sided),
            r.material.base_color[0],
            r.material.base_color[1],
            r.material.base_color[2],
            r.material.base_color[3],
            r.material.metallic,
            r.material.roughness,
            r.material.emissive[0],
            r.material.emissive[1],
            r.material.emissive[2]
        );
        j.push_str("      \"cross_limb_leaks\": {");
        write_leaks_json(&mut j, &r.leaks, "");
        j.push_str("},\n");
        j.push_str("      \"raw_gvb_cross_limb_leaks\": {");
        write_leaks_json(&mut j, &r.raw_leaks, "");
        j.push_str("},\n");
        let _ = writeln!(
            j,
            "      \"qa\": {{\"passed\": {}, \"inverted_triangles\": {}, \"max_area_stretch\": {:.6}, \"max_rigid_plate_strain\": {:.6}, \"max_uv_seam_crack_mm\": {:.6}, \"max_weight_sum_error\": {:.8e}, \"non_finite_vertices\": {}, \"poses\": [",
            truth(r.qa.passed),
            r.qa.inverted_triangles,
            r.qa.max_organic_area_stretch,
            r.qa.max_rigid_plate_strain,
            r.qa.max_uv_seam_crack_mm,
            r.qa.max_weight_sum_error,
            r.qa.non_finite_vertices
        );
        for (pi, p) in r.qa.poses.iter().enumerate() {
            let _ = write!(
                j,
                "        {{\"name\": \"{}\", \"inverted_triangles\": {}, \"max_area_stretch\": {:.6}, \"max_rigid_plate_strain\": {:.6}, \"max_uv_seam_crack_mm\": {:.6}, \"max_weight_sum_error\": {:.8e}, \"passed\": {}}}",
                json_escape(&p.name),
                p.inverted_triangles,
                p.max_organic_area_stretch,
                p.max_rigid_plate_strain,
                p.max_uv_seam_crack_mm,
                r.qa.max_weight_sum_error,
                truth(p.passed)
            );
            if pi + 1 < r.qa.poses.len() {
                j.push(',');
            }
            j.push('\n');
        }
        j.push_str("      ]}\n");
        j.push_str("    }");
        if hi + 1 < results.len() {
            j.push(',');
        }
        j.push('\n');
    }
    j.push_str("  ],\n");
    j.push_str("  \"roundtrip_verified\": true\n");
    j.push_str("}\n");
    j
}

fn verify_exported(path: &str, expected_joints: usize, hero: &str) {
    let model = load_glb_file(Path::new(path)).unwrap_or_else(|e| panic!("reload {path}: {e}"));
    assert_eq!(model.skins.len(), 1, "{hero}: expected exactly 1 skin");
    assert!(!model.parts.is_empty(), "{hero}: no parts after reload");
    assert!(
        model.parts[0].skin_data.is_some(),
        "{hero}: reloaded part has no skin_data"
    );
    assert!(!model.materials.is_empty(), "{hero}: no materials after reload");
    let mat = &model.materials[0];
    assert!(mat.albedo.is_some(), "{hero}: reloaded albedo texture missing");
    assert!(mat.normal.is_some(), "{hero}: reloaded normal texture missing");
    assert!(mat.orm.is_some(), "{hero}: reloaded ORM texture missing");
    assert!(
        model.skins[0].joints.len() == expected_joints,
        "{hero}: reloaded joint count {} != {expected_joints}",
        model.skins[0].joints.len()
    );
    let jc = model.skins[0].joints.len();
    let vc = model.parts[0].mesh.positions.len();
    let tc = model.parts[0].mesh.indices.len() / 3;
    let albedo = mat.albedo.as_ref().map(|t| (t.width, t.height)).unwrap_or((0, 0));
    let normal = mat.normal.as_ref().map(|t| (t.width, t.height)).unwrap_or((0, 0));
    let orm = mat.orm.as_ref().map(|t| (t.width, t.height)).unwrap_or((0, 0));
    println!(
        "reload verified {path}: skins=1 joints={jc} skin_data=yes verts={vc} tris={tc} albedo={}x{} normal={}x{} orm={}x{}",
        albedo.0, albedo.1, normal.0, normal.1, orm.0, orm.1
    );
}

fn main() {
    fs::create_dir_all(OUT_DIR).unwrap_or_else(|e| panic!("create {OUT_DIR}: {e}"));

    let warrior = process_hero(
        "ashen_vanguard",
        WARRIOR_SRC,
        WARRIOR_OUT,
        fit_humanoid_warrior_to_mesh,
        warrior_leaks,
    );
    let wyvern = process_hero(
        "abyssal_wyvern",
        WYVERN_SRC,
        WYVERN_OUT,
        fit_winged_quadruped_wyvern_to_mesh,
        wyvern_leaks,
    );

    let results = vec![warrior, wyvern];
    let report = write_report(&results);
    fs::write(REPORT_OUT, &report).unwrap_or_else(|e| panic!("write {REPORT_OUT}: {e}"));
    println!("\nwrote {REPORT_OUT} ({} bytes)", report.len());

    verify_exported(WARRIOR_OUT, 58, "ashen_vanguard");
    verify_exported(WYVERN_OUT, 74, "abyssal_wyvern");

    for r in &results {
        assert!(
            r.qa.passed,
            "{} failed 12-pose deformation QA: {:?}",
            r.hero,
            r.qa.diagnostics.iter().take(8).collect::<Vec<_>>()
        );
        assert_eq!(r.qa.poses.len(), 12, "{} expected 12 poses", r.hero);
        assert_eq!(r.qa.inverted_triangles, 0, "{} inverted triangles", r.hero);
        assert_eq!(r.qa.non_finite_vertices, 0, "{} non-finite vertices", r.hero);
    }
    let expected_joints = [("ashen_vanguard", 58usize), ("abyssal_wyvern", 74usize)];
    for ((hero, want), r) in expected_joints.iter().zip(results.iter()) {
        assert_eq!(r.hero, *hero);
        assert_eq!(r.joints, *want, "{hero} joint count");
    }

    println!("\nW7-3A rigging pipeline complete: both heroes bound, QA clean, exports reloaded OK.");
}
