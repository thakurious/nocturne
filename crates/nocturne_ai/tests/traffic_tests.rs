//! Deterministic tests for the engine-generic AI traffic simulation: a 3x3 km 100-agent grid
//! stress test, signals, obstacles, bubble recycling, determinism and spatial audio budgeting.

use glam::{Vec2, Vec3};
use nocturne_ai::{
    SignalColor, SignalPhase, TrafficConfig, TrafficLane, TrafficNetwork, TrafficNode,
    TrafficObstacle, TrafficSim, TrafficVehicleSpec,
};
use std::collections::HashMap;
use std::time::Instant;

const DT: f32 = 1.0 / 60.0;

fn class_specs() -> Vec<TrafficVehicleSpec> {
    vec![
        TrafficVehicleSpec {
            class_id: 0,
            length_m: 4.6,
            width_m: 1.85,
            max_speed_mps: 30.0,
            max_accel_mps2: 2.5,
            comfortable_decel_mps2: 3.4,
            min_gap_m: 2.0,
            time_headway_s: 1.35,
            wheel_radius_m: 0.33,
        },
        TrafficVehicleSpec {
            class_id: 1,
            length_m: 4.7,
            width_m: 1.85,
            max_speed_mps: 27.0,
            max_accel_mps2: 2.2,
            comfortable_decel_mps2: 3.2,
            min_gap_m: 2.0,
            time_headway_s: 1.45,
            wheel_radius_m: 0.32,
        },
        TrafficVehicleSpec {
            class_id: 2,
            length_m: 4.9,
            width_m: 2.0,
            max_speed_mps: 28.0,
            max_accel_mps2: 2.1,
            comfortable_decel_mps2: 3.1,
            min_gap_m: 2.2,
            time_headway_s: 1.5,
            wheel_radius_m: 0.36,
        },
        TrafficVehicleSpec {
            class_id: 3,
            length_m: 6.0,
            width_m: 2.2,
            max_speed_mps: 24.0,
            max_accel_mps2: 1.7,
            comfortable_decel_mps2: 2.9,
            min_gap_m: 2.4,
            time_headway_s: 1.6,
            wheel_radius_m: 0.36,
        },
        TrafficVehicleSpec {
            class_id: 4,
            length_m: 10.5,
            width_m: 2.5,
            max_speed_mps: 22.0,
            max_accel_mps2: 1.2,
            comfortable_decel_mps2: 2.4,
            min_gap_m: 2.8,
            time_headway_s: 1.8,
            wheel_radius_m: 0.52,
        },
    ]
}

