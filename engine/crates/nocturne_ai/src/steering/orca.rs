//! ORCA (optimal reciprocal collision avoidance) for walkers on the XZ plane, following the RVO2 guide:
//! per neighbour build a half-plane of permitted velocities (cutoff-circle / leg / overlap cases),
//! share responsibility 50/50 (100% against static agents), then pick the permitted velocity closest to
//! the preferred one with the 2D incremental linear program, falling back to the minimum-violation
//! LP3 repair when infeasible. A uniform grid finds neighbours (deterministic counting sort).
//! Static polygon obstacles are NOT handled here: use nav + probe avoidance for walls, and model
//! static agents (`is_static`) for pillars/crates.

use glam::Vec2;

const EPS: f32 = 1e-5;

#[derive(Clone, Copy, Debug)]
pub struct OrcaAgent {
    pub pos: Vec2,
    pub vel: Vec2,
    pub radius: f32,
    pub max_speed: f32,
    pub pref_vel: Vec2,
    /// Never moves; others take full responsibility for avoiding it.
    pub is_static: bool,
}

impl OrcaAgent {
    pub fn new(pos: Vec2, vel: Vec2, radius: f32, max_speed: f32, pref_vel: Vec2) -> Self {
        Self { pos, vel, radius, max_speed, pref_vel, is_static: false }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct OrcaParams {
    /// How far ahead (s) agents plan to avoid each other.
    pub time_horizon: f32,
    /// Neighbour search radius (m); should be about max_speed * time_horizon + radii.
    pub neighbor_dist: f32,
    pub max_neighbors: usize,
    /// Simulation step, used for the already-overlapping case.
    pub dt: f32,
    /// Magnitude (m/s) of a tiny deterministic per-agent perturbation of the preferred velocity that
    /// breaks perfect-symmetry deadlocks (RVO2's own circle demo does the same).
    pub perturb: f32,
    /// Fraction of the preferred speed added sideways (a consistent "pass on the right" convention).
    /// Gives crowds a roundabout-style swirl instead of freezing in perfectly symmetric jams.
    pub right_bias: f32,
}

impl Default for OrcaParams {
    fn default() -> Self {
        Self { time_horizon: 3.0, neighbor_dist: 8.0, max_neighbors: 12, dt: 1.0 / 60.0, perturb: 1e-3, right_bias: 0.1 }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Line {
    point: Vec2,
    dir: Vec2,
}

#[inline]
fn det(a: Vec2, b: Vec2) -> f32 {
    a.x * b.y - a.y * b.x
}

#[derive(Default)]
pub struct Orca {
    pub params: OrcaParams,
    lines: Vec<Line>,
    proj: Vec<Line>,
    cell_start: Vec<u32>,
    cell_items: Vec<u32>,
    cell_of: Vec<u32>,
    nbrs: Vec<(f32, u32)>,
    grid_min: Vec2,
    grid_w: usize,
    grid_h: usize,
    /// Number of agents whose LP was infeasible last call (diagnostic).
    pub infeasible: usize,
    frame: u32,
}

impl Orca {
    pub fn new(params: OrcaParams) -> Self {
        Self { params, ..Default::default() }
    }

    /// Compute a collision-free velocity for every agent. `out` is resized to `agents.len()`.
    pub fn compute(&mut self, agents: &[OrcaAgent], out: &mut Vec<Vec2>) {
        out.clear();
        out.resize(agents.len(), Vec2::ZERO);
        self.build_grid(agents);
        self.infeasible = 0;
        self.frame = self.frame.wrapping_add(1);
        for i in 0..agents.len() {
            self.gather(agents, i);
            out[i] = self.solve(agents, i);
        }
    }

    fn build_grid(&mut self, agents: &[OrcaAgent]) {
        let n = agents.len();
        self.cell_of.clear();
        if n == 0 {
            return;
        }
        let cs = self.params.neighbor_dist.max(0.5);
        let (mut mn, mut mx) = (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY));
        for a in agents {
            mn = mn.min(a.pos);
            mx = mx.max(a.pos);
        }
        self.grid_min = mn;
        self.grid_w = (((mx.x - mn.x) / cs) as usize + 1).min(2048);
        self.grid_h = (((mx.y - mn.y) / cs) as usize + 1).min(2048);
        let cells = self.grid_w * self.grid_h;
        self.cell_start.clear();
        self.cell_start.resize(cells + 1, 0);
        for a in agents {
            let c = self.cell_index(a.pos, cs);
            self.cell_of.push(c as u32);
            self.cell_start[c + 1] += 1;
        }
        for c in 0..cells {
            self.cell_start[c + 1] += self.cell_start[c];
        }
        self.cell_items.clear();
        self.cell_items.resize(n, 0);
        let mut fill = self.cell_start.clone();
        for (i, &c) in self.cell_of.iter().enumerate() {
            self.cell_items[fill[c as usize] as usize] = i as u32;
            fill[c as usize] += 1;
        }
    }

    fn cell_index(&self, p: Vec2, cs: f32) -> usize {
        let x = (((p.x - self.grid_min.x) / cs) as usize).min(self.grid_w - 1);
        let y = (((p.y - self.grid_min.y) / cs) as usize).min(self.grid_h - 1);
        y * self.grid_w + x
    }

    fn gather(&mut self, agents: &[OrcaAgent], i: usize) {
        self.nbrs.clear();
        let cs = self.params.neighbor_dist.max(0.5);
        let range2 = self.params.neighbor_dist * self.params.neighbor_dist;
        let c = self.cell_of[i] as usize;
        let (cx, cy) = ((c % self.grid_w) as i32, (c / self.grid_w) as i32);
        let _ = cs;
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (x, y) = (cx + dx, cy + dy);
                if x < 0 || y < 0 || x >= self.grid_w as i32 || y >= self.grid_h as i32 {
                    continue;
                }
                let cell = y as usize * self.grid_w + x as usize;
                for k in self.cell_start[cell]..self.cell_start[cell + 1] {
                    let j = self.cell_items[k as usize] as usize;
                    if j == i {
                        continue;
                    }
                    let d2 = (agents[j].pos - agents[i].pos).length_squared();
                    if d2 < range2 {
                        self.nbrs.push((d2, j as u32));
                    }
                }
            }
        }
        // nearest first, ties by index: deterministic regardless of grid traversal
        self.nbrs.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap().then(a.1.cmp(&b.1)));
        self.nbrs.truncate(self.params.max_neighbors);
    }

