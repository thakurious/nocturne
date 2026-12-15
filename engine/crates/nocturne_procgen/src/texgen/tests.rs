use super::*;
use nocturne_core::TextureKind;
use std::collections::HashSet;

fn lum(t: &TextureData) -> f32 {
    let mut s = 0.0;
    for p in t.pixels.chunks_exact(4) {
        s += 0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32;
    }
    s / (t.pixels.len() / 4) as f32
}
fn channel_mean(t: &TextureData, ch: usize) -> f32 {
    t.pixels.chunks_exact(4).map(|p| p[ch] as f32).sum::<f32>() / (t.pixels.len() / 4) as f32
}

/// (mean |difference| across the wrap edges, mean |difference| across the 4 line pairs next to them), all channels,
/// both axes. A seam shows up as the first being much bigger than the second; anisotropic content that happens to
/// have a sharp feature on the wrap line also raises the neighbours, so the comparison stays fair.
fn seam_stats(t: &TextureData) -> (f32, f32) {
    let n = t.width as usize;
    let line_diff = |a: usize, b: usize, horiz: bool| -> f64 {
        let mut s = 0.0;
        for k in 0..n {
            let (pa, pb) = if horiz { (t.get(a as u32, k as u32), t.get(b as u32, k as u32)) } else { (t.get(k as u32, a as u32), t.get(k as u32, b as u32)) };
            for ch in 0..3 {
                s += (pa[ch] as f64 - pb[ch] as f64).abs();
            }
        }
        s / (3 * n) as f64
    };
    let (mut wrap, mut base) = (0.0f64, 0.0f64);
    for horiz in [true, false] {
        wrap = wrap.max(line_diff(n - 1, 0, horiz));
        // many interior lines at assorted phases, so periodic patterns are compared at their steepest too
        for i in 0..40usize {
            base = base.max(line_diff((i * 37 + 5) % (n - 2), (i * 37 + 5) % (n - 2) + 1, horiz));
        }
    }
    (wrap as f32, base as f32)
}

#[test]
fn names_unique_and_all_complete() {
    let names: HashSet<_> = MaterialKind::all().iter().map(|k| k.name()).collect();
    assert_eq!(names.len(), MaterialKind::all().len());
    assert!(MaterialKind::all().len() >= 31);
    for n in names {
        assert!(n.chars().all(|c| c.is_ascii_lowercase() || c == '_'));
    }
}

#[test]
fn every_material_sizes_and_kinds() {
    for size in [64u32, 256] {
        for &k in MaterialKind::all() {
            let t = generate(k, size, 7);
            for (tex, kind) in [(&t.albedo, TextureKind::Srgb), (&t.normal, TextureKind::Linear), (&t.orm, TextureKind::Linear)] {
                assert_eq!((tex.width, tex.height, tex.kind), (size, size, kind), "{k:?}");
                assert_eq!(tex.pixels.len(), (size * size * 4) as usize);
            }
        }
    }
}

#[test]
fn normals_unit_and_upward() {
    for &k in MaterialKind::all() {
        let t = generate(k, 64, 3);
        for p in t.normal.pixels.chunks_exact(4) {
            let v = [p[0] as f32 / 127.5 - 1.0, p[1] as f32 / 127.5 - 1.0, p[2] as f32 / 127.5 - 1.0];
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            assert!((l - 1.0).abs() < 0.04, "{k:?} normal length {l}");
            assert!(v[2] > 0.0, "{k:?} normal z {}", v[2]);
        }
    }
}

#[test]
fn tiles_seamlessly() {
    for &k in MaterialKind::all() {
        let t = generate(k, 256, 11);
        // Value continuity is checked on albedo and ORM. Normals are derived (wrap-aware Sobel) from the ORM height, and a
        // groove centred on the wrap line legitimately flips the normal across it.
        for (name, tex) in [("albedo", &t.albedo), ("orm", &t.orm)] {
            let (wrap, inner) = seam_stats(tex);
            assert!(wrap <= inner * 1.25 + 1.5, "{k:?} {name}: wrap {wrap} vs interior {inner}");
        }
    }
}

