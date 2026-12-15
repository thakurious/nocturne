//! Integration tests against the licence-cleared weapon models in `assets/weapons`.
//!
//! Counts are printed once and then pinned, so a change in the importer that
//! silently drops geometry fails here instead of in the game.

use std::path::PathBuf;
use std::time::Instant;

use nocturne_asset::{
    load_glb, load_glb_file, load_png_file, model_bounds, parse_materials_json, parse_parts_json, triangle_count,
    triangle_report, ImportedModel,
};
use nocturne_core::{TextureKind, Vec3};

fn assets() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../assets")
}

fn load(path: &std::path::Path) -> ImportedModel {
    let t = Instant::now();
    let model = load_glb_file(path).unwrap_or_else(|e| panic!("load {}: {e}", path.display()));
    eprintln!(
        "loaded {} in {:.1} ms: {} parts, {} materials, {} triangles, {} warnings",
        path.file_name().unwrap().to_string_lossy(),
        t.elapsed().as_secs_f64() * 1000.0,
        model.parts.len(),
        model.materials.len(),
        triangle_count(&model),
        model.warnings.len()
    );
    model
}

fn assert_sane(model: &ImportedModel) {
    for part in &model.parts {
        assert!(part.mesh.is_consistent(), "{} is inconsistent", part.name);
        let n = part.mesh.positions.len();
        for (i, normal) in part.mesh.normals.iter().enumerate() {
            let v = Vec3::from_array(*normal);
            assert!(v.is_finite(), "{} normal {i} not finite", part.name);
            assert!((v.length() - 1.0).abs() < 1e-3, "{} normal {i} length {}", part.name, v.length());
        }
        for (i, t) in part.mesh.tangents.iter().enumerate() {
            let v = Vec3::new(t[0], t[1], t[2]);
            assert!(v.is_finite() && t[3].is_finite(), "{} tangent {i} not finite", part.name);
            assert!((v.length() - 1.0).abs() < 1e-3, "{} tangent {i} length {}", part.name, v.length());
            // The frame is right-handed exactly when w says so: bitangent = cross(normal, tangent) * w
            // must be a unit vector, which it is whenever both inputs are unit and not parallel.
            let normal = Vec3::from_array(part.mesh.normals[i]);
            let b = normal.cross(v) * t[3];
            if normal.cross(v).length() > 0.5 {
                assert!((b.length() - 1.0).abs() < 1e-2, "{} bitangent {i} length {}", part.name, b.length());
            }
            // Tangent frames stay orthonormal: tangent perpendicular to the normal.
            assert!(normal.dot(v).abs() < 1e-3, "{} tangent {i} not orthogonal to normal", part.name);
        }
        for idx in &part.mesh.indices {
            assert!((*idx as usize) < n, "{} index {idx} >= {n}", part.name);
        }
    }
}

#[test]
fn vx9_high() {
    let model = load(&assets().join("weapons/vx9/vx9.glb"));
    eprintln!("vx9 parts: {:?}", triangle_report(&model));
    eprintln!("vx9 materials: {:?}", model.materials.iter().map(|m| (&m.name, m.translucent, m.base_color)).collect::<Vec<_>>());
    eprintln!("vx9 warnings: {:?}", model.warnings);
    assert_eq!(model.parts.len(), 15, "one part per primitive");
    assert_eq!(model.materials.len(), 5);
    // The file holds 40 790 triangles; five are degenerate and hygiene drops them.
    assert_eq!(triangle_count(&model), 40_785);
    // A carbine is well under a metre and a half, and far bigger than a pistol.
    let b = model_bounds(&model);
    let size = b.max - b.min;
    eprintln!("vx9 bounds min {:?} max {:?} size {:?}", b.min, b.max, size);
    // The hero mesh is about 1.17 m along its barrel axis (butt to muzzle device).
    assert!((1.0..1.4).contains(&size.x), "barrel axis extent {} m", size.x);
    assert!(size.y < 0.6 && size.z < 0.2, "cross section {:?} is implausibly large", size);
    assert_sane(&model);
    // The transmission extension marks the lens materials translucent.
    assert!(model.materials.iter().any(|m| m.translucent), "expected a transmissive material");
    // Factors only: no embedded images.
    assert!(model.materials.iter().all(|m| m.albedo.is_none()));
}