    fn solve(&mut self, agents: &[OrcaAgent], i: usize) -> Vec2 {
        let me = &agents[i];
        if me.is_static {
            return Vec2::ZERO;
        }
        let inv_t = 1.0 / self.params.time_horizon;
        let inv_dt = 1.0 / self.params.dt;
        self.lines.clear();
        for &(_, j) in &self.nbrs {
            let o = &agents[j as usize];
            let mut rel_pos = o.pos - me.pos;
            let rel_vel = me.vel - o.vel;
            let dist_sq = rel_pos.length_squared();
            let r = me.radius + o.radius;
            let r_sq = r * r;
            if dist_sq < 1e-10 {
                // coincident: deterministic antisymmetric fallback direction
                rel_pos = if (i as u32) < j { Vec2::new(1e-3, 0.0) } else { Vec2::new(-1e-3, 0.0) };
            }
            let dist_sq = rel_pos.length_squared();
            let (dir, u);
            if dist_sq > r_sq {
                let w = rel_vel - rel_pos * inv_t;
                let w_sq = w.length_squared();
                let dot1 = w.dot(rel_pos);
                if dot1 < 0.0 && dot1 * dot1 > r_sq * w_sq {
                    let w_len = w_sq.sqrt();
                    let unit_w = w / w_len;
                    dir = Vec2::new(unit_w.y, -unit_w.x);
                    u = unit_w * (r * inv_t - w_len);
                } else {
                    let leg = (dist_sq - r_sq).sqrt();
                    if det(rel_pos, w) > 0.0 {
                        dir = Vec2::new(rel_pos.x * leg - rel_pos.y * r, rel_pos.x * r + rel_pos.y * leg) / dist_sq;
                    } else {
                        dir = -Vec2::new(rel_pos.x * leg + rel_pos.y * r, -rel_pos.x * r + rel_pos.y * leg) / dist_sq;
                    }
                    u = rel_vel.dot(dir) * dir - rel_vel;
                }
            } else {
                let w = rel_vel - rel_pos * inv_dt;
                let w_len = w.length().max(1e-6);
                let unit_w = w / w_len;
                dir = Vec2::new(unit_w.y, -unit_w.x);
                u = unit_w * (r * inv_dt - w_len);
            }
            let share = if o.is_static { 1.0 } else { 0.5 };
            self.lines.push(Line { point: me.vel + u * share, dir });
        }
        let mut result = Vec2::ZERO;
        let n = self.lines.len();
        let ang = nocturne_core::rng::hash01(i as u32, self.frame, 0x0cca) * std::f32::consts::TAU;
        let pref = me.pref_vel + Vec2::new(me.pref_vel.y, -me.pref_vel.x) * self.params.right_bias + Vec2::new(ang.cos(), ang.sin()) * self.params.perturb;
        let fail = linear_program2(&self.lines, me.max_speed, pref, false, &mut result);
        if fail < n {
            self.infeasible += 1;
            linear_program3(&self.lines, fail, me.max_speed, &mut self.proj, &mut result);
        }
        result
    }
}

