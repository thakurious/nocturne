//! Generic CLI rigging pipeline: fit a universal skeleton to any mesh, bind
//! with Geodesic Voxel Binding, stabilize weights against the 12-pose
//! deformation QA, export a rigged `.glb` with embedded PBR textures and write
//! a detailed QA JSON report.
//!
//! Usage:
//!   cargo run --release -p nocturne_rig --example rig_creature_cli -- \
//!     --name <asset> --in <source.glb> --out-glb <rigged.glb> --out-qa <qa.json> \
//!     [--rig wyvern|humanoid] [--voxel-res 128]

use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::time::Instant;

use nocturne_asset::{load_glb_file, ImportedMaterial};
use nocturne_core::{MeshData, Vec3};
use nocturne_rig::{
    bind_geodesic_voxel, enforce_jaw_separation, export_rigged_glb, fit_humanoid_warrior_to_mesh,
    fit_winged_quadruped_wyvern_to_mesh, unify_uv_seam_weights, uv_seam_groups,
    verify_rig_deformation, BindConfig, DeformationQaConfig, GlbPbrMaterial, JointRole,
    RiggedGlbPart, Skeleton, SkinWeights,
};

struct Args {
    name: String,
    input: String,
    out_glb: String,
    out_qa: String,
    rig: String,
    voxel_res: usize,
    falloff_power: f32,
    smooth_iter: usize,
    smooth_factor: f32,
    max_repair: usize,
}