fn build_grid_3km() -> TrafficNetwork {
    let cells = 13usize;
    let spacing = 250.0f32;
    let start = -1500.0f32;
    let off = 2.0f32;
    let nid = |r: usize, c: usize| -> u32 { (r * cells + c) as u32 };
    let npos = |r: usize, c: usize| -> Vec3 {
        Vec3::new(start + c as f32 * spacing, 0.0, start + r as f32 * spacing)
    };
    let mut nodes = Vec::with_capacity(cells * cells);
    for r in 0..cells {
        for c in 0..cells {
            nodes.push(TrafficNode {
                id: nid(r, c),
                pos: npos(r, c),
                is_signalized: true,
                is_roundabout: false,
            });
        }
    }
    struct RawLane {
        from: u32,
        to: u32,
        pts: Vec<Vec3>,
        next_target: Option<(u32, u32)>,
    }
    let mut raw: Vec<RawLane> = Vec::new();
    for r in 0..cells {
        for c in 0..cells - 1 {
            let a = nid(r, c);
            let b = nid(r, c + 1);
            let za = npos(r, c).z + off;
            let zb = npos(r, c + 1).z + off;
            raw.push(RawLane {
                from: a,
                to: b,
                pts: vec![Vec3::new(npos(r, c).x, 0.0, za), Vec3::new(npos(r, c + 1).x, 0.0, zb)],
                next_target: if c + 2 < cells { Some((b, nid(r, c + 2))) } else { None },
            });
            let z2 = npos(r, c).z - off;
            raw.push(RawLane {
                from: b,
                to: a,
                pts: vec![Vec3::new(npos(r, c + 1).x, 0.0, z2), Vec3::new(npos(r, c).x, 0.0, z2)],
                next_target: if c > 0 { Some((a, nid(r, c - 1))) } else { None },
            });
        }
    }
    for c in 0..cells {
        for r in 0..cells - 1 {
            let a = nid(r, c);
            let b = nid(r + 1, c);
            // +Z travel keeps right-hand lane on -X offset.
            let xa = npos(r, c).x - off;
            raw.push(RawLane {
                from: a,
                to: b,
                pts: vec![Vec3::new(xa, 0.0, npos(r, c).z), Vec3::new(xa, 0.0, npos(r + 1, c).z)],
                next_target: if r + 2 < cells { Some((b, nid(r + 2, c))) } else { None },
            });
            let xb = npos(r, c).x + off;
            raw.push(RawLane {
                from: b,
                to: a,
                pts: vec![Vec3::new(xb, 0.0, npos(r + 1, c).z), Vec3::new(xb, 0.0, npos(r, c).z)],
                next_target: if r > 0 { Some((a, nid(r - 1, c))) } else { None },
            });
        }
    }
    let mut map: HashMap<(u32, u32), u32> = HashMap::new();
    for (i, l) in raw.iter().enumerate() {
        map.insert((l.from, l.to), i as u32);
    }
    let mut lanes = Vec::with_capacity(raw.len());
    for (i, l) in raw.iter().enumerate() {
        let mut next_lanes = Vec::new();
        if let Some(key) = l.next_target {
            if let Some(&nid) = map.get(&key) {
                next_lanes.push(nid);
            }
        }
        lanes.push(TrafficLane {
            id: i as u32,
            from_node: l.from,
            to_node: l.to,
            speed_limit_mps: 14.0,
            width_m: 2.6,
            waypoints: l.pts.clone(),
            next_lanes,
        });
    }
    TrafficNetwork::from_nodes_and_lanes(nodes, lanes)
}

fn build_single_lane_network(lane_length: f32, signalized_end: bool) -> TrafficNetwork {
    let nodes = vec![
        TrafficNode { id: 1, pos: Vec3::new(0.0, 0.0, 0.0), is_signalized: false, is_roundabout: false },
        TrafficNode {
            id: 2,
            pos: Vec3::new(lane_length, 0.0, 0.0),
            is_signalized: signalized_end,
            is_roundabout: false,
        },
        TrafficNode {
            id: 3,
            pos: Vec3::new(lane_length + 400.0, 0.0, 0.0),
            is_signalized: false,
            is_roundabout: false,
        },
    ];
    let lanes = vec![
        TrafficLane {
            id: 10,
            from_node: 1,
            to_node: 2,
            speed_limit_mps: 16.0,
            width_m: 2.4,
            waypoints: vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(lane_length, 0.0, 0.0)],
            next_lanes: vec![11],
        },
        TrafficLane {
            id: 11,
            from_node: 2,
            to_node: 3,
            speed_limit_mps: 16.0,
            width_m: 2.4,
            waypoints: vec![Vec3::new(lane_length, 0.0, 0.0), Vec3::new(lane_length + 400.0, 0.0, 0.0)],
            next_lanes: vec![],
        },
    ];
    TrafficNetwork::from_nodes_and_lanes(nodes, lanes)
}

fn spec_for(class_id: u16) -> TrafficVehicleSpec {
    *class_specs()
        .iter()
        .find(|s| s.class_id == class_id)
        .expect("known class")
}

fn assert_agents_finite(sim: &TrafficSim) {
    for a in sim.agents() {
        assert!(a.pos.is_finite(), "agent {} pos non-finite", a.id);
        assert!(a.forward.is_finite(), "agent {} forward non-finite", a.id);
        assert!(a.yaw.is_finite() && a.steer_rad.is_finite() && a.wheel_spin_rad.is_finite());
        assert!(a.speed_mps.is_finite() && a.speed_mps >= 0.0);
        assert!(a.accel_mps2.is_finite());
        assert!(a.dist_m.is_finite());
        assert!(a.body_pitch_rad.is_finite() && a.body_roll_rad.is_finite());
    }
}

