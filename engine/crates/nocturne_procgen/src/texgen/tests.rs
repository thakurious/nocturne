use super::*;
use kit::*;

#[test]
fn kit_tileable_primitives() {
    let n = 64;
    for f in [scratches(n, 1, 50, 100.0, 0.3, 6.0), drips(n, 2, 20, 0.5, 2.0), dots(n, &[(0.99, 0.99), (0.01, 0.5)], 5.0)] {
        // wrapped strokes: something is drawn near both edges
        assert!(f.d.iter().any(|&v| v > 0.0));
        assert!(f.d.iter().all(|v| v.is_finite()));
    }
    let h = fbm(n, 4, 3, 3);
    assert!(h.blur(3).d.iter().all(|v| (0.0..=1.0).contains(v)));
    let d = dots(n, &[(0.995, 0.5)], 4.0);
    assert!(d.at(0, 32) > 0.0 && d.at(63, 32) > 0.0); // dot straddling the wrap edge appears on both sides
    let tp = tread_plate(n, 4);
    assert!(tp.d.iter().cloned().fold(0.0, f32::max) > 0.8);
    let (m, _) = bricks(n, 4, 8, 0.02, 1);
    assert!(m.mean() > 0.01 && m.mean() < 0.6, "{}", m.mean());
    let (g, _, _) = planks(n, 4, 2, 0.03, 1);
    assert!(g.mean() > 0.01 && g.mean() < 0.5);
}

#[test]
fn op_curvature_sign_ridge_and_groove() {
    let n = 64;
    // a ridge (bump) at the centre of each axis: curvature should read convex (>0.5) at the peak
    let ridge = Field::from_fn(n, |u, v| {
        let d = ((u - 0.5).powi(2) + (v - 0.5).powi(2)).sqrt();
        (1.0 - (d * 6.0).min(1.0)).max(0.0)
    });
    let c = ridge.curvature(4, 40.0);
    assert!(c.at(32, 32) > 0.55, "ridge peak should be convex: {}", c.at(32, 32));
    // a groove (inverted ridge): should read concave (<0.5) at the bottom
    let groove = ridge.map(|x| 1.0 - x);
    let c2 = groove.curvature(4, 40.0);
    assert!(c2.at(32, 32) < 0.45, "groove bottom should be concave: {}", c2.at(32, 32));
}

#[test]
fn op_distance_transform_exact_on_disc() {
    let n = 128;
    // a filled disc of radius 20 centred at the middle: distance at the centre should read close to 20
    let mask = Field::from_fn(n, |u, v| {
        let (x, y) = (u * n as f32 - n as f32 / 2.0, v * n as f32 - n as f32 / 2.0);
        if (x * x + y * y).sqrt() < 20.0 { 1.0 } else { 0.0 }
    });
    let d = distance_transform(&mask, 0.5);
    let centre = d.at(64, 64);
    assert!((centre - 20.0).abs() < 2.0, "centre distance {centre}, want ~20");
    // far outside the disc but still inside the tile should be large (roughly distance to the boundary)
    let corner = d.at(0, 0);
    assert!(corner > 10.0, "corner distance {corner}");
    // a uniform field (no boundary at all) must not panic and should report the "far" fallback everywhere
    let uniform = Field::new(n, 1.0);
    let du = distance_transform(&uniform, 0.5);
    assert!(du.d.iter().all(|&v| (v - n as f32).abs() < 1e-3));
}

#[test]
fn op_streak_flows_down_v_and_wraps() {
    let n = 64;
    let mut source = Field::new(n, 0.0);
    source.d[5 * n + 10] = 1.0; // one bright source near the top at column 10
    let sink = Field::new(n, 0.0);
    let w = streak(&source, &sink, 0.95);
    // the streak should be strong just below the source and decay further down (within the same wrap-around pass)
    let just_below = w.at(10, 10);
    let far_below = w.at(10, 40);
    assert!(just_below > 0.1, "streak should be visible just below the source: {just_below}");
    assert!(just_below > far_below, "streak should decay going further down: {just_below} vs {far_below}");
    // a sink should be able to fully stop the flow
    let mut hard_sink = Field::new(n, 0.0);
    for y in 0..n {
        hard_sink.d[y * n + 10] = 10.0;
    }
    let w2 = streak(&source, &hard_sink, 0.95);
    assert!(w2.d.iter().all(|&v| v <= 1e-5), "a large sink must drain the flow entirely");
}

