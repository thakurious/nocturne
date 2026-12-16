use glam::{Vec2, Vec3};
use nocturne_ai::nav::*;
use std::cell::Cell;
use std::time::Instant;

fn flat_sample(_x: f32, _z: f32) -> NavSample {
    NavSample {
        height: 0.0,
        slope_deg: 0.0,
        blocked: false,
        cost: 1.0,
    }
}

fn path_length_xz_local(path: &[Vec3]) -> f32 {
    path.windows(2)
        .map(|w| {
            Vec3::new(w[1].x - w[0].x, 0.0, w[1].z - w[0].z).length()
        })
        .sum()
}

fn assert_path_walkable(mesh: &TiledNavMesh, path: &[Vec3]) {
    assert!(!path.is_empty(), "path must not be empty");
    for p in path {
        assert!(
            mesh.is_walkable(Vec2::new(p.x, p.z)),
            "waypoint not walkable: {p:?}"
        );
        if let Some(h) = mesh.sample_height(Vec2::new(p.x, p.z)) {
            assert!(
                (h - p.y).abs() < 1.0e-4,
                "waypoint height {} differs from mesh height {} at {p:?}",
                p.y,
                h
            );
        }
    }
    for seg in path.windows(2) {
        let a = seg[0];
        let b = seg[1];
        let d = ((b.x - a.x).powi(2) + (b.z - a.z).powi(2)).sqrt();
        let steps = (d / 0.5).ceil().max(1.0) as i32;
        for s in 0..steps {
            let t = (s as f32 + 0.5) / steps as f32;
            let x = a.x + (b.x - a.x) * t;
            let z = a.z + (b.z - a.z) * t;
            assert!(
                mesh.is_walkable(Vec2::new(x, z)),
                "path segment crosses blocked cell at ({x},{z}) between {a:?} and {b:?}"
            );
        }
    }
}

fn scale_sample(x: f32, z: f32) -> NavSample {
    let height = 2.5 * (x * 0.015).sin() * (z * 0.018).cos()
        + 1.9 * (x * 0.052 + z * 0.031).sin();
    let mut slope_deg = 6.0;
    let mut blocked = false;
    let mut cost = 1.5;
    // A straight cobble-lane corridor whose cheaper cost beats cutting across the rough ground.
    if (24.0..=40.0).contains(&z) {
        cost = 0.65;
    }
    // Steep impassable cliff band blocking the naive straight line around z = 0.
    if (60.0..=100.0).contains(&x) && (-40.0..=20.0).contains(&z) {
        slope_deg = 75.0;
    }
    // A small deep-water pond away from the main route.
    if (-320.0..=-280.0).contains(&x) && (-100.0..=-60.0).contains(&z) {
        blocked = true;
    }
    NavSample {
        height,
        slope_deg,
        blocked,
        cost,
    }
}

fn bridge_crossing_sign(path: &[Vec3]) -> i32 {
    for seg in path.windows(2) {
        let a = seg[0];
        let b = seg[1];
        let d = ((b.x - a.x).powi(2) + (b.z - a.z).powi(2)).sqrt();
        let steps = (d / 0.5).ceil().max(1.0) as i32;
        for s in 0..=steps {
            let t = s as f32 / steps as f32;
            let x = a.x + (b.x - a.x) * t;
            let z = a.z + (b.z - a.z) * t;
            if (-32.0..=0.0).contains(&x) {
                return if z < 0.0 { -1 } else { 1 };
            }
        }
    }
    0
}