fn assert_no_overlaps(sim: &TrafficSim) {
    let agents = sim.agents();
    for i in 0..agents.len() {
        for j in i + 1..agents.len() {
            let a = &agents[i];
            let b = &agents[j];
            let sa = spec_for(a.class_id);
            let sb = spec_for(b.class_id);
            if a.lane_id == b.lane_id {
                let gap = (a.dist_m - b.dist_m).abs() - (sa.length_m + sb.length_m) * 0.5;
                assert!(
                    gap > -0.35,
                    "same-lane overlap lane {} agents {} / {}: gap {gap:.3}",
                    a.lane_id,
                    a.id,
                    b.id
                );
            }
            // Conservative AABB overlap check from heading (lanes are axis-aligned in this grid).
            let hx_a = a.forward.x.abs() * sa.length_m * 0.5 + a.forward.z.abs() * sa.width_m * 0.5;
            let hz_a = a.forward.z.abs() * sa.length_m * 0.5 + a.forward.x.abs() * sa.width_m * 0.5;
            let hx_b = b.forward.x.abs() * sb.length_m * 0.5 + b.forward.z.abs() * sb.width_m * 0.5;
            let hz_b = b.forward.z.abs() * sb.length_m * 0.5 + b.forward.x.abs() * sb.width_m * 0.5;
            let dx = (a.pos.x - b.pos.x).abs();
            let dz = (a.pos.z - b.pos.z).abs();
            let overlap_x = dx < hx_a + hx_b - 0.08;
            let overlap_z = dz < hz_a + hz_b - 0.08;
            assert!(
                !(overlap_x && overlap_z),
                "AABB overlap between agent {} (lane {}) and {} (lane {}): dx {:.2} dz {:.2}",
                a.id,
                a.lane_id,
                b.id,
                b.lane_id,
                dx,
                dz
            );
        }
    }
}

