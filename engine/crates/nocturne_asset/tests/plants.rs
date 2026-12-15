//! Integration tests for the TreeGen Studio plant exports in `assets/plants`.
//!
//! Each plant's GLB loads, has triangles and a plausible height. Per-plant tests
//! used to be ignored while the loader dropped the alpha mask/cutoff, double-sided
//! materials and the `_WIND` vertex attribute; those are read now (W4-W8).
//! `_YOUNGSKIN` is still skipped with one warning per attribute name, and the
//! separate LOD files and impostor atlas are still not part of the imported model.

use std::path::PathBuf;

use nocturne_asset::{load_glb_file, model_bounds, triangle_count, ImportedModel};

fn plants() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../assets/plants")
}

fn load(slug: &str, file: &str) -> ImportedModel {
    let path = plants().join(slug).join(file);
    let model = load_glb_file(&path).unwrap_or_else(|e| panic!("load {}: {e}", path.display()));
    let tris = triangle_count(&model);
    let bounds = model_bounds(&model);
    let size = bounds.max - bounds.min;
    eprintln!(
        "{slug}: {} parts, {} materials, {} triangles, height {:.3} m, bounds {:?}..{:?}, warnings {:?}",
        model.parts.len(),
        model.materials.len(),
        tris,
        size.y,
        bounds.min,
        bounds.max,
        model.warnings
    );
    model
}

fn check(model: &ImportedModel, min_height: f32, max_height: f32) {
    assert!(!model.parts.is_empty(), "no parts");
    let tris = triangle_count(model);
    assert!(tris > 0, "no triangles");
    let bounds = model_bounds(model);
    let height = bounds.max.y - bounds.min.y;
    assert!(
        height >= min_height && height <= max_height,
        "height {height:.3} m outside {min_height}..{max_height} m"
    );
    for part in &model.parts {
        assert!(part.mesh.is_consistent(), "part {} is inconsistent", part.name);
    }
}

#[test]
fn all_seven_plants_load_basic_geometry() {
    let cases = [
        ("scots-pine", "scots-pine-101.glb", 2.0, 40.0),
        ("english-oak", "english-oak-42.glb", 2.0, 40.0),
        ("canary-island-date-palm", "canary-island-date-palm-77.glb", 2.0, 40.0),
        ("silver-birch-dead", "silver-birch-91.glb", 2.0, 40.0),
        ("creosote-bush", "creosote-bush-23.glb", 0.1, 3.0),
        ("blue-grama", "blue-grama-58.glb", 0.1, 3.0),
        ("red-sandstone", "red-sandstone-34.glb", 0.2, 6.0),
    ];
    for (slug, file, min_h, max_h) in cases {
        let model = load(slug, file);
        check(&model, min_h, max_h);
    }
}

#[test]
fn scots_pine() {
    check(&load("scots-pine", "scots-pine-101.glb"), 2.0, 40.0);
}

#[test]
fn english_oak() {
    check(&load("english-oak", "english-oak-42.glb"), 2.0, 40.0);
}

#[test]
fn canary_island_date_palm() {
    check(&load("canary-island-date-palm", "canary-island-date-palm-77.glb"), 2.0, 40.0);
}

#[test]
fn silver_birch_dead() {
    check(&load("silver-birch-dead", "silver-birch-91.glb"), 2.0, 40.0);
}

#[test]
fn creosote_bush() {
    check(&load("creosote-bush", "creosote-bush-23.glb"), 0.1, 3.0);
}

#[test]
fn blue_grama() {
    check(&load("blue-grama", "blue-grama-58.glb"), 0.1, 3.0);
}

#[test]
fn red_sandstone() {
    check(&load("red-sandstone", "red-sandstone-34.glb"), 0.2, 6.0);
}
