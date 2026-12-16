use glam::{Vec2, Vec3};
use nocturne_ai::steering::*;

const DT: f32 = 1.0 / 60.0;

#[test]
fn arrive_stops_without_oscillating() {
    for start_speed in [0.0f32, 5.0] {
        let mut v = Vehicle2::new(Vec2::new(0.0, 0.0), 6.0, 12.0);
        v.vel = Vec2::new(start_speed, 0.0);
        let target = Vec2::new(30.0, 0.0);
        let mut max_x = 0.0f32;
        let mut reversed = false;
        let mut t = 0.0;
        for _ in 0..60 * 20 {
            let d = arrive(v.pos, target, v.max_speed, v.max_accel, DT);
            v.step(d, DT);
            t += DT;
            max_x = max_x.max(v.pos.x);
            if v.vel.x < -0.15 {
                reversed = true;
            }
        }
        println!("arrive from v0={start_speed}: final {:.4} (overshoot {:.4}), speed {:.5}, t={t}", v.pos.x, max_x - 30.0, v.vel.length());
        assert!((v.pos.x - 30.0).abs() < 0.05);
        assert!(v.vel.length() < 0.01);
        assert!(max_x - 30.0 < 0.01, "overshoot {}", max_x - 30.0);
        assert!(!reversed, "velocity must never reverse (oscillation)");
    }
}

#[test]
fn pursue_intercepts_faster_than_seek() {
    let run = |use_pursue: bool| {
        let mut chaser = Vehicle2::new(Vec2::ZERO, 8.0, 40.0);
        let mut target_pos = Vec2::new(30.0, 0.0);
        let tvel = Vec2::new(0.0, 5.0);
        let mut t = 0.0;
        while t < 30.0 {
            let d = if use_pursue { pursue(chaser.pos, chaser.max_speed, target_pos, tvel) } else { seek(chaser.pos, target_pos, chaser.max_speed) };
            chaser.step(d, DT);
            target_pos += tvel * DT;
            t += DT;
            if (chaser.pos - target_pos).length() < 0.5 {
                return Some(t);
            }
        }
        None
    };
    let (tp, ts) = (run(true).expect("pursue catches"), run(false));
    println!("pursue {tp:.2}s vs seek {ts:?}");
    assert!(ts.map_or(true, |ts| tp < ts * 0.85));
    // closed-form intercept sanity: stationary target
    let t = intercept_time(Vec2::ZERO, 5.0, Vec2::new(10.0, 0.0), Vec2::ZERO).unwrap();
    assert!((t - 2.0).abs() < 1e-4);
    assert!(intercept_time(Vec2::ZERO, 1.0, Vec2::new(10.0, 0.0), Vec2::new(2.0, 0.0)).is_none());
}

fn orca_sim(agents: &mut Vec<OrcaAgent>, goals: &[Vec2], params: OrcaParams, max_t: f32) -> (f32, f32, bool, f32) {
    let mut orca = Orca::new(params);
    let mut out = Vec::new();
    let mut min_ratio = f32::INFINITY;
    let mut t = 0.0;
    let mut all_arrived_at = f32::NAN;
    while t < max_t {
        for (a, g) in agents.iter_mut().zip(goals) {
            let d = *g - a.pos;
            let dist = d.length();
            a.pref_vel = if dist > 1e-3 { d / dist * a.max_speed.min(dist / 0.5) } else { Vec2::ZERO };
        }
        orca.compute(agents, &mut out);
        for (a, v) in agents.iter_mut().zip(&out) {
            a.vel = *v;
            a.pos += *v * DT;
        }
        t += DT;
        for i in 0..agents.len() {
            for j in i + 1..agents.len() {
                let r = (agents[i].pos - agents[j].pos).length() / (agents[i].radius + agents[j].radius);
                min_ratio = min_ratio.min(r);
            }
        }
        if agents.iter().zip(goals).all(|(a, g)| (a.pos - *g).length() < 0.3) {
            all_arrived_at = t;
            break;
        }
    }
    let arrived = agents.iter().zip(goals).all(|(a, g)| (a.pos - *g).length() < 0.3);
    (min_ratio, all_arrived_at, arrived, t)
}