#[test]
fn grid_100_agents_no_overlaps_signals_and_cpu_budget() {
    let network = build_grid_3km();
    assert_eq!(network.node_count(), 169);
    assert_eq!(network.lane_count(), 624);
    // Arc sampling endpoints/tangents are continuous and finite.
    for lane_id in [0u32, 1, 300, 623] {
        let len = network.lane_length(lane_id);
        assert!(len > 200.0 && len < 300.0);
        let (p0, t0) = network.sample_lane(lane_id, 0.0);
        let (pm, tm) = network.sample_lane(lane_id, len * 0.5);
        let (pe, te) = network.sample_lane(lane_id, len);
        assert!(p0.is_finite() && pm.is_finite() && pe.is_finite());
        assert!(t0.is_finite() && tm.is_finite() && te.is_finite());
        assert!((t0.dot(tm).abs() - 1.0).abs() < 1e-3);
        assert!((tm.dot(te).abs() - 1.0).abs() < 1e-3);
        assert!(network.stop_line_distance(lane_id) < len);
        assert!(network.sample_lane(9999, f32::NAN).0.is_finite());
    }
    let mut config = TrafficConfig::default();
    config.target_active_count = 100;
    config.green_duration_s = 8.0;
    config.yellow_duration_s = 2.0;
    config.all_red_clearance_s = 0.6;
    let mut sim = TrafficSim::new(network.clone(), class_specs(), config, 0x5EED);
    sim.populate_initial(Vec3::ZERO);
    assert_eq!(sim.agents().len(), 100, "initial population did not reach target count");
    assert_agents_finite(&sim);
    assert_no_overlaps(&sim);
    for a in sim.agents() {
        let radial = (a.pos.x * a.pos.x + a.pos.z * a.pos.z).sqrt();
        assert!(radial <= config.spawn_outer_radius_m + 0.5, "initial spawn outside bubble: {radial}");
    }

    // At least one signal lives at the origin-adjacent node and reports consistent colors.
    let mut sig_checked = 0;
    for r in 5..=7 {
        for c in 5..=7 {
            let id = (r * 13 + c) as u32;
            if let Some(state) = sim.signal_state(id) {
                sig_checked += 1;
                let east = state.color_for_dir(Vec2::new(1.0, 0.0));
                let south = state.color_for_dir(Vec2::new(0.0, 1.0));
                assert!(matches!(east, SignalColor::Green | SignalColor::Red | SignalColor::Yellow));
                assert!(matches!(south, SignalColor::Green | SignalColor::Red | SignalColor::Yellow));
                if state.phase == SignalPhase::Green {
                    assert_ne!(east, south, "perpendicular approaches must see opposite greens");
                }
            }
        }
    }
    assert_eq!(sig_checked, 9);
    assert!(sim.signal_state(999_999).is_none());

    // Run 30 s of 60 Hz traffic; verify finite state, no overlaps and IDM/signal behavior.
    let ticks = 1800usize;
    let mut saw_red_stop = false;
    let mut saw_green_restart = false;
    let mut was_stopped: HashMap<u32, bool> = HashMap::new();
    let mut elapsed = std::time::Duration::ZERO;
    for tick in 0..ticks {
        let t0 = Instant::now();
        sim.step(DT, Vec3::ZERO, &[], tick % 2 == 0);
        elapsed += t0.elapsed();
        assert_agents_finite(&sim);
        if tick % 3 == 0 {
            assert_no_overlaps(&sim);
        }
        for a in sim.agents() {
            let stopped = a.speed_mps < 0.35;
            if let Some(sig) = sim.signal_state(13 * 6 + 6) {
                let _ = sig;
            }
            let lane_to_node = network.lane(a.lane_id).map(|l| l.to_node).unwrap_or(0);
            if let Some(state) = sim.signal_state(lane_to_node) {
                let axis = network.lane_axis(a.lane_id);
                let dir = if axis == 1 { Vec2::new(1.0, 0.0) } else { Vec2::new(0.0, 1.0) };
                // Direction sign does not change the N/S vs E/W axis classification.
                let color = state.color_for_dir(dir);
                if color == SignalColor::Red && stopped && network.stop_line_distance(a.lane_id) - a.dist_m < 8.0 {
                    saw_red_stop = true;
                    was_stopped.insert(a.id, true);
                }
                if color == SignalColor::Green
                    && a.speed_mps > 3.0
                    && was_stopped.remove(&a.id).unwrap_or(false)
                {
                    saw_green_restart = true;
                }
            }
        }
    }
    let avg_ms = elapsed.as_secs_f64() * 1000.0 / ticks as f64;
    eprintln!(
        "[traffic] 100 agents over 3x3 km grid: avg step {:.4} ms ({} ticks), red_stop {} green_restart {}",
        avg_ms, ticks, saw_red_stop, saw_green_restart
    );
    assert!(avg_ms < 1.0, "100-agent step too slow: {avg_ms:.4} ms");
    assert!(saw_red_stop, "expected at least one agent stopped at a red light");
    assert!(saw_green_restart, "expected at least one stopped agent to resume on green");
}

