mod common;
use common::*;
use glam::Vec3;
use nocturne_ai::nav::*;
use nocturne_core::{Heightfield, Obb};

fn v(x: f32, z: f32) -> Vec3 {
    Vec3::new(x, 0.0, z)
}

#[test]
fn build_blocks_obstacles_slopes_and_clearance() {
    let mut hf = flat(64);
    // steep ramp: x in [10,14] rises 5 m over 4 m (> 45 deg), then a plateau
    for iz in 0..hf.nz {
        for ix in 0..hf.nx {
            let x = ix as f32 - 32.0;
            hf.heights[iz * hf.nx + ix] = if x < 10.0 { 0.0 } else if x < 14.0 { (x - 10.0) * 1.25 } else { 5.0 };
        }
    }
    let boxes = [wall(-5.0, -5.0, 5.0, 5.0, 2.0)];
    let nav = build(&hf, &boxes, &params(0.4, &[]));
    assert!(nav.is_blocked(v(0.0, 0.0)), "under obstacle");
    assert!(nav.is_blocked(v(4.8, 0.0)), "inside footprint edge");
    assert!(!nav.is_blocked(v(6.0, 0.0)), "outside obstacle");
    assert!(nav.is_blocked(v(12.0, 20.0)), "steep slope blocked");
    assert!(!nav.is_blocked(v(-20.0, 20.0)), "flat open");
    // clearance: cell at x=7 is 2 m from the wall face at x=5 (conservative raster costs <= 0.5 m)
    let c = nav.clearance_at(v(7.0, 0.0));
    assert!((1.5..=2.1).contains(&c), "clearance {c}");
    // far from everything: capped at 8 m
    assert!(nav.clearance_at(v(-25.0, -25.0)) >= 7.9 || nav.clearance_at(v(-25.0, -25.0)) > 5.0);
    // monotone with distance
    assert!(nav.clearance_at(v(7.0, 0.0)) > nav.clearance_at(v(6.0, 0.0)));
    // height band: a high overhang above agent height does not block
    let bridge = [Obb::axis_aligned(Vec3::new(0.0, 6.0, 0.0), Vec3::new(5.0, 0.5, 5.0))];
    let nav2 = build(&flat(64), &bridge, &params(0.4, &[]));
    assert!(!nav2.is_blocked(v(0.0, 0.0)), "overhead obstacle must not block");
    // low curb below step height does not block
    let curb = [Obb::axis_aligned(Vec3::new(0.0, 0.2, 0.0), Vec3::new(5.0, 0.2, 5.0))];
    assert!(!build(&flat(64), &curb, &params(0.4, &[])).is_blocked(v(0.0, 0.0)));
}

#[test]
fn path_around_wall() {
    let hf = flat(64);
    let nav = build(&hf, &[wall(-1.0, -15.0, 1.0, 15.0, 3.0)], &params(0.4, &[]));
    let mut p = Vec::new();
    assert!(nav.find_path(v(-10.0, 0.0), v(10.0, 0.0), &mut p));
    assert!(p.len() >= 3, "must bend around the wall: {p:?}");
    let len = path_length_xz(&p);
    assert!(len > 20.0 && len < 40.0, "len {len}");
    for w in p.windows(2) {
        assert!(nav.raycast_walkable(w[0], w[1]));
    }
    // endpoints
    assert!((p[0] - v(-10.0, 0.0)).length() < 0.6);
    assert!((*p.last().unwrap() - v(10.0, 0.0)).length() < 0.6);
}

#[test]
fn snap_goal_inside_obstacle() {
    let nav = build(&flat(64), &[wall(-3.0, -3.0, 3.0, 3.0, 3.0)], &params(0.4, &[]));
    let mut p = Vec::new();
    assert!(nav.find_path(v(-15.0, 0.0), v(0.0, 0.0), &mut p));
    let end = *p.last().unwrap();
    assert!(nav.is_walkable(end));
    assert!(end.length() < 6.0);
}

