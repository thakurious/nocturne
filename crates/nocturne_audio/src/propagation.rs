//! Multi-ray volumetric occlusion, portal diffraction and listener room-acoustics estimation.
//!
//! All queries run on the control/simulation side and produce plain `Copy` values that are pushed to
//! the audio thread through the command ring. No heap allocation happens inside the mixer.

use crate::occluder::{AcousticGeometry, AcousticHit, AcousticMaterial, AcousticPortal};
use nocturne_core::Vec3;

const AIR_CLARITY_LP_MIN: f32 = 300.0;
const AIR_CLARITY_LP_MAX: f32 = 20_000.0;
const REVERB_MAX_DIST: f32 = 40.0;

/// Tuning for the geometric propagation solver.
#[derive(Clone, Copy, Debug)]
pub struct PropagationConfig {
    /// Source radius in metres for smooth multi-ray volumetric occlusion.
    pub source_radius: f32,
    /// 1 centre ray + (n - 1) Fibonacci disk offsets perpendicular to source -> listener.
    pub occlusion_rays: usize,
    /// Maximum portal hops for a diffraction path.
    pub max_portal_hops: usize,
    /// Spherical Fibonacci rays around the listener for room estimation.
    pub reverb_rays: usize,
}

impl Default for PropagationConfig {
    fn default() -> Self {
        Self { source_radius: 0.35, occlusion_rays: 9, max_portal_hops: 2, reverb_rays: 24 }
    }
}

/// Result of propagating one source to the listener.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DirectPropagation {
    /// Fraction of the volumetric ray bundle with unobstructed line of sight (0..1).
    pub visibility: f32,
    /// Effective direct low/mid/high transmission energy through walls (0..1 per band).
    pub transmission_bands: [f32; 3],
    /// Energy arriving via the shortest open portal path(s), loss-weighted.
    pub diffraction_gain: f32,
    /// Combined direct + diffracted gain used for occlusion and muffling.
    pub combined_gain: f32,
    /// Frequency-aware low-pass cutoff (300 Hz .. 20 kHz).
    pub lowpass_hz: f32,
    /// 0 = clear line of sight, 1 = heavily occluded.
    pub occlusion_factor: f32,
    /// Blend of the real source with the dominant doorway position when diffraction dominates.
    pub apparent_pos: Vec3,
    /// Distance including the extra diffracted path length when relevant.
    pub effective_distance: f32,
}

impl Default for DirectPropagation {
    fn default() -> Self {
        Self {
            visibility: 1.0,
            transmission_bands: [1.0; 3],
            diffraction_gain: 0.0,
            combined_gain: 1.0,
            lowpass_hz: AIR_CLARITY_LP_MAX,
            occlusion_factor: 0.0,
            apparent_pos: Vec3::ZERO,
            effective_distance: 0.0,
        }
    }
}

/// Probe result describing the enclosure around the listener.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoomAcoustics {
    /// 0 = open sky/field, 1 = fully enclosed room.
    pub enclosure: f32,
    pub mean_free_path_m: f32,
    /// Estimated RT60 in seconds, clamped to `[0.15, 3.5]`.
    pub rt60_s: f32,
    /// Early reflection strength (0..1).
    pub early_reflections: f32,
    /// Suggested reverb return level scale.
    pub reverb_send_scale: f32,
    /// `1 - enclosure`; directly usable to muffle outdoor ambience indoors.
    pub outdoor_exposure: f32,
}

impl Default for RoomAcoustics {
    fn default() -> Self {
        Self { enclosure: 0.0, mean_free_path_m: 0.0, rt60_s: 0.15, early_reflections: 0.0, reverb_send_scale: 0.05, outdoor_exposure: 1.0 }
    }
}

impl RoomAcoustics {
    /// Derived damping factor (0 bright .. 1 dark) for `SetReverbRoom`.
    pub fn damping(&self) -> f32 {
        (0.25 + 0.5 * self.enclosure.clamp(0.0, 1.0)).clamp(0.0, 1.0)
    }
}

/// Exponential temporal smoothing so threshold crossings never click.
#[derive(Clone, Debug)]
pub struct SmoothedAcousticState {
    pub direct: DirectPropagation,
    pub room: RoomAcoustics,
    direct_init: bool,
    room_init: bool,
    pub tau_s: f32,
}

