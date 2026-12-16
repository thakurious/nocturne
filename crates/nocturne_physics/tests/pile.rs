mod common;
use glam::Vec3;
use nocturne_core::SIM_DT;
use nocturne_physics::testkit::*;
use nocturne_physics::*;
use std::time::Instant;

fn run_pile(seconds: f32, report: bool) -> (PhysicsWorld, Vec<BodyHandle>) {
    let mut w = arena_world();
    let hs = spawn_pile(&mut w, 300, 1234);
    let steps = (seconds / SIM_DT) as usize;
    let (mut act_sum, mut act_n, mut act_worst) = (0.0f64, 0usize, 0.0f64);
    let (mut rest_sum, mut rest_n, mut rest_worst) = (0.0f64, 0usize, 0.0f64);
    let mut ev = Vec::new();
    for i in 0..steps {
        let t = Instant::now();
        w.step(SIM_DT);
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        let st = w.stats();
        if st.awake * 2 > st.bodies {
            act_sum += ms;
            act_n += 1;
            act_worst = act_worst.max(ms);
        } else if st.awake == 0 || i + 120 > steps {
            rest_sum += ms;
            rest_n += 1;
            rest_worst = rest_worst.max(ms);
        }
        if i % 20 == 0 {
            for (_, b) in w.bodies() {
                assert!(b.pos.is_finite() && b.rot.is_finite() && b.linvel.is_finite(), "non-finite at step {i}");
                assert!(b.pos.y > -2.0, "fell through the floor: {:?}", b.pos);
            }
        }
        ev.clear();
        w.drain_contact_events(&mut ev);
    }
    if report {
        let st = w.stats();
        println!(
            "PILE active(>50% awake): avg {:.3} ms worst {:.3} ms over {} steps | at rest: avg {:.4} ms worst {:.4} ms over {} steps | final awake {}/{} islands {} contacts {}",
            act_sum / act_n.max(1) as f64,
            act_worst,
            act_n,
            rest_sum / rest_n.max(1) as f64,
            rest_worst,
            rest_n,
            st.awake,
            st.bodies,
            st.islands,
            st.contacts
        );
    }
    (w, hs)
}

#[test]
fn pile_of_300_settles_fast_and_stable() {
    let (w, hs) = run_pile(14.0, true);
    let st = w.stats();
    let pen = w.max_penetration();
    println!("max penetration {pen} m, awake {} / {}", st.awake, st.bodies);
    assert!(pen < 0.03, "penetration {pen}");
    assert!(st.sleeping * 10 >= st.bodies * 8, "most bodies asleep: {}/{}", st.sleeping, st.bodies);
    for h in hs {
        let b = w.body(h).unwrap();
        assert!(b.pos.x.abs() < 11.0 && b.pos.z.abs() < 11.0, "escaped the arena {:?}", b.pos);
    }
    let _ = Vec3::ZERO;
}

#[test]
fn pile_is_bitwise_deterministic() {
    let (a, _) = run_pile(4.0, false);
    let (b, _) = run_pile(4.0, false);
    assert_eq!(state_hash(&a), state_hash(&b));
    assert_ne!(state_hash(&a), 0);
}
