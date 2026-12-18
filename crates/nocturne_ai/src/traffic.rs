//! Engine-generic multi-lane AI traffic: directed lane graph, intersection traffic signals,
//! IDM car-following, obstacle yielding, multi-class vehicle specs, deterministic spawning and a
//! rotating focus bubble for streaming urban traffic. Pure CPU and dependency-free beyond glam +
//! `nocturne_core::Rng`.

use glam::{Vec2, Vec3};
use nocturne_core::Rng;
use std::f32::consts::TAU;

/// Distance before a lane's end node where vehicles stop for a red signal (metres).
pub const STOP_LINE_BACKOFF_M: f32 = 3.0;

/// Graph node: an intersection/waypoint with optional signal and roundabout flags.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrafficNode {
    pub id: u32,
    pub pos: Vec3,
    pub is_signalized: bool,
    pub is_roundabout: bool,
}

/// Directed lane from `from_node` to `to_node` with optional polyline geometry and outgoing links.
#[derive(Clone, Debug, PartialEq)]
pub struct TrafficLane {
    pub id: u32,
    pub from_node: u32,
    pub to_node: u32,
    pub speed_limit_mps: f32,
    pub width_m: f32,
    pub waypoints: Vec<Vec3>,
    pub next_lanes: Vec<u32>,
}

#[derive(Clone, Debug)]
struct LaneGeometry {
    points: Vec<Vec3>,
    cum: Vec<f32>,
    length: f32,
    axis: u8,
    to_node_idx: usize,
    next_lane_indices: Vec<usize>,
    speed_limit: f32,
}

/// Precomputed directed traffic lane network with smooth arc-length sampling and signal groups.
#[derive(Clone, Debug)]
pub struct TrafficNetwork {
    pub nodes: Vec<TrafficNode>,
    pub lanes: Vec<TrafficLane>,
    geos: Vec<LaneGeometry>,
    node_lookup: Vec<(u32, usize)>,
    lane_lookup: Vec<(u32, usize)>,
}

impl TrafficNetwork {
    /// Build a network from nodes and directed lanes, sanitizing non-finite geometry and
    /// precomputing arc lengths, tangents and lane-link indices.
    pub fn from_nodes_and_lanes(mut nodes: Vec<TrafficNode>, mut lanes: Vec<TrafficLane>) -> Self {
        for n in &mut nodes {
            if !n.pos.is_finite() {
                n.pos = Vec3::ZERO;
            }
        }
        for l in &mut lanes {
            if !l.speed_limit_mps.is_finite() || l.speed_limit_mps <= 0.0 {
                l.speed_limit_mps = 12.0;
            } else {
                l.speed_limit_mps = l.speed_limit_mps.clamp(1.0, 80.0);
            }
            if !l.width_m.is_finite() || l.width_m <= 0.0 {
                l.width_m = 2.4;
            } else {
                l.width_m = l.width_m.clamp(0.5, 12.0);
            }
            for p in &mut l.waypoints {
                if !p.is_finite() {
                    *p = Vec3::ZERO;
                }
            }
        }
        let mut node_lookup: Vec<(u32, usize)> = nodes.iter().enumerate().map(|(i, n)| (n.id, i)).collect();
        node_lookup.sort_by_key(|&(id, _)| id);
        let mut lane_lookup: Vec<(u32, usize)> = lanes.iter().enumerate().map(|(i, l)| (l.id, i)).collect();
        lane_lookup.sort_by_key(|&(id, _)| id);

        let mut geos = Vec::with_capacity(lanes.len());
        for lane in &lanes {
            let from_pos = node_lookup
                .binary_search_by_key(&lane.from_node, |&(id, _)| id)
                .ok()
                .map(|i| nodes[node_lookup[i].1].pos)
                .unwrap_or(Vec3::ZERO);
            let to_idx = node_lookup
                .binary_search_by_key(&lane.to_node, |&(id, _)| id)
                .ok()
                .map(|i| node_lookup[i].1)
                .unwrap_or(0);
            let to_pos = nodes.get(to_idx).map(|n| n.pos).unwrap_or(Vec3::ZERO);
            let mut pts: Vec<Vec3> = if lane.waypoints.len() >= 2 {
                lane.waypoints.clone()
            } else if lane.waypoints.len() == 1 {
                vec![from_pos, lane.waypoints[0], to_pos]
            } else {
                vec![from_pos, to_pos]
            };
            let mut clean: Vec<Vec3> = Vec::with_capacity(pts.len());
            for p in pts.drain(..) {
                if p.is_finite() && clean.last().map_or(true, |q: &Vec3| q.distance_squared(p) > 1e-6) {
                    clean.push(p);
                }
            }
            if clean.len() < 2 {
                let base = clean.first().copied().unwrap_or(from_pos);
                let end = if to_pos.distance_squared(base) > 1e-6 { to_pos } else { base + Vec3::NEG_Z * 1.0 };
                clean = vec![base, end];
            }
            let mut cum = Vec::with_capacity(clean.len());
            cum.push(0.0);
            let mut acc = 0.0f32;
            for w in clean.windows(2) {
                let d = w[1].distance(w[0]);
                acc += if d.is_finite() { d.max(0.0) } else { 0.0 };
                cum.push(acc);
            }
            let total = *cum.last().unwrap_or(&0.0);
            if total < 1e-3 {
                let base = clean[0];
                clean = vec![base, base + Vec3::NEG_Z * 1.0];
                cum = vec![0.0, 1.0];
            }
            let length = *cum.last().unwrap_or(&1.0);
            let n = clean.len();
            let dir = clean[n - 1] - clean[n - 2];
            let dx = if dir.x.is_finite() { dir.x } else { 0.0 };
            let dz = if dir.z.is_finite() { dir.z } else { -1.0 };
            let axis = if dx.abs() > dz.abs() { 1 } else { 0 };
            let mut next_lane_indices = Vec::with_capacity(lane.next_lanes.len());
            for nid in &lane.next_lanes {
                if let Ok(pos) = lane_lookup.binary_search_by_key(nid, |&(id, _)| id) {
                    let idx = lane_lookup[pos].1;
                    if !next_lane_indices.contains(&idx) {
                        next_lane_indices.push(idx);
                    }
                }
            }
            geos.push(LaneGeometry {
                points: clean,
                cum,
                length,
                axis,
                to_node_idx: to_idx,
                next_lane_indices,
                speed_limit: lane.speed_limit_mps,
            });
        }
        Self { nodes, lanes, geos, node_lookup, lane_lookup }
    }

    /// Node count.
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Lane count.
    pub fn lane_count(&self) -> usize {
        self.lanes.len()
    }