impl Default for SmoothedAcousticState {
    fn default() -> Self {
        Self::new()
    }
}

impl SmoothedAcousticState {
    pub fn new() -> Self {
        Self {
            direct: DirectPropagation::default(),
            room: RoomAcoustics::default(),
            direct_init: false,
            room_init: false,
            tau_s: 0.07,
        }
    }

    pub fn update_direct(&mut self, target: &DirectPropagation, dt: f32) -> DirectPropagation {
        if !self.direct_init {
            self.direct = *target;
            self.direct_init = true;
        } else {
            self.direct = smooth_direct(&self.direct, target, dt, self.tau_s);
        }
        self.direct
    }

    pub fn update_room(&mut self, target: &RoomAcoustics, dt: f32) -> RoomAcoustics {
        if !self.room_init {
            self.room = *target;
            self.room_init = true;
        } else {
            self.room = smooth_room(&self.room, target, dt, self.tau_s);
        }
        self.room
    }
}

fn alpha(dt: f32, tau: f32) -> f32 {
    if dt <= 0.0 {
        return 0.0;
    }
    let tau = tau.max(1e-4);
    1.0 - (-dt / tau).exp()
}

#[inline]
fn mix(a: f32, b: f32, k: f32) -> f32 {
    a + (b - a) * k
}

/// Exponential smoothing blend for a direct propagation result.
pub fn smooth_direct(prev: &DirectPropagation, target: &DirectPropagation, dt: f32, tau_s: f32) -> DirectPropagation {
    let k = alpha(dt, tau_s);
    let lp_prev = prev.lowpass_hz.max(1.0).ln();
    let lp_tgt = target.lowpass_hz.max(1.0).ln();
    DirectPropagation {
        visibility: mix(prev.visibility, target.visibility, k).clamp(0.0, 1.0),
        transmission_bands: [
            mix(prev.transmission_bands[0], target.transmission_bands[0], k).clamp(0.0, 1.0),
            mix(prev.transmission_bands[1], target.transmission_bands[1], k).clamp(0.0, 1.0),
            mix(prev.transmission_bands[2], target.transmission_bands[2], k).clamp(0.0, 1.0),
        ],
        diffraction_gain: mix(prev.diffraction_gain, target.diffraction_gain, k).clamp(0.0, 1.0),
        combined_gain: mix(prev.combined_gain, target.combined_gain, k).clamp(0.0, 1.0),
        lowpass_hz: mix(lp_prev, lp_tgt, k).exp().clamp(AIR_CLARITY_LP_MIN, AIR_CLARITY_LP_MAX),
        occlusion_factor: mix(prev.occlusion_factor, target.occlusion_factor, k).clamp(0.0, 1.0),
        apparent_pos: prev.apparent_pos.lerp(target.apparent_pos, k),
        effective_distance: mix(prev.effective_distance, target.effective_distance, k).max(0.0),
    }
}

/// Exponential smoothing blend for room acoustics.
pub fn smooth_room(prev: &RoomAcoustics, target: &RoomAcoustics, dt: f32, tau_s: f32) -> RoomAcoustics {
    let k = alpha(dt, tau_s);
    let enclosure = mix(prev.enclosure, target.enclosure, k).clamp(0.0, 1.0);
    RoomAcoustics {
        enclosure,
        mean_free_path_m: mix(prev.mean_free_path_m, target.mean_free_path_m, k).max(0.0),
        rt60_s: mix(prev.rt60_s, target.rt60_s, k).clamp(0.15, 3.5),
        early_reflections: mix(prev.early_reflections, target.early_reflections, k).clamp(0.0, 1.0),
        reverb_send_scale: mix(prev.reverb_send_scale, target.reverb_send_scale, k).max(0.0),
        outdoor_exposure: (1.0 - enclosure).clamp(0.0, 1.0),
    }
}

/// Stateless geometric solver configured by `PropagationConfig`.
#[derive(Clone, Copy, Debug, Default)]
pub struct AcousticSolver {
    pub config: PropagationConfig,
}

impl AcousticSolver {
    pub fn new(config: PropagationConfig) -> Self {
        Self { config }
    }

