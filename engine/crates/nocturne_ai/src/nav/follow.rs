//! Path following: look-ahead target on the polyline, corner rounding, arrival, progress tracking,
//! stuck detection and off-path recovery.
//!
//! The follower never moves the agent; each tick it turns the agent position into a *target point* (and
//! a status). The steering layer decides how to get there. Idea borrowed from the Recast/Godot corridor
//! guides: keep a cursor on the path, steer to a corner/look-ahead point, replan when the corridor is
//! invalid. We keep it a polyline (post-smoothing) instead of a polygon corridor.

use super::{NavGrid, PathSearch};
use glam::Vec3;

#[derive(Clone, Debug)]
pub struct FollowParams {
    /// Look-ahead distance = clamp(speed * lookahead_time, min, max).
    pub lookahead_min: f32,
    pub lookahead_max: f32,
    pub lookahead_time: f32,
    /// Within this horizontal distance of the final point the path is complete.
    pub arrive_radius: f32,
    /// If the furthest path progress grows by less than `stuck_min_progress` for this long: Stuck.
    pub stuck_time: f32,
    pub stuck_min_progress: f32,
    /// Farther than this from the path polyline counts as off-path.
    pub off_path_dist: f32,
    /// Re-validate the remaining path whenever the nav grid changed (dynamic obstacles).
    pub check_blockage: bool,
    /// How far ahead along the path (metres) blockage is checked.
    pub blockage_horizon: f32,
    /// Agent radius used for path validation.
    pub radius: f32,
}