fn linear_program1(lines: &[Line], n: usize, radius: f32, opt: Vec2, dir_opt: bool, result: &mut Vec2) -> bool {
    let l = lines[n];
    let dot = l.point.dot(l.dir);
    let disc = dot * dot + radius * radius - l.point.length_squared();
    if disc < 0.0 {
        return false;
    }
    let sq = disc.sqrt();
    let (mut t_left, mut t_right) = (-dot - sq, -dot + sq);
    for li in &lines[..n] {
        let denom = det(l.dir, li.dir);
        let numer = det(li.dir, l.point - li.point);
        if denom.abs() <= EPS {
            if numer < 0.0 {
                return false;
            }
            continue;
        }
        let t = numer / denom;
        if denom >= 0.0 {
            t_right = t_right.min(t);
        } else {
            t_left = t_left.max(t);
        }
        if t_left > t_right {
            return false;
        }
    }
    if dir_opt {
        *result = if opt.dot(l.dir) > 0.0 { l.point + l.dir * t_right } else { l.point + l.dir * t_left };
    } else {
        let t = l.dir.dot(opt - l.point);
        *result = if t < t_left {
            l.point + l.dir * t_left
        } else if t > t_right {
            l.point + l.dir * t_right
        } else {
            l.point + l.dir * t
        };
    }
    true
}

fn linear_program2(lines: &[Line], radius: f32, opt: Vec2, dir_opt: bool, result: &mut Vec2) -> usize {
    if dir_opt {
        *result = opt * radius;
    } else if opt.length_squared() > radius * radius {
        *result = opt.normalize() * radius;
    } else {
        *result = opt;
    }
    for i in 0..lines.len() {
        if det(lines[i].dir, lines[i].point - *result) > 0.0 {
            let tmp = *result;
            if !linear_program1(lines, i, radius, opt, dir_opt, result) {
                *result = tmp;
                return i;
            }
        }
    }
    lines.len()
}

fn linear_program3(lines: &[Line], begin: usize, radius: f32, proj: &mut Vec<Line>, result: &mut Vec2) {
    let mut distance = 0.0f32;
    for i in begin..lines.len() {
        if det(lines[i].dir, lines[i].point - *result) > distance {
            proj.clear();
            for j in 0..i {
                let d = det(lines[i].dir, lines[j].dir);
                let point;
                if d.abs() <= EPS {
                    if lines[i].dir.dot(lines[j].dir) > 0.0 {
                        continue;
                    }
                    point = (lines[i].point + lines[j].point) * 0.5;
                } else {
                    point = lines[i].point + lines[i].dir * (det(lines[j].dir, lines[i].point - lines[j].point) / d);
                }
                proj.push(Line { point, dir: (lines[j].dir - lines[i].dir).normalize_or_zero() });
            }
            let tmp = *result;
            let opt = Vec2::new(-lines[i].dir.y, lines[i].dir.x);
            if linear_program2(proj, radius, opt, true, result) < proj.len() {
                *result = tmp;
            }
            distance = det(lines[i].dir, lines[i].point - *result);
        }
    }
}