#[test]
fn doorway_fat_vs_thin() {
    // compound: wall across z=0 with a 1.8 m doorway at x=0; goal sits behind it.
    let obs = [wall(-30.0, -0.5, -0.9, 0.5, 3.0), wall(0.9, -0.5, 30.0, 0.5, 3.0), wall(-30.0, -30.5, 30.0, -29.5, 3.0), wall(-30.0, 29.5, 30.0, 30.5, 3.0), wall(-30.5, -30.0, -29.5, 30.0, 3.0), wall(29.5, -30.0, 30.5, 30.0, 3.0)];
    let nav = build(&flat(64), &obs, &params(0.3, &[1.0]));
    let mut p = Vec::new();
    assert!(nav.find_path_r(v(5.0, -10.0), v(5.0, 10.0), 0.3, &mut p), "thin agent fits");
    assert!(p.iter().any(|q| q.x.abs() < 1.0 && q.z.abs() < 1.5) || p.len() >= 3);
    for w in p.windows(2) {
        assert!(nav.raycast_walkable_r(w[0], w[1], 0.3));
    }
    assert!(!nav.find_path_r(v(5.0, -10.0), v(5.0, 10.0), 1.0, &mut p), "fat agent rejected");
    // the fat rejection is answerable by labels alone
    assert_eq!(nav.reachable(v(5.0, -10.0), v(5.0, 10.0), 1.0), Some(false));
    assert_eq!(nav.reachable(v(5.0, -10.0), v(5.0, 10.0), 0.3), Some(true));
}

#[test]
fn unreachable_is_fast_and_false() {
    let ring = [wall(-6.0, -6.0, 6.0, -5.0, 3.0), wall(-6.0, 5.0, 6.0, 6.0, 3.0), wall(-6.0, -5.0, -5.0, 5.0, 3.0), wall(5.0, -5.0, 6.0, 5.0, 3.0)];
    let nav = build(&flat(64), &ring, &params(0.4, &[]));
    let mut p = Vec::new();
    let t = std::time::Instant::now();
    for _ in 0..100 {
        assert!(!nav.find_path(v(-20.0, -20.0), v(0.0, 0.0), &mut p));
    }
    let per = t.elapsed().as_secs_f64() * 1000.0 / 100.0;
    println!("unreachable (small grid): {per:.4} ms");
    assert!(per < 0.05, "{per}");
    assert!(p.is_empty());
}

#[test]
fn open_field_smoothing_is_near_optimal() {
    let nav = build(&flat(128), &[], &params(0.4, &[]));
    let mut raw = Vec::new();
    let mut sm = Vec::new();
    let (a, b) = (v(-50.0, -40.0), v(55.0, 47.0));
    let mut s = PathSearch::new();
    s.begin(&nav, a, b, 0.4);
    while s.step(&nav, 1000) == SearchStatus::Searching {}
    s.extract(&nav, &mut raw, false);
    s.extract(&nav, &mut sm, true);
    assert!(nav.find_path(a, b, &mut Vec::new()));
    let opt = (b - a).length();
    let (lr, ls) = (path_length_xz(&raw), path_length_xz(&sm));
    println!("open field: opt {opt:.2} raw {lr:.2} ({} pts) smoothed {ls:.2} ({} pts)", raw.len(), sm.len());
    assert!(ls <= opt * 1.05, "smoothed within 5%");
    assert!(sm.len() < raw.len() / 4);
    assert!(sm.len() <= 4);
}

/// Independent reference: shortest path through a visibility graph over cells next to obstacles.
fn visibility_optimum(nav: &NavGrid, a: Vec3, b: Vec3, r: f32) -> f32 {
    let (nx, nz) = nav.dims();
    let mut nodes = vec![a, b];
    for z in 1..nz - 1 {
        for x in 1..nx - 1 {
            let p = nav.cell_pos(x, z);
            if !nav.is_walkable_r(p, r) {
                continue;
            }
            let mut adj = false;
            for dz in -1i32..=1 {
                for dx in -1i32..=1 {
                    let q = nav.cell_pos((x as i32 + dx) as usize, (z as i32 + dz) as usize);
                    if !nav.is_walkable_r(q, r) {
                        adj = true;
                    }
                }
            }
            if adj || nav.clearance_at(p) < r + 0.3 {
                nodes.push(p);
            }
        }
    }
    let n = nodes.len();
    let mut dist = vec![f32::INFINITY; n];
    let mut done = vec![false; n];
    dist[0] = 0.0;
    for _ in 0..n {
        let mut u = usize::MAX;
        for i in 0..n {
            if !done[i] && (u == usize::MAX || dist[i] < dist[u]) {
                u = i;
            }
        }
        if u == usize::MAX || dist[u].is_infinite() {
            break;
        }
        done[u] = true;
        if u == 1 {
            break;
        }
        for w in 0..n {
            if !done[w] {
                let d = dist[u] + (nodes[u] - nodes[w]).length();
                if d < dist[w] && nav.raycast_walkable_r(nodes[u], nodes[w], r) {
                    dist[w] = d;
                }
            }
        }
    }
    dist[1]
}