    /// Look up a node by id.
    pub fn node(&self, id: u32) -> Option<&TrafficNode> {
        let pos = self.node_lookup.binary_search_by_key(&id, |&(i, _)| i).ok()?;
        self.nodes.get(self.node_lookup[pos].1)
    }

    /// Look up a lane by id.
    pub fn lane(&self, id: u32) -> Option<&TrafficLane> {
        let pos = self.lane_lookup.binary_search_by_key(&id, |&(i, _)| i).ok()?;
        self.lanes.get(self.lane_lookup[pos].1)
    }

    fn lane_index(&self, lane_id: u32) -> Option<usize> {
        let pos = self.lane_lookup.binary_search_by_key(&lane_id, |&(i, _)| i).ok()?;
        self.lane_lookup.get(pos).map(|&(_, i)| i)
    }

    fn node_index(&self, node_id: u32) -> Option<usize> {
        let pos = self.node_lookup.binary_search_by_key(&node_id, |&(i, _)| i).ok()?;
        self.node_lookup.get(pos).map(|&(_, i)| i)
    }

    /// Lane arc length in metres (`0` for unknown lanes).
    pub fn lane_length(&self, lane_id: u32) -> f32 {
        self.lane_index(lane_id).and_then(|i| self.geos.get(i)).map_or(0.0, |g| g.length)
    }

    /// Distance from the lane start to its stop line before the end node (metres).
    pub fn stop_line_distance(&self, lane_id: u32) -> f32 {
        let len = self.lane_length(lane_id);
        (len - STOP_LINE_BACKOFF_M).max(0.0)
    }

    /// Flow axis of a lane at its end node (`0` = N/S along Z, `1` = E/W along X).
    pub fn lane_axis(&self, lane_id: u32) -> u8 {
        self.lane_index(lane_id).and_then(|i| self.geos.get(i)).map_or(0, |g| g.axis)
    }

    /// Smoothly sample position and unit travel tangent at arc distance `dist_m` along `lane_id`.
    /// Non-finite or out-of-range distances are clamped safely; unknown lanes return a neutral
    /// fallback.
    pub fn sample_lane(&self, lane_id: u32, dist_m: f32) -> (Vec3, Vec3) {
        match self.lane_index(lane_id).and_then(|i| self.geos.get(i)) {
            Some(g) => sample_polyline(&g.points, &g.cum, dist_m),
            None => (Vec3::ZERO, Vec3::NEG_Z),
        }
    }
}

fn sample_polyline(points: &[Vec3], cum: &[f32], dist_m: f32) -> (Vec3, Vec3) {
    if points.is_empty() {
        return (Vec3::ZERO, Vec3::NEG_Z);
    }
    if points.len() == 1 {
        return (points[0], Vec3::NEG_Z);
    }
    let total = *cum.last().unwrap_or(&0.0);
    let d = if dist_m.is_finite() { dist_m.clamp(0.0, total) } else { 0.0 };
    let n = points.len();
    let mut seg = n - 2;
    for i in 0..n - 1 {
        if d <= cum[i + 1] + 1e-5 {
            seg = i;
            break;
        }
    }
    let seg_len = (cum[seg + 1] - cum[seg]).max(1e-5);
    let t = ((d - cum[seg]) / seg_len).clamp(0.0, 1.0);
    let p_prev = points[seg.saturating_sub(1)];
    let p1 = points[seg];
    let p2 = points[seg + 1];
    let p_next = points[(seg + 2).min(n - 1)];
    let seg_vec = p2 - p1;
    let unit = |v: Vec3| {
        if v.is_finite() && v.length_squared() > 1e-10 {
            v.normalize()
        } else {
            seg_vec
        }
    };
    // Endpoint tangents follow the segment; interior tangents blend the incoming/outgoing chords.
    let dir_start = if seg == 0 { unit(seg_vec) } else { unit(unit(seg_vec) + unit(p2 - p_prev)) };
    let dir_end = if seg + 2 >= n { unit(seg_vec) } else { unit(unit(seg_vec) + unit(p_next - p1)) };
    let m0 = dir_start * seg_len;
    let m1 = dir_end * seg_len;
    let t2 = t * t;
    let t3 = t2 * t;
    let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
    let h10 = t3 - 2.0 * t2 + t;
    let h01 = -2.0 * t3 + 3.0 * t2;
    let h11 = t3 - t2;
    let pos = p1 * h00 + m0 * h10 + p2 * h01 + m1 * h11;
    let d00 = 6.0 * t2 - 6.0 * t;
    let d10 = 3.0 * t2 - 4.0 * t + 1.0;
    let d01 = -6.0 * t2 + 6.0 * t;
    let d11 = 3.0 * t2 - 2.0 * t;
    let dtan = p1 * d00 + m0 * d10 + p2 * d01 + m1 * d11;
    let mut tan = dtan;
    if !tan.is_finite() || tan.length_squared() < 1e-10 {
        tan = seg_vec;
    }
    if !tan.is_finite() || tan.length_squared() < 1e-10 {
        tan = Vec3::NEG_Z;
    }
    let tan = tan.normalize();
    let pos = if pos.is_finite() { pos } else { points[0] };
    (pos, tan)
}

/// Traffic signal lamp colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SignalColor {
    Green,
    Yellow,
    Red,
}

/// Phase of an intersection signal group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SignalPhase {
    Green,
    Yellow,
    AllRed,
}

/// Live signal state for one signalized intersection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IntersectionSignalState {
    pub node_id: u32,
    pub phase_timer_s: f32,
    /// Currently green flow axis (`0` = N/S along Z, `1` = E/W along X).
    pub green_axis: u8,
    pub phase: SignalPhase,
}

impl IntersectionSignalState {
    /// Query the lamp colour seen by traffic moving along `dir_xz`.
    pub fn color_for_dir(&self, dir_xz: Vec2) -> SignalColor {
        let valid = dir_xz.is_finite() && dir_xz.length_squared() > 1e-8;
        let axis = if valid && dir_xz.x.abs() > dir_xz.y.abs() { 1u8 } else { 0u8 };
        self.color_for_axis(axis)
    }

    fn color_for_axis(&self, axis: u8) -> SignalColor {
        let green_axis = if self.green_axis == 1 { 1 } else { 0 };
        match self.phase {
            SignalPhase::AllRed => SignalColor::Red,
            SignalPhase::Green => {
                if axis == green_axis {
                    SignalColor::Green
                } else {
                    SignalColor::Red
                }
            }
            SignalPhase::Yellow => {
                if axis == green_axis {
                    SignalColor::Yellow
                } else {
                    SignalColor::Red
                }
            }
        }
    }
}

/// Per-class vehicle dimensions and IDM parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrafficVehicleSpec {
    pub class_id: u16,
    pub length_m: f32,
    pub width_m: f32,
    pub max_speed_mps: f32,
    pub max_accel_mps2: f32,
    pub comfortable_decel_mps2: f32,
    pub min_gap_m: f32,
    pub time_headway_s: f32,
    pub wheel_radius_m: f32,
}