#[test]
fn red_light_stops_and_green_restarts() {
    let network = build_single_lane_network(100.0, true);
    let mut config = TrafficConfig::default();
    config.target_active_count = 0;
    config.spawn_inner_radius_m = 10.0;
    config.spawn_outer_radius_m = 70.0;
    config.despawn_radius_m = 2000.0;
    config.green_duration_s = 8.0;
    config.yellow_duration_s = 1.0;
    config.all_red_clearance_s = 0.5;
    let mut sim = TrafficSim::new(network.clone(), class_specs(), config, 1);
    sim.populate_initial(Vec3::new(20.0, 0.0, 0.0));
    assert!(sim.agents().is_empty());
    let slot = sim.spawn_on_lane(10, 50.0, 12.0, 0).expect("spawn lane");
    assert_eq!(sim.agents()[slot].lane_id, 10);

    // Initial signal: green for N/S (axis 0), red for this E/W lane (axis 1).
    let sig0 = *sim.signal_state(2).expect("signalized node");
    assert_eq!(sig0.phase, SignalPhase::Green);
    assert_eq!(sig0.color_for_dir(Vec2::new(1.0, 0.0)), SignalColor::Red);
    assert_eq!(sig0.color_for_dir(Vec2::new(0.0, 1.0)), SignalColor::Green);

    let focus = Vec3::new(50.0, 0.0, 0.0);
    let mut min_speed_before = f32::INFINITY;
    let mut stopped_dist = 0.0f32;
    let mut stopped_before_line = false;
    let mut max_speed_after = 0.0f32;
    let mut crossed = false;
    let mut saw_yellow = false;
    let mut saw_all_red = false;
    let stop_center_max = network.stop_line_distance(10) - spec_for(0).length_m * 0.5;
    let switch_tick = ((config.green_duration_s + config.yellow_duration_s + config.all_red_clearance_s) / DT).round() as usize;
    for tick in 0..900 {
        sim.step(DT, focus, &[], true);
        assert_agents_finite(&sim);
        let a = sim.agents()[slot];
        if tick < switch_tick - 40 {
            if a.speed_mps < min_speed_before {
                min_speed_before = a.speed_mps;
                stopped_dist = a.dist_m;
            }
            if tick > 240 && a.speed_mps < 0.25 {
                if a.lane_id == 10 && a.dist_m <= stop_center_max + 0.3 && a.dist_m > stop_center_max - 4.0 {
                    stopped_before_line = true;
                }
            }
        }
        if let Some(sig) = sim.signal_state(2) {
            if sig.phase == SignalPhase::Yellow {
                saw_yellow = true;
            }
            if sig.phase == SignalPhase::AllRed {
                saw_all_red = true;
            }
        }
        if tick > switch_tick + 30 {
            max_speed_after = max_speed_after.max(a.speed_mps);
            if a.lane_id == 11 || a.dist_m > network.stop_line_distance(10) + 2.0 {
                crossed = true;
            }
        }
    }
    eprintln!(
        "[traffic] signal test: min_speed {:.3}, stopped_dist {:.2} (limit {:.2}), before_line {}, restart max speed {:.2}, crossed {}, yellow {}, all_red {}",
        min_speed_before, stopped_dist, stop_center_max, stopped_before_line, max_speed_after, crossed, saw_yellow, saw_all_red
    );
    assert!(min_speed_before < 0.25, "did not stop for red light: min speed {min_speed_before}");
    assert!(stopped_before_line, "stopped past or far from stop line: dist {stopped_dist} limit {stop_center_max}");
    assert!(saw_yellow && saw_all_red, "signal did not step through yellow/all-red clearance");
    assert!(max_speed_after > 5.0, "did not resume on green: {max_speed_after}");
    assert!(crossed, "did not proceed across the intersection on green");
}