    pub fn evaluate_source(&self, scene: &dyn AcousticGeometry, listener: Vec3, source: Vec3, source_radius: f32) -> DirectPropagation {
        let radius = if source_radius > 0.0 { source_radius } else { self.config.source_radius };
        let to_listener = listener - source;
        let dist = to_listener.length();
        if dist < 1e-4 {
            return DirectPropagation { apparent_pos: source, effective_distance: dist, ..DirectPropagation::default() };
        }
        let dir = to_listener / dist;
        let (u, v) = ortho_basis(dir);
        let nr = self.config.occlusion_rays.max(1);
        let mut hits: Vec<AcousticHit> = Vec::with_capacity(32);
        let mut vis_sum = 0.0f32;
        let mut trans_sum = [0.0f32; 3];
        for i in 0..nr {
            let (ox, oy) = if nr == 1 || i == 0 {
                (0.0, 0.0)
            } else {
                fib_disk(i - 1, nr - 1)
            };
            let offset = u * (ox * radius) + v * (oy * radius);
            let origin = source + offset;
            let target = listener + offset;
            let ray_dist = (target - origin).length();
            hits.clear();
            let ray_dir = if ray_dist > 1e-6 { (target - origin) / ray_dist } else { dir };
            scene.raycast_all(origin, ray_dir, ray_dist - 1e-3, &mut hits);
            let mut ray_vis = 1.0f32;
            let mut ray_trans = [1.0f32; 3];
            for h in &hits {
                if h.t <= 1e-4 {
                    continue;
                }
                if h.is_portal.is_some() {
                    ray_vis *= portal_openness_from_material(&h.material);
                } else {
                    ray_vis = 0.0;
                }
                for b in 0..3 {
                    ray_trans[b] *= h.material.transmission[b].clamp(0.0, 1.0);
                }
            }
            vis_sum += ray_vis;
            for b in 0..3 {
                trans_sum[b] += ray_trans[b];
            }
        }
        let inv_nr = 1.0 / nr as f32;
        let visibility = (vis_sum * inv_nr).clamp(0.0, 1.0);
        let transmission_bands = [(trans_sum[0] * inv_nr).clamp(0.0, 1.0), (trans_sum[1] * inv_nr).clamp(0.0, 1.0), (trans_sum[2] * inv_nr).clamp(0.0, 1.0)];
        let direct_weighted = weighted_transmission(transmission_bands);

        // Portal diffraction paths: source -> portal(s) -> listener, up to max_portal_hops.
        let portals = scene.portals();
        let mut best_diff = 0.0f32;
        let mut best_portal = 0usize;
        let mut best_path_len = dist;
        if !portals.is_empty() && self.config.max_portal_hops > 0 {
            let mut scratch: Vec<AcousticHit> = Vec::with_capacity(24);
            // one hop
            for (pi, p) in portals.iter().enumerate() {
                if p.openness <= 1e-3 {
                    continue;
                }
                if !segment_clear(scene, source, p.center, &mut scratch) {
                    continue;
                }
                if !segment_clear(scene, p.center, listener, &mut scratch) {
                    continue;
                }
                let gain = portal_path_gain(source, listener, &[p], dist);
                if gain > best_diff {
                    best_diff = gain;
                    best_portal = pi;
                    best_path_len = (p.center - source).length() + (listener - p.center).length();
                }
            }
            // two hops
            if self.config.max_portal_hops >= 2 && portals.len() > 1 {
                for (ai, a) in portals.iter().enumerate() {
                    if a.openness <= 1e-3 || !segment_clear(scene, source, a.center, &mut scratch) {
                        continue;
                    }
                    for (bi, b) in portals.iter().enumerate() {
                        if bi == ai || b.openness <= 1e-3 {
                            continue;
                        }
                        if !segment_clear(scene, a.center, b.center, &mut scratch) {
                            continue;
                        }
                        if !segment_clear(scene, b.center, listener, &mut scratch) {
                            continue;
                        }
                        let gain = portal_path_gain(source, listener, &[a, b], dist);
                        if gain > best_diff {
                            best_diff = gain;
                            best_portal = bi;
                            best_path_len = (a.center - source).length() + (b.center - a.center).length() + (listener - b.center).length();
                        }
                    }
                }
            }
        }
        let diffraction_gain = best_diff.clamp(0.0, 1.0);
        let combined_gain = (direct_weighted + diffraction_gain).clamp(0.0, 1.0);
        let clarity = (brightness(transmission_bands) + diffraction_gain * 0.9).clamp(0.0, 1.0);
        let lowpass_hz = (AIR_CLARITY_LP_MIN * (AIR_CLARITY_LP_MAX / AIR_CLARITY_LP_MIN).powf(clarity)).clamp(AIR_CLARITY_LP_MIN, AIR_CLARITY_LP_MAX);
        let occlusion_factor = (1.0 - combined_gain).clamp(0.0, 1.0);

        let dominance = if diffraction_gain > 1e-5 { diffraction_gain / (diffraction_gain + direct_weighted + 1e-6) } else { 0.0 };
        let pos_w = (dominance * (1.0 - visibility)).clamp(0.0, 1.0);
        let portal_center = if !portals.is_empty() && best_diff > 0.0 { portals[best_portal].center } else { source };
        let apparent_pos = source.lerp(portal_center, pos_w);
        let effective_distance = dist + pos_w * (best_path_len - dist).max(0.0);

        DirectPropagation {
            visibility,
            transmission_bands,
            diffraction_gain,
            combined_gain,
            lowpass_hz,
            occlusion_factor,
            apparent_pos,
            effective_distance,
        }
    }