#[test]
fn vx9_low_named_parts() {
    let model = load(&assets().join("weapons/vx9/vx9_low.glb"));
    let report = triangle_report(&model);
    eprintln!("vx9_low parts ({}): {:?}", report.len(), report);
    eprintln!("vx9_low warnings: {:?}", model.warnings);
    assert_eq!(model.parts.len(), 32, "one mesh per named moving part");
    // The file holds 32 635 triangles; hygiene drops the degenerate ones.
    assert_eq!(triangle_count(&model), 32_609);
    let names: Vec<&str> = model.parts.iter().map(|p| p.name.as_str()).collect();
    for expect in ["bolt", "trigger", "magazine", "charging_handle"] {
        assert!(names.iter().any(|n| n.contains(expect)), "missing part {expect} in {names:?}");
    }
    let b = model_bounds(&model);
    let size = b.max - b.min;
    eprintln!("vx9_low bounds min {:?} max {:?} size {:?}", b.min, b.max, size);
    // Composed node transforms: muzzle at z = -0.522, stock heel at z = +0.316.
    assert!((0.7..1.0).contains(&size.z), "barrel axis extent {} m", size.z);
    assert!(size.x < 0.4 && size.y < 0.4, "cross section {:?}", size);
    // The muzzle is the most negative Z and the stock the most positive.
    assert!(b.min.z < -0.5 && b.max.z > 0.3, "expected muzzle at -Z, stock at +Z: {:?}", (b.min, b.max));
    assert_sane(&model);
}

#[test]
fn mk4_pistol_embedded_textures() {
    let model = load(&assets().join("weapons/mk4_pistol/mk4_pistol.glb"));
    eprintln!("mk4 parts: {:?}", triangle_report(&model));
    eprintln!(
        "mk4 materials: {:?}",
        model.materials.iter().map(|m| (m.name.clone(), m.albedo.as_ref().map(|t| (t.width, t.height)), m.translucent)).collect::<Vec<_>>()
    );
    assert_eq!(model.parts.len(), 13);
    assert_eq!(model.materials.len(), 11);
    // 8 590 triangles in the file; 22 are degenerate and hygiene drops them.
    let tris = triangle_count(&model);
    eprintln!("mk4 triangles: {tris}");
    assert_eq!(tris, 8_568);
    let b = model_bounds(&model);
    let size = b.max - b.min;
    eprintln!("mk4 bounds min {:?} max {:?} size {:?}", b.min, b.max, size);
    // Suppressor tip at z = -0.36, grip top near z = +0.02: about 0.38 m overall.
    assert!((0.33..0.45).contains(&size.z), "length {} m", size.z);
    assert!(size.x < 0.06, "a pistol is narrow, got {}", size.x);
    assert!(b.min.z < -0.34, "suppressor should reach -Z: {}", b.min.z);
    assert_sane(&model);
    let textured = model.materials.iter().filter(|m| m.normal.is_some() || m.orm.is_some()).count();
    assert!(textured >= 5, "expected the embedded pngs to land on materials, got {textured}");
    for mat in &model.materials {
        if let Some(alb) = &mat.albedo {
            assert_eq!(alb.kind, TextureKind::Srgb);
            assert_eq!(alb.pixels.len(), (alb.width * alb.height * 4) as usize);
            assert!(alb.width >= 64 && alb.height >= 64, "{} albedo {}x{}", mat.name, alb.width, alb.height);
        }
        if let Some(n) = &mat.normal {
            assert_eq!(n.kind, TextureKind::Linear);
            assert_eq!(n.width, 512);
            assert_eq!(n.height, 512);
            assert_eq!(n.pixels.len(), 512 * 512 * 4);
        }
        if let Some(o) = &mat.orm {
            assert_eq!(o.kind, TextureKind::Linear);
            assert_eq!((o.width, o.height), (512, 512));
            // Height channel is the mean surface where the source had no height map.
            assert!(o.pixels.chunks_exact(4).all(|p| p[3] == 128));
        }
    }
    // Emissive strength was applied: some material glows.
    assert!(model.materials.iter().any(|m| m.emissive.iter().sum::<f32>() > 0.0));
}