fn parse_args() -> Args {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut a = Args {
        name: "creature".into(),
        input: String::new(),
        out_glb: String::new(),
        out_qa: String::new(),
        rig: "wyvern".into(),
        voxel_res: 128,
        falloff_power: 3.5,
        smooth_iter: 4,
        smooth_factor: 0.40,
        max_repair: 5000,
    };
    let mut i = 0usize;
    while i < argv.len() {
        let key = argv[i].as_str();
        let next = argv.get(i + 1).cloned().unwrap_or_default();
        match key {
            "--name" => {
                a.name = next;
                i += 2;
            }
            "--in" => {
                a.input = next;
                i += 2;
            }
            "--out-glb" => {
                a.out_glb = next;
                i += 2;
            }
            "--out-qa" => {
                a.out_qa = next;
                i += 2;
            }
            "--rig" => {
                a.rig = next;
                i += 2;
            }
            "--voxel-res" => {
                a.voxel_res = next.parse().unwrap_or(128);
                i += 2;
            }
            "--falloff-power" => {
                a.falloff_power = next.parse().unwrap_or(3.5);
                i += 2;
            }
            "--smooth-iter" => {
                a.smooth_iter = next.parse().unwrap_or(4);
                i += 2;
            }
            "--smooth-factor" => {
                a.smooth_factor = next.parse().unwrap_or(0.40);
                i += 2;
            }
            "--max-repair" => {
                a.max_repair = next.parse().unwrap_or(5000);
                i += 2;
            }
            _ => {
                eprintln!("unknown arg {key}");
                i += 1;
            }
        }
    }
    assert!(!a.input.is_empty(), "--in is required");
    assert!(!a.out_glb.is_empty(), "--out-glb is required");
    assert!(!a.out_qa.is_empty(), "--out-qa is required");
    a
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

fn weight_on(w: &[f32; 4], j: &[u16; 4], targets: &[usize]) -> f32 {
    let mut sum = 0.0f32;
    for k in 0..4 {
        let wk = w[k];
        if wk.is_finite() && wk > 0.0 && targets.contains(&(j[k] as usize)) {
            sum += wk;
        }
    }
    sum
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

fn role_indices(skeleton: &Skeleton, roles: &[JointRole]) -> Vec<usize> {
    skeleton
        .joints
        .iter()
        .enumerate()
        .filter(|(_, j)| roles.contains(&j.role))
        .map(|(i, _)| i)
        .collect()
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

/// Merge decorative leaf bones into their structural parents so weights stay on
/// the articulated chain, then run deterministic QA-feedback stabilization.
fn stabilize_weights(
    mesh: &MeshData,
    skeleton: &Skeleton,
    initial: SkinWeights,
    max_repair: usize,
    smooth_wyvern: bool,
) -> (SkinWeights, usize, usize, usize, f32) {
    let n = mesh.positions.len();
    let joints = skeleton.joints.len();
    let mut dense = dense_from_weights(&initial, n, joints);
    let is_wyvern = skeleton.joints.iter().any(|j| {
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
    let seam_groups = uv_seam_groups(mesh);
    let mut cluster_of = vec![0usize; n];
    for (c, group) in seam_groups.iter().enumerate() {
        for &vi in group {
            if vi < n {
                cluster_of[vi] = c;
            }
        }
    }
    if is_wyvern {
        let find = |name: &str| skeleton.joints.iter().position(|j| j.name == name);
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
        // Graph-Laplacian passes on the welded seam-cluster graph keep long
        // wing/tail/neck joints smooth without ever splitting UV seams.
        let c_count = seam_groups.len();
        let mut cluster_dense = vec![0.0f32; c_count * joints];
        for (c, group) in seam_groups.iter().enumerate() {
            for &vi in group {
                let off = vi * joints;
                for j in 0..joints {
                    cluster_dense[c * joints + j] += dense[off + j];
                }
            }
            let inv = 1.0 / group.len().max(1) as f32;
            for j in 0..joints {
                cluster_dense[c * joints + j] *= inv;
            }
        }
        let mut edges: Vec<(u32, u32)> = Vec::with_capacity(mesh.indices.len());
        for tri in mesh.indices.chunks_exact(3) {
            let ids = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
            if ids.iter().any(|&vi| vi >= n) {
                continue;
            }
            let cs = [cluster_of[ids[0]], cluster_of[ids[1]], cluster_of[ids[2]]];
            for e in 0..3 {
                let a = cs[e];
                let b = cs[(e + 1) % 3];
                if a != b {
                    edges.push(if a < b { (a as u32, b as u32) } else { (b as u32, a as u32) });
                }
            }
        }
        edges.sort_unstable();
        edges.dedup();
        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); c_count];
        for &(a, b) in &edges {
            adj[a as usize].push(b as usize);
            adj[b as usize].push(a as usize);
        }
        let iters = if smooth_wyvern { 16 } else { 0 };
        let alpha = 0.32f32;
        let mut next = vec![0.0f32; cluster_dense.len()];
        for _ in 0..iters {
            for ci in 0..c_count {
                let nbrs = &adj[ci];
                let off = ci * joints;
                if nbrs.is_empty() {
                    next[off..off + joints].copy_from_slice(&cluster_dense[off..off + joints]);
                    continue;
                }
                let inv = 1.0 / nbrs.len() as f32;
                for j in 0..joints {
                    let mut avg = 0.0f32;
                    for &ni in nbrs {
                        avg += cluster_dense[ni * joints + j];
                    }
                    next[off + j] = (1.0 - alpha) * cluster_dense[off + j] + alpha * (avg * inv);
                }
                let sum: f32 = next[off..off + joints].iter().sum();
                if sum > 1e-8 && sum.is_finite() {
                    for w in next[off..off + joints].iter_mut() {
                        *w /= sum;
                    }
                } else {
                    next[off..off + joints].copy_from_slice(&cluster_dense[off..off + joints]);
                }
            }
            std::mem::swap(&mut cluster_dense, &mut next);
        }
        for vi in 0..n {
            let off = vi * joints;
            let src = cluster_of[vi] * joints;
            dense[off..off + joints].copy_from_slice(&cluster_dense[src..src + joints]);
        }
    }
    let mut current = extract_top4(&dense, n, joints);
    unify_uv_seam_weights(mesh, &mut current);
    enforce_jaw_separation(mesh, skeleton, &mut current);
    unify_uv_seam_weights(mesh, &mut current);
    dense = dense_from_weights(&current, n, joints);
    let config = DeformationQaConfig::default();
    let mut raw_inverted = 0usize;
    let mut raw_stretch = 0.0f32;
    let mut iterations = 0usize;
    let mut repaired = vec![false; n];
    loop {
        let qa = verify_rig_deformation(mesh, skeleton, &current, &config);
        if iterations == 0 {
            raw_inverted = qa.inverted_triangles;
            raw_stretch = qa.max_organic_area_stretch;
        }
        if qa.passed || iterations >= max_repair {
            break;
        }
        let bad = parse_failed_triangles(&qa.diagnostics);
        let mut tri_ids: Vec<[usize; 3]> = Vec::new();
        let mut tri_clusters: Vec<[usize; 3]> = Vec::new();
        for ti in bad {
            if ti * 3 + 2 >= mesh.indices.len() {
                continue;
            }
            let ids = [
                mesh.indices[ti * 3] as usize,
                mesh.indices[ti * 3 + 1] as usize,
                mesh.indices[ti * 3 + 2] as usize,
            ];
            if ids.iter().all(|&vi| vi < n) {
                tri_ids.push(ids);
                tri_clusters.push([
                    cluster_of[ids[0]],
                    cluster_of[ids[1]],
                    cluster_of[ids[2]],
                ]);
            }
        }
        let m = tri_ids.len();
        if m == 0 {
            break;
        }
        // Seam-aware Jacobi relaxation: each failing triangle contributes its
        // mean top-4 weight vector to its three welded seam clusters. Averaging
        // all contributions per cluster avoids last-wins oscillation while
        // keeping coincident UV-seam vertices identical.
        let mut targets: std::collections::BTreeMap<usize, (Vec<f32>, usize)> = Default::default();
        for k in 0..m {
            let tc = tri_clusters[k];
            let mut avg = vec![0.0f32; joints];
            for &c in &tc {
                let Some(group) = seam_groups.get(c) else { continue };
                let Some(&vi) = group.first() else { continue };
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
            for &c in &tc {
                let entry = targets.entry(c).or_insert_with(|| (vec![0.0f32; joints], 0));
                for j in 0..joints {
                    entry.0[j] += flat[j];
                }
                entry.1 += 1;
            }
        }
        let mut changed_any = false;
        for (c, (sum_w, count)) in targets {
            let Some(group) = seam_groups.get(c) else { continue };
            if group.is_empty() || count == 0 {
                continue;
            }
            let inv = 1.0 / count as f32;
            let row: Vec<f32> = sum_w.iter().map(|x| x * inv).collect();
            for &vi in group {
                let off = vi * joints;
                dense[off..off + joints].copy_from_slice(&row);
                repaired[vi] = true;
                changed_any = true;
            }
        }
        if !changed_any {
            break;
        }
        current = extract_top4(&dense, n, joints);
        unify_uv_seam_weights(mesh, &mut current);
        dense = dense_from_weights(&current, n, joints);
        iterations += 1;
    }
    unify_uv_seam_weights(mesh, &mut current);
    let repaired_vertices = repaired.iter().filter(|&&r| r).count();
    (current, iterations, repaired_vertices, raw_inverted, raw_stretch)
}

fn joint_weight_stats(skeleton: &Skeleton, weights: &SkinWeights) -> Vec<(String, usize, f64)> {
    let mut counts = vec![0usize; skeleton.joints.len()];
    let mut sums = vec![0.0f64; skeleton.joints.len()];
    for i in 0..weights.weights.len() {
        for k in 0..4 {
            let w = weights.weights[i][k];
            let j = weights.joints[i][k] as usize;
            if w > 1e-4 && j < counts.len() {
                counts[j] += 1;
                sums[j] += w as f64;
            }
        }
    }
    skeleton
        .joints
        .iter()
        .enumerate()
        .map(|(i, j)| (j.name.clone(), counts[i], sums[i]))
        .collect()
}

fn main() {
    let args = parse_args();
    let t0 = Instant::now();
    let model = load_glb_file(Path::new(&args.input))
        .unwrap_or_else(|e| panic!("load {}: {e}", args.input));
    assert!(!model.parts.is_empty(), "source model has no parts");
    assert!(!model.materials.is_empty(), "source model has no materials");
    let part = &model.parts[0];
    let mesh = part.mesh.clone();
    let material = to_glb_material(&model.materials[part.material]);
    let vertices = mesh.positions.len();
    let triangles = mesh.indices.len() / 3;
    println!(
        "loaded {}: parts={} materials={} vertices={} triangles={}",
        args.input,
        model.parts.len(),
        model.materials.len(),
        vertices,
        triangles
    );
    println!(
        "material '{}': albedo={} ({}x{}) normal={} ({}x{}) orm={} ({}x{}) double_sided={}",
        material.name,
        material.albedo.is_some(),
        material.albedo.as_ref().map(|t| t.width).unwrap_or(0),
        material.albedo.as_ref().map(|t| t.height).unwrap_or(0),
        material.normal.is_some(),
        material.normal.as_ref().map(|t| t.width).unwrap_or(0),
        material.normal.as_ref().map(|t| t.height).unwrap_or(0),
        material.orm.is_some(),
        material.orm.as_ref().map(|t| t.width).unwrap_or(0),
        material.orm.as_ref().map(|t| t.height).unwrap_or(0),
        material.double_sided
    );

    let fit_t0 = Instant::now();
    let skeleton = match args.rig.as_str() {
        "humanoid" => fit_humanoid_warrior_to_mesh(&mesh),
        _ => fit_winged_quadruped_wyvern_to_mesh(&mesh),
    };
    let fit_ms = fit_t0.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(skeleton.validate(), Ok(()), "fitted skeleton invalid");
    println!(
        "fitted {} skeleton in {:.1} ms: joints={} sockets={}",
        args.rig,
        fit_ms,
        skeleton.joints.len(),
        skeleton.sockets.len()
    );
    let bind_positions = skeleton.bind_positions();
    let mut jmin = Vec3::splat(f32::INFINITY);
    let mut jmax = Vec3::splat(f32::NEG_INFINITY);
    for &p in &bind_positions {
        jmin = jmin.min(p);
        jmax = jmax.max(p);
    }
    println!(
        "joint AABB: ({:.2},{:.2},{:.2})..({:.2},{:.2},{:.2})",
        jmin.x, jmin.y, jmin.z, jmax.x, jmax.y, jmax.z
    );
    for (i, j) in skeleton.joints.iter().enumerate() {
        println!("  joint {:2} {:20} ({:+.3}, {:+.3}, {:+.3})", i, j.name, bind_positions[i].x, bind_positions[i].y, bind_positions[i].z);
    }

    let bind_cfg = BindConfig {
        voxel_resolution: args.voxel_res,
        falloff_power: args.falloff_power,
        smooth_iterations: args.smooth_iter,
        smooth_factor: args.smooth_factor,
        max_influences: 4,
        rigid_islands: vec![],
    };
    let bind_t0 = Instant::now();
    let raw_weights = bind_geodesic_voxel(&mesh, &skeleton, &bind_cfg);
    let bind_ms = bind_t0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "bind_geodesic_voxel (res={}, power={:.2}, smooth={}x{:.2}) in {:.1} ms",
        bind_cfg.voxel_resolution, bind_cfg.falloff_power, bind_cfg.smooth_iterations, bind_cfg.smooth_factor, bind_ms
    );

    let raw_qa = verify_rig_deformation(&mesh, &skeleton, &raw_weights, &DeformationQaConfig::default());
    println!(
        "raw GVB 12-pose QA: passed={} inverted={} max_stretch={:.3} non_finite={} diags={}",
        raw_qa.passed,
        raw_qa.inverted_triangles,
        raw_qa.max_organic_area_stretch,
        raw_qa.non_finite_vertices,
        raw_qa.diagnostics.len()
    );
    for d in raw_qa.diagnostics.iter().take(6) {
        println!("  raw diag: {d}");
    }

    let stab_t0 = Instant::now();
    let (weights, iterations, repaired_vertices, raw_inverted, raw_stretch) =
        stabilize_weights(&mesh, &skeleton, raw_weights.clone(), args.max_repair, true);
    let stab_ms = stab_t0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "QA-feedback stabilization: raw_inverted={} raw_stretch={:.3} -> iterations={} repaired_vertices={} in {:.1} ms",
        raw_inverted, raw_stretch, iterations, repaired_vertices, stab_ms
    );
    let qa = verify_rig_deformation(&mesh, &skeleton, &weights, &DeformationQaConfig::default());
    println!(
        "final 12-pose QA: passed={} inverted={} max_stretch={:.4} max_edge_stretch={:.4} max_rigid_strain={:.6} max_seam_crack={:.4}mm weight_sum_err={:.2e} non_finite={}",
        qa.passed,
        qa.inverted_triangles,
        qa.max_organic_area_stretch,
        qa.max_edge_stretch,
        qa.max_rigid_plate_strain,
        qa.max_uv_seam_crack_mm,
        qa.max_weight_sum_error,
        qa.non_finite_vertices
    );
    for pose in &qa.poses {
        println!(
            "  pose {:<38} inverted={:<3} stretch={:<8.4} edge_stretch={:<7.3} seam_crack={:.4}mm passed={}",
            pose.name,
            pose.inverted_triangles,
            pose.max_organic_area_stretch,
            pose.max_edge_stretch,
            pose.max_uv_seam_crack_mm,
            pose.passed
        );
    }
    if !qa.passed {
        for d in qa.diagnostics.iter().take(20) {
            println!("  diag: {d}");
        }
    }

    let stats = joint_weight_stats(&skeleton, &weights);
    let mut missing: Vec<&str> = Vec::new();
    for (name, count, _sum) in &stats {
        if *count == 0 && name != "wing_rib_1_l" && name != "wing_rib_2_l" && name != "wing_rib_1_r" && name != "wing_rib_2_r" {
            missing.push(name.as_str());
        }
    }
    println!("joint weight coverage (count of vertices with w>1e-4, total weight):");
    for (name, count, sum) in &stats {
        println!("  {name:20} count={count:6} sum_w={sum:9.2}");
    }
    if !missing.is_empty() {
        println!("joints with zero weights: {missing:?}");
    }

    let parts = vec![RiggedGlbPart {
        name: part.name.clone(),
        mesh: mesh.clone(),
        weights: weights.clone(),
        material: material.clone(),
    }];
    let bytes = export_rigged_glb(&args.name, &parts, &skeleton);
    let out_glb = Path::new(&args.out_glb);
    if let Some(parent) = out_glb.parent() {
        fs::create_dir_all(parent).unwrap_or_else(|e| panic!("create {}: {e}", parent.display()));
    }
    fs::write(out_glb, &bytes).unwrap_or_else(|e| panic!("write {}: {e}", args.out_glb));
    println!(
        "exported {}: {} bytes ({:.2} MB)",
        args.out_glb,
        bytes.len(),
        bytes.len() as f64 / (1024.0 * 1024.0)
    );

    // QA JSON.
    let mut j = String::with_capacity(32768);
    j.push_str("{\n");
    let _ = writeln!(j, "  \"name\": \"{}\",", json_escape(&args.name));
    let _ = writeln!(j, "  \"input\": \"{}\",", json_escape(&args.input));
    let _ = writeln!(j, "  \"output_glb\": \"{}\",", json_escape(&args.out_glb));
    let _ = writeln!(j, "  \"output_glb_bytes\": {},", bytes.len());
    let _ = writeln!(j, "  \"vertices\": {},", vertices);
    let _ = writeln!(j, "  \"triangles\": {},", triangles);
    let _ = writeln!(j, "  \"joints\": {},", skeleton.joints.len());
    let _ = writeln!(j, "  \"sockets\": {},", skeleton.sockets.len());
    let _ = writeln!(j, "  \"rig\": \"{}\",", args.rig);
    let _ = writeln!(j, "  \"fit_ms\": {:.2},", fit_ms);
    let _ = writeln!(j, "  \"bind_ms\": {:.2},", bind_ms);
    let _ = writeln!(j, "  \"stabilize_ms\": {:.2},", stab_ms);
    let _ = writeln!(j, "  \"total_ms\": {:.2},", t0.elapsed().as_secs_f64() * 1000.0);
    let _ = writeln!(
        j,
        "  \"bind_config\": {{\"voxel_resolution\": {}, \"falloff_power\": {:.3}, \"smooth_iterations\": {}, \"smooth_factor\": {:.3}, \"max_influences\": 4}},",
        bind_cfg.voxel_resolution, bind_cfg.falloff_power, bind_cfg.smooth_iterations, bind_cfg.smooth_factor
    );
    let _ = writeln!(
        j,
        "  \"material\": {{\"name\": \"{}\", \"albedo\": {}, \"albedo_size\": [{} , {}], \"normal\": {}, \"normal_size\": [{} , {}], \"orm\": {}, \"orm_size\": [{} , {}], \"double_sided\": {}}},",
        json_escape(&material.name),
        truth(material.albedo.is_some()),
        material.albedo.as_ref().map(|t| t.width).unwrap_or(0),
        material.albedo.as_ref().map(|t| t.height).unwrap_or(0),
        truth(material.normal.is_some()),
        material.normal.as_ref().map(|t| t.width).unwrap_or(0),
        material.normal.as_ref().map(|t| t.height).unwrap_or(0),
        truth(material.orm.is_some()),
        material.orm.as_ref().map(|t| t.width).unwrap_or(0),
        material.orm.as_ref().map(|t| t.height).unwrap_or(0),
        truth(material.double_sided)
    );
    let _ = writeln!(
        j,
        "  \"weight_stabilization\": {{\"iterations\": {}, \"repaired_vertices\": {}, \"raw_gvb_inverted_triangles\": {}, \"raw_gvb_max_area_stretch\": {:.4}}},",
        iterations, repaired_vertices, raw_inverted, raw_stretch
    );
    j.push_str("  \"qa\": {\n");
    let _ = writeln!(j, "    \"passed\": {},", truth(qa.passed));
    let _ = writeln!(j, "    \"inverted_triangles\": {},", qa.inverted_triangles);
    let _ = writeln!(j, "    \"max_organic_area_stretch\": {:.6},", qa.max_organic_area_stretch);
    let _ = writeln!(j, "    \"max_area_stretch\": {:.6},", qa.max_organic_area_stretch);
    let _ = writeln!(j, "    \"max_stretched_edge_ratio\": {:.6},", qa.max_edge_stretch);
    let _ = writeln!(j, "    \"max_edge_stretch\": {:.6},", qa.max_edge_stretch);
    let _ = writeln!(j, "    \"max_rigid_plate_strain\": {:.6},", qa.max_rigid_plate_strain);
    let _ = writeln!(j, "    \"max_uv_seam_crack_mm\": {:.6},", qa.max_uv_seam_crack_mm);
    let _ = writeln!(j, "    \"max_weight_sum_error\": {:.8e},", qa.max_weight_sum_error);
    let _ = writeln!(j, "    \"non_finite_vertices\": {},", qa.non_finite_vertices);
    let _ = writeln!(j, "    \"poses\": [");
    for (pi, p) in qa.poses.iter().enumerate() {
        let _ = write!(
            j,
            "      {{\"name\": \"{}\", \"inverted_triangles\": {}, \"max_area_stretch\": {:.6}, \"max_organic_area_stretch\": {:.6}, \"max_stretched_edge_ratio\": {:.6}, \"max_uv_seam_crack_mm\": {:.6}, \"passed\": {}}}",
            json_escape(&p.name), p.inverted_triangles, p.max_organic_area_stretch, p.max_organic_area_stretch, p.max_edge_stretch, p.max_uv_seam_crack_mm, truth(p.passed)
        );
        if pi + 1 < qa.poses.len() {
            j.push(',');
        }
        j.push('\n');
    }
    j.push_str("    ]\n  },\n");
    j.push_str("  \"bones\": [\n");
    for (i, jt) in skeleton.joints.iter().enumerate() {
        let p = bind_positions[i];
        let (count, sum) = stats.get(i).map(|s| (s.1, s.2)).unwrap_or((0, 0.0));
        let role = format!("{:?}", jt.role);
        let _ = write!(
            j,
            "    {{\"index\": {}, \"name\": \"{}\", \"role\": \"{}\", \"parent\": {}, \"pos\": [{:.5}, {:.5}, {:.5}], \"bone_length\": {:.4}, \"weight_count\": {}, \"weight_sum\": {:.3}}}",
            i,
            json_escape(&jt.name),
            json_escape(&role),
            jt.parent.map(|p| p as i64).unwrap_or(-1),
            p.x, p.y, p.z, jt.bone_length, count, sum
        );
        if i + 1 < skeleton.joints.len() {
            j.push(',');
        }
        j.push('\n');
    }
    j.push_str("  ],\n");
    // Group summaries for jaw/wings/tail/legs.
    let group_count = |targets: &[usize]| -> (usize, f64, f64) {
        let mut count = 0usize;
        let mut total = 0.0f64;
        let mut max = 0.0f64;
        for vi in 0..weights.weights.len() {
            let w = weight_on(&weights.weights[vi], &weights.joints[vi], targets) as f64;
            if w > 1e-4 {
                count += 1;
                total += w;
                if w > max {
                    max = w;
                }
            }
        }
        (count, total, max)
    };
    let jaw_targets = role_indices(&skeleton, &[JointRole::Jaw]);
    let (jaw_c, jaw_t, jaw_m) = group_count(&jaw_targets);
    let wing_side_targets = |suffix: &str| -> Vec<usize> {
        skeleton
            .joints
            .iter()
            .enumerate()
            .filter(|(_, j)| (j.name.starts_with("wing_") || j.name.starts_with("wing_rib_")) && j.name.ends_with(suffix))
            .map(|(i, _)| i)
            .collect()
    };
    let (wl_c, wl_t, wl_m) = group_count(&wing_side_targets("_l"));
    let (wr_c, wr_t, wr_m) = group_count(&wing_side_targets("_r"));
    let tail_targets = prefix_indices(&skeleton, &["tail_"]);
    let (t_c, t_t, t_m) = group_count(&tail_targets);
    let leg_targets = prefix_indices(&skeleton, &["thigh_", "shin_", "foot_", "toe_", "claw_"]);
    let (l_c, l_t, l_m) = group_count(&leg_targets);
    let _ = writeln!(
        j,
        "  \"group_weight_stats\": {{\"jaw\": {{\"vertices\": {}, \"total_weight\": {:.2}, \"max_weight\": {:.3}}}, \"wing_l\": {{\"vertices\": {}, \"total_weight\": {:.2}, \"max_weight\": {:.3}}}, \"wing_r\": {{\"vertices\": {}, \"total_weight\": {:.2}, \"max_weight\": {:.3}}}, \"tail\": {{\"vertices\": {}, \"total_weight\": {:.2}, \"max_weight\": {:.3}}}, \"legs\": {{\"vertices\": {}, \"total_weight\": {:.2}, \"max_weight\": {:.3}}}}}",
        jaw_c, jaw_t, jaw_m, wl_c, wl_t, wl_m, wr_c, wr_t, wr_m, t_c, t_t, t_m, l_c, l_t, l_m
    );
    j.push_str("}\n");
    let out_qa = Path::new(&args.out_qa);
    if let Some(parent) = out_qa.parent() {
        fs::create_dir_all(parent).unwrap_or_else(|e| panic!("create {}: {e}", parent.display()));
    }
    fs::write(out_qa, &j).unwrap_or_else(|e| panic!("write {}: {e}", args.out_qa));
    println!("wrote {} ({} bytes)", args.out_qa, j.len());

    // Reload verification.
    let reloaded = load_glb_file(out_glb).unwrap_or_else(|e| panic!("reload {}: {e}", args.out_glb));
    assert_eq!(reloaded.skins.len(), 1, "expected 1 skin after reload");
    assert!(!reloaded.parts.is_empty(), "no parts after reload");
    assert!(reloaded.parts[0].skin_data.is_some(), "reloaded part has no skin_data");
    let rmat = reloaded.materials.first().expect("no material after reload");
    assert!(rmat.albedo.is_some() && rmat.normal.is_some() && rmat.orm.is_some(), "reloaded PBR textures missing");
    println!(
        "reload verified: skins=1 joints={} verts={} tris={} albedo={}x{} normal={}x{} orm={}x{}",
        reloaded.skins[0].joints.len(),
        reloaded.parts[0].mesh.positions.len(),
        reloaded.parts[0].mesh.indices.len() / 3,
        rmat.albedo.as_ref().map(|t| t.width).unwrap_or(0),
        rmat.albedo.as_ref().map(|t| t.height).unwrap_or(0),
        rmat.normal.as_ref().map(|t| t.width).unwrap_or(0),
        rmat.normal.as_ref().map(|t| t.height).unwrap_or(0),
        rmat.orm.as_ref().map(|t| t.width).unwrap_or(0),
        rmat.orm.as_ref().map(|t| t.height).unwrap_or(0)
    );

    if !qa.passed {
        println!("WARNING: deformation QA did not fully pass");
    }
}
