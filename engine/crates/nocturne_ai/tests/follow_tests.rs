mod common;
use common::*;
use glam::Vec3;
use nocturne_ai::nav::*;
use nocturne_core::Obb;

fn v(x: f32, z: f32) -> Vec3 {
    Vec3::new(x, 0.0, z)
}

/// Move `pos` toward `target` at `speed`; refuse to enter hard-blocked cells (stand-in for physics).
fn walk(nav: &NavGrid, pos: Vec3, target: Vec3, speed: f32, dt: f32) -> Vec3 {
    let d = Vec3::new(target.x - pos.x, 0.0, target.z - pos.z);
    let step = (speed * dt).min(d.length());
    let np = pos + d.normalize_or_zero() * step;
    if nav.is_blocked(np) {
        pos
    } else {
        np
    }
}

#[test]
fn follower_walks_winding_path_without_leaving_walkable_cells() {
    let nav = build(&flat(80), &maze_obstacles(), &params(0.4, &[]));
    let mut search = PathSearch::new();
    let mut f = PathFollower::new(FollowParams::default());
    let (a, b) = (v(-26.0, -26.0), v(-26.0, 26.0));
    assert!(f.plan(&nav, &mut search, a, b));
    let mut pos = a;
    let dt = 1.0 / 60.0;
    let mut arrived = false;
    let mut max_clear_violation = 0.0f32;
    for tick in 0..60 * 60 {
        let o = f.update(Some(&nav), pos, 5.0, dt);
        assert!(!o.status.needs_replan(), "unexpected replan at tick {tick}: {:?}", o.status);
        if o.status == FollowStatus::Arrived {
            arrived = true;
            println!("arrived after {:.1} s", tick as f32 * dt);
            break;
        }
        pos = walk(&nav, pos, o.target, 5.0, dt);
        assert!(!nav.is_blocked(pos));
        max_clear_violation = max_clear_violation.max(0.3 - nav.clearance_at(pos));
    }
    assert!(arrived, "never arrived, at {pos:?}");
    assert!(max_clear_violation <= 0.1, "agent got within 0.2 m of an obstacle (violation {max_clear_violation})");
}

fn door_world() -> NavGrid {
    // wall across z=0 with a 3 m door at x=0; open around both ends
    build(&flat(64), &[wall(-25.0, -0.5, -1.5, 0.5, 3.0), wall(1.5, -0.5, 25.0, 0.5, 3.0)], &params(0.4, &[]))
}

#[test]
fn newly_stamped_obstacle_is_noticed_and_replanned() {
    let mut nav = door_world();
    let mut search = PathSearch::new();
    let mut f = PathFollower::new(FollowParams::default());
    let (a, b) = (v(0.0, -12.0), v(0.0, 12.0));
    assert!(f.plan(&nav, &mut search, a, b));
    let straight = f.path().len();
    assert!(straight <= 3);
    let mut pos = a;
    let dt = 1.0 / 60.0;
    let mut stamped = false;
    let mut replanned = false;
    for _ in 0..60 * 60 {
        if !stamped && pos.z > -6.0 {
            nav.stamp_obstacle(&Obb::axis_aligned(Vec3::new(0.0, 1.0, 0.0), Vec3::new(1.6, 1.0, 0.7)), true);
            stamped = true;
        }
        let before = f.replans;
        let o = f.update_replan(&nav, &mut search, pos, 5.0, dt);
        replanned |= f.replans > before;
        if o.status == FollowStatus::Arrived {
            break;
        }
        pos = walk(&nav, pos, o.target, 5.0, dt);
    }
    assert!(stamped && replanned, "blockage must trigger a replan");
    assert_eq!(f.status(), FollowStatus::Arrived, "pos {pos:?}");
    assert!(f.path().len() > straight, "new route goes around the door");
}

#[test]
fn stuck_timer_triggers_replan_without_blockage_check() {
    let mut nav = door_world();
    let mut search = PathSearch::new();
    let mut f = PathFollower::new(FollowParams { check_blockage: false, ..FollowParams::default() });
    let (a, b) = (v(0.0, -12.0), v(0.0, 12.0));
    assert!(f.plan(&nav, &mut search, a, b));
    let mut pos = a;
    let dt = 1.0 / 60.0;
    let mut saw_stuck = false;
    let mut stamped = false;
    for _ in 0..60 * 80 {
        if !stamped && pos.z > -6.0 {
            nav.stamp_obstacle(&Obb::axis_aligned(Vec3::new(0.0, 1.0, 0.0), Vec3::new(1.6, 1.0, 0.7)), true);
            stamped = true;
        }
        let o = f.update(Some(&nav), pos, 5.0, dt);
        if o.status == FollowStatus::Stuck {
            saw_stuck = true;
            assert!(f.replan(&nav, &mut search, pos));
            continue;
        }
        if o.status == FollowStatus::Arrived {
            break;
        }
        pos = walk(&nav, pos, o.target, 5.0, dt);
    }
    assert!(saw_stuck);
    assert_eq!(f.status(), FollowStatus::Arrived, "pos {pos:?}");
}

#[test]
fn off_path_recovery() {
    let nav = door_world();
    let mut search = PathSearch::new();
    let mut f = PathFollower::new(FollowParams::default());
    assert!(f.plan(&nav, &mut search, v(-10.0, -12.0), v(10.0, 12.0)));
    // shove the agent 6 m sideways (explosion): still visible path points -> rejoin without replan
    let o = f.update(Some(&nav), v(-4.0, -18.0), 5.0, 0.016);
    assert!(!o.status.needs_replan(), "{:?}", o.status);
    // teleport behind the wall: no straight way back -> OffPath
    let o = f.update(Some(&nav), v(-12.0, 10.0), 5.0, 0.016);
    assert!(o.status == FollowStatus::OffPath || o.status == FollowStatus::Following);
}