#[test]
fn orca_head_on_pair_passes_without_overlap() {
    let r = 0.5;
    let mut agents = vec![
        OrcaAgent::new(Vec2::new(-10.0, 0.0), Vec2::ZERO, r, 1.5, Vec2::ZERO),
        OrcaAgent::new(Vec2::new(10.0, 0.0), Vec2::ZERO, r, 1.5, Vec2::ZERO),
    ];
    let goals = [Vec2::new(10.0, 0.0), Vec2::new(-10.0, 0.0)];
    let (min_ratio, at, arrived, _) = orca_sim(&mut agents, &goals, OrcaParams::default(), 40.0);
    println!("head-on: min dist ratio {min_ratio:.3} (1.0 = touching), arrived at {at:.1}s");
    assert!(arrived);
    assert!(min_ratio >= 1.0 - 1e-3, "agents overlapped: {min_ratio}");
}

#[test]
fn orca_24_agents_swap_across_circle() {
    let n = 24;
    let (r, radius) = (0.4, 10.0);
    let mut agents = Vec::new();
    let mut goals = Vec::new();
    for i in 0..n {
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        let p = Vec2::new(a.cos(), a.sin()) * radius;
        agents.push(OrcaAgent::new(p, Vec2::ZERO, r, 1.4, Vec2::ZERO));
        goals.push(-p);
    }
    let params = OrcaParams { time_horizon: 2.5, neighbor_dist: 8.0, max_neighbors: 16, dt: DT, ..Default::default() };
    let (min_ratio, at, arrived, t) = orca_sim(&mut agents, &goals, params, 60.0);
    println!("circle swap: all arrived={arrived} at {at:.1}s (limit {t:.0}s), min pair distance = {:.3} x (2r)", min_ratio);
    assert!(arrived, "deadlock / timeout");
    assert!(min_ratio >= 0.95, "min pair distance ratio {min_ratio}");
}

#[test]
fn orca_is_deterministic_and_respects_static_agents() {
    let mk = || {
        let mut v = vec![OrcaAgent::new(Vec2::new(-6.0, 0.0), Vec2::ZERO, 0.4, 1.5, Vec2::ZERO)];
        let mut pillar = OrcaAgent::new(Vec2::new(0.0, 0.05), Vec2::ZERO, 0.6, 0.0, Vec2::ZERO);
        pillar.is_static = true;
        v.push(pillar);
        v
    };
    let goals = [Vec2::new(6.0, 0.0), Vec2::new(0.0, 0.05)];
    let mut a = mk();
    let mut b = mk();
    let ra = orca_sim(&mut a, &goals, OrcaParams::default(), 20.0);
    let rb = orca_sim(&mut b, &goals, OrcaParams::default(), 20.0);
    assert_eq!(a[0].pos, b[0].pos);
    assert_eq!(ra.0, rb.0);
    assert!(ra.0 >= 0.999, "walked through the pillar: {}", ra.0);
    assert!(ra.2, "walker reaches goal around the pillar");
}

#[test]
fn orca_scales() {
    // 400 agents random: just make sure it runs and no NaNs; timing printed
    let mut rng = nocturne_core::Rng::new(1);
    let mut agents: Vec<OrcaAgent> = (0..400)
        .map(|_| {
            let p = Vec2::new(rng.range(-60.0, 60.0), rng.range(-60.0, 60.0));
            OrcaAgent::new(p, Vec2::ZERO, 0.4, 1.5, -p.normalize_or_zero() * 1.4)
        })
        .collect();
    let mut orca = Orca::new(OrcaParams::default());
    let mut out = Vec::new();
    let t = std::time::Instant::now();
    for _ in 0..20 {
        orca.compute(&agents, &mut out);
        for (a, v) in agents.iter_mut().zip(&out) {
            a.vel = *v;
            a.pos += *v * DT;
        }
    }
    println!("ORCA 400 agents: {:.3} ms/step", t.elapsed().as_secs_f64() * 1e3 / 20.0);
    assert!(out.iter().all(|v| v.is_finite()));
}