impl TrafficVehicleSpec {
    fn sanitized(self) -> Self {
        let pos = |v: f32, fb: f32, lo: f32, hi: f32| {
            if v.is_finite() {
                v.clamp(lo, hi)
            } else {
                fb
            }
        };
        Self {
            class_id: self.class_id,
            length_m: pos(self.length_m, 4.5, 1.0, 30.0),
            width_m: pos(self.width_m, 2.0, 0.6, 5.0),
            max_speed_mps: pos(self.max_speed_mps, 28.0, 2.0, 80.0),
            max_accel_mps2: pos(self.max_accel_mps2, 2.2, 0.3, 12.0),
            comfortable_decel_mps2: pos(self.comfortable_decel_mps2, 3.2, 0.5, 12.0),
            min_gap_m: pos(self.min_gap_m, 2.0, 0.3, 15.0),
            time_headway_s: pos(self.time_headway_s, 1.4, 0.2, 5.0),
            wheel_radius_m: pos(self.wheel_radius_m, 0.34, 0.08, 2.0),
        }
    }
}

/// Dynamic obstacle / player car passed into [`TrafficSim::step`] so AI traffic can brake and yield.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrafficObstacle {
    pub pos: Vec3,
    pub vel: Vec3,
    pub radius_m: f32,
}

/// Simulated traffic vehicle state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrafficAgent {
    pub id: u32,
    pub class_id: u16,
    pub color_seed: u32,
    pub lane_id: u32,
    pub dist_m: f32,
    pub speed_mps: f32,
    pub accel_mps2: f32,
    pub pos: Vec3,
    pub forward: Vec3,
    pub yaw: f32,
    pub steer_rad: f32,
    pub wheel_spin_rad: f32,
    pub brake_lights: bool,
    pub headlights: bool,
    pub body_pitch_rad: f32,
    pub body_roll_rad: f32,
}

/// Traffic streaming/bubble and signal cycle configuration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrafficConfig {
    pub target_active_count: usize,
    pub spawn_inner_radius_m: f32,
    pub spawn_outer_radius_m: f32,
    pub despawn_radius_m: f32,
    pub green_duration_s: f32,
    pub yellow_duration_s: f32,
    pub all_red_clearance_s: f32,
}

impl Default for TrafficConfig {
    fn default() -> Self {
        Self {
            target_active_count: 90,
            spawn_inner_radius_m: 75.0,
            spawn_outer_radius_m: 380.0,
            despawn_radius_m: 450.0,
            green_duration_s: 14.0,
            yellow_duration_s: 3.0,
            all_red_clearance_s: 1.0,
        }
    }
}

impl TrafficConfig {
    fn sanitized(mut self) -> Self {
        self.target_active_count = self.target_active_count.min(4096);
        let pos = |v: f32, fb: f32| if v.is_finite() { v.max(0.0) } else { fb };
        let inner = pos(self.spawn_inner_radius_m, 75.0);
        let outer = pos(self.spawn_outer_radius_m, 380.0).max(inner + 1.0);
        self.spawn_inner_radius_m = inner;
        self.spawn_outer_radius_m = outer;
        self.despawn_radius_m = pos(self.despawn_radius_m, outer + 70.0).max(outer + 1.0);
        self.green_duration_s = if self.green_duration_s.is_finite() {
            self.green_duration_s.clamp(0.1, 600.0)
        } else {
            14.0
        };
        self.yellow_duration_s = if self.yellow_duration_s.is_finite() {
            self.yellow_duration_s.clamp(0.0, 60.0)
        } else {
            3.0
        };
        self.all_red_clearance_s = if self.all_red_clearance_s.is_finite() {
            self.all_red_clearance_s.clamp(0.0, 30.0)
        } else {
            1.0
        };
        self
    }
}

#[derive(Clone, Copy, Debug)]
struct AgentInternal {
    spec_index: usize,
    lane_idx: usize,
    next_lane: Option<usize>,
    speed_factor: f32,
    steer_smooth: f32,
}

const FLAG_MUST_STOP: u8 = 1;
const FLAG_BRAKE_HOLD: u8 = 2;
const FLAG_OBSTACLE: u8 = 4;
const FLAG_RESPAWN: u8 = 8;

/// Deterministic multi-lane AI traffic simulator with signals, IDM following and bubble respawn.
#[derive(Clone, Debug)]
pub struct TrafficSim {
    network: TrafficNetwork,
    specs: Vec<TrafficVehicleSpec>,
    config: TrafficConfig,
    rng: Rng,
    agents: Vec<TrafficAgent>,
    internal: Vec<AgentInternal>,
    signals: Vec<IntersectionSignalState>,
    node_signal_slot: Vec<Option<usize>>,
    next_id: u32,
    scratch_acc: Vec<f32>,
    scratch_flags: Vec<u8>,
    scratch_limit: Vec<f32>,
    scratch_new_speed: Vec<f32>,
    scratch_new_dist: Vec<f32>,
    scratch_leader_same: Vec<usize>,
    scratch_candidates: Vec<usize>,
}

impl TrafficSim {
    /// Create a traffic simulation over `network` with at least one vehicle spec.
    pub fn new(network: TrafficNetwork, specs: Vec<TrafficVehicleSpec>, config: TrafficConfig, seed: u64) -> Self {
        let mut specs: Vec<TrafficVehicleSpec> = specs.into_iter().map(|s| s.sanitized()).collect();
        if specs.is_empty() {
            specs.push(TrafficVehicleSpec {
                class_id: 0,
                length_m: 4.5,
                width_m: 2.0,
                max_speed_mps: 28.0,
                max_accel_mps2: 2.4,
                comfortable_decel_mps2: 3.4,
                min_gap_m: 2.0,
                time_headway_s: 1.4,
                wheel_radius_m: 0.34,
            });
        }
        let config = config.sanitized();
        let mut signals = Vec::new();
        let mut node_signal_slot = vec![None; network.nodes.len()];
        for (i, n) in network.nodes.iter().enumerate() {
            if n.is_signalized {
                node_signal_slot[i] = Some(signals.len());
                signals.push(IntersectionSignalState {
                    node_id: n.id,
                    phase_timer_s: 0.0,
                    green_axis: 0,
                    phase: SignalPhase::Green,
                });
            }
        }
        let cap = config.target_active_count.max(8);
        let lane_cap = network.lane_count();
        Self {
            network,
            specs,
            config,
            rng: Rng::new(seed),
            agents: Vec::with_capacity(cap),
            internal: Vec::with_capacity(cap),
            signals,
            node_signal_slot,
            next_id: 0,
            scratch_acc: Vec::with_capacity(cap),
            scratch_flags: Vec::with_capacity(cap),
            scratch_limit: Vec::with_capacity(cap),
            scratch_new_speed: Vec::with_capacity(cap),
            scratch_new_dist: Vec::with_capacity(cap),
            scratch_leader_same: Vec::with_capacity(cap),
            scratch_candidates: Vec::with_capacity(lane_cap),
        }
    }

