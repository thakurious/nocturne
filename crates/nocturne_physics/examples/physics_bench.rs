//! Physics benchmark. Prints one JSON object.
//!   nice -n 10 cargo run --release -p nocturne_physics --example physics_bench
//! Scenario A: 300 mixed bodies dropped into a walled arena on bumpy terrain (active phase -> asleep).
//! Scenario B: 1,000 sleeping boxes + 50 awake spheres bouncing around them.
//! Timings are wall-clock per `PhysicsWorld::step` (stats only; the simulation itself never reads a clock).

use nocturne_core::SIM_DT;
use nocturne_physics::testkit::*;
use std::time::Instant;

#[derive(Default)]
struct Acc {
    sum: f64,
    n: usize,
    worst: f64,
    samples: Vec<f64>,
}
impl Acc {
    fn add(&mut self, ms: f64) {
        self.sum += ms;
        self.n += 1;
        self.worst = self.worst.max(ms);
        self.samples.push(ms);
    }
    fn json(&mut self) -> String {
        self.samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let p = |q: f64| self.samples.get(((self.samples.len() as f64 - 1.0) * q) as usize).copied().unwrap_or(0.0);
        format!(
            "{{\"steps\":{},\"avg_ms\":{:.4},\"p50_ms\":{:.4},\"p95_ms\":{:.4},\"worst_ms\":{:.4}}}",
            self.n,
            self.sum / self.n.max(1) as f64,
            p(0.5),
            p(0.95),
            self.worst
        )
    }
}

fn main() {
    // A: pile
    let mut w = arena_world();
    spawn_pile(&mut w, 300, 1234);
    let (mut active, mut rest, mut all) = (Acc::default(), Acc::default(), Acc::default());
    let mut awake_trace = Vec::new();
    for i in 0..(14.0 / SIM_DT) as usize {
        let t = Instant::now();
        w.step(SIM_DT);
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        all.add(ms);
        let st = w.stats();
        if st.awake * 2 > st.bodies {
            active.add(ms);
        } else if st.awake * 20 < st.bodies {
            rest.add(ms);
        }
        if i % 120 == 0 {
            awake_trace.push(st.awake);
        }
    }
    let st = w.stats();
    let pile = format!(
        "{{\"bodies\":300,\"active_phase_gt50pct_awake\":{},\"rest_phase_lt5pct_awake\":{},\"all\":{},\"awake_every_2s\":{:?},\"final_awake\":{},\"max_penetration_m\":{:.4},\"hash\":\"{:016x}\"}}",
        active.json(),
        rest.json(),
        all.json(),
        awake_trace,
        st.awake,
        w.max_penetration(),
        state_hash(&w)
    );

    // B: 1000 sleeping + 50 awake
    let (mut w, _) = sleeping_field(1000, 50, 5);
    let st0 = w.stats();
    let mut b = Acc::default();
    for _ in 0..180 {
        let t = Instant::now();
        w.step(SIM_DT);
        b.add(t.elapsed().as_secs_f64() * 1000.0);
    }
    let st1 = w.stats();
    let field = format!(
        "{{\"sleeping_at_start\":{},\"awake_at_start\":{},\"awake_at_end\":{},\"first_3s\":{}}}",
        st0.sleeping,
        st0.awake,
        st1.awake,
        b.json()
    );
    println!("{{\"pile_300\":{},\"sleeping_1000_awake_50\":{}}}", pile, field);
}