    pub fn evaluate_listener_room(&self, scene: &dyn AcousticGeometry, listener: Vec3) -> RoomAcoustics {
        let n = self.config.reverb_rays.max(1);
        let mut hits: Vec<AcousticHit> = Vec::with_capacity(16);
        let mut eff_total = 0usize;
        let mut eff_hits = 0usize;
        let mut hit_dist_sum = 0.0f32;
        let mut hit_count = 0usize;
        let mut abs_sum = 0.0f32;
        let mut early_sum = 0.0f32;
        for i in 0..n {
            let dir = fib_sphere(i, n);
            // Ignore the ground hemisphere for enclosure: an open plaza with a floor must still read as outdoor.
            if dir.y <= -0.35 {
                continue;
            }
            eff_total += 1;
            hits.clear();
            scene.raycast_all(listener, dir, REVERB_MAX_DIST, &mut hits);
            let mut nearest: Option<AcousticHit> = None;
            for h in &hits {
                if h.t <= 1e-3 || h.t > REVERB_MAX_DIST {
                    continue;
                }
                if nearest.map_or(true, |cur| h.t < cur.t) {
                    nearest = Some(*h);
                }
            }
            if let Some(h) = nearest {
                eff_hits += 1;
                hit_dist_sum += h.t;
                hit_count += 1;
                abs_sum += h.material.absorption[1].clamp(0.01, 0.95);
                early_sum += (-h.t / 10.0).exp() * (1.0 - 0.5 * h.material.scattering.clamp(0.0, 1.0));
            }
        }
        let enclosure = if eff_total > 0 { (eff_hits as f32 / eff_total as f32).clamp(0.0, 1.0) } else { 0.0 };
        let mean_free_path_m = if hit_count > 0 { (hit_dist_sum / hit_count as f32) * (4.0 / 3.0) } else { 0.0 };
        let rt60_s = if hit_count > 0 {
            let avg_abs = (abs_sum / hit_count as f32).clamp(0.01, 0.95);
            let eyring = (-((1.0 - avg_abs).ln())).max(0.01);
            let rt = 0.04025 * mean_free_path_m / eyring;
            let openness_floor = 0.15 + 0.15 * (1.0 - enclosure);
            (rt * enclosure.max(0.05) + 0.10 * (1.0 - enclosure)).clamp(openness_floor.min(0.15), 3.5)
        } else {
            0.15
        };
        let early_reflections = if hit_count > 0 { (early_sum / eff_total.max(1) as f32).clamp(0.0, 1.0) } else { 0.0 };
        let reverb_send_scale = (0.05 + 0.70 * enclosure * (0.6 + 0.35 * (rt60_s / 2.0).min(1.5)) + 0.12 * early_reflections).clamp(0.05, 1.8);
        RoomAcoustics {
            enclosure,
            mean_free_path_m,
            rt60_s,
            early_reflections,
            reverb_send_scale,
            outdoor_exposure: (1.0 - enclosure).clamp(0.0, 1.0),
        }
    }
}

