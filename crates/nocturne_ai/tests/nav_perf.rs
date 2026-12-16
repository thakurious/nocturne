mod common;
use common::*;
use glam::Vec3;
use nocturne_ai::nav::*;
use nocturne_core::Rng;
use std::sync::OnceLock;
use std::time::Instant;

static GRID: OnceLock<NavGrid> = OnceLock::new();
fn grid() -> &'static NavGrid {
    GRID.get_or_init(|| {
        let (hf, mut obs) = big_world();
        // a sealed 12x12 pen far from the others, for the unreachable case
        for w in [wall(100.0, 100.0, 112.0, 101.0, 3.0), wall(100.0, 111.0, 112.0, 112.0, 3.0), wall(100.0, 101.0, 101.0, 111.0, 3.0), wall(111.0, 101.0, 112.0, 111.0, 3.0)] {
            obs.push(w);
        }
        let t = Instant::now();
        let g = NavGrid::build(&hf, &obs, &params(0.4, &[]));
        let (nx, nz) = g.dims();
        println!("nav build: {nx}x{nz} = {} cells, {:.0} ms, {:.1} MB, {} components", nx * nz, t.elapsed().as_secs_f64() * 1e3, g.memory_bytes() as f64 / 1e6, g.component_count());
        g
    })
}

fn min_of<F: FnMut() -> f64>(mut f: F, n: usize) -> f64 {
    (0..n).map(|_| f()).fold(f64::INFINITY, f64::min)
}

#[test]
fn performance_targets() {
    let nav = grid();
    let mut rng = Rng::new(99);
    let mut pts = Vec::new();
    while pts.len() < 60 {
        let p = Vec3::new(rng.range(-190.0, 190.0), 0.0, rng.range(-190.0, 190.0));
        if let Some(q) = nav.nearest_walkable(p, 5.0) {
            pts.push(q);
        }
    }
    let mut out = Vec::new();
    let mut s = PathSearch::new();
    // warm
    nav.find_path_with(&mut s, pts[0], pts[1], 0.4, &mut out);

    // typical ~100 m paths
    let mut cases = Vec::new();
    for i in 0..pts.len() {
        for j in 0..pts.len() {
            let d = (pts[i] - pts[j]).length();
            if (80.0..120.0).contains(&d) && cases.len() < 40 {
                cases.push((pts[i], pts[j]));
            }
        }
    }
    assert!(cases.len() >= 10);
    let mut worst_typ = 0.0f64;
    let mut sum_typ = 0.0;
    let mut found = 0;
    for &(a, b) in &cases {
        let t = min_of(|| {
            let t0 = Instant::now();
            nav.find_path_with(&mut s, a, b, 0.4, &mut out);
            t0.elapsed().as_secs_f64() * 1e3
        }, 5);
        if nav.find_path_with(&mut s, a, b, 0.4, &mut out) {
            found += 1;
        }
        worst_typ = worst_typ.max(t);
        sum_typ += t;
    }
    println!("typical ~100 m paths: n={} found={found} mean {:.3} ms, worst {:.3} ms (min of 5 runs each)", cases.len(), sum_typ / cases.len() as f64, worst_typ);

    // worst case across the map: opposite corners and a few long pairs
    let mut worst_map = 0.0f64;
    let a = nav.nearest_walkable(Vec3::new(-138.0, 0.0, -138.0), 20.0).unwrap();
    let b = nav.nearest_walkable(Vec3::new(138.0, 0.0, 138.0), 20.0).unwrap();
    let mut long = vec![(a, b), (b, a)];
    for k in 0..20 {
        long.push((pts[k], pts[(k * 7 + 3) % 60]));
    }
    for &(a, b) in &long {
        let t = min_of(|| {
            let t0 = Instant::now();
            nav.find_path_with(&mut s, a, b, 0.4, &mut out);
            t0.elapsed().as_secs_f64() * 1e3
        }, 3);
        worst_map = worst_map.max(t);
    }
    println!("worst across map: {worst_map:.3} ms (expanded {} nodes on last)", s.expanded);

    // unreachable (goal inside the sealed pen)
    let t = min_of(|| {
        let t0 = Instant::now();
        for _ in 0..100 {
            nav.find_path_with(&mut s, pts[0], Vec3::new(106.0, 0.0, 106.0), 0.4, &mut out);
        }
        t0.elapsed().as_secs_f64() * 1e3 / 100.0
    }, 3);
    assert!(!nav.find_path_with(&mut s, pts[0], Vec3::new(106.0, 0.0, 106.0), 0.4, &mut out));
    println!("unreachable: {t:.4} ms");
    println!("targets: typical <1 ms, worst <5 ms, unreachable <0.05 ms");
    assert!(worst_typ < 2.0, "typical path too slow (loaded machine?)");
    assert!(worst_map < 10.0);
    assert!(t < 0.1);
}

#[test]
fn dynamic_stamp_cost() {
    let nav_src = grid();
    let _ = nav_src; // shared grid is immutable; build a local mutable copy of a small world for stamping
    let mut nav = NavGrid::build(&flat(256), &[], &params(0.4, &[]));
    let b = wall(-5.0, -5.0, 5.0, 5.0, 3.0);
    let t = Instant::now();
    nav.stamp_obstacle(&b, true);
    let ms = t.elapsed().as_secs_f64() * 1e3;
    let t = Instant::now();
    nav.refresh_components();
    println!("stamp 10x10 m box: {ms:.2} ms; component refresh (512x512): {:.2} ms", t.elapsed().as_secs_f64() * 1e3);
}
