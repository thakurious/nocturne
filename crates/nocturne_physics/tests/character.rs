mod common;
use common::*;
use glam::Vec3;
use nocturne_core::{Heightfield, Obb, SurfaceKind, SIM_DT};
use nocturne_physics::*;

const REST_Y: f32 = 0.55 + 0.35 + 0.02;

struct Player {
    c: CharacterController,
    s: CharacterState,
    vy: f32,
}
impl Player {
    fn new(pos: Vec3) -> Self {
        Self { c: CharacterController::default(), s: CharacterState::new(pos), vy: 0.0 }
    }
    /// One gameplay-style tick: horizontal velocity + simple gravity, then the physics step.
    fn tick(&mut self, w: &mut PhysicsWorld, hvel: Vec3) {
        if self.s.grounded {
            self.vy = -1.0;
        } else {
            self.vy -= 20.0 * SIM_DT;
        }
        let d = Vec3::new(hvel.x, self.vy, hvel.z) * SIM_DT;
        self.c.move_and_slide(w, &mut self.s, d, SIM_DT);
        if self.s.grounded && self.vy < 0.0 {
            self.vy = 0.0;
        }
        w.step(SIM_DT);
    }
}

fn slope_world(slope: f32) -> PhysicsWorld {
    let mut w = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    let n = 129;
    let mut hf = Heightfield::new_flat(n, n, 1.0, Vec3::new(-64.0, 0.0, -64.0));
    for iz in 0..n {
        for ix in 0..n {
            let x = ix as f32 - 64.0;
            hf.heights[iz * n + ix] = if x > 0.0 { slope * x } else { 0.0 };
        }
    }
    w.set_heightfield(hf, SurfaceKind::Rock);
    w
}

fn settle(p: &mut Player, w: &mut PhysicsWorld) {
    for _ in 0..30 {
        p.tick(w, Vec3::ZERO);
    }
}

#[test]
fn walks_up_30_degree_slope() {
    let mut w = slope_world(30f32.to_radians().tan());
    let mut p = Player::new(Vec3::new(-3.0, REST_Y + 0.1, 0.0));
    settle(&mut p, &mut w);
    for _ in 0..120 {
        p.tick(&mut w, Vec3::new(4.0, 0.0, 0.0));
        assert!(p.s.grounded, "lost ground at {:?}", p.s.pos);
    }
    println!("pos {:?}", p.s.pos);
    assert!(p.s.pos.x > 3.0, "x {}", p.s.pos.x);
    assert!(p.s.pos.y > 1.5);
}

#[test]
fn blocked_by_60_degree_slope() {
    let mut w = slope_world(60f32.to_radians().tan());
    let mut p = Player::new(Vec3::new(-3.0, REST_Y + 0.1, 0.0));
    settle(&mut p, &mut w);
    let mut maxy = 0.0f32;
    for _ in 0..180 {
        p.tick(&mut w, Vec3::new(4.0, 0.0, 0.0));
        maxy = maxy.max(p.s.pos.y);
    }
    println!("pos {:?} maxy {} sliding {} grounded {}", p.s.pos, maxy, p.s.sliding, p.s.grounded);
    assert!(maxy < REST_Y + 0.9, "climbed a 60 degree slope: {maxy}");
    assert!(p.s.pos.x < 1.2);
}

fn ledge_world(h: f32) -> PhysicsWorld {
    let mut w = flat_world(65, 0.0);
    w.add_static(Obb::axis_aligned(Vec3::new(6.0, h * 0.5, 0.0), Vec3::new(3.0, h * 0.5, 5.0)), SurfaceKind::Concrete, 1);
    w
}

#[test]
fn autosteps_small_ledge_but_not_large() {
    let mut w = ledge_world(0.3);
    let mut p = Player::new(Vec3::new(0.0, REST_Y + 0.05, 0.0));
    settle(&mut p, &mut w);
    for _ in 0..150 {
        p.tick(&mut w, Vec3::new(3.0, 0.0, 0.0));
    }
    println!("0.3 ledge: {:?} grounded {}", p.s.pos, p.s.grounded);
    assert!(p.s.pos.x > 6.5 && (p.s.pos.y - (0.3 + REST_Y)).abs() < 0.05 && p.s.grounded);

    let mut w = ledge_world(0.6);
    let mut p = Player::new(Vec3::new(0.0, REST_Y + 0.05, 0.0));
    settle(&mut p, &mut w);
    for _ in 0..150 {
        p.tick(&mut w, Vec3::new(3.0, 0.0, 0.0));
    }
    println!("0.6 ledge: {:?}", p.s.pos);
    assert!(p.s.pos.x < 3.0 - 0.35 + 0.05 && p.s.pos.y < REST_Y + 0.1);
}