    /// Populate the focus bubble with `target_active_count` safely spaced, non-overlapping agents.
    pub fn populate_initial(&mut self, focus_pos: Vec3) {
        let focus = if focus_pos.is_finite() { focus_pos } else { Vec3::ZERO };
        self.agents.clear();
        self.internal.clear();
        self.next_id = 0;
        let target = self.config.target_active_count.min(4096);
        if target == 0 || self.network.lanes.is_empty() {
            return;
        }
        let inner = 0.0;
        let outer = self.config.spawn_outer_radius_m;
        let mut candidates = std::mem::take(&mut self.scratch_candidates);
        build_lane_candidates(&self.network, focus, inner, outer, &mut candidates);
        if candidates.is_empty() {
            self.scratch_candidates = candidates;
            return;
        }
        let mut made = 0usize;
        let mut total_attempts = 0usize;
        let max_total_attempts = target.saturating_mul(40).max(600);
        while made < target && total_attempts < max_total_attempts {
            total_attempts += 1;
            let slot = self.agents.len();
            let placeholder = TrafficAgent {
                id: 0,
                class_id: 0,
                color_seed: 0,
                lane_id: 0,
                dist_m: 0.0,
                speed_mps: 0.0,
                accel_mps2: 0.0,
                pos: Vec3::ZERO,
                forward: Vec3::NEG_Z,
                yaw: 0.0,
                steer_rad: 0.0,
                wheel_spin_rad: 0.0,
                brake_lights: false,
                headlights: false,
                body_pitch_rad: 0.0,
                body_roll_rad: 0.0,
            };
            self.agents.push(placeholder);
            self.internal.push(AgentInternal {
                spec_index: 0,
                lane_idx: 0,
                next_lane: None,
                speed_factor: 0.85,
                steer_smooth: 0.0,
            });
            if self.try_spawn_slot(slot, focus, inner, outer, &candidates, 24) {
                made += 1;
            } else {
                self.agents.pop();
                self.internal.pop();
                // Try a few more random attempts before giving up on this batch.
                let mut retry = 0;
                let mut ok = false;
                while retry < 8 && !ok {
                    retry += 1;
                    total_attempts += 1;
                    self.agents.push(placeholder);
                    self.internal.push(AgentInternal {
                        spec_index: 0,
                        lane_idx: 0,
                        next_lane: None,
                        speed_factor: 0.85,
                        steer_smooth: 0.0,
                    });
                    if self.try_spawn_slot(slot, focus, inner, outer, &candidates, 24) {
                        made += 1;
                        ok = true;
                    } else {
                        self.agents.pop();
                        self.internal.pop();
                    }
                }
                if !ok {
                    // Could not place another safely spaced vehicle; stop filling.
                    break;
                }
            }
        }
        self.scratch_candidates = candidates;
        self.ensure_scratch(self.agents.len());
    }

    /// Deterministically place one additional agent on a specific lane at arc distance `dist_m`
    /// with `class_index` into the spec list (clamped). Returns its slot index, or `None` for an
    /// unknown lane.
    pub fn spawn_on_lane(
        &mut self,
        lane_id: u32,
        dist_m: f32,
        speed_mps: f32,
        class_index: usize,
    ) -> Option<usize> {
        let lane_idx = self.network.lane_index(lane_id)?;
        let geo = self.network.geos.get(lane_idx)?;
        let spec_index = class_index.min(self.specs.len().saturating_sub(1));
        let spec = self.specs.get(spec_index)?;
        let dist = if dist_m.is_finite() { dist_m.clamp(0.0, geo.length) } else { 0.0 };
        let (pos, forward_raw) = sample_polyline(&geo.points, &geo.cum, dist);
        let forward = if forward_raw.is_finite() && forward_raw.length_squared() > 1e-8 {
            forward_raw.normalize()
        } else {
            Vec3::NEG_Z
        };
        let yaw = forward.x.atan2(-forward.z);
        let speed = if speed_mps.is_finite() {
            speed_mps.clamp(0.0, spec.max_speed_mps)
        } else {
            0.0
        };
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let color_seed = self.rng.next_u32();
        let next_lane = choose_next_lane(&self.network, lane_idx, &mut self.rng);
        let slot = self.agents.len();
        self.agents.push(TrafficAgent {
            id,
            class_id: spec.class_id,
            color_seed,
            lane_id: self.network.lanes[lane_idx].id,
            dist_m: dist,
            speed_mps: speed,
            accel_mps2: 0.0,
            pos,
            forward,
            yaw: if yaw.is_finite() { yaw } else { 0.0 },
            steer_rad: 0.0,
            wheel_spin_rad: 0.0,
            brake_lights: false,
            headlights: false,
            body_pitch_rad: 0.0,
            body_roll_rad: 0.0,
        });
        self.internal.push(AgentInternal {
            spec_index,
            lane_idx,
            next_lane,
            speed_factor: 1.0,
            steer_smooth: 0.0,
        });
        self.ensure_scratch(self.agents.len());
        Some(slot)
    }

