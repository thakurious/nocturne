//! Combat helpers on the nav grid: cover search, random points, flank points.
//! Line of sight is a caller closure `los(from_world, to_world) -> bool` (true = clear), so the
//! physics raycast stays outside this crate.

use super::{radius_units, NavGrid};
use glam::Vec3;
use nocturne_core::Rng;

#[derive(Clone, Debug)]
pub struct CoverParams {
    /// Eye height above ground used when testing line of sight from a candidate cell.
    pub eye_height: f32,
    /// Height above ground of the threat position if the caller passes ground-level points.
    pub threat_height: f32,
    /// Sample every `stride` cells (1 = every cell).
    pub stride: usize,
    /// Upper bound on LOS closure calls.
    pub max_los_checks: usize,
    /// Penalty weight for cover that is closer to the threat than the agent is.
    pub toward_threat_penalty: f32,
    /// Cover must keep at least this distance from the threat.
    pub min_threat_dist: f32,
    /// Skip cells farther than this from any obstacle: open ground cannot be cover, and skipping them
    /// saves most of the LOS budget.
    pub max_clearance: f32,
    pub radius: f32,
}

impl Default for CoverParams {
    fn default() -> Self {
        Self { eye_height: 1.2, threat_height: 1.6, stride: 2, max_los_checks: 256, toward_threat_penalty: 0.75, min_threat_dist: 6.0, max_clearance: 6.0, radius: 0.4 }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CoverResult {
    pub pos: Vec3,
    pub score: f32,
    pub los_checks: usize,
}

impl NavGrid {
    /// Best hidden spot within `radius` of `near`: a walkable cell, same component as `near`, from which
    /// `los(threat, cell_eye)` is false. Cells are scanned in rings (nearest first), score = distance
    /// from `near` + penalty for moving toward the threat. Deterministic.
    pub fn find_cover(
        &self,
        threat: Vec3,
        near: Vec3,
        radius: f32,
        p: &CoverParams,
        los: &mut dyn FnMut(Vec3, Vec3) -> bool,
    ) -> Option<CoverResult> {
        let ru = radius_units(p.radius);
        let (cx, cz) = self.cell_floor(near.x, near.z);
        let rc = (radius / self.cs).ceil() as i32;
        let stride = p.stride.max(1) as i32;
        let threat_eye = threat + Vec3::Y * p.threat_height * 0.0; // caller supplies eye-level threat
        let d_near_threat = (near - threat).length();
        let near_idx = self.nearest_idx(near, 4.0, ru)?;
        let near_pos = self.idx_pos(near_idx);
        let mut best: Option<CoverResult> = None;
        let mut checks = 0;
        for r in 0..=rc / stride {
            let rr = r * stride;
            let mut ring = |x: i32, z: i32, best: &mut Option<CoverResult>, checks: &mut usize| {
                if x < 0 || z < 0 || x >= self.nx as i32 || z >= self.nz as i32 || *checks >= p.max_los_checks {
                    return;
                }
                let i = z as usize * self.nx + x as usize;
                if self.clear[i] < ru || self.clear[i] as f32 > p.max_clearance * super::CLEAR_UNITS_PER_M {
                    return;
                }
                let pos = self.idx_pos(i);
                let d = ((pos.x - near.x).powi(2) + (pos.z - near.z).powi(2)).sqrt();
                if d > radius || (pos - threat).length() < p.min_threat_dist {
                    return;
                }
                if self.reachable(near_pos, pos, p.radius) == Some(false) {
                    return;
                }
                let toward = (d_near_threat - (pos - threat).length()).max(0.0);
                let score = d + p.toward_threat_penalty * toward;
                if best.map_or(false, |b| b.score <= score) {
                    return;
                }
                *checks += 1;
                if !los(threat_eye, pos + Vec3::Y * p.eye_height) {
                    *best = Some(CoverResult { pos, score, los_checks: 0 });
                }
            };
            if rr == 0 {
                ring(cx, cz, &mut best, &mut checks);
            } else {
                let mut k = -rr;
                while k <= rr {
                    ring(cx + k, cz - rr, &mut best, &mut checks);
                    ring(cx + k, cz + rr, &mut best, &mut checks);
                    k += stride;
                }
                let mut k = -rr + stride;
                while k < rr {
                    ring(cx - rr, cz + k, &mut best, &mut checks);
                    ring(cx + rr, cz + k, &mut best, &mut checks);
                    k += stride;
                }
            }
            // everything farther than the best score can only be worse
            if let Some(b) = best {
                if (rr as f32 - 1.0) * self.cs > b.score {
                    break;
                }
            }
            if checks >= p.max_los_checks {
                break;
            }
        }
        best.map(|mut b| {
            b.los_checks = checks;
            b
        })
    }

    /// Random walkable point in the annulus `[min_r, max_r]` around `center`, in the same component
    /// (when labels know). Up to 16 attempts, each consumes the rng deterministically.
    pub fn random_walkable_near(&self, center: Vec3, min_r: f32, max_r: f32, rng: &mut Rng) -> Option<Vec3> {
        let ru = radius_units(self.params.agent_radius);
        for _ in 0..16 {
            let a = rng.f32() * std::f32::consts::TAU;
            let r = min_r + (max_r - min_r) * rng.f32().sqrt();
            let p = Vec3::new(center.x + a.cos() * r, center.y, center.z + a.sin() * r);
            if let Some(i) = self.idx_of(p) {
                if self.clear[i] >= ru {
                    let q = self.idx_pos(i);
                    if self.reachable(center, q, self.params.agent_radius) != Some(false) {
                        return Some(q);
                    }
                }
            }
        }
        None
    }

    /// A point `dist` from `target` roughly perpendicular to the line `from -> target`, on the side
    /// (`side` = +1 left / -1 right of the approach direction) the caller prefers; falls back to the other
    /// side if blocked. `spread` (radians, 0..) rotates the point toward behind the target for deeper flanks.
    pub fn flank_point(&self, from: Vec3, target: Vec3, dist: f32, side: f32, spread: f32) -> Option<Vec3> {
        let to = Vec3::new(target.x - from.x, 0.0, target.z - from.z).normalize_or_zero();
        if to == Vec3::ZERO {
            return None;
        }
        let ru = radius_units(self.params.agent_radius);
        for s in [side.signum(), -side.signum()] {
            // angle measured from the direction target->from, swung to the side by 90 deg + spread
            let base = (-to).x.atan2((-to).z);
            let ang = base + s * (std::f32::consts::FRAC_PI_2 + spread);
            let p = Vec3::new(target.x + ang.sin() * dist, target.y, target.z + ang.cos() * dist);
            if let Some(i) = self.nearest_idx(p, 4.0, ru) {
                let q = self.idx_pos(i);
                if self.reachable(from, q, self.params.agent_radius) != Some(false) {
                    return Some(q);
                }
            }
        }
        None
    }
}
