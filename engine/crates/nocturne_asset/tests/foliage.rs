//! Foliage material data from imported plants (docs/wave4/W8-foliage-materials.md, F1).

use std::path::PathBuf;

use nocturne_asset::{load_glb_file, ImportedModel};

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn load(path: &str) -> ImportedModel {
    let full = workspace_root().join(path);
    load_glb_file(&full).unwrap_or_else(|e| panic!("load {}: {e}", full.display()))
}

fn plants() -> [(&'static str, &'static str); 7] {
    [
        ("scots-pine", "assets/plants/scots-pine/scots-pine-101.glb"),
        ("english-oak", "assets/plants/english-oak/english-oak-42.glb"),
        ("canary-island-date-palm", "assets/plants/canary-island-date-palm/canary-island-date-palm-77.glb"),
        ("silver-birch-dead", "assets/plants/silver-birch-dead/silver-birch-91.glb"),
        ("creosote-bush", "assets/plants/creosote-bush/creosote-bush-23.glb"),
        ("blue-grama", "assets/plants/blue-grama/blue-grama-58.glb"),
        ("red-sandstone", "assets/plants/red-sandstone/red-sandstone-34.glb"),
    ]
}

#[test]
fn f1_plant_materials_and_wind_attribute() {
    for (slug, path) in plants() {
        let model = load(path);
        let mut saw_leaf = false;
        let mut saw_bark = false;
        for mat in &model.materials {
            match mat.name.as_str() {
                "leaf" => {
                    saw_leaf = true;
                    let cutoff = mat.alpha_cutoff.unwrap_or_else(|| panic!("{slug}: leaf alpha_cutoff missing"));
                    assert!((cutoff - 0.43).abs() < 1e-4, "{slug}: leaf alpha_cutoff {cutoff} != 0.43");
                    assert!(mat.double_sided, "{slug}: leaf material must be double-sided");
                }
                "bark" => {
                    saw_bark = true;
                    assert!(mat.alpha_cutoff.is_none(), "{slug}: bark alpha_cutoff should be None, got {:?}", mat.alpha_cutoff);
                    assert!(mat.double_sided, "{slug}: bark material must be double-sided");
                }
                "stone" => {
                    assert!(mat.alpha_cutoff.is_none(), "{slug}: stone alpha_cutoff should be None, got {:?}", mat.alpha_cutoff);
                    assert!(mat.double_sided, "{slug}: stone material must be double-sided");
                }
                other => panic!("{slug}: unexpected material {other}"),
            }
        }
        match slug {
            "scots-pine" | "english-oak" | "canary-island-date-palm" | "creosote-bush" => {
                assert!(saw_leaf && saw_bark, "{slug}: expected bark and leaf materials");
            }
            "blue-grama" => assert!(saw_leaf && !saw_bark, "blue-grama: expected a single leaf material"),
            "silver-birch-dead" => assert!(!saw_leaf && saw_bark, "silver-birch-dead: expected a single bark material"),
            "red-sandstone" => assert!(!saw_leaf && !saw_bark, "red-sandstone: expected the stone material"),
            _ => unreachable!(),
        }

        let mut wind_parts = 0;
        for part in &model.parts {
            if part.has_wind {
                wind_parts += 1;
                let (mut max_a, mut min_a) = (0.0f32, 1.0f32);
                for c in &part.mesh.colors {
                    max_a = max_a.max(c[3]);
                    min_a = min_a.min(c[3]);
                }
                assert!(max_a > 0.3, "{slug}/{}: wind weight max {max_a} <= 0.3", part.name);
                assert!(min_a < 0.05, "{slug}/{}: wind weight min {min_a} >= 0.05", part.name);
            }
        }
        let has_wind_attr = matches!(slug, "scots-pine" | "english-oak" | "canary-island-date-palm" | "creosote-bush" | "blue-grama");
        if has_wind_attr {
            assert!(wind_parts >= 1, "{slug}: no part reported has_wind");
        } else {
            assert_eq!(wind_parts, 0, "{slug}: unexpected has_wind part");
            if slug == "silver-birch-dead" {
                assert!(model.parts.iter().all(|p| !p.has_wind), "birch must have no _WIND parts");
            }
        }
        if slug == "english-oak" {
            let young = model.warnings.iter().filter(|w| w.contains("_YOUNGSKIN")).count();
            assert_eq!(young, 1, "expected one warning for _YOUNGSKIN, warnings: {:?}", model.warnings);
            assert!(!model.warnings.iter().any(|w| w.contains("_WIND")), "known _WIND attribute must not warn: {:?}", model.warnings);
        }
    }
}

#[test]
fn f1_blend_without_alpha_channel_is_opaque() {
    // The converted bush references an RGB albedo without an alpha channel, so its BLEND flag has no
    // matte to test against and stays on the opaque path.
    let model = load("assets/props/wild_rooibos_bush/wild_rooibos_bush.glb");
    assert!(!model.materials.is_empty());
    for mat in &model.materials {
        assert_eq!(mat.alpha_cutoff, None, "{}: RGB albedo has no alpha channel", mat.name);
        assert!(mat.double_sided, "{}: expected double-sided", mat.name);
    }
    assert!(model.parts.iter().all(|p| !p.has_wind));
}