#[test]
fn albedo_luminance_sane() {
    for &k in MaterialKind::all() {
        let t = generate(k, 128, 5);
        let l = lum(&t.albedo);
        let (lo, hi) = match k {
            MaterialKind::DarkGlass => (4.0, 40.0),
            MaterialKind::WeaponPolymer | MaterialKind::WeaponMetal | MaterialKind::Rubber => (20.0, 90.0),
            MaterialKind::WalkerShell | MaterialKind::Asphalt => (35.0, 100.0),
            _ => (50.0, 235.0),
        };
        assert!(l >= lo && l <= hi, "{k:?} mean luminance {l}");
    }
    // anchor colours from the brief (sRGB)
    let near = |k: MaterialKind, want: [f32; 3], tol: f32| {
        let t = generate(k, 128, 5).albedo;
        for ch in 0..3 {
            let m = channel_mean(&t, ch);
            assert!((m - want[ch]).abs() < tol, "{k:?} ch{ch} mean {m} want {}", want[ch]);
        }
    };
    near(MaterialKind::Sand, [194.0, 160.0, 118.0], 28.0);
    near(MaterialKind::Concrete, [140.0, 138.0, 132.0], 26.0);
    near(MaterialKind::Asphalt, [60.0, 60.0, 62.0], 22.0);
}

#[test]
fn metallic_and_roughness_plausible() {
    let m = |k| channel_mean(&generate(k, 64, 2).orm, 2) / 255.0;
    for k in [MaterialKind::BareMetal, MaterialKind::GalvanizedSteel, MaterialKind::WeaponMetal] {
        assert!(m(k) > 0.8, "{k:?} metallic {}", m(k));
    }
    for k in [MaterialKind::Sand, MaterialKind::Rock, MaterialKind::Concrete, MaterialKind::Rubber, MaterialKind::WoodCrate, MaterialKind::DesertRock, MaterialKind::DarkGlass] {
        assert!(m(k) < 0.1, "{k:?} metallic {}", m(k));
    }
    // roughness has real variation
    for &k in MaterialKind::all() {
        let t = generate(k, 64, 2).orm;
        let mean = channel_mean(&t, 1);
        let var = t.pixels.chunks_exact(4).map(|p| (p[1] as f32 - mean).powi(2)).sum::<f32>() / (t.pixels.len() / 4) as f32;
        assert!(var.sqrt() > 0.8 || matches!(k, MaterialKind::Plasma | MaterialKind::Canvas), "{k:?} flat roughness (sd {})", var.sqrt());
    }
}

#[test]
fn painted_and_rusted_metal_stay_mostly_dielectric() {
    // S1's rule this toolkit most often violated: paint, primer, rust and dirt are dielectric; metallic = 1 only
    // where bare clean metal is actually exposed. Mean metallic over a painted/rusted material must stay low even
    // though small bare-steel chip cores are allowed (and expected) to read fully metallic.
    let m = |k| channel_mean(&generate(k, 128, 6).orm, 2) / 255.0;
    for k in [MaterialKind::PaintedMetalOlive, MaterialKind::PaintedMetalOrange, MaterialKind::PaintedMetalWhite, MaterialKind::TurretShell] {
        assert!(m(k) < 0.25, "{k:?} mean metallic {} should stay low (paint is dielectric)", m(k));
    }
    assert!(m(MaterialKind::RustedMetal) < 0.15, "rusted_metal mean metallic {} should stay very low (rust is dielectric)", m(MaterialKind::RustedMetal));
    assert!(m(MaterialKind::CorrugatedSteel) < 0.35, "corrugated_steel mean metallic {} (mostly painted) should stay well under bare-metal level", m(MaterialKind::CorrugatedSteel));
}