#[test]
fn single_tile_obstacle_detour() {
    let cfg = TiledNavConfig::default();
    let mut mesh = TiledNavMesh::new(cfg);
    let sample = |x: f32, z: f32| -> NavSample {
        let blocked = (30.0..=34.0).contains(&x) && (12.0..=52.0).contains(&z);
        NavSample {
            height: 0.0,
            slope_deg: 0.0,
            blocked,
            cost: 1.0,
        }
    };
    let coord = NavTileCoord { tx: 0, tz: 0 };
    mesh.build_or_insert_tile(coord, &sample);
    assert_eq!(mesh.tile_count(), 1);
    assert!(mesh.tile(coord).is_some());
    let tile = mesh.tile(coord).unwrap();
    assert_eq!(tile.cells, 32);
    assert_eq!(tile.walkable.len(), 32 * 32);
    assert_eq!(tile.heights.len(), 32 * 32);
    assert_eq!(tile.costs.len(), 32 * 32);
    assert_eq!(tile.regions.len(), 32 * 32);
    assert!(!tile.portals.is_empty());

    let start = Vec3::new(12.0, 0.0, 32.0);
    let goal = Vec3::new(52.0, 0.0, 32.0);
    assert!(mesh.is_walkable(Vec2::new(start.x, start.z)));
    assert!(!mesh.is_walkable(Vec2::new(32.0, 32.0)));
    let path = mesh.find_path(start, goal).expect("single-tile detour path");
    assert_path_walkable(&mesh, &path);
    assert!(path.len() <= 8, "smoothing should keep waypoints low: {path:?}");
    let straight = path_length_xz_local(&[start, goal]);
    assert!(
        path_length_xz_local(&path) > straight + 1.0,
        "path should bend around the wall"
    );
    // A goal outside the loaded tile cannot be snapped into the tile.
    assert!(mesh.find_path(start, Vec3::new(140.0, 0.0, 32.0)).is_none());
}

#[test]
fn cross_tile_river_bridge_path_smoothing() {
    let cfg = TiledNavConfig::default();
    let mut mesh = TiledNavMesh::new(cfg);
    let sample = |x: f32, z: f32| -> NavSample {
        let in_river = z.abs() < 10.0 && x.abs() > 4.0;
        NavSample {
            height: 0.0,
            slope_deg: if in_river { 80.0 } else { 0.0 },
            blocked: in_river,
            cost: 1.0,
        }
    };
    let built = mesh.ensure_radius(Vec2::new(0.0, 0.0), 200.0, &sample);
    assert!(built > 4);
    assert!(mesh.tile_count() >= 9);
    assert!(mesh.portal_link_count() > 0);

    let start = Vec3::new(-100.0, 0.0, -80.0);
    let goal = Vec3::new(100.0, 0.0, 80.0);
    let path = mesh.find_path(start, goal).expect("river crossing path");
    assert_path_walkable(&mesh, &path);
    assert!(
        path.len() <= 12,
        "string pulling should reduce grid stairs to few waypoints: {} -> {path:?}",
        path.len()
    );
    let crosses_bridge = path.windows(2).any(|seg| {
        let a = seg[0];
        let b = seg[1];
        let d = ((b.x - a.x).powi(2) + (b.z - a.z).powi(2)).sqrt();
        let steps = (d / 0.5).ceil().max(1.0) as i32;
        (0..=steps).any(|s| {
            let t = s as f32 / steps as f32;
            let x = a.x + (b.x - a.x) * t;
            let z = a.z + (b.z - a.z) * t;
            x.abs() <= 5.0 && z.abs() <= 10.0
        })
    });
    assert!(crosses_bridge, "path must cross at the narrow bridge: {path:?}");
    assert!(path_length_xz_local(&path) > 200.0);
}

#[test]
fn streaming_5x5km_window_eviction_and_road_preference() {
    let cfg = TiledNavConfig::default();
    assert_eq!(cfg.max_cached_tiles, 256);
    assert_eq!(cfg.cells_per_tile, 32);
    let mut mesh = TiledNavMesh::new(cfg);
    let max_tiles = cfg.max_cached_tiles;
    let mut checked_mid_path = false;
    for step in 0..=16 {
        let cx = -1000.0 + step as f32 * 125.0;
        let built = mesh.ensure_radius(Vec2::new(cx, 0.0), 512.0, &scale_sample);
        assert!(built > 0 || step > 0);
        assert!(
            mesh.tile_count() <= max_tiles,
            "step {step} cx {cx}: tile_count {} exceeds cap {max_tiles}",
            mesh.tile_count()
        );
        assert!(
            mesh.portal_link_count() <= mesh.tile_count() * 12 + 16,
            "stale portal links accumulated: {} links for {} tiles",
            mesh.portal_link_count(),
            mesh.tile_count()
        );
        if cx.abs() < 1.0e-3 {
            assert!(mesh.tile_count() > 50);
            let start = Vec3::new(-220.0, 0.0, 0.0);
            let goal = Vec3::new(220.0, 0.0, 0.0);
            let path = mesh.find_path(start, goal).expect("multi-tile path across window");
            assert_path_walkable(&mesh, &path);
            let len = path_length_xz_local(&path);
            assert!(len > 400.0, "path length {len} should exceed 400 m");
            assert!(
                path.iter().any(|p| p.z > 15.0),
                "path should prefer the cheaper road band near z ~ 32: {path:?}"
            );
            checked_mid_path = true;
        }
    }
    assert!(checked_mid_path, "journey must include x = 0 window");
    // Far tiles from the start of the 2 km journey were evicted, and no leaks remain.
    assert!(mesh.tile(NavTileCoord { tx: -16, tz: 0 }).is_none());
    assert!(mesh.tile(NavTileCoord { tx: 15, tz: 0 }).is_some());
    assert!(mesh.tile_count() >= 50 && mesh.tile_count() <= max_tiles);
}