#[test]
fn vx9_texture_set_and_marker_maps() {
    let dir = assets().join("weapons/vx9/textures");
    let albedo = load_png_file(&dir.join("vx9_albedo.png"), true).unwrap();
    let normal = load_png_file(&dir.join("vx9_normal.png"), false).unwrap();
    let orm = load_png_file(&dir.join("vx9_orm.png"), false).unwrap();
    eprintln!("vx9 textures: albedo {}x{}, normal {}x{}, orm {}x{}", albedo.width, albedo.height, normal.width, normal.height, orm.width, orm.height);
    assert_eq!(albedo.kind, TextureKind::Srgb);
    assert_eq!(normal.kind, TextureKind::Linear);
    assert_eq!(orm.kind, TextureKind::Linear);
    for tex in [&albedo, &normal, &orm] {
        assert_eq!(tex.pixels.len(), (tex.width * tex.height * 4) as usize);
        assert!(tex.width >= 1024 && tex.height >= 1024, "{}x{} is small for a hero texture", tex.width, tex.height);
    }
    // All three maps of one set share a size.
    assert_eq!((albedo.width, albedo.height), (normal.width, normal.height));
    assert_eq!((albedo.width, albedo.height), (orm.width, orm.height));

    let text = std::fs::read_to_string(assets().join("weapons/vx9/materials.json")).unwrap();
    let meta = parse_materials_json(&text).unwrap();
    assert!(meta.markers.iter().any(|m| m.name == "Muzzle"));
    assert!(meta.markers.iter().any(|m| m.name == "OpticEye"));
    assert!(meta.materials.len() > 10);
    assert_eq!(meta.lod_distances.len(), 2);

    let parts = std::fs::read_to_string(assets().join("weapons/vx9/vx9_parts.json")).unwrap();
    let map = parse_parts_json(&parts).unwrap();
    assert_eq!(map.gun, "VX-9");
    assert!(map.parts.len() > 20);
    assert!(map.sockets.iter().any(|s| s.name == "Muzzle"));
}

#[test]
fn robustness_on_real_bytes() {
    let path = assets().join("weapons/mk4_pistol/mk4_pistol.glb");
    let bytes = std::fs::read(&path).unwrap();
    // Truncation at several cuts.
    for frac in [0.0, 0.01, 0.5, 0.99] {
        let cut = ((bytes.len() as f64) * frac) as usize;
        assert!(load_glb("cut", &bytes[..cut]).is_err(), "accepted a file cut at {frac}");
    }
    let mut wrong = bytes.clone();
    wrong[0] ^= 0xFF;
    assert!(load_glb("bad-magic", &wrong).is_err());
    // Chunk length past the end of the buffer.
    let mut over = bytes.clone();
    over[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(load_glb("over", &over).is_err());

    let mut rng = nocturne_core::Rng::new(0x0C0_FFEE);
    for _ in 0..1500 {
        let mut flipped = bytes.clone();
        let n = 1 + rng.range_u32(0, 6) as usize;
        for _ in 0..n {
            let at = rng.index(flipped.len());
            flipped[at] ^= 1 << rng.range_u32(0, 8);
        }
        let _ = load_glb("fuzz", &flipped);
    }
}