#[test]
fn drone_orbit_keeps_range_inside_band() {
    let params = StrafeParams { min_range: 9.0, max_range: 14.0, speed: 5.0, ..Default::default() };
    let target = Vec3::new(3.0, 1.0, -2.0);
    let mut drone = Vehicle3::new(Vec3::new(30.0, 5.0, -2.0), 6.0, 10.0).with_turn_rate(3.0);
    let mut strafe = Strafe::new(11);
    let (mut lo, mut hi) = (f32::INFINITY, 0.0f32);
    let mut reversals = 0;
    let mut last_dir = strafe.dir;
    for i in 0..60 * 60 {
        let h = strafe.desired(drone.pos, target, &params, DT);
        let vy = hover_altitude(drone.pos.y, 5.0, 2.0, 3.0);
        drone.step(Vec3::new(h.x, vy, h.z), DT);
        if strafe.dir != last_dir {
            reversals += 1;
            last_dir = strafe.dir;
        }
        if i > 60 * 10 {
            let d = Vec3::new(drone.pos.x - target.x, 0.0, drone.pos.z - target.z).length();
            lo = lo.min(d);
            hi = hi.max(d);
        }
    }
    println!("orbit range after settling: [{lo:.2}, {hi:.2}] for band [9, 14]; {reversals} reversals; altitude {:.2}", drone.pos.y);
    assert!(lo >= 8.0 && hi <= 15.0, "range left the band: {lo}..{hi}");
    assert!(reversals >= 3);
    assert!((drone.pos.y - 5.0).abs() < 0.3);
}

/// Vertical wall at x = 10, spanning z in [-5, 5].
fn wall_probe(origin: Vec3, dir: Vec3, dist: f32) -> Option<(f32, Vec3)> {
    if dir.x.abs() < 1e-6 {
        return None;
    }
    let t = (10.0 - origin.x) / dir.x;
    if t < 0.0 || t > dist {
        return None;
    }
    let z = origin.z + dir.z * t;
    if z.abs() > 5.0 {
        return None;
    }
    Some((t, Vec3::new(-dir.x.signum(), 0.0, 0.0)))
}

#[test]
fn whiskers_steer_around_a_wall_within_probe_budget() {
    for budget in [5usize, 2] {
        let mut v = Vehicle2::new(Vec2::new(0.0, 0.0), 4.0, 12.0);
        let goal = Vec2::new(20.0, 0.0);
        let mut wh = Whiskers::new(WhiskerParams { budget, ..Default::default() });
        let mut arb = Arbiter::<Vec2>::new();
        let mut penetrated = false;
        let mut reached = None;
        let mut max_probes = 0;
        for i in 0..60 * 40 {
            let heading = Vec3::new(goal.x - v.pos.x, 0.0, goal.y - v.pos.y);
            let a = wh.update(Vec3::new(v.pos.x, 0.5, v.pos.y), heading, DT, &mut wall_probe);
            max_probes = max_probes.max(wh.probes_used);
            arb.add(2, 1.0, Vec2::new(a.x, a.z) * v.max_speed);
            arb.add(1, 1.0, seek(v.pos, goal, v.max_speed));
            v.step(arb.resolve(v.max_speed), DT);
            if (v.pos.x - 10.0).abs() < 0.15 && v.pos.y.abs() < 5.0 {
                penetrated = true;
            }
            if v.pos.x > 12.0 && reached.is_none() {
                reached = Some(i as f32 * DT);
            }
        }
        println!("whiskers budget {budget}: passed wall at {:?} s, penetrated={penetrated}, max probes/tick {max_probes}", reached);
        assert!(!penetrated);
        assert!(reached.is_some(), "never got around the wall (budget {budget})");
        assert!(max_probes <= budget);
    }
}

