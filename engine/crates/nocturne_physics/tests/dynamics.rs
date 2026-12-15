mod common;
use common::*;
use glam::{Quat, Vec3};
use nocturne_core::{Heightfield, Obb, SurfaceKind, SIM_DT};
use nocturne_physics::*;

#[test]
fn sphere_in_v_valley_settles_at_analytic_height_and_sleeps() {
    // terrain y = 0.5*|x| (26.6 degree V). A sphere of radius r rests where it touches both planes:
    // centre height = r / cos(atan(0.5)).
    let mut w = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    let n = 65;
    let mut hf = Heightfield::new_flat(n, n, 1.0, Vec3::new(-32.0, 0.0, -32.0));
    for iz in 0..n {
        for ix in 0..n {
            hf.heights[iz * n + ix] = 0.5 * (ix as f32 - 32.0).abs();
        }
    }
    w.set_heightfield(hf, SurfaceKind::Concrete);
    let r = 0.4;
    let mut d = BodyDesc::new(Shape::Sphere { radius: r }, Vec3::new(2.5, 4.0, 0.0));
    d.restitution = 0.0;
    let h = w.add_body(d);
    run(&mut w, 12.0);
    let b = w.body(h).unwrap();
    let expect = r / (0.5f32.atan()).cos();
    println!("pos {:?} expect y {} sleeping {}", b.pos, expect, b.sleeping);
    assert!((b.pos.y - expect).abs() < 0.015, "y {} vs {}", b.pos.y, expect);
    assert!(b.pos.x.abs() < 0.1);
    assert!(b.sleeping);
}

#[test]
fn pyramid_of_15_stands() {
    let mut w = flat_world(33, 0.0);
    let mut hs = vec![];
    for row in 0..5 {
        let n = 5 - row;
        for i in 0..n {
            let x = (i as f32 - (n as f32 - 1.0) * 0.5) * 1.0;
            hs.push(w.add_body(boxd(0.5, Vec3::new(x, 0.5 + row as f32, 0.0))));
        }
    }
    let start: Vec<Vec3> = hs.iter().map(|h| w.body(*h).unwrap().pos).collect();
    run(&mut w, 5.0);
    let mut worst = 0.0f32;
    for (h, s) in hs.iter().zip(start) {
        worst = worst.max((w.body(*h).unwrap().pos - s).length());
    }
    println!("pyramid worst displacement {worst}");
    assert!(worst < 0.1);
}

fn ramp_test(friction: f32) -> f32 {
    let mut w = flat_world(65, -30.0);
    let th = 30f32.to_radians();
    let rot = Quat::from_rotation_z(th);
    w.add_static(Obb::new(Vec3::ZERO, Vec3::new(10.0, 0.5, 5.0), rot), SurfaceKind::Concrete, 1);
    let n = rot * Vec3::Y;
    let mut d = boxd(0.5, n * 1.0 + Vec3::ZERO);
    d.rot = rot;
    d.friction = friction;
    let start = d.pos;
    let h = w.add_body(d);
    run(&mut w, 3.0);
    (w.body(h).unwrap().pos - start).length()
}

#[test]
fn ramp_friction_slides_or_holds() {
    let slid = ramp_test(0.2);
    let held = ramp_test(0.9);
    println!("slid {slid} held {held}");
    assert!(slid > 1.5);
    assert!(held < 0.05);
}

#[test]
fn restitution_bounce_height() {
    let mut w = flat_world(33, 0.0);
    let mut d = BodyDesc::new(Shape::Sphere { radius: 0.25 }, Vec3::new(0.0, 3.25, 0.0));
    d.restitution = 0.6;
    let h = w.add_body(d);
    let mut seen_bounce = false;
    let mut peak = 0.0f32;
    let mut prev_vy = 0.0;
    for _ in 0..240 {
        w.step(SIM_DT);
        let b = w.body(h).unwrap();
        if b.linvel.y > 0.5 {
            seen_bounce = true;
        }
        if seen_bounce {
            peak = peak.max(b.pos.y);
            if prev_vy > 0.0 && b.linvel.y <= 0.0 {
                break;
            }
        }
        prev_vy = b.linvel.y;
    }
    let bounce = peak - 0.25;
    let expect = 0.36 * 3.0;
    println!("bounce {bounce} expect {expect}");
    assert!((bounce - expect).abs() < expect * 0.15);
}