#[test]
fn unreachable_island_and_cliff_wall_fast() {
    let cfg = TiledNavConfig::default();
    let island_sample = |x: f32, z: f32| -> NavSample {
        let r = ((x - 60.0).powi(2) + z * z).sqrt();
        let water = (18.0..=30.0).contains(&r);
        NavSample {
            height: 0.0,
            slope_deg: 0.0,
            blocked: water,
            cost: 1.0,
        }
    };
    let mut island_mesh = TiledNavMesh::new(cfg);
    island_mesh.ensure_radius(Vec2::new(10.0, 0.0), 130.0, &island_sample);
    let a = Vec3::new(-40.0, 0.0, 0.0);
    let b = Vec3::new(60.0, 0.0, 0.0);
    assert!(island_mesh.is_walkable(Vec2::new(a.x, a.z)));
    assert!(island_mesh.is_walkable(Vec2::new(b.x, b.z)));
    let t = Instant::now();
    for _ in 0..50 {
        assert!(island_mesh.find_path(a, b).is_none());
    }
    let island_ms = t.elapsed().as_secs_f64() * 1e3 / 50.0;
    println!("unreachable island query: {island_ms:.4} ms");
    assert!(island_ms < 2.0, "unreachable query too slow: {island_ms:.4} ms");

    let cliff_sample = |x: f32, _z: f32| -> NavSample {
        NavSample {
            height: 0.0,
            slope_deg: if x.abs() < 4.0 { 80.0 } else { 0.0 },
            blocked: false,
            cost: 1.0,
        }
    };
    let mut cliff_mesh = TiledNavMesh::new(cfg);
    cliff_mesh.ensure_radius(Vec2::new(0.0, 0.0), 100.0, &cliff_sample);
    let p = Vec3::new(-35.0, 0.0, 0.0);
    let q = Vec3::new(35.0, 0.0, 0.0);
    let t = Instant::now();
    for _ in 0..20 {
        assert!(cliff_mesh.find_path(p, q).is_none());
    }
    let cliff_ms = t.elapsed().as_secs_f64() * 1e3 / 20.0;
    println!("unreachable cliff query: {cliff_ms:.4} ms");
    assert!(cliff_ms < 2.0, "unreachable cliff query too slow: {cliff_ms:.4} ms");
}

#[test]
fn dynamic_tile_rebuild_reroutes_bridges() {
    let cfg = TiledNavConfig::default();
    let open_a = Cell::new(true);
    let open_b = Cell::new(true);
    let sample = |x: f32, z: f32| -> NavSample {
        let river = (-32.0..0.0).contains(&x);
        let bridge_a = (-40.0..=-24.0).contains(&z) && open_a.get();
        let bridge_b = (24.0..=40.0).contains(&z) && open_b.get();
        let blocked = river && !(bridge_a || bridge_b);
        NavSample {
            height: 0.0,
            slope_deg: 0.0,
            blocked,
            cost: 1.0,
        }
    };
    let mut mesh = TiledNavMesh::new(cfg);
    mesh.ensure_radius(Vec2::new(0.0, 0.0), 140.0, &sample);
    let start = Vec3::new(-50.0, 0.0, 0.0);
    let goal = Vec3::new(50.0, 0.0, 0.0);
    let path = mesh.find_path(start, goal).expect("initial bridge path");
    assert_path_walkable(&mesh, &path);
    let first_sign = bridge_crossing_sign(&path);
    assert!(first_sign != 0, "path must cross one of the bridges: {path:?}");
    let first_tile = if first_sign < 0 {
        open_a.set(false);
        NavTileCoord { tx: -1, tz: -1 }
    } else {
        open_b.set(false);
        NavTileCoord { tx: -1, tz: 0 }
    };
    assert!(
        mesh.invalidate_tile(first_tile),
        "bridge tile must exist before invalidation"
    );
    assert!(mesh.tile(first_tile).is_none());
    mesh.build_or_insert_tile(first_tile, &sample);
    let rerouted = mesh.find_path(start, goal).expect("alternate bridge path");
    assert_path_walkable(&mesh, &rerouted);
    let second_sign = bridge_crossing_sign(&rerouted);
    assert_eq!(
        second_sign, -first_sign,
        "blocking one bridge should route over the other"
    );

    // Close the remaining bridge too; rebuilding its tile must make the goal unreachable.
    let second_tile = if first_sign < 0 {
        open_b.set(false);
        NavTileCoord { tx: -1, tz: 0 }
    } else {
        open_a.set(false);
        NavTileCoord { tx: -1, tz: -1 }
    };
    mesh.invalidate_tile(second_tile);
    mesh.build_or_insert_tile(second_tile, &sample);
    assert!(
        mesh.find_path(start, goal).is_none(),
        "no bridges remain, path must be None"
    );
}