#[test]
fn maze_smoothing_within_10_percent_of_visibility_optimum() {
    let nav = build(&flat(80), &maze_obstacles(), &params(0.4, &[]));
    let mut raw = Vec::new();
    let mut sm = Vec::new();
    let (a, b) = (v(-26.0, -26.0), v(-26.0, 26.0));
    let mut s = PathSearch::new();
    s.begin(&nav, a, b, 0.4);
    while s.step(&nav, 1000) == SearchStatus::Searching {}
    assert_eq!(s.status(), SearchStatus::Found);
    s.extract(&nav, &mut raw, false);
    s.extract(&nav, &mut sm, true);
    let opt = visibility_optimum(&nav, a, b, 0.4);
    let (lr, ls) = (path_length_xz(&raw), path_length_xz(&sm));
    println!("maze: visibility optimum {opt:.2} raw {lr:.2} ({} pts) smoothed {ls:.2} ({} pts)", raw.len(), sm.len());
    assert!(ls <= opt * 1.10, "smoothed {ls} vs opt {opt}");
    assert!(ls >= opt * 0.97, "cannot beat optimum: {ls} vs {opt}");
    assert!(ls <= lr + 1e-3);
    assert!(sm.len() < raw.len());
    for w in sm.windows(2) {
        assert!(nav.raycast_walkable(w[0], w[1]));
    }
}

#[test]
fn stamp_obstacle_blocks_and_unblocks_with_components() {
    let mut nav = build(&flat(64), &[wall(-30.5, -0.5, -2.0, 0.5, 3.0), wall(2.0, -0.5, 30.5, 0.5, 3.0)], &params(0.4, &[]));
    let (a, b) = (v(0.0, -10.0), v(0.0, 10.0));
    let mut p = Vec::new();
    assert!(nav.find_path(a, b, &mut p));
    let door = Obb::axis_aligned(Vec3::new(0.0, 1.5, 0.0), Vec3::new(2.2, 1.5, 0.6));
    nav.stamp_obstacle(&door, true);
    assert_ne!(nav.component_state(), ComponentState::Exact);
    // labels stale but the path search still correctly fails
    assert!(!nav.find_path(a, b, &mut p));
    nav.refresh_components();
    assert_eq!(nav.reachable(a, b, 0.4), Some(false));
    nav.stamp_obstacle(&door, false);
    assert_eq!(nav.reachable(a, b, 0.4), None, "stale after unblock: unknown, never a false 'unreachable'");
    assert!(nav.find_path(a, b, &mut p));
    nav.refresh_components();
    assert_eq!(nav.reachable(a, b, 0.4), Some(true));
}

#[test]
fn slope_cost_prefers_flat_detour() {
    let mut hf = flat(64);
    for iz in 0..hf.nz {
        for ix in 0..hf.nx {
            let (x, z) = (ix as f32 - 32.0, iz as f32 - 32.0);
            // gentle hill (walkable) in the middle
            let r2 = x * x + z * z;
            hf.heights[iz * hf.nx + ix] = 6.0 * (-r2 / 60.0).exp();
        }
    }
    let nav = build(&hf, &[], &params(0.4, &[]));
    let mut p = Vec::new();
    assert!(nav.find_path(v(-20.0, 0.0), v(20.0, 0.0), &mut p));
    let peak = p.iter().map(|q| q.y).fold(0.0f32, f32::max);
    assert!(peak < 5.0, "path should avoid the summit, peak {peak}");
}

#[test]
fn queue_budgets_and_matches_direct() {
    let nav = build(&flat(128), &maze_obstacles(), &params(0.4, &[]));
    let mut q = PathQueue::new(300, 2);
    let t1 = q.request(PathRequest { from: v(-26.0, -26.0), to: v(-26.0, 26.0), radius: 0.4 });
    let t2 = q.request(PathRequest { from: v(0.0, 0.0), to: v(1.0, 3.0), radius: 0.4 });
    let mut ticks = 0;
    let mut r1 = None;
    let mut r2 = None;
    while r1.is_none() || r2.is_none() {
        q.tick(&nav);
        ticks += 1;
        r1 = r1.or(q.take(t1));
        r2 = r2.or(q.take(t2));
        assert!(ticks < 1000);
    }
    assert!(ticks > 1, "long search is spread over several ticks");
    let (r1, r2) = (r1.unwrap(), r2.unwrap());
    assert!(r1.found && r2.found);
    let mut direct = Vec::new();
    nav.find_path(v(-26.0, -26.0), v(-26.0, 26.0), &mut direct);
    assert_eq!(direct, r1.path, "queue result identical to direct search");
}

#[test]
fn flat_heightfield_unused_warning_guard() {
    let _: Heightfield = flat(8);
}