#[test]
fn ccd_sphere_does_not_tunnel_wall_or_terrain() {
    let mut w = flat_world(129, 0.0);
    w.add_static(Obb::axis_aligned(Vec3::new(10.0, 2.0, 0.0), Vec3::new(0.1, 2.0, 5.0)), SurfaceKind::Concrete, 7);
    for ccd in [true, false] {
        let mut d = BodyDesc::new(Shape::Sphere { radius: 0.05 }, Vec3::new(0.0, 2.0, 0.0));
        d.linvel = Vec3::new(80.0, 0.0, 0.0);
        d.gravity_scale = 0.0;
        d.ccd = ccd;
        d.restitution = 0.3;
        let h = w.add_body(d);
        let mut maxx = f32::MIN;
        for _ in 0..60 {
            w.step(SIM_DT);
            maxx = maxx.max(w.body(h).unwrap().pos.x);
        }
        println!("ccd={ccd} maxx {maxx}");
        assert!(maxx < 10.0, "tunnelled (ccd={ccd})");
        w.remove_body(h);
        // straight down onto terrain
        let mut d = BodyDesc::new(Shape::Sphere { radius: 0.05 }, Vec3::new(-20.0, 30.0, 0.0));
        d.linvel = Vec3::new(0.0, -80.0, 0.0);
        d.ccd = ccd;
        let h = w.add_body(d);
        let mut miny = f32::MAX;
        for _ in 0..60 {
            w.step(SIM_DT);
            miny = miny.min(w.body(h).unwrap().pos.y);
        }
        println!("ccd={ccd} miny {miny}");
        assert!(miny > -0.01, "fell through terrain (ccd={ccd})");
        w.remove_body(h);
    }
}

#[test]
fn explosion_scatters_stack_and_wakes_sleepers() {
    let mut w = flat_world(65, 0.0);
    let hs: Vec<_> = (0..5).map(|i| w.add_body(boxd(0.5, Vec3::new(0.0, 0.5 + i as f32, 0.0)))).collect();
    let far = w.add_body(boxd(0.5, Vec3::new(30.0, 0.5, 0.0)));
    run(&mut w, 3.0);
    assert!(hs.iter().all(|h| w.body(*h).unwrap().sleeping));
    let affected = w.apply_radial_impulse(Vec3::new(2.0, 0.5, 0.0), 8.0, 4000.0);
    println!("affected {}", affected.len());
    assert_eq!(affected.len(), 5);
    assert!(affected.iter().all(|(_, f)| *f > 0.0 && *f <= 1.0));
    assert!(affected.iter().all(|(h, _)| *h != far));
    assert!(hs.iter().all(|h| !w.body(*h).unwrap().sleeping));
    // nearest box gets the largest falloff
    let f0 = affected.iter().find(|(h, _)| *h == hs[0]).unwrap().1;
    let f4 = affected.iter().find(|(h, _)| *h == hs[4]).unwrap().1;
    assert!(f0 > f4);
    run(&mut w, 1.0);
    let top = w.body(hs[4]).unwrap().pos;
    assert!(top.x < -1.0 || top.y < 3.0, "stack scattered: {:?}", top);
    assert!(w.body(far).unwrap().sleeping);
}

#[test]
fn removing_bodies_midgame_is_safe() {
    let mut w = flat_world(33, 0.0);
    let hs: Vec<_> = (0..6).map(|i| w.add_body(boxd(0.5, Vec3::new(0.0, 0.5 + i as f32, 0.0)))).collect();
    run(&mut w, 3.0);
    w.remove_body(hs[2]);
    assert!(w.body(hs[2]).is_none());
    w.step(SIM_DT);
    let nh = w.add_body(boxd(0.5, Vec3::new(5.0, 2.0, 0.0)));
    assert_ne!(nh, hs[2]);
    run(&mut w, 2.0);
    assert!(!w.body(hs[3]).unwrap().sleeping || w.body(hs[3]).unwrap().pos.y < 3.4);
    w.remove_body(hs[2]); // stale handle: no-op
}