#[test]
fn tile_metadata_config_and_erosion() {
    let cfg = TiledNavConfig::default();
    assert_eq!(cfg.tile_size_m, 64.0);
    assert_eq!(cfg.cells_per_tile, 32);
    assert_eq!(cfg.max_slope_deg, 35.0);
    assert_eq!(cfg.max_step_height_m, 0.75);
    assert_eq!(cfg.agent_radius_m, 0.5);
    assert_eq!(cfg.max_cached_tiles, 256);
    assert!((cfg.cell_size() - 2.0).abs() < 1.0e-6);

    // cells_per_tile is clamped to [8, 128].
    let mut clamped = cfg;
    clamped.cells_per_tile = 1;
    let tile = NavTile::bake(NavTileCoord { tx: 0, tz: 0 }, &clamped, &flat_sample);
    assert_eq!(tile.cells, 8);
    assert_eq!(tile.walkable.len(), 64);
    clamped.cells_per_tile = 9999;
    let tile = NavTile::bake(NavTileCoord { tx: 0, tz: 0 }, &clamped, &flat_sample);
    assert_eq!(tile.cells, 128);

    // Large agent radius erodes walkable cells around a single blocked footprint cell.
    let mut eroded_cfg = TiledNavConfig::default();
    eroded_cfg.agent_radius_m = 1.0; // >= 0.5 * 2 m cell size
    let sample = |x: f32, z: f32| -> NavSample {
        let blocked = (32.0..=34.0).contains(&x) && (32.0..=34.0).contains(&z);
        NavSample {
            height: 0.0,
            slope_deg: 0.0,
            blocked,
            cost: 0.5,
        }
    };
    let tile = NavTile::bake(NavTileCoord { tx: 0, tz: 0 }, &eroded_cfg, &sample);
    let c = 16usize;
    let idx = |ix: usize, iz: usize| iz * 32 + ix;
    assert!(!tile.walkable[idx(c, c)], "blocked footprint");
    assert!(!tile.walkable[idx(c + 1, c)], "neighbour eroded");
    assert!(!tile.walkable[idx(c + 1, c + 1)], "diagonal neighbour eroded");
    assert!(!tile.walkable[idx(c, c - 1)], "neighbour eroded");
    assert!(tile.walkable[idx(c - 2, c)], "two cells away stays walkable");

    // Portal spans exist on all four sides of an open tile.
    let open_tile = NavTile::bake(NavTileCoord { tx: 0, tz: 0 }, &cfg, &flat_sample);
    let sides: Vec<NavSide> = open_tile.portals.iter().map(|p| p.side).collect();
    for side in [NavSide::North, NavSide::South, NavSide::East, NavSide::West] {
        assert!(sides.contains(&side), "missing portal on {side:?}");
    }
    assert!(open_tile.portals.iter().all(|p| p.span_start == 0 && p.span_end == 31 && p.mid_height == 0.0));
    let low_cost = |_x: f32, _z: f32| -> NavSample {
        NavSample {
            height: 0.0,
            slope_deg: 0.0,
            blocked: false,
            cost: 0.0,
        }
    };
    let cheap_tile = NavTile::bake(NavTileCoord { tx: 0, tz: 0 }, &cfg, &low_cost);
    assert!((cheap_tile.costs[0] - 0.1).abs() < 1.0e-6, "cost clamped to >= 0.1");

    // Mesh-level queries, portal links and removal.
    let mut mesh = TiledNavMesh::new(cfg);
    let a = NavTileCoord { tx: 0, tz: 404 };
    let b = NavTileCoord { tx: 1, tz: 404 };
    mesh.build_or_insert_tile(a, &flat_sample);
    mesh.build_or_insert_tile(b, &flat_sample);
    assert_eq!(mesh.tile_count(), 2);
    assert_eq!(mesh.portal_link_count(), 1);
    assert!(mesh.is_walkable(Vec2::new(90.0, 404.0 * 64.0 + 32.0)));
    assert!(!mesh.is_walkable(Vec2::new(-1.0, 0.0)));
    assert_eq!(mesh.sample_height(Vec2::new(90.0, 404.0 * 64.0 + 32.0)), Some(0.0));
    assert_eq!(mesh.sample_height(Vec2::new(-1.0, 0.0)), None);
    assert!(mesh.remove_tile(a));
    assert_eq!(mesh.tile_count(), 1);
    assert_eq!(mesh.portal_link_count(), 0);
    assert!(!mesh.remove_tile(a));
    assert!(mesh.invalidate_tile(b));
    assert_eq!(mesh.tile_count(), 0);
    assert!(mesh.find_path(Vec3::ZERO, Vec3::ZERO).is_none());
}