#[test]
fn predictive_avoid_steers_drones_apart_in_3d() {
    // two drones head-on at the same altitude, tiny lateral offset
    let mut a = Vehicle3::new(Vec3::new(-15.0, 5.0, 0.0), 5.0, 10.0);
    let mut b = Vehicle3::new(Vec3::new(15.0, 5.0, 0.2), 5.0, 10.0);
    let mut min_d = f32::INFINITY;
    for _ in 0..60 * 12 {
        let na = [Neighbor { pos: b.pos, vel: b.vel, radius: 0.7 }];
        let nb = [Neighbor { pos: a.pos, vel: a.vel, radius: 0.7 }];
        let mut arb_a = Arbiter::<Vec3>::new();
        arb_a.add(2, 1.0, predictive_avoid(a.pos, a.vel, 1.1, &na, 3.0, 5.0));
        arb_a.add(1, 1.0, seek(a.pos, Vec3::new(15.0, 5.0, 0.0), 5.0));
        let mut arb_b = Arbiter::<Vec3>::new();
        arb_b.add(2, 1.0, predictive_avoid(b.pos, b.vel, 1.1, &nb, 3.0, 5.0));
        arb_b.add(1, 1.0, seek(b.pos, Vec3::new(-15.0, 5.0, 0.0), 5.0));
        a.step(arb_a.resolve(5.0), DT);
        b.step(arb_b.resolve(5.0), DT);
        min_d = min_d.min((a.pos - b.pos).length());
    }
    println!("predictive avoid: min separation {min_d:.2} (sum radii 1.4)");
    assert!(min_d > 1.5, "drones collided: {min_d}");
    assert!(a.pos.x > 5.0 && b.pos.x < -5.0, "both still make progress");
}

#[test]
fn wander_is_smooth_and_seeded() {
    let run = |seed| {
        let mut w = Wander::new(seed);
        let mut dir = Vec2::X;
        let mut out = Vec::new();
        for _ in 0..600 {
            let d = w.desired2(dir, DT, 2.0);
            dir = d.normalize();
            out.push(d);
        }
        out
    };
    let a = run(7);
    assert_eq!(a, run(7));
    assert_ne!(a, run(8));
    let max_turn = a.windows(2).map(|w| w[0].normalize().dot(w[1].normalize()).clamp(-1.0, 1.0).acos()).fold(0.0f32, f32::max);
    assert!(max_turn < 1.5 * DT * 1.05, "wander heading changes smoothly, max step {max_turn}");
}

#[test]
fn flocking_helpers_and_arbiter_budget() {
    let me = Vec2::ZERO;
    let nb = [Vec2::new(0.5, 0.0), Vec2::new(-0.2, 0.1)];
    let sep = separation(me, nb.iter().copied(), 2.0, 3.0);
    assert!(sep.x < 0.0 || sep.length() > 0.0);
    assert!(sep.length() <= 3.0 + 1e-4);
    assert!(cohesion(me, [Vec2::new(10.0, 0.0), Vec2::new(10.0, 2.0)].into_iter(), 2.0).x > 1.5);
    assert!((alignment([Vec2::new(0.0, 1.0), Vec2::new(0.0, 3.0)].into_iter(), 2.0) - Vec2::new(0.0, 2.0)).length() < 1e-5);
    // priority budget: a full-speed high priority request starves the low one
    let mut arb = Arbiter::<Vec2>::new();
    arb.add(5, 1.0, Vec2::new(0.0, 4.0));
    arb.add(1, 1.0, Vec2::new(4.0, 0.0));
    let v = arb.resolve(4.0);
    assert!((v - Vec2::new(0.0, 4.0)).length() < 1e-4);
    // same priority: weighted average
    arb.add(1, 3.0, Vec2::new(4.0, 0.0));
    arb.add(1, 1.0, Vec2::new(0.0, 4.0));
    let v = arb.resolve(4.0);
    assert!((v - Vec2::new(3.0, 1.0)).length() < 1e-4);
}

#[test]
fn determinism_same_seed_same_outputs() {
    let run = || {
        let mut s = Strafe::new(99);
        let mut w = Wander::new(5);
        let mut d = Vehicle3::new(Vec3::new(20.0, 4.0, 0.0), 6.0, 9.0);
        for _ in 0..600 {
            let h = s.desired(d.pos, Vec3::ZERO, &StrafeParams::default(), DT) + w.desired3(d.vel, DT, 1.0);
            d.step(h, DT);
        }
        d.pos
    };
    assert_eq!(run(), run());
}