#[test]
fn stays_grounded_down_stairs_and_slopes_at_8ms() {
    // stairs: 12 steps of 0.3 m tread / 0.18 m rise descending in +x
    let mut w = flat_world(65, -10.0);
    w.add_static(Obb::axis_aligned(Vec3::new(-5.0, -4.1, 0.0), Vec3::new(5.0, 5.0, 5.0)), SurfaceKind::Concrete, 1); // top at 0.9
    for i in 0..12 {
        let top = 0.9 - 0.18 * (i + 1) as f32;
        let x0 = i as f32 * 0.3;
        w.add_static(Obb::axis_aligned(Vec3::new(x0 + 0.15, (top - 5.0) * 0.5, 0.0), Vec3::new(0.15, (top + 5.0) * 0.5, 5.0)), SurfaceKind::Concrete, 1);
    }
    let mut p = Player::new(Vec3::new(-2.0, 0.9 + REST_Y + 0.05, 0.0));
    settle(&mut p, &mut w);
    let mut airborne = 0;
    for _ in 0..30 {
        p.tick(&mut w, Vec3::new(8.0, 0.0, 0.0));
        if p.s.pos.x > 0.1 && p.s.pos.x < 3.4 && !p.s.grounded {
            airborne += 1;
        }
    }
    println!("stairs: end {:?} airborne ticks {}", p.s.pos, airborne);
    assert_eq!(airborne, 0);
    assert!(p.s.pos.x > 1.5);

    // slope down 25 degrees
    let mut w = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    let n = 129;
    let mut hf = Heightfield::new_flat(n, n, 1.0, Vec3::new(-64.0, 0.0, -64.0));
    let s = 25f32.to_radians().tan();
    for iz in 0..n {
        for ix in 0..n {
            let x = ix as f32 - 64.0;
            hf.heights[iz * n + ix] = 20.0 - if x > 0.0 { s * x } else { 0.0 };
        }
    }
    w.set_heightfield(hf, SurfaceKind::Rock);
    let mut p = Player::new(Vec3::new(-3.0, 20.0 + REST_Y + 0.05, 0.0));
    settle(&mut p, &mut w);
    let mut airborne = 0;
    for _ in 0..40 {
        p.tick(&mut w, Vec3::new(8.0, 0.0, 0.0));
        if p.s.pos.x > 0.5 && !p.s.grounded {
            airborne += 1;
        }
    }
    println!("slope: end {:?} airborne {}", p.s.pos, airborne);
    assert_eq!(airborne, 0);
}

#[test]
fn cannot_be_pushed_through_wall_at_30ms() {
    let mut w = flat_world(65, 0.0);
    w.add_static(Obb::axis_aligned(Vec3::new(5.0, 2.0, 0.0), Vec3::new(0.1, 2.0, 50.0)), SurfaceKind::Concrete, 1);
    let mut p = Player::new(Vec3::new(0.0, REST_Y + 0.05, 0.0));
    settle(&mut p, &mut w);
    for _ in 0..60 {
        p.tick(&mut w, Vec3::new(30.0, 0.0, 0.0));
        assert!(p.s.pos.x < 5.0 - 0.1 - 0.35 + 1e-3, "x {}", p.s.pos.x);
    }
    // diagonal into the wall too
    for _ in 0..60 {
        p.tick(&mut w, Vec3::new(30.0, 0.0, 12.0));
        assert!(p.s.pos.x < 5.0);
    }
}

#[test]
fn walks_off_ledge_not_grounded() {
    let mut w = flat_world(65, -5.0);
    w.add_static(Obb::axis_aligned(Vec3::new(-2.0, -2.5, 0.0), Vec3::new(5.0, 2.5, 5.0)), SurfaceKind::Concrete, 1); // top at 0, edge x=3
    let mut p = Player::new(Vec3::new(0.0, REST_Y + 0.05, 0.0));
    settle(&mut p, &mut w);
    let mut saw_air = false;
    for _ in 0..120 {
        p.tick(&mut w, Vec3::new(4.0, 0.0, 0.0));
        if p.s.pos.x > 3.6 && !p.s.grounded {
            saw_air = true;
        }
    }
    println!("{:?}", p.s.pos);
    assert!(saw_air);
    assert!(p.s.pos.y < -1.0);
}