#[test]
fn obstacle_blocks_lane_then_traffic_resumes() {
    let network = TrafficNetwork::from_nodes_and_lanes(
        vec![
            TrafficNode { id: 1, pos: Vec3::ZERO, is_signalized: false, is_roundabout: false },
            TrafficNode { id: 2, pos: Vec3::new(500.0, 0.0, 0.0), is_signalized: false, is_roundabout: false },
            TrafficNode { id: 3, pos: Vec3::new(900.0, 0.0, 0.0), is_signalized: false, is_roundabout: false },
        ],
        vec![
            TrafficLane {
                id: 1,
                from_node: 1,
                to_node: 2,
                speed_limit_mps: 16.0,
                width_m: 2.6,
                waypoints: vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(500.0, 0.0, 0.0)],
                next_lanes: vec![2],
            },
            TrafficLane {
                id: 2,
                from_node: 2,
                to_node: 3,
                speed_limit_mps: 16.0,
                width_m: 2.6,
                waypoints: vec![Vec3::new(500.0, 0.0, 0.0), Vec3::new(900.0, 0.0, 0.0)],
                next_lanes: vec![],
            },
        ],
    );
    let mut config = TrafficConfig::default();
    config.target_active_count = 0;
    config.despawn_radius_m = 5000.0;
    let mut sim = TrafficSim::new(network, class_specs(), config, 2);
    let slot = sim.spawn_on_lane(1, 30.0, 15.0, 0).expect("spawn");
    let focus = Vec3::new(200.0, 0.0, 0.0);
    for _ in 0..60 {
        sim.step(DT, focus, &[], false);
    }
    let a = sim.agents()[slot];
    assert!(a.speed_mps > 13.0, "free traffic did not cruise: {}", a.speed_mps);
    assert_eq!(a.lane_id, 1);
    let obstacle = TrafficObstacle {
        pos: a.pos + a.forward * 26.0,
        vel: Vec3::ZERO,
        radius_m: 1.25,
    };
    let obs_front = (obstacle.pos - a.pos).dot(a.forward);
    let mut min_gap = f32::INFINITY;
    let mut min_speed = f32::INFINITY;
    for _ in 0..300 {
        sim.step(DT, focus, &[obstacle], false);
        assert_agents_finite(&sim);
        let cur = sim.agents()[slot];
        let gap = (obstacle.pos - cur.pos).dot(cur.forward)
            - spec_for(cur.class_id).length_m * 0.5
            - obstacle.radius_m;
        min_gap = min_gap.min(gap);
        min_speed = min_speed.min(cur.speed_mps);
        assert!(gap > -0.08, "agent penetrated blocked lane obstacle: gap {gap:.3}");
    }
    let stopped = sim.agents()[slot];
    eprintln!(
        "[traffic] obstacle: initial front gap {:.2} m -> stopped speed {:.3} m/s, min gap {:.3} m, accel {:.2}",
        obs_front - spec_for(0).length_m * 0.5 - obstacle.radius_m,
        stopped.speed_mps,
        min_gap,
        stopped.accel_mps2
    );
    assert!(min_speed < 0.4, "agent did not brake for lane obstacle: min speed {min_speed}");
    assert!(stopped.brake_lights || stopped.speed_mps < 0.4, "no brake light state while stopped");
    for _ in 0..300 {
        sim.step(DT, focus, &[], false);
    }
    let resumed = sim.agents()[slot];
    eprintln!("[traffic] obstacle removed: resumed speed {:.2} m/s, pos {:.1}", resumed.speed_mps, resumed.pos.x);
    assert!(resumed.speed_mps > 5.0, "traffic did not resume after obstacle left: {}", resumed.speed_mps);
    assert!(resumed.pos.x > stopped.pos.x + 3.0, "vehicle did not move forward after obstacle cleared");
}

#[test]
fn focus_bubble_recycles_agents_progressively() {
    let network = build_grid_3km();
    let mut config = TrafficConfig::default();
    config.target_active_count = 60;
    config.spawn_inner_radius_m = 75.0;
    config.spawn_outer_radius_m = 380.0;
    config.despawn_radius_m = 450.0;
    let mut sim = TrafficSim::new(network, class_specs(), config, 0xB0BB1E);
    let start = Vec3::new(-750.0, 0.0, 0.0);
    sim.populate_initial(start);
    assert_eq!(sim.agents().len(), 60);
    let old_colors: Vec<u32> = sim.agents().iter().map(|a| a.color_seed).collect();

    // Jump the focus 1.5 km away: everyone is immediately outside the despawn radius.
    let dest = Vec3::new(750.0, 0.0, 0.0);
    sim.step(DT, dest, &[], false);
    assert_eq!(sim.agents().len(), 60);
    assert_agents_finite(&sim);
    assert_no_overlaps(&sim);
    let mut changed = 0usize;
    for (i, a) in sim.agents().iter().enumerate() {
        let radial = ((a.pos.x - dest.x).powi(2) + (a.pos.z - dest.z).powi(2)).sqrt();
        assert!(
            radial >= config.spawn_inner_radius_m - 0.5 && radial <= config.spawn_outer_radius_m + 0.5,
            "recycled agent {i} outside annulus: radial {radial:.2}"
        );
        if a.color_seed != old_colors[i] {
            changed += 1;
        }
    }
    assert!(changed > 40, "expected recycled agents to get fresh colors, changed {changed}");

    // Progressive focus drift 1.5 km: count stays fixed and every agent stays inside the bubble.
    let start_focus = dest;
    let end_focus = Vec3::new(-750.0, 0.0, 0.0);
    let mut max_radial = 0.0f32;
    for step_i in 0..360 {
        let t = (step_i + 1) as f32 / 360.0;
        let focus = start_focus + (end_focus - start_focus) * t;
        sim.step(DT, focus, &[], step_i % 2 == 0);
        assert_eq!(sim.agents().len(), 60);
        assert_agents_finite(&sim);
        let move_allowance = (end_focus - start_focus).length() / 360.0 + 2.0;
        for a in sim.agents() {
            let r = ((a.pos.x - focus.x).powi(2) + (a.pos.z - focus.z).powi(2)).sqrt();
            max_radial = max_radial.max(r);
            assert!(
                r <= config.despawn_radius_m + move_allowance,
                "agent {} drifted past despawn bubble at step {} focus {:?}: r {:.1} m, pos {:?}, lane {}, speed {:.2}",
                a.id,
                step_i,
                focus,
                r,
                a.pos,
                a.lane_id,
                a.speed_mps
            );
        }
    }
    assert!(max_radial <= config.despawn_radius_m + 10.0, "max radial {max_radial}");
    let near_dest = sim
        .agents()
        .iter()
        .filter(|a| {
            ((a.pos.x - end_focus.x).powi(2) + (a.pos.z - end_focus.z).powi(2)).sqrt()
                <= config.despawn_radius_m + 0.5
        })
        .count();
    assert!(near_dest == 60, "bubble did not follow focus: only {near_dest}/60 inside despawn radius");
}

