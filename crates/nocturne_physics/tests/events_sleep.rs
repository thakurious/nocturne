mod common;
use common::*;
use glam::Vec3;
use nocturne_core::SIM_DT;
use nocturne_physics::*;

#[test]
fn impact_event_then_no_spam_at_rest() {
    let mut w = flat_world(33, 0.0);
    let h = w.add_body(boxd(0.5, Vec3::new(0.0, 2.5, 0.0)));
    let mut ev = Vec::new();
    let mut first = None;
    for _ in 0..60 {
        w.step(SIM_DT);
        w.drain_contact_events(&mut ev);
        if first.is_none() && !ev.is_empty() {
            first = Some(ev[0]);
        }
        ev.clear();
    }
    let e = first.expect("impact event");
    println!("{:?}", e);
    assert!(e.rel_speed > 5.0 && e.rel_speed < 7.5, "rel_speed {}", e.rel_speed);
    assert!(e.impulse > 5.0);
    assert_eq!(e.a, ColliderRef::Body(h));
    assert_eq!(e.b, ColliderRef::Terrain);
    assert!(e.normal.y < -0.9, "normal points body -> terrain: {:?}", e.normal);
    assert_eq!(e.surface_b, nocturne_core::SurfaceKind::Concrete);
    // resting stack: silent
    let mut w = flat_world(33, 0.0);
    for i in 0..5 {
        w.add_body(boxd(0.5, Vec3::new(0.0, 0.5 + i as f32, 0.0)));
    }
    run(&mut w, 1.5);
    w.drain_contact_events(&mut ev);
    ev.clear();
    let mut late = 0;
    for _ in 0..180 {
        w.step(SIM_DT);
        w.drain_contact_events(&mut ev);
        late += ev.len();
        ev.clear();
    }
    assert_eq!(late, 0, "resting stack spammed events");
}

#[test]
fn sleepers_wake_through_contacts_and_resleep() {
    let mut w = flat_world(33, 0.0);
    let hs: Vec<_> = (0..4).map(|i| w.add_body(boxd(0.5, Vec3::new(0.0, 0.5 + i as f32, 0.0)))).collect();
    run(&mut w, 3.0);
    assert_eq!(w.stats().awake, 0);
    let step_ms_asleep = {
        w.step(SIM_DT);
        w.stats().step_ms
    };
    println!("asleep step {} ms", step_ms_asleep);
    // drop a ball on the top
    let mut d = BodyDesc::new(Shape::Sphere { radius: 0.3 }, Vec3::new(0.0, 8.0, 0.0));
    d.restitution = 0.0;
    let ball = w.add_body(d);
    let mut woke_stack = false;
    for _ in 0..120 {
        w.step(SIM_DT);
        if !w.body(hs[0]).unwrap().sleeping {
            woke_stack = true;
        }
    }
    assert!(woke_stack, "ball landing on the stack must wake it (through the contact chain)");
    run(&mut w, 4.0);
    assert!(w.body(ball).is_some());
    assert_eq!(w.stats().awake, 0, "everything sleeps again: {:?}", w.stats());
    // impulse wakes
    w.apply_impulse(hs[3], Vec3::new(50.0, 0.0, 0.0), None);
    assert!(!w.body(hs[3]).unwrap().sleeping);
    run(&mut w, 0.5);
    // body_mut wakes
    let before = w.stats().awake;
    w.body_mut(hs[0]).unwrap().linvel = Vec3::new(0.0, 5.0, 0.0);
    assert!(w.stats().awake >= before);
    assert!(!w.body(hs[0]).unwrap().sleeping);
}

#[test]
fn collision_layers_and_masks() {
    let mut w = flat_world(33, 0.0);
    let mut a = BodyDesc::new(Shape::Sphere { radius: 0.5 }, Vec3::new(0.0, 5.0, 0.0));
    a.layer = 0b10;
    a.mask = 0b10; // ghosts: collide only with other ghosts, not with the terrain (layer 1)
    let ha = w.add_body(a);
    run(&mut w, 3.0);
    assert!(w.body(ha).unwrap().pos.y < -5.0, "ghost should fall through terrain");
    let b = BodyDesc::new(Shape::Sphere { radius: 0.5 }, Vec3::new(2.0, 5.0, 0.0));
    let hb = w.add_body(b);
    run(&mut w, 3.0);
    assert!((w.body(hb).unwrap().pos.y - 0.5).abs() < 0.02);
}

#[test]
fn many_sleepers_cost_almost_nothing() {
    let (mut w, hs) = nocturne_physics::testkit::sleeping_field(1000, 50, 5);
    let st = w.stats();
    println!("field: {:?}", st);
    assert!(st.sleeping >= 900);
    let mut worst = 0.0f32;
    let mut sum = 0.0;
    for _ in 0..60 {
        w.step(SIM_DT);
        let s = w.stats().step_ms;
        worst = worst.max(s);
        sum += s;
    }
    println!("1000 sleeping + 50 awake: avg {:.3} ms worst {:.3} ms", sum / 60.0, worst);
    for h in hs {
        assert!(w.body(h).unwrap().pos.is_finite());
    }
}