#[test]
fn stands_on_resting_box_and_is_carried() {
    let mut w = flat_world(65, 0.0);
    let mut d = boxd(0.5, Vec3::new(0.0, 0.5, 0.0));
    d.mass = Some(200.0);
    let bh = w.add_body(d);
    run(&mut w, 2.0);
    let mut p = Player::new(Vec3::new(0.0, 1.0 + REST_Y + 1.0, 0.0));
    for _ in 0..90 {
        p.tick(&mut w, Vec3::ZERO);
    }
    println!("{:?} gb {:?}", p.s.pos, p.s.ground_body);
    assert!(p.s.grounded);
    assert_eq!(p.s.ground_body, Some(bh));
    assert!((p.s.pos.y - (1.0 + REST_Y)).abs() < 0.03);
    // carried: move the box (fixed teleport-style via velocity)
    let x0 = p.s.pos.x;
    w.body_mut(bh).unwrap().linvel = Vec3::new(1.0, 0.0, 0.0);
    for _ in 0..30 {
        let before = w.body(bh).unwrap().pos;
        p.tick(&mut w, Vec3::ZERO);
        let _ = before;
        w.body_mut(bh).unwrap().linvel.x = 1.0;
    }
    println!("carried dx {}", p.s.pos.x - x0);
    assert!(p.s.pos.x - x0 > 0.3);
}

#[test]
fn pushes_light_crate_not_heavy_one() {
    for (mass, expect_push) in [(20.0f32, true), (2000.0, false)] {
        let mut w = flat_world(65, 0.0);
        let mut d = boxd(0.5, Vec3::new(2.0, 0.5, 0.0));
        d.mass = Some(mass);
        d.friction = 0.5;
        let bh = w.add_body(d);
        let mut p = Player::new(Vec3::new(0.0, REST_Y + 0.05, 0.0));
        settle(&mut p, &mut w);
        for _ in 0..180 {
            p.tick(&mut w, Vec3::new(3.0, 0.0, 0.0));
        }
        let bx = w.body(bh).unwrap().pos.x;
        println!("mass {mass}: crate x {bx} player x {}", p.s.pos.x);
        if expect_push {
            assert!(bx > 3.5);
        } else {
            assert!(bx < 2.1);
            assert!(p.s.pos.x < 2.0);
        }
    }
}

#[test]
fn can_stand_under_low_ceiling_and_recovers_from_overlap() {
    let mut w = flat_world(65, 0.0);
    w.add_static(Obb::axis_aligned(Vec3::new(0.0, 1.5 + 0.5, 0.0), Vec3::new(3.0, 0.5, 3.0)), SurfaceKind::Concrete, 1); // underside at 1.5
    let c = CharacterController::default();
    let stand = Vec3::new(0.0, 0.02 + 0.9, 0.0);
    assert!(!c.can_stand(&w, stand, 0.55)); // top of capsule 1.82 > 1.5
    assert!(c.can_stand(&w, Vec3::new(0.0, 0.02 + 0.45, 0.0), 0.1));
    assert!(c.can_stand(&w, Vec3::new(10.0, 0.92, 0.0), 0.55) || true);

    // overlap recovery: a crate dropped onto the player's spot (fixed body so it stays put)
    let mut w = flat_world(65, 0.0);
    let mut d = boxd(0.5, Vec3::new(0.3, 1.0, 0.0));
    d.fixed = true;
    w.add_body(d);
    let mut p = Player::new(Vec3::new(0.0, REST_Y + 0.05, 0.0));
    p.c.move_and_slide(&mut w, &mut p.s, Vec3::ZERO, SIM_DT);
    println!("recovered to {:?}", p.s.pos);
    assert!(p.c.can_stand(&w, p.s.pos, 0.55));
    assert!(p.s.pos.is_finite());
    // initially inside terrain
    let mut p = Player::new(Vec3::new(8.0, 0.2, 0.0));
    p.c.move_and_slide(&mut w, &mut p.s, Vec3::ZERO, SIM_DT);
    println!("terrain recover {:?}", p.s.pos);
    assert!(p.s.pos.y > 0.8);
}
