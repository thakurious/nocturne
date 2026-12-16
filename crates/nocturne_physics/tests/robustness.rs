mod common;
use common::*;
use glam::{Quat, Vec3};
use nocturne_core::SIM_DT;
use nocturne_physics::*;

fn asleep_at(w: &mut PhysicsWorld, max_s: f32) -> f32 {
    let mut t = 0.0;
    while t < max_s {
        w.step(SIM_DT);
        t += SIM_DT;
        if w.stats().awake == 0 { return t; }
    }
    -1.0
}

#[test]
fn rolling_sphere_and_barrel_stop() {
    let mut w = flat_world(129, 0.0);
    let mut d = BodyDesc::new(Shape::Sphere { radius: 0.3 }, Vec3::new(-20.0, 0.3, 0.0));
    d.linvel = Vec3::new(6.0, 0.0, 0.0);
    d.angvel = Vec3::new(0.0, 0.0, -20.0);
    let hs = w.add_body(d);
    let mut d = BodyDesc::new(Shape::Capsule { radius: 0.3, half_height: 0.4 }, Vec3::new(-20.0, 0.3, 5.0));
    d.rot = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
    d.linvel = Vec3::new(6.0, 0.0, 0.0);
    let hc = w.add_body(d);
    let t = asleep_at(&mut w, 40.0);
    println!("rolling objects asleep at {t}s: sphere x {} capsule x {}", w.body(hs).unwrap().pos.x, w.body(hc).unwrap().pos.x);
    assert!(t > 0.0 && t < 30.0, "rolling bodies must come to rest and sleep");
}

#[test]
fn stack_variants() {
    // offset + rotated stack
    let mut w = flat_world(65, 0.0);
    let mut hs = vec![];
    for i in 0..8 {
        let mut d = boxd(0.5, Vec3::new(0.02 * (i % 2) as f32, 0.5 + i as f32 * 1.0 + 0.001, 0.0));
        d.rot = Quat::from_rotation_y(0.3);
        hs.push(w.add_body(d));
    }
    let t = asleep_at(&mut w, 10.0);
    let top = w.body(hs[7]).unwrap().pos;
    println!("offset rotated stack asleep at {t}, top {:?}", top);
    assert!(t > 0.0 && top.y > 7.3 && top.x.abs() < 0.3);
    // heavy on light
    let mut w = flat_world(65, 0.0);
    let mut a = boxd(0.5, Vec3::new(0.0, 0.5, 0.0));
    a.mass = Some(1.0);
    let ha = w.add_body(a);
    let mut b = boxd(0.5, Vec3::new(0.0, 1.5, 0.0));
    b.mass = Some(50.0);
    let hb = w.add_body(b);
    let _ = asleep_at(&mut w, 10.0);
    println!("50:1 a.y {} b.y {}", w.body(ha).unwrap().pos.y, w.body(hb).unwrap().pos.y);
    assert!(w.body(hb).unwrap().pos.y > 1.4 && w.body(ha).unwrap().pos.y > 0.45, "heavy box must not sink through light one");
    // 12 high tower
    let mut w = flat_world(65, 0.0);
    let hs: Vec<_> = (0..12).map(|i| w.add_body(boxd(0.5, Vec3::new(0.0, 0.5 + i as f32, 0.0)))).collect();
    let t = asleep_at(&mut w, 15.0);
    println!("12 tower asleep at {t}, top {:?}", w.body(hs[11]).unwrap().pos);
    assert!(w.body(hs[11]).unwrap().pos.y > 11.0 && w.body(hs[11]).unwrap().pos.x.abs() < 0.3);
    // wall of boxes
    let mut w = flat_world(65, 0.0);
    let mut v = vec![];
    for row in 0..6 { for i in 0..(if row % 2 == 1 { 7 } else { 8 }) {
        let x = (i as f32 - 3.5) * 1.0 + if row % 2 == 1 { 0.5 } else { 0.0 };
        v.push(w.add_body(boxd(0.5, Vec3::new(x, 0.5 + row as f32, 0.0))));
    }}
    let t = asleep_at(&mut w, 10.0);
    let mut worst = 0.0f32;
    for (i, h) in v.iter().enumerate() { let row = i / 8; let _ = row; worst = worst.max(w.body(*h).unwrap().pos.z.abs()); }
    println!("wall asleep at {t}, worst z {worst}");
    assert!(worst < 0.1 && t > 0.0);
    // box dropped on edge-overhang pile
    let mut w = flat_world(65, 0.0);
    let base = w.add_body(boxd(0.5, Vec3::new(0.0, 0.5, 0.0)));
    let mut top = boxd(0.5, Vec3::new(0.45, 1.5, 0.0));
    top.rot = Quat::from_rotation_y(0.7);
    let ht = w.add_body(top);
    let t = asleep_at(&mut w, 10.0);
    println!("overhang asleep at {t} top {:?} base {:?}", w.body(ht).unwrap().pos, w.body(base).unwrap().pos);
    assert!(t > 0.0 && w.body(ht).unwrap().pos.y > 1.4);
}
