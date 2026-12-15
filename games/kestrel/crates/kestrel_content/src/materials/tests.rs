use super::*;
use nocturne_core::{TextureData, TextureKind};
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