fn portal_openness_from_material(m: &AcousticMaterial) -> f32 {
    let closed = AcousticMaterial::TIMBER.transmission[2];
    ((m.transmission[2] - closed) / (1.0 - closed)).clamp(0.0, 1.0)
}

fn weighted_transmission(t: [f32; 3]) -> f32 {
    0.20 * t[0] + 0.40 * t[1] + 0.40 * t[2]
}

fn brightness(t: [f32; 3]) -> f32 {
    0.05 * t[0] + 0.25 * t[1] + 0.70 * t[2]
}

fn portal_path_gain(source: Vec3, listener: Vec3, path: &[&AcousticPortal], direct_dist: f32) -> f32 {
    if path.is_empty() {
        return 0.0;
    }
    let mut openness = 1.0f32;
    let mut path_len = 0.0f32;
    let mut prev = source;
    let mut corner = 1.0f32;
    for (i, p) in path.iter().enumerate() {
        openness *= p.openness.clamp(0.0, 1.0);
        let d = (p.center - prev).length();
        path_len += d;
        if d > 1e-4 && i > 0 {
            let inc = (p.center - prev) / d;
            let out_vec = if i + 1 < path.len() { path[i + 1].center - p.center } else { listener - p.center };
            let out_len = out_vec.length();
            if out_len > 1e-4 {
                let dot = inc.dot(out_vec / out_len).clamp(-1.0, 1.0);
                corner *= 0.35 + 0.65 * (0.5 * (1.0 + dot));
            }
        }
        prev = p.center;
    }
    path_len += (listener - prev).length();
    if path_len < 1e-4 || direct_dist < 1e-4 {
        return 0.0;
    }
    let spread = (direct_dist / path_len.max(direct_dist)).clamp(0.05, 1.0);
    (openness * corner * spread * 0.85).clamp(0.0, 1.0)
}

fn segment_clear(scene: &dyn AcousticGeometry, from: Vec3, to: Vec3, scratch: &mut Vec<AcousticHit>) -> bool {
    let delta = to - from;
    let dist = delta.length();
    if dist < 1e-4 {
        return true;
    }
    let dir = delta / dist;
    // Trim both ends slightly so the endpoint portal plane itself is not counted as a blocker.
    let start_pad = 0.04f32.min(dist * 0.2);
    let end_pad = 0.04f32.min(dist * 0.2);
    let max_d = dist - start_pad - end_pad;
    if max_d <= 1e-4 {
        return true;
    }
    let start = from + dir * start_pad;
    scratch.clear();
    scene.raycast_all(start, dir, max_d, scratch);
    for h in scratch.iter() {
        if h.t <= 1e-4 {
            continue;
        }
        if let Some(_id) = h.is_portal {
            // Another portal only lets the path through when it is open.
            if portal_openness_from_material(&h.material) > 0.5 {
                continue;
            }
            return false;
        }
        return false;
    }
    true
}

fn ortho_basis(n: Vec3) -> (Vec3, Vec3) {
    let helper = if n.y.abs() < 0.9 { Vec3::Y } else { Vec3::Z };
    let u = n.cross(helper).normalize_or_zero();
    let u = if u == Vec3::ZERO { Vec3::X } else { u };
    let v = n.cross(u).normalize_or_zero();
    (u, if v == Vec3::ZERO { Vec3::Z } else { v })
}

fn fib_disk(index: usize, count: usize) -> (f32, f32) {
    if count == 0 {
        return (0.0, 0.0);
    }
    let golden = 2.399_963_2f32;
    let r = (((index as f32 + 0.5) / count as f32).sqrt() * 0.92).clamp(0.0, 0.95);
    let theta = golden * index as f32;
    (theta.cos() * r, theta.sin() * r)
}

fn fib_sphere(index: usize, count: usize) -> Vec3 {
    let n = count.max(1) as f32;
    let y = 1.0 - (2.0 * index as f32 + 1.0) / n;
    let r = (1.0 - y * y).max(0.0).sqrt();
    let theta = std::f32::consts::PI * (1.0 + 5.0f32.sqrt()) * index as f32;
    Vec3::new(theta.cos() * r, y, theta.sin() * r)
}