#[test]
fn performance_and_determinism() {
    let cfg = TiledNavConfig::default();
    let mut build_times = Vec::new();
    for i in 0..=16 {
        let coord = NavTileCoord { tx: i, tz: 0 };
        let t = Instant::now();
        let tile = NavTile::bake(coord, &cfg, &scale_sample);
        let ms = t.elapsed().as_secs_f64() * 1e3;
        std::hint::black_box(tile.walkable.len());
        build_times.push(ms);
    }
    let min_build = build_times.iter().copied().fold(f64::INFINITY, f64::min);
    let sum_build: f64 = build_times.iter().sum();
    let avg_build = sum_build / build_times.len() as f64;
    println!("tiled nav tile bake: min {min_build:.4} ms, mean {avg_build:.4} ms");
    assert!(min_build < 1.0, "tile bake too slow: {min_build:.4} ms");

    let mut mesh = TiledNavMesh::new(cfg);
    mesh.ensure_radius(Vec2::new(0.0, 0.0), 512.0, &scale_sample);
    let a = Vec3::new(-250.0, 0.0, 0.0);
    let b = Vec3::new(250.0, 0.0, 0.0);
    let first = mesh.find_path(a, b).expect("warm 500 m path");
    assert_path_walkable(&mesh, &first);
    let second = mesh.find_path(a, b).expect("second 500 m path");
    assert_eq!(first.len(), second.len());
    for (p, q) in first.iter().zip(second.iter()) {
        assert_eq!(p.x.to_bits(), q.x.to_bits());
        assert_eq!(p.y.to_bits(), q.y.to_bits());
        assert_eq!(p.z.to_bits(), q.z.to_bits());
    }
    // Two independently built meshes produce bit-identical paths.
    let mut mesh2 = TiledNavMesh::new(cfg);
    mesh2.ensure_radius(Vec2::new(0.0, 0.0), 512.0, &scale_sample);
    let third = mesh2.find_path(a, b).expect("second mesh 500 m path");
    assert_eq!(first.len(), third.len());
    for (p, q) in first.iter().zip(third.iter()) {
        assert_eq!(p.x.to_bits(), q.x.to_bits());
        assert_eq!(p.y.to_bits(), q.y.to_bits());
        assert_eq!(p.z.to_bits(), q.z.to_bits());
    }

    let mut query_times = Vec::new();
    for _ in 0..8 {
        let t = Instant::now();
        let path = mesh.find_path(a, b).expect("timed 500 m path");
        let ms = t.elapsed().as_secs_f64() * 1e3;
        std::hint::black_box(path.len());
        query_times.push(ms);
    }
    let min_query = query_times.iter().copied().fold(f64::INFINITY, f64::min);
    let sum_query: f64 = query_times.iter().sum();
    let avg_query = sum_query / query_times.len() as f64;
    println!("tiled nav 500 m cross-tile query: min {min_query:.4} ms, mean {avg_query:.4} ms");
    assert!(min_query < 5.0, "500 m path query too slow: {min_query:.4} ms");
}