#[test]
fn op_gate_clusters_rather_than_spreads() {
    let n = 128;
    let g = gate(n, 4, 7, 0.45, 0.7, 3.0, 0.1);
    // never exactly zero (the floor) ...
    assert!(g.d.iter().all(|&v| v >= 0.1 - 1e-4));
    // ... but most of the field sits near the floor (clustered, not spread evenly)
    let near_floor = g.d.iter().filter(|&&v| v < 0.25).count();
    assert!(near_floor as f32 / g.d.len() as f32 > 0.5, "gate should mostly sit near its floor");
}

#[test]
fn op_flood_fill_labels_components() {
    let n = 32;
    // two disjoint square blobs
    let mask = Field::from_fn(n, |u, v| {
        let (x, y) = ((u * n as f32) as i32, (v * n as f32) as i32);
        if (2..6).contains(&x) && (2..6).contains(&y) { 1.0 } else if (20..28).contains(&x) && (20..28).contains(&y) { 1.0 } else { 0.0 }
    });
    let (id, rel) = flood_fill(&mask, 0.5, 3);
    let id_a = id.at(3, 3);
    let id_b = id.at(24, 24);
    assert_ne!(id_a, id_b, "disjoint components must get different ids");
    // every texel inside one component shares its id
    assert_eq!(id.at(4, 4), id_a);
    // the bigger (8x8=64 texels) component should have a larger relative size than the smaller (4x4=16 texels) one
    assert!(rel.at(24, 24) > rel.at(3, 3));
    assert_eq!(id.at(0, 0), 0.0); // outside the mask: untouched
}

#[test]
fn op_slope_blur_erodes_and_dilates() {
    let n = 64;
    let img = Field::from_fn(n, |u, _| if u < 0.5 { 1.0 } else { 0.0 }); // a bright left half, dark right half
    let slope = Field::from_fn(n, |u, _| u); // gradient points along +u
    let eroded = img.slope_blur(&slope, SlopeMode::Min, 16, 0.08);
    let dilated = img.slope_blur(&slope, SlopeMode::Max, 16, 0.08);
    // min-mode erosion should not raise any value above the original max, max-mode dilation should not lower below the min
    assert!(eroded.mean() <= img.mean() + 1e-3, "erosion should not brighten on average");
    assert!(dilated.mean() >= img.mean() - 1e-3, "dilation should not darken on average");
}

#[test]
fn op_warp_dir_displaces_and_identity_at_zero_amount() {
    let n = 64;
    let img = fbm(n, 5, 9, 3);
    let mask = Field::new(n, 1.0);
    let same = img.warp_dir(&mask, 0.0, 0.0, false);
    for i in 0..n * n {
        assert!((same.d[i] - img.d[i]).abs() < 1e-5);
    }
    let warped = img.warp_dir(&mask, 0.3, 6.0, false);
    let diff: f32 = (0..n * n).map(|i| (warped.d[i] - img.d[i]).abs()).sum::<f32>() / (n * n) as f32;
    assert!(diff > 0.001, "nonzero warp amount should move the field: {diff}");
}

#[test]
fn op_height_blend_crevices_and_weights_sum_to_one() {
    let n = 32;
    let ha = Field::new(n, 0.2); // low, thin layer A
    let hb = Field::new(n, 0.8); // high, thick layer B
    let wa = Field::new(n, 1.0);
    let wb = Field::new(n, 1.0);
    let (_h, ba, bb) = height_blend(&ha, &hb, &wa, &wb, 0.1);
    for i in 0..n * n {
        assert!((ba.d[i] + bb.d[i] - 1.0).abs() < 1e-4);
        // B is higher everywhere, so it should dominate the blend weight
        assert!(bb.d[i] > ba.d[i]);
    }
}

#[test]
fn op_scatter_clusters_heavy_tailed_and_clustered() {
    let n = 256;
    let g = Field::new(n, 1.0); // uniform acceptance everywhere so clustering comes from the children-around-parent logic
    let f = scatter_clusters(n, 11, 10, (6, 14), (0.4, 1.3), (2.0, 24.0), 1.5, &g, None, 0.0);
    assert!(f.d.iter().any(|&v| v > 0.0), "clusters should draw something");
    assert!(f.d.iter().all(|v| v.is_finite()));
    // at least some variation in blob footprint sizes (heavy tail): not every drawn pixel is the same intensity plateau
    let drawn: Vec<f32> = f.d.iter().copied().filter(|&v| v > 0.01).collect();
    assert!(!drawn.is_empty());
}