impl Default for FollowParams {
    fn default() -> Self {
        Self {
            lookahead_min: 1.0,
            lookahead_max: 3.0,
            lookahead_time: 0.6,
            arrive_radius: 0.5,
            stuck_time: 1.5,
            stuck_min_progress: 0.25,
            off_path_dist: 2.5,
            check_blockage: true,
            blockage_horizon: 12.0,
            radius: 0.4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FollowStatus {
    /// No path set.
    Idle,
    Following,
    Arrived,
    /// No progress for `stuck_time`: caller (or `update_replan`) should request a new path.
    Stuck,
    /// Too far from the path and no straight way back.
    OffPath,
    /// A dynamic obstacle now blocks the remaining path.
    Blocked,
}

impl FollowStatus {
    pub fn needs_replan(self) -> bool {
        matches!(self, FollowStatus::Stuck | FollowStatus::OffPath | FollowStatus::Blocked)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct FollowOutput {
    pub status: FollowStatus,
    /// Point to steer toward (look-ahead on the path; the goal itself once it is within reach).
    pub target: Vec3,
    /// Path distance left to the goal in metres.
    pub remaining: f32,
    /// True when `target` is the final goal (steering should use `arrive`).
    pub final_leg: bool,
}

#[derive(Clone, Debug)]
pub struct PathFollower {
    pub params: FollowParams,
    path: Vec<Vec3>,
    cum: Vec<f32>,
    seg: usize,
    progress: f32,
    mark_progress: f32,
    mark_timer: f32,
    grid_version: u32,
    status: FollowStatus,
    pub replans: u32,
}

impl PathFollower {
    pub fn new(params: FollowParams) -> Self {
        Self {
            params,
            path: Vec::new(),
            cum: Vec::new(),
            seg: 0,
            progress: 0.0,
            mark_progress: 0.0,
            mark_timer: 0.0,
            grid_version: 0,
            status: FollowStatus::Idle,
            replans: 0,
        }
    }

    pub fn status(&self) -> FollowStatus {
        self.status
    }
    pub fn path(&self) -> &[Vec3] {
        &self.path
    }
    pub fn goal(&self) -> Option<Vec3> {
        self.path.last().copied()
    }
    pub fn has_path(&self) -> bool {
        self.path.len() >= 2 && !matches!(self.status, FollowStatus::Idle)
    }

    pub fn clear(&mut self) {
        self.path.clear();
        self.cum.clear();
        self.status = FollowStatus::Idle;
    }

    /// Adopt a new path (as produced by `find_path`). `nav_version` is `nav.version()` at search time.
    pub fn set_path(&mut self, path: &[Vec3], nav_version: u32) {
        self.path.clear();
        self.path.extend_from_slice(path);
        self.cum.clear();
        let mut acc = 0.0;
        for i in 0..self.path.len() {
            if i > 0 {
                acc += xz(self.path[i] - self.path[i - 1]).length();
            }
            self.cum.push(acc);
        }
        self.seg = 0;
        self.progress = 0.0;
        self.mark_progress = 0.0;
        self.mark_timer = 0.0;
        self.grid_version = nav_version;
        self.status = if self.path.len() >= 2 { FollowStatus::Following } else if self.path.len() == 1 { FollowStatus::Following } else { FollowStatus::Idle };
    }

    /// Plan from `from` to `to` and adopt the path. Returns false if no path exists.
    pub fn plan(&mut self, nav: &NavGrid, search: &mut PathSearch, from: Vec3, to: Vec3) -> bool {
        let mut p = Vec::new();
        if nav.find_path_with(search, from, to, self.params.radius, &mut p) {
            self.set_path(&p, nav.version());
            true
        } else {
            self.clear();
            false
        }
    }

    /// Re-plan to the current goal from `pos`.
    pub fn replan(&mut self, nav: &NavGrid, search: &mut PathSearch, pos: Vec3) -> bool {
        let Some(goal) = self.goal() else { return false };
        self.replans += 1;
        self.plan(nav, search, pos, goal)
    }

    /// `update` that also replans automatically when the status asks for it. If the replan fails the
    /// returned status stays at the problem (Stuck/Blocked/OffPath) so the AI can pick another goal.
    pub fn update_replan(&mut self, nav: &NavGrid, search: &mut PathSearch, pos: Vec3, speed: f32, dt: f32) -> FollowOutput {
        let out = self.update(Some(nav), pos, speed, dt);
        if out.status.needs_replan() && self.replan(nav, search, pos) {
            return self.update(Some(nav), pos, speed, 0.0);
        }
        out
    }

    /// One follower tick. `nav` is optional; with it the follower validates look-ahead segments,
    /// recovers from off-path states and notices newly blocked paths.
    pub fn update(&mut self, nav: Option<&NavGrid>, pos: Vec3, speed: f32, dt: f32) -> FollowOutput {
        let n = self.path.len();
        if n == 0 || self.status == FollowStatus::Idle {
            return FollowOutput { status: FollowStatus::Idle, target: pos, remaining: 0.0, final_leg: false };
        }
        let goal = self.path[n - 1];
        let total = *self.cum.last().unwrap();
        if xz(goal - pos).length() <= self.params.arrive_radius {
            self.status = FollowStatus::Arrived;
            return FollowOutput { status: self.status, target: goal, remaining: 0.0, final_leg: true };
        }
        if n == 1 {
            return FollowOutput { status: FollowStatus::Following, target: goal, remaining: xz(goal - pos).length(), final_leg: true };
        }
        // nearest point on the polyline, scanning forward from the current segment (and one back)
        let lo = self.seg.saturating_sub(1);
        let hi = (self.seg + 10).min(n - 2);
        let mut best = (f32::INFINITY, self.seg, 0.0f32);
        for j in lo..=hi {
            let a = self.path[j];
            let ab = xz(self.path[j + 1] - a);
            let l2 = ab.length_squared();
            let t = if l2 > 1e-9 { (xz(pos - a).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
            let d = (xz(pos - a) - ab * t).length();
            if d < best.0 - 1e-4 {
                best = (d, j, t);
            }
        }
        let (off, seg, t) = best;
        self.seg = seg;
        let s = self.cum[seg] + t * (self.cum[seg + 1] - self.cum[seg]);
        self.progress = self.progress.max(s);

        // stuck detection: the high-water progress must keep growing
        if self.progress - self.mark_progress >= self.params.stuck_min_progress {
            self.mark_progress = self.progress;
            self.mark_timer = 0.0;
        } else {
            self.mark_timer += dt;
        }
        let mut status = FollowStatus::Following;
        if self.mark_timer >= self.params.stuck_time {
            status = FollowStatus::Stuck;
            self.mark_timer = 0.0;
        }

        // dynamic obstacle check on the stretch ahead
        if let Some(nav) = nav {
            if self.params.check_blockage && nav.version() != self.grid_version {
                if self.blocked_ahead(nav, pos, s) {
                    status = FollowStatus::Blocked;
                } else {
                    self.grid_version = nav.version();
                }
            }
        }

        if off > self.params.off_path_dist {
            // off path: try to rejoin at the furthest path point we can see; else ask for a replan
            let mut rejoin = None;
            if let Some(nav) = nav {
                for j in (seg + 1..n).rev().take(12) {
                    if nav.raycast_walkable_r(pos, self.path[j], self.params.radius) {
                        rejoin = Some(self.path[j]);
                        break;
                    }
                }
            }
            match rejoin {
                Some(p) => {
                    self.status = if status.needs_replan() { status } else { FollowStatus::Following };
                    return FollowOutput { status: self.status, target: p, remaining: total - s + off, final_leg: false };
                }
                None => {
                    self.status = FollowStatus::OffPath;
                    return FollowOutput { status: self.status, target: self.point_at(s), remaining: total - s + off, final_leg: false };
                }
            }
        }

        let look = (speed * self.params.lookahead_time).clamp(self.params.lookahead_min, self.params.lookahead_max);
        let mut tgt;
        let mut final_leg;
        let mut l = look;
        loop {
            let target_s = (s + l).min(total);
            tgt = self.point_at(target_s);
            final_leg = total - target_s <= 1e-3;
            let ok = match nav {
                Some(nav) => nav.raycast_walkable_r(pos, tgt, self.params.radius),
                None => true,
            };
            if ok || l <= 0.3 {
                if !ok {
                    // fall back to the next waypoint, which the planner guaranteed visible from the path
                    tgt = self.path[seg + 1];
                    final_leg = seg + 1 == n - 1;
                }
                break;
            }
            l *= 0.5;
        }
        self.status = status;
        FollowOutput { status, target: tgt, remaining: total - s, final_leg }
    }

    fn blocked_ahead(&self, nav: &NavGrid, pos: Vec3, s: f32) -> bool {
        let n = self.path.len();
        let mut prev = pos;
        let end_s = s + self.params.blockage_horizon;
        for j in (self.seg + 1)..n {
            let p = self.path[j];
            if !nav.raycast_walkable_r(prev, p, self.params.radius) {
                return true;
            }
            if self.cum[j] >= end_s {
                break;
            }
            prev = p;
        }
        false
    }

    /// Point at arclength `s` along the path.
    pub fn point_at(&self, s: f32) -> Vec3 {
        let n = self.path.len();
        if n == 0 {
            return Vec3::ZERO;
        }
        if s <= 0.0 || n == 1 {
            return self.path[0];
        }
        let mut j = self.seg.min(n - 2);
        while j > 0 && self.cum[j] > s {
            j -= 1;
        }
        while j + 1 < n - 1 && self.cum[j + 1] < s {
            j += 1;
        }
        let l = self.cum[j + 1] - self.cum[j];
        let t = if l > 1e-6 { ((s - self.cum[j]) / l).clamp(0.0, 1.0) } else { 1.0 };
        self.path[j].lerp(self.path[j + 1], t)
    }

    /// Fraction of the path completed (0..1).
    pub fn progress_fraction(&self) -> f32 {
        let total = self.cum.last().copied().unwrap_or(0.0);
        if total <= 0.0 {
            1.0
        } else {
            (self.progress / total).clamp(0.0, 1.0)
        }
    }
}

#[inline]
fn xz(v: Vec3) -> glam::Vec2 {
    glam::Vec2::new(v.x, v.z)
}