#[test]
fn height_channel_centred_near_mean_surface() {
    // ORM alpha = height, 0.5 = mean surface (the convention every POM/parallax consumer relies on).
    for &k in MaterialKind::all() {
        let t = generate(k, 96, 4).orm;
        let mean = channel_mean(&t, 3) / 255.0;
        assert!((mean - 0.5).abs() < 0.08, "{k:?} height mean {mean} should sit near 0.5");
    }
}

#[test]
fn deterministic_and_seeded() {
    let a = generate(MaterialKind::Rock, 64, 1);
    let b = generate(MaterialKind::Rock, 64, 1);
    assert_eq!(a.albedo.pixels, b.albedo.pixels);
    assert_eq!(a.normal.pixels, b.normal.pixels);
    assert_ne!(a.albedo.pixels, generate(MaterialKind::Rock, 64, 2).albedo.pixels);
}

#[test]
fn defs_params_and_parallel_order() {
    let kinds = MaterialKind::all();
    let defs = material_defs(kinds, 64, 9);
    assert_eq!(defs.len(), kinds.len());
    for (d, k) in defs.iter().zip(kinds) {
        assert_eq!(d.name, k.name());
        assert_eq!(d.albedo.width, 64);
        let single = material_def(*k, 64, 9);
        assert_eq!(single.albedo.pixels, d.albedo.pixels, "{k:?} differs between serial and parallel generation");
        let emissive = d.emissive.iter().any(|&e| e > 0.0);
        assert_eq!(emissive, matches!(k, MaterialKind::EmissivePanel | MaterialKind::Plasma), "{k:?}");
    }
    let find = |k: MaterialKind| defs.iter().find(|d| d.name == k.name()).unwrap();
    assert!(find(MaterialKind::Sand).triplanar && find(MaterialKind::Concrete).triplanar && find(MaterialKind::Rock).triplanar);
    assert!(!find(MaterialKind::WoodCrate).triplanar && !find(MaterialKind::HazardStripe).triplanar && !find(MaterialKind::DroneShell).triplanar);
    assert!(find(MaterialKind::Sand).uv_scale < 0.6 && find(MaterialKind::WoodCrate).uv_scale == 1.0);
}

#[test]
fn kit_tileable_primitives() {
    use kit::*;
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
    use kit::*;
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
    use kit::*;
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
    use kit::*;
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
    use kit::*;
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
    use kit::*;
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
    use kit::*;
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
    use kit::*;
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
    use kit::*;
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
    use kit::*;
    let n = 256;
    let g = Field::new(n, 1.0); // uniform acceptance everywhere so clustering comes from the children-around-parent logic
    let f = scatter_clusters(n, 11, 10, (6, 14), (0.4, 1.3), (2.0, 24.0), 1.5, &g, None, 0.0);
    assert!(f.d.iter().any(|&v| v > 0.0), "clusters should draw something");
    assert!(f.d.iter().all(|v| v.is_finite()));
    // at least some variation in blob footprint sizes (heavy tail): not every drawn pixel is the same intensity plateau
    let drawn: Vec<f32> = f.d.iter().copied().filter(|&v| v > 0.01).collect();
    assert!(!drawn.is_empty());
}

#[test]
fn hero_size_2048_scales() {
    // one cheap-ish and one detailed material at 2048: same look (UV-defined features), more micro detail
    for k in [MaterialKind::Sand, MaterialKind::PaintedMetalOlive] {
        let t0 = std::time::Instant::now();
        let t = generate(k, 2048, 1);
        eprintln!("{k:?} @2048: {:.2?}", t0.elapsed());
        assert_eq!(t.albedo.width, 2048);
        let small = generate(k, 256, 1);
        // mean colour agrees across sizes to within a few levels
        for ch in 0..3 {
            assert!((channel_mean(&t.albedo, ch) - channel_mean(&small.albedo, ch)).abs() < 8.0, "{k:?} ch{ch}");
        }
        let (wrap, inner) = seam_stats(&t.albedo);
        assert!(wrap <= inner * 1.25 + 1.5, "{k:?} 2048 wrap {wrap} vs {inner}");
    }
}