#[test]
fn deterministic_replay_and_nearest_agents_query() {
    let network = build_grid_3km();
    let mut config = TrafficConfig::default();
    config.target_active_count = 40;
    config.green_duration_s = 6.0;
    let specs = class_specs();
    let mut a = TrafficSim::new(network.clone(), specs.clone(), config, 0xD3E3);
    let mut b = TrafficSim::new(network.clone(), specs, config, 0xD3E3);
    a.populate_initial(Vec3::ZERO);
    b.populate_initial(Vec3::ZERO);
    assert_eq!(a.agents().len(), b.agents().len());
    for (x, y) in a.agents().iter().zip(b.agents().iter()) {
        assert_eq!(x, y);
    }
    let obstacles = [TrafficObstacle {
        pos: Vec3::new(120.0, 0.0, 4.0),
        vel: Vec3::new(0.0, 0.0, 0.0),
        radius_m: 1.4,
    }];
    for tick in 0..600 {
        let focus = Vec3::new((tick as f32) * 0.05, 0.0, 0.0);
        let obs: &[TrafficObstacle] = if tick % 3 == 0 { &obstacles } else { &[] };
        a.step(DT, focus, obs, tick % 2 == 0);
        b.step(DT, focus, obs, tick % 2 == 0);
        if tick % 20 == 0 {
            assert_eq!(a.agents(), b.agents(), "deterministic traffic diverged at tick {tick}");
            for node_idx in 0..network.node_count() {
                let id = network.nodes[node_idx].id;
                assert_eq!(a.signal_state(id), b.signal_state(id));
            }
        }
    }
    assert_eq!(a.agents(), b.agents());

    // Spatial query returns sorted nearest indices with deterministic tie-breaks.
    let query = Vec3::new(0.0, 0.0, 0.0);
    let near = a.nearest_agents(query, 8);
    assert_eq!(near.len(), 8);
    let mut prev = -1.0f32;
    for &idx in &near {
        let p = a.agents()[idx].pos;
        let d = ((p.x - query.x).powi(2) + (p.z - query.z).powi(2)).sqrt();
        assert!(d + 1e-5 >= prev, "nearest_agents unsorted: {prev} -> {d}");
        prev = d;
    }
    // Check it matches brute-force ordering of all agents.
    let mut all: Vec<(f32, usize)> = a
        .agents()
        .iter()
        .enumerate()
        .map(|(i, ag)| (((ag.pos.x - query.x).powi(2) + (ag.pos.z - query.z).powi(2)), i))
        .collect();
    all.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap().then(x.1.cmp(&y.1)));
    let expect: Vec<usize> = all.iter().take(8).map(|&(_, i)| i).collect();
    assert_eq!(near, expect);
    assert!(a.nearest_agents(query, 0).is_empty());
    assert!(a.nearest_agents(Vec3::new(f32::NAN, 0.0, 0.0), 5).is_empty());
    assert_eq!(a.nearest_agents(query, 1000).len(), a.agents().len());
}
