//! Runs the non-GPU samples' logic and checks their results. The GPU samples (render_scene, mini_game) are run by
//! hand under the GPU lock: `flock R/target/gpu.lock nice -n 10 cargo run --release -p nocturne_samples --example <name>`.

use nocturne_samples::{audio_offline, gen_level, load_model, nav_path, physics_drop, terrain_stream};

#[test]
fn physics_drop_lands_twenty_boxes_on_the_floor() {
    let r = physics_drop::run().expect("physics_drop run");
    assert_eq!(r.ticks, 300);
    assert_eq!(r.bodies, 20, "expected 20 bodies, got {}", r.bodies);
    assert_eq!(r.heights.len(), 20);
    for (i, &h) in r.heights.iter().enumerate() {
        assert!(h.is_finite(), "box {i} height not finite");
        // Boxes have half-extent 0.25 and rest on a floor whose top is y = 0.
        assert!((h - 0.25).abs() < 0.05, "box {i} rests at y = {h}, expected about 0.25");
    }
    let json = r.to_json();
    assert!(json.starts_with('{') && json.ends_with('}'), "JSON line looks malformed: {json}");
    assert!(json.contains("\"sample\":\"physics_drop\""));
}

#[test]
fn audio_offline_writes_a_wav_with_expected_level() {
    let path_buf = std::env::temp_dir().join("nocturne_audio_offline_test.wav");
    let path = path_buf.to_str().expect("utf-8 temp path");
    let r = audio_offline::run(path).expect("audio_offline run");
    assert_eq!(r.sample_rate, 48_000);
    assert_eq!(r.frames, 96_000);
    assert!((r.seconds - 2.0).abs() < 1e-4);
    // A 0.8-amplitude sine at gain 0.5, equal-power panned to the centre (1/sqrt(2) per channel):
    // peak = 0.8 * 0.5 / sqrt(2) = 0.283, RMS = peak / sqrt(2) = 0.200.
    assert!((r.peak - 0.2828).abs() < 0.05, "peak {} not near 0.283", r.peak);
    assert!((r.rms - 0.1999).abs() < 0.04, "rms {} not near 0.200", r.rms);
    assert_eq!(r.clipped, 0, "unexpected clipping");
    let wav = nocturne_audio::read_wav(path).expect("read back WAV");
    assert_eq!(wav.sample_rate, 48_000);
    assert_eq!(wav.channels, 2);
    assert_eq!(wav.samples.len(), 192_000);
    assert!(r.wav_bytes > 44);
    let json = r.to_json();
    assert!(json.contains("\"sample\":\"audio_offline\""));
}

#[test]
fn nav_path_routes_around_the_wall() {
    let r = nav_path::run().expect("nav_path run");
    assert!(r.found);
    assert!(r.waypoints >= 2, "path needs at least start and goal, got {}", r.waypoints);
    let straight = (glam::Vec3::new(16.0, 0.0, 12.0) - glam::Vec3::new(-16.0, 0.0, -12.0)).length();
    assert!((r.straight_m - straight).abs() < 1e-3);
    assert!(r.length_m > r.straight_m + 0.5, "path {} should detour around the wall (straight {})", r.length_m, r.straight_m);
    assert!(r.length_m < r.straight_m * 2.5, "path too long: {}", r.length_m);
    assert!(r.walkable_ratio > 0.5 && r.walkable_ratio < 1.0, "unexpected walkable ratio {}", r.walkable_ratio);
    let json = r.to_json();
    assert!(json.contains("\"sample\":\"nav_path\""));
}

#[test]
fn gen_level_is_deterministic_with_expected_counts() {
    let r = gen_level::run().expect("gen_level run");
    assert!(r.identical, "two runs with the same seed differ");
    assert_eq!(r.first.hash, r.second.hash);
    assert_eq!(r.first.material_hash, r.second.material_hash);
    assert_eq!(r.first.seed, 2026);
    assert_eq!(r.first.structures, 3);
    assert!(r.first.terrain_chunks > 0);
    assert!(r.first.terrain_triangles > 0);
    assert!(r.first.structure_triangles > 0);
    assert!(r.first.scatter_instances >= 50, "scatter {}", r.first.scatter_instances);
    assert_eq!(r.first.material_maps, 3);
    assert_eq!(r.first.material_size, 128);
    assert_ne!(r.first.material_hash, 0);
    assert!(r.first.triangles > 0);
    let json = r.to_json();
    assert!(json.contains("\"identical\":true"));
    assert!(json.contains("\"sample\":\"gen_level\""));
}

#[test]
fn terrain_stream_builds_and_streams_tiles_across_a_floating_origin_snap() {
    let r = terrain_stream::run().expect("terrain_stream run");
    assert_eq!(r.seed, 2026);
    assert!(r.water_bodies >= 3, "expected sea, lake and oasis water bodies, got {}", r.water_bodies);
    assert!(r.height_max_m - r.height_min_m > 50.0, "terrain height span {} too flat", r.height_max_m - r.height_min_m);
    assert!(r.tile_meshes > 0, "no tiles streamed");
    assert!(r.triangles > 0 && r.vertices > 0);
    assert!(r.lods_seen >= 3, "expected several LOD rings along the path, saw {}", r.lods_seen);
    assert!(r.active_tiles > 0, "no active tiles after streaming");
    assert!(r.total_generated >= r.tile_meshes as u64);
    assert!(r.origin_shifts >= 1, "path should cross the 512 m origin threshold");
    assert!(r.all_meshes_consistent, "a streamed tile mesh was not consistent");
    let json = r.to_json();
    assert!(json.starts_with('{') && json.ends_with('}'), "JSON line looks malformed: {json}");
    assert!(json.contains("\"sample\":\"terrain_stream\""));
    assert!(json.contains("\"all_meshes_consistent\":true"));
}

#[test]
fn load_model_reads_the_crate_prop() {
    let r = load_model::run().expect("load_model run");
    assert!(!r.parts.is_empty(), "model has no parts");
    assert!(!r.materials.is_empty(), "model has no materials");
    assert!(r.triangles > 0, "model has no triangles");
    let sum: usize = r.parts.iter().map(|p| p.triangles).sum();
    assert_eq!(sum, r.triangles, "triangle_count should equal the sum over parts");
    assert!(r.parts.iter().all(|p| p.triangles > 0 && p.material < r.materials.len()));
    assert!(r.bounds_size.iter().all(|v| v.is_finite() && *v > 0.0));
    assert!(r.path.ends_with("assets/props/wooden_crate_01/wooden_crate_01.glb"));
    let json = r.to_json();
    assert!(json.contains("\"sample\":\"load_model\""));
}