    /// Advance signals, IDM following, red-light stops, obstacle yielding, lane transitions and
    /// bubble respawning by `dt` seconds.
    pub fn step(&mut self, dt: f32, focus_pos: Vec3, obstacles: &[TrafficObstacle], headlights_on: bool) {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.05) } else { 0.0 };
        if dt <= 0.0 {
            return;
        }
        let focus = if focus_pos.is_finite() { focus_pos } else { Vec3::ZERO };
        advance_signals(&mut self.signals, &self.config, dt);
        let n = self.agents.len();
        if n == 0 {
            return;
        }
        self.ensure_scratch(n);
        let TrafficSim {
            network,
            specs,
            config,
            rng,
            agents,
            internal,
            signals,
            node_signal_slot,
            next_id,
            scratch_acc,
            scratch_flags,
            scratch_limit,
            scratch_new_speed,
            scratch_new_dist,
            scratch_leader_same,
            scratch_candidates,
            ..
        } = self;

        let max_speed_cap = specs.iter().map(|s| s.max_speed_mps).fold(1.0f32, f32::max);
        let dt_safe = dt;

        // Pass 1: compute IDM acceleration and stopping constraints from the previous state.
        for i in 0..n {
            scratch_flags[i] = 0;
            scratch_limit[i] = f32::INFINITY;
            scratch_leader_same[i] = usize::MAX;
            let agent = &agents[i];
            let state = &internal[i];
            let geo = match network.geos.get(state.lane_idx) {
                Some(g) => g,
                None => {
                    scratch_acc[i] = -1.0;
                    scratch_flags[i] |= FLAG_RESPAWN;
                    continue;
                }
            };
            let spec = &specs[state.spec_index.min(specs.len() - 1)];
            let v = if agent.speed_mps.is_finite() { agent.speed_mps.clamp(0.0, max_speed_cap) } else { 0.0 };
            let half_len = spec.length_m * 0.5;
            let v0 = (geo.speed_limit * state.speed_factor).min(spec.max_speed_mps).max(0.5);
            let a = spec.max_accel_mps2;
            let b = spec.comfortable_decel_mps2;
            let s0 = spec.min_gap_m;
            let t_hw = spec.time_headway_s;
            let free_acc = a * (1.0 - (v / v0).clamp(0.0, 3.0).powi(4));
            let mut best_acc = free_acc;

            // Nearest same-lane leader.
            let mut best_gap = f32::INFINITY;
            let mut best_leader_v = 0.0f32;
            let mut had_leader = false;
            for j in 0..n {
                if j == i {
                    continue;
                }
                let other = &agents[j];
                if !other.pos.is_finite() || !other.dist_m.is_finite() {
                    continue;
                }
                if other.lane_id == agent.lane_id && other.dist_m > agent.dist_m + 0.001 {
                    let ospec = &specs[internal[j].spec_index.min(specs.len() - 1)];
                    let gap = other.dist_m - agent.dist_m - (spec.length_m + ospec.length_m) * 0.5;
                    if gap < best_gap {
                        best_gap = gap;
                        best_leader_v = if other.speed_mps.is_finite() { other.speed_mps.max(0.0) } else { 0.0 };
                        scratch_leader_same[i] = j;
                        had_leader = true;
                    }
                }
                if let Some(nl) = state.next_lane {
                    if let Some(next_lane) = network.lanes.get(nl) {
                        if other.lane_id == next_lane.id {
                            let ospec = &specs[internal[j].spec_index.min(specs.len() - 1)];
                            let gap = (geo.length - agent.dist_m) + other.dist_m
                                - (spec.length_m + ospec.length_m) * 0.5;
                            if gap < best_gap {
                                best_gap = gap;
                                best_leader_v = if other.speed_mps.is_finite() { other.speed_mps.max(0.0) } else { 0.0 };
                                had_leader = true;
                            }
                        }
                    }
                }
            }
            if had_leader {
                let dv = v - best_leader_v;
                let s_star = s0 + (v * t_hw + v * dv / (2.0 * (a * b).sqrt().max(0.1))).max(0.0);
                let g = best_gap.max(0.08);
                let acc = a * (1.0 - (v / v0).clamp(0.0, 3.0).powi(4) - (s_star / g) * (s_star / g));
                best_acc = best_acc.min(acc);
                if best_gap < 8.0 || acc < -0.3 {
                    scratch_flags[i] |= FLAG_BRAKE_HOLD;
                }
            }

            // Red/yellow signal stop line constraint.
            let signal_slot = node_signal_slot.get(geo.to_node_idx).copied().flatten();
            if let Some(slot) = signal_slot {
                if let Some(sig) = signals.get(slot) {
                    let stop_dist = (geo.length - STOP_LINE_BACKOFF_M).max(0.0);
                    let front = agent.dist_m + half_len;
                    if front <= stop_dist + 0.05 {
                        let color = sig.color_for_axis(geo.axis);
                        let gap_stop = (stop_dist - front).max(0.0);
                        let must_stop = match color {
                            SignalColor::Red => true,
                            SignalColor::Green => false,
                            SignalColor::Yellow => {
                                let need = v * v / (2.0 * b.max(0.5)) + 1.0;
                                gap_stop > need
                            }
                        };
                        if must_stop {
                            scratch_flags[i] |= FLAG_MUST_STOP | FLAG_BRAKE_HOLD;
                            let s_star = s0 + (v * t_hw + v * v / (2.0 * (a * b).sqrt().max(0.1))).max(0.0);
                            let g = gap_stop.max(0.05);
                            let acc = a * (1.0 - (v / v0).clamp(0.0, 3.0).powi(4) - (s_star / g) * (s_star / g));
                            best_acc = best_acc.min(acc);
                            let limit = (stop_dist - half_len).max(0.0);
                            if limit < scratch_limit[i] {
                                scratch_limit[i] = limit;
                            }
                            if gap_stop <= 0.08 {
                                best_acc = best_acc.min(-b * 2.0);
                            }
                        }
                    }
                }
            }

            // Dynamic obstacles / player car ahead in the lane corridor.
            let fwd_ok = agent.forward.is_finite() && agent.forward.length_squared() > 1e-6;
            let fx = if fwd_ok {
                let f = agent.forward;
                f.x
            } else {
                0.0
            };
            let fz = if fwd_ok {
                let f = agent.forward;
                f.z
            } else {
                -1.0
            };
            let flen = (fx * fx + fz * fz).sqrt().max(1e-5);
            let fx = fx / flen;
            let fz = fz / flen;
            let lookahead = (v * 2.6 + 16.0).clamp(28.0, 90.0);
            for obs in obstacles {
                if !obs.pos.is_finite() {
                    continue;
                }
                let dx = obs.pos.x - agent.pos.x;
                let dz = obs.pos.z - agent.pos.z;
                if !dx.is_finite() || !dz.is_finite() {
                    continue;
                }
                let along = dx * fx + dz * fz;
                if along <= 0.0 || along > lookahead {
                    continue;
                }
                let lateral = (dx * fz - dz * fx).abs();
                let obs_r = if obs.radius_m.is_finite() { obs.radius_m.clamp(0.1, 10.0) } else { 0.5 };
                if lateral > obs_r + spec.width_m * 0.5 + 0.75 {
                    continue;
                }
                scratch_flags[i] |= FLAG_OBSTACLE | FLAG_BRAKE_HOLD;
                let gap = along - half_len - obs_r;
                let obs_v = if obs.vel.is_finite() {
                    (obs.vel.x * fx + obs.vel.z * fz).clamp(-30.0, 30.0)
                } else {
                    0.0
                };
                if gap <= 0.12 {
                    best_acc = best_acc.min(-b * 3.0);
                    let lim = agent.dist_m;
                    if lim < scratch_limit[i] {
                        scratch_limit[i] = lim;
                    }
                } else {
                    let dv = v - obs_v;
                    let s_star = s0 + (v * t_hw + v * dv.max(0.0) / (2.0 * (a * b).sqrt().max(0.1))).max(0.0);
                    let g = gap.max(0.06);
                    let acc = a * (1.0 - (v / v0).clamp(0.0, 3.0).powi(4) - (s_star / g) * (s_star / g));
                    best_acc = best_acc.min(acc);
                    let lim = agent.dist_m + (gap - 0.08).max(0.0);
                    if lim < scratch_limit[i] {
                        scratch_limit[i] = lim;
                    }
                }
            }

            let max_decel = (b * 3.0).clamp(5.0, 10.0);
            let mut acc = best_acc.clamp(-max_decel, a);
            if !acc.is_finite() {
                acc = -max_decel;
            }
            if v < 0.05 && acc < 0.0 && (scratch_flags[i] & (FLAG_MUST_STOP | FLAG_OBSTACLE)) != 0 && best_gap < 20.0 {
                acc = acc.min(-0.5);
            }
            scratch_acc[i] = acc;
        }

        // Pass 2: tentative speed and distance integration, stop/obstacle limits.
        for i in 0..n {
            if (scratch_flags[i] & FLAG_RESPAWN) != 0 {
                scratch_new_speed[i] = 0.0;
                scratch_new_dist[i] = agents[i].dist_m;
                continue;
            }
            let agent = &agents[i];
            let spec = &specs[internal[i].spec_index.min(specs.len() - 1)];
            let v = if agent.speed_mps.is_finite() { agent.speed_mps.clamp(0.0, max_speed_cap) } else { 0.0 };
            let mut v_new = (v + scratch_acc[i] * dt_safe).clamp(0.0, spec.max_speed_mps);
            let mut dist_new = agent.dist_m + v_new * dt_safe;
            if !dist_new.is_finite() {
                dist_new = agent.dist_m;
            }
            let lim = scratch_limit[i];
            if lim.is_finite() && agent.dist_m <= lim + 0.02 && dist_new > lim {
                dist_new = lim.max(agent.dist_m);
                if dist_new <= agent.dist_m + 1e-4 {
                    v_new = 0.0;
                }
            }
            scratch_new_speed[i] = v_new;
            scratch_new_dist[i] = dist_new;
        }

        // Pass 3: hard same-lane non-overlap clamp against tentative leader positions.
        for i in 0..n {
            if (scratch_flags[i] & FLAG_RESPAWN) != 0 {
                continue;
            }
            let leader = scratch_leader_same[i];
            if leader >= n {
                continue;
            }
            let li = internal[i].lane_idx;
            let len = network.geos.get(li).map_or(0.0, |g| g.length);
            if scratch_new_dist[leader] >= len {
                continue;
            }
            let spec_i = &specs[internal[i].spec_index.min(specs.len() - 1)];
            let spec_l = &specs[internal[leader].spec_index.min(specs.len() - 1)];
            let half_sum = (spec_i.length_m + spec_l.length_m) * 0.5;
            let max_d = scratch_new_dist[leader] - half_sum - 0.05;
            if scratch_new_dist[i] > max_d {
                let old_d = agents[i].dist_m;
                if max_d >= old_d {
                    scratch_new_dist[i] = max_d;
                } else {
                    scratch_new_dist[i] = old_d;
                }
                scratch_new_speed[i] = scratch_new_speed[i].min(scratch_new_speed[leader].max(0.0));
                if scratch_new_dist[i] <= old_d + 1e-4 {
                    scratch_new_speed[i] = 0.0;
                }
            }
        }

        // Pass 4: commit motion, lane transitions, poses, lighting and despawn marking.
        for i in 0..n {
            if (scratch_flags[i] & FLAG_RESPAWN) != 0 {
                continue;
            }
            let agent = &mut agents[i];
            let state = &mut internal[i];
            let old_v = if agent.speed_mps.is_finite() { agent.speed_mps } else { 0.0 };
            let v_new = if scratch_new_speed[i].is_finite() {
                scratch_new_speed[i].clamp(0.0, max_speed_cap)
            } else {
                0.0
            };
            let mut dist_new = if scratch_new_dist[i].is_finite() {
                scratch_new_dist[i]
            } else {
                agent.dist_m
            };
            if !old_v.is_finite() || !agent.dist_m.is_finite() {
                scratch_flags[i] |= FLAG_RESPAWN;
                continue;
            }
            let mut lane_idx = state.lane_idx;
            let mut transitions = 0usize;
            loop {
                let len = match network.geos.get(lane_idx) {
                    Some(g) => g.length,
                    None => {
                        scratch_flags[i] |= FLAG_RESPAWN;
                        break;
                    }
                };
                if dist_new < len {
                    break;
                }
                let next = match state.next_lane.take() {
                    Some(n_l) => n_l,
                    None => {
                        scratch_flags[i] |= FLAG_RESPAWN;
                        break;
                    }
                };
                if network.geos.get(next).is_none() {
                    scratch_flags[i] |= FLAG_RESPAWN;
                    break;
                }
                dist_new -= len.max(0.1);
                lane_idx = next;
                state.lane_idx = lane_idx;
                state.next_lane = choose_next_lane(network, lane_idx, rng);
                transitions += 1;
                if transitions > 6 {
                    scratch_flags[i] |= FLAG_RESPAWN;
                    break;
                }
            }
            if (scratch_flags[i] & FLAG_RESPAWN) != 0 {
                continue;
            }
            let geo = match network.geos.get(lane_idx) {
                Some(g) => g,
                None => {
                    scratch_flags[i] |= FLAG_RESPAWN;
                    continue;
                }
            };
            let lane_id = network.lanes.get(lane_idx).map_or(agent.lane_id, |l| l.id);
            let dist = if dist_new.is_finite() { dist_new.max(0.0) } else { 0.0 };
            let (pos, forward_raw) = sample_polyline(&geo.points, &geo.cum, dist);
            let forward = if forward_raw.is_finite() && forward_raw.length_squared() > 1e-8 {
                forward_raw.normalize()
            } else {
                Vec3::NEG_Z
            };
            let yaw = forward.x.atan2(-forward.z);
            agent.lane_id = lane_id;
            agent.dist_m = dist;
            agent.pos = pos;
            agent.forward = forward;
            agent.yaw = if yaw.is_finite() { yaw } else { 0.0 };
            agent.speed_mps = if v_new.is_finite() { v_new.clamp(0.0, max_speed_cap) } else { 0.0 };
            let accel_actual = if dt_safe > 1e-6 {
                ((agent.speed_mps - old_v) / dt_safe).clamp(-15.0, 15.0)
            } else {
                scratch_acc[i].clamp(-15.0, 15.0)
            };
            agent.accel_mps2 = if accel_actual.is_finite() { accel_actual } else { 0.0 };

            let look_dist = dist + 3.5 + agent.speed_mps * 0.55;
            let look_fwd = if look_dist <= geo.length {
                sample_polyline(&geo.points, &geo.cum, look_dist).1
            } else if let Some(nl) = state.next_lane {
                if let Some(g2) = network.geos.get(nl) {
                    let rem = (look_dist - geo.length).min(g2.length);
                    sample_polyline(&g2.points, &g2.cum, rem).1
                } else {
                    forward
                }
            } else {
                forward
            };
            let look_yaw = look_fwd.x.atan2(-look_fwd.z);
            let dyaw = wrap_angle(look_yaw - agent.yaw);
            let steer_target = if dyaw.is_finite() { dyaw.clamp(-0.55, 0.55) } else { 0.0 };
            let steer_k = 1.0 - (-dt_safe * 9.0).exp();
            state.steer_smooth += (steer_target - state.steer_smooth) * steer_k;
            if !state.steer_smooth.is_finite() {
                state.steer_smooth = 0.0;
            }
            state.steer_smooth = state.steer_smooth.clamp(-0.6, 0.6);
            agent.steer_rad = state.steer_smooth;
            let spec = &specs[state.spec_index.min(specs.len() - 1)];
            let roll = spec.wheel_radius_m.max(0.05);
            agent.wheel_spin_rad = (agent.wheel_spin_rad + agent.speed_mps / roll * dt_safe).rem_euclid(TAU);
            if !agent.wheel_spin_rad.is_finite() {
                agent.wheel_spin_rad = 0.0;
            }
            agent.body_pitch_rad = (-agent.accel_mps2 * 0.010).clamp(-0.06, 0.06);
            let speed_frac = (agent.speed_mps / spec.max_speed_mps.max(1.0)).clamp(0.0, 1.0);
            agent.body_roll_rad = (agent.steer_rad * speed_frac * speed_frac * 0.12).clamp(-0.1, 0.1);
            let flags = scratch_flags[i];
            agent.brake_lights = agent.accel_mps2 < -0.35
                || (agent.speed_mps < 0.4 && (flags & (FLAG_MUST_STOP | FLAG_OBSTACLE | FLAG_BRAKE_HOLD)) != 0);
            agent.headlights = headlights_on;

            let dx = agent.pos.x - focus.x;
            let dz = agent.pos.z - focus.z;
            let dist2 = dx * dx + dz * dz;
            let despawn_sq = config.despawn_radius_m * config.despawn_radius_m;
            if !dist2.is_finite() || dist2 > despawn_sq {
                scratch_flags[i] |= FLAG_RESPAWN;
            }
        }

        // Pass 5: respawn despawned agents into the annulus around the focus, safely spaced.
        let mut any_respawn = false;
        for i in 0..n {
            if (scratch_flags[i] & FLAG_RESPAWN) != 0 {
                any_respawn = true;
                break;
            }
        }
        if any_respawn {
            let inner = config.spawn_inner_radius_m;
            let outer = config.spawn_outer_radius_m;
            scratch_candidates.clear();
            build_lane_candidates(network, focus, inner, outer, scratch_candidates);
            if !scratch_candidates.is_empty() {
                for i in 0..n {
                    if (scratch_flags[i] & FLAG_RESPAWN) == 0 {
                        continue;
                    }
                    let ids_before = *next_id;
                    let lane_idx = internal[i].lane_idx;
                    let _ = lane_idx;
                    if !try_spawn_slot_values(
                        i,
                        focus,
                        inner,
                        outer,
                        scratch_candidates,
                        network,
                        specs,
                        rng,
                        agents,
                        internal,
                        next_id,
                        256,
                    ) {
                        // Put the id generator back if spawning failed; leave the agent where it is
                        // but move it to the focus edge so it will be retried next tick.
                        *next_id = ids_before;
                    }
                }
            }
        }
    }

    /// Current agents in stable slot order.
    pub fn agents(&self) -> &[TrafficAgent] {
        &self.agents
    }

    /// Signal state for a signalized node id, if any.
    pub fn signal_state(&self, node_id: u32) -> Option<&IntersectionSignalState> {
        let node_idx = self.network.node_index(node_id)?;
        let slot = self.node_signal_slot.get(node_idx).copied().flatten()?;
        self.signals.get(slot)
    }

    /// Indices of the `max_count` agents nearest to `pos` in the horizontal plane, sorted nearest
    /// first (ties broken by slot index) for spatial audio/Doppler budgeting.
    pub fn nearest_agents(&self, pos: Vec3, max_count: usize) -> Vec<usize> {
        if max_count == 0 || !pos.is_finite() {
            return Vec::new();
        }
        let mut d: Vec<(f32, usize)> = Vec::with_capacity(self.agents.len());
        for (i, a) in self.agents.iter().enumerate() {
            let dx = a.pos.x - pos.x;
            let dz = a.pos.z - pos.z;
            let dist2 = dx * dx + dz * dz;
            if dist2.is_finite() {
                d.push((dist2, i));
            }
        }
        d.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal).then(a.1.cmp(&b.1)));
        d.truncate(max_count);
        d.into_iter().map(|(_, i)| i).collect()
    }

    fn ensure_scratch(&mut self, n: usize) {
        if self.scratch_acc.len() != n {
            self.scratch_acc.resize(n, 0.0);
            self.scratch_flags.resize(n, 0);
            self.scratch_limit.resize(n, f32::INFINITY);
            self.scratch_new_speed.resize(n, 0.0);
            self.scratch_new_dist.resize(n, 0.0);
            self.scratch_leader_same.resize(n, usize::MAX);
        }
    }

    fn try_spawn_slot(
        &mut self,
        slot: usize,
        focus: Vec3,
        inner: f32,
        outer: f32,
        candidates: &[usize],
        attempts: usize,
    ) -> bool {
        let TrafficSim { network, specs, rng, agents, internal, next_id, .. } = self;
        try_spawn_slot_values(
            slot, focus, inner, outer, candidates, network, specs, rng, agents, internal, next_id, attempts,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn try_spawn_slot_values(
    slot: usize,
    focus: Vec3,
    inner: f32,
    outer: f32,
    candidates: &[usize],
    network: &TrafficNetwork,
    specs: &[TrafficVehicleSpec],
    rng: &mut Rng,
    agents: &mut [TrafficAgent],
    internal: &mut [AgentInternal],
    next_id: &mut u32,
    attempts: usize,
) -> bool {
    if candidates.is_empty() || specs.is_empty() || agents.is_empty() {
        return false;
    }
    for _ in 0..attempts.max(1) {
        let spec_index = rng.index(specs.len());
        let spec = &specs[spec_index];
        let lane_idx = candidates[rng.index(candidates.len())];
        let geo = match network.geos.get(lane_idx) {
            Some(g) => g,
            None => continue,
        };
        if geo.length < spec.length_m + 2.0 {
            continue;
        }
        let margin = (spec.length_m * 0.5 + 2.5).min(geo.length * 0.25);
        let lo = margin;
        let hi = (geo.length - margin).max(lo + 0.05);
        let dist = rng.range(lo, hi).clamp(0.0, geo.length);
        let (pos, forward_raw) = sample_polyline(&geo.points, &geo.cum, dist);
        let dx = pos.x - focus.x;
        let dz = pos.z - focus.z;
        let radial_sq = dx * dx + dz * dz;
        if !radial_sq.is_finite() {
            continue;
        }
        let radial = radial_sq.sqrt();
        if radial < inner || radial > outer {
            continue;
        }
        // Safe non-overlapping spacing against all existing agents (excluding this slot).
        let mut safe = true;
        for (j, other) in agents.iter().enumerate() {
            if j == slot {
                continue;
            }
            let ospec = &specs[internal[j].spec_index.min(specs.len() - 1)];
            let ox = pos.x - other.pos.x;
            let oz = pos.z - other.pos.z;
            let od2 = ox * ox + oz * oz;
            let min_center = (spec.length_m + ospec.length_m) * 0.5 + 1.5;
            if !od2.is_finite() || od2 < min_center * min_center {
                safe = false;
                break;
            }
            if other.lane_id == network.lanes[lane_idx].id {
                let min_long = (spec.length_m + ospec.length_m) * 0.5 + 4.0;
                if (other.dist_m - dist).abs() < min_long {
                    safe = false;
                    break;
                }
            }
        }
        if !safe {
            continue;
        }
        let forward = if forward_raw.is_finite() && forward_raw.length_squared() > 1e-8 {
            forward_raw.normalize()
        } else {
            Vec3::NEG_Z
        };
        let yaw = forward.x.atan2(-forward.z);
        let speed_factor = rng.range(0.82, 0.97);
        let initial_speed = (geo.speed_limit * speed_factor).min(spec.max_speed_mps) * rng.range(0.35, 0.60);
        let id = *next_id;
        *next_id = next_id.wrapping_add(1);
        let color_seed = rng.next_u32();
        let next_lane = choose_next_lane(network, lane_idx, rng);
        agents[slot] = TrafficAgent {
            id,
            class_id: spec.class_id,
            color_seed,
            lane_id: network.lanes[lane_idx].id,
            dist_m: dist,
            speed_mps: if initial_speed.is_finite() { initial_speed.max(0.0) } else { 0.0 },
            accel_mps2: 0.0,
            pos,
            forward,
            yaw: if yaw.is_finite() { yaw } else { 0.0 },
            steer_rad: 0.0,
            wheel_spin_rad: 0.0,
            brake_lights: false,
            headlights: false,
            body_pitch_rad: 0.0,
            body_roll_rad: 0.0,
        };
        internal[slot] = AgentInternal {
            spec_index,
            lane_idx,
            next_lane,
            speed_factor,
            steer_smooth: 0.0,
        };
        return true;
    }
    false
}

fn choose_next_lane(network: &TrafficNetwork, lane_idx: usize, rng: &mut Rng) -> Option<usize> {
    let geo = network.geos.get(lane_idx)?;
    if geo.next_lane_indices.is_empty() {
        None
    } else {
        Some(geo.next_lane_indices[rng.index(geo.next_lane_indices.len())])
    }
}

fn advance_signals(signals: &mut [IntersectionSignalState], config: &TrafficConfig, dt: f32) {
    for s in signals {
        if !s.phase_timer_s.is_finite() {
            s.phase_timer_s = 0.0;
        }
        s.phase_timer_s += dt;
        let mut guard = 0;
        loop {
            guard += 1;
            if guard > 4 {
                s.phase_timer_s = 0.0;
                break;
            }
            match s.phase {
                SignalPhase::Green => {
                    if s.phase_timer_s >= config.green_duration_s {
                        s.phase_timer_s -= config.green_duration_s;
                        s.phase = SignalPhase::Yellow;
                    } else {
                        break;
                    }
                }
                SignalPhase::Yellow => {
                    if config.yellow_duration_s <= 0.0 || s.phase_timer_s >= config.yellow_duration_s {
                        s.phase_timer_s -= config.yellow_duration_s;
                        s.phase = SignalPhase::AllRed;
                    } else {
                        break;
                    }
                }
                SignalPhase::AllRed => {
                    if config.all_red_clearance_s <= 0.0 || s.phase_timer_s >= config.all_red_clearance_s {
                        s.phase_timer_s -= config.all_red_clearance_s;
                        s.phase = SignalPhase::Green;
                        s.green_axis ^= 1;
                    } else {
                        break;
                    }
                }
            }
        }
        if !s.phase_timer_s.is_finite() || s.phase_timer_s < 0.0 {
            s.phase_timer_s = 0.0;
        }
    }
}

fn build_lane_candidates(network: &TrafficNetwork, focus: Vec3, inner: f32, outer: f32, out: &mut Vec<usize>) {
    out.clear();
    let outer_sq = outer * outer;
    let inner_sq = inner * inner;
    for (idx, geo) in network.geos.iter().enumerate() {
        if geo.points.len() < 2 || geo.length < 4.0 {
            continue;
        }
        let mut min_d2 = f32::INFINITY;
        let mut max_end_d2 = 0.0f32;
        for (i, w) in geo.points.windows(2).enumerate() {
            let a = w[0];
            let b = w[1];
            let seg_len = geo.cum[i + 1] - geo.cum[i];
            let ax = a.x - focus.x;
            let az = a.z - focus.z;
            let bx = b.x - focus.x;
            let bz = b.z - focus.z;
            let ad2 = ax * ax + az * az;
            let bd2 = bx * bx + bz * bz;
            max_end_d2 = max_end_d2.max(ad2).max(bd2);
            let t = if seg_len > 1e-4 {
                let abx = b.x - a.x;
                let abz = b.z - a.z;
                let len2 = abx * abx + abz * abz;
                if len2 > 1e-6 {
                    (-(ax * abx + az * abz) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                }
            } else {
                0.0
            };
            let cx = ax + (bx - ax) * t;
            let cz = az + (bz - az) * t;
            let cd2 = cx * cx + cz * cz;
            if cd2 < min_d2 {
                min_d2 = cd2;
            }
        }
        if min_d2 <= outer_sq && max_end_d2 >= inner_sq {
            out.push(idx);
        }
    }
}

fn wrap_angle(a: f32) -> f32 {
    if !a.is_finite() {
        return 0.0;
    }
    let two_pi = TAU;
    let mut r = a % two_pi;
    if r > std::f32::consts::PI {
        r -= two_pi;
    } else if r < -std::f32::consts::PI {
        r += two_pi;
    }
    r
}
