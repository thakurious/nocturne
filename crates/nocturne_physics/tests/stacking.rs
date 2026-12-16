mod common;
use common::*;
use glam::Vec3;
use nocturne_core::SIM_DT;
use nocturne_physics::*;

#[test]
fn sphere_on_flat_settles_and_sleeps() {
    let mut w = flat_world(33, 0.0);
    let mut d = BodyDesc::new(Shape::Sphere { radius: 0.5 }, Vec3::new(0.0, 3.0, 0.0));
    d.restitution = 0.0;
    let h = w.add_body(d);
    run(&mut w, 4.0);
    let b = w.body(h).unwrap();
    assert!((b.pos.y - 0.5).abs() < 0.012, "y={}", b.pos.y);
    assert!(b.sleeping);
}

#[test]
fn eight_box_stack_stands() {
    let mut w = flat_world(33, 0.0);
    let hs: Vec<_> = (0..8).map(|i| w.add_body(boxd(0.5, Vec3::new(0.0, 0.5 + i as f32 * 1.0, 0.0)))).collect();
    let mut max_tick = 0.0f32; // worst per-tick top-box motion from t=2 s on (until it sleeps)
    let mut asleep_at = None;
    let mut prev = w.body(hs[7]).unwrap().pos;
    for i in 0..(5.0 / SIM_DT) as usize {
        w.step(SIM_DT);
        let p = w.body(hs[7]).unwrap().pos;
        if i as f32 * SIM_DT > 2.0 {
            max_tick = max_tick.max((p - prev).length());
        }
        prev = p;
        if asleep_at.is_none() && w.stats().awake == 0 {
            asleep_at = Some(i as f32 * SIM_DT);
        }
    }
    let top = w.body(hs[7]).unwrap().pos;
    let drift = Vec3::new(top.x, 0.0, top.z).length();
    println!("top {:?} drift {} max tick motion after 2s {} asleep at {:?}", top, drift, max_tick, asleep_at);
    assert!(drift < 0.02, "drift {drift}");
    assert!(max_tick < 0.001, "jitter {max_tick}");
    assert!(asleep_at.is_some());
    for h in &hs {
        assert!(w.body(*h).unwrap().sleeping, "asleep");
    }
}
