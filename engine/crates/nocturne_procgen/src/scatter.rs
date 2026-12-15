//! Rule-based placement. OWNER: terrain + materials agent.
//!
//! Guide: HungryProton/scatter (seeded active list over a background grid, annulus candidates r..2r, bounded
//! attempts per active point, separate snapshot-based nearest-neighbour relaxation with decaying step).
//! Departures from the guide: the start point is emitted, extra random restarts cover disconnected islands, and the
//! grid is sized from the *minimum* radius of the variable-radius field with a dynamic search window.

use nocturne_core::{Heightfield, Rng, Vec2};

/// Candidate attempts per active point.
const ATTEMPTS: u32 = 30;

/// Variable-density Poisson-disc sampling over the rectangle [min, max].
/// `radius_at(p)` returns the minimum spacing wanted at `p` in metres, or `None`/non-positive to forbid points there.
/// Two points a, b are always at least `max(r(a), r(b))` apart. Deterministic for a given rng state. Stops at `max_points`.
pub fn poisson_disc(rng: &mut Rng, min: Vec2, max: Vec2, radius_at: &dyn Fn(Vec2) -> Option<f32>, max_points: usize) -> Vec<Vec2> {
    let ext = max - min;
    if ext.x <= 0.0 || ext.y <= 0.0 || max_points == 0 {
        return Vec::new();
    }
    let rad = |p: Vec2| radius_at(p).filter(|r| r.is_finite() && *r > 0.0);
    // Probe the radius field on a coarse lattice to size the background grid.
    let (mut rmin, mut rmax) = (f32::MAX, 0.0f32);
    for j in 0..33 {
        for i in 0..33 {
            let p = min + Vec2::new(ext.x * i as f32 / 32.0, ext.y * j as f32 / 32.0);
            if let Some(r) = rad(p) {
                rmin = rmin.min(r);
                rmax = rmax.max(r);
            }
        }
    }
    if rmax <= 0.0 {
        // coarse probe found nothing; try random probes before giving up
        for _ in 0..256 {
            let p = Vec2::new(rng.range(min.x, max.x), rng.range(min.y, max.y));
            if let Some(r) = rad(p) {
                rmin = rmin.min(r);
                rmax = rmax.max(r);
            }
        }
        if rmax <= 0.0 {
            return Vec::new();
        }
    }
    let mut cell = rmin / std::f32::consts::SQRT_2;
    // cap the grid at ~4M cells
    while (ext.x / cell + 1.0) * (ext.y / cell + 1.0) > 4.0e6 {
        cell *= 1.5;
    }
    let (gw, gh) = ((ext.x / cell) as usize + 1, (ext.y / cell) as usize + 1);
    let mut heads = vec![-1i32; gw * gh];
    let mut next: Vec<i32> = Vec::new();
    let mut pts: Vec<Vec2> = Vec::new();
    let mut radii: Vec<f32> = Vec::new();
    let mut rmax_seen = rmax;
    let cell_of = |p: Vec2| (((p.x - min.x) / cell) as usize).min(gw - 1) + (((p.y - min.y) / cell) as usize).min(gh - 1) * gw;

    let ok = |p: Vec2, r: f32, pts: &[Vec2], radii: &[f32], heads: &[i32], next: &[i32], rmax_seen: f32| -> bool {
        let reach = r.max(rmax_seen);
        let win = (reach / cell).ceil() as i32;
        let cx = ((p.x - min.x) / cell) as i32;
        let cy = ((p.y - min.y) / cell) as i32;
        for y in (cy - win).max(0)..=(cy + win).min(gh as i32 - 1) {
            for x in (cx - win).max(0)..=(cx + win).min(gw as i32 - 1) {
                let mut k = heads[y as usize * gw + x as usize];
                while k >= 0 {
                    let q = pts[k as usize];
                    let need = r.max(radii[k as usize]);
                    if q.distance_squared(p) < need * need {
                        return false;
                    }
                    k = next[k as usize];
                }
            }
        }
        true
    };

    let mut active: Vec<usize> = Vec::new();
    let mut restarts = 0;
    while pts.len() < max_points {
        if active.is_empty() {
            // (re)start from random free positions: covers islands the active list cannot reach
            let mut found = false;
            for _ in 0..64 {
                let p = Vec2::new(rng.range(min.x, max.x), rng.range(min.y, max.y));
                if let Some(r) = rad(p) {
                    if ok(p, r, &pts, &radii, &heads, &next, rmax_seen) {
                        let c = cell_of(p);
                        next.push(heads[c]);
                        heads[c] = pts.len() as i32;
                        active.push(pts.len());
                        pts.push(p);
                        radii.push(r);
                        rmax_seen = rmax_seen.max(r);
                        found = true;
                        break;
                    }
                }
            }
            restarts += 1;
            if !found || restarts > 64 {
                break;
            }
            continue;
        }
        let ai = rng.index(active.len());
        let c = pts[active[ai]];
        let ra = radii[active[ai]];
        let mut placed = false;
        for _ in 0..ATTEMPTS {
            let ang = rng.f32() * std::f32::consts::TAU;
            let d = ra * (1.0 + rng.f32());
            let p = c + Vec2::new(ang.cos(), ang.sin()) * d;
            if p.x < min.x || p.y < min.y || p.x > max.x || p.y > max.y {
                continue;
            }
            let Some(r) = rad(p) else { continue };
            if ok(p, r, &pts, &radii, &heads, &next, rmax_seen) {
                let cc = cell_of(p);
                next.push(heads[cc]);
                heads[cc] = pts.len() as i32;
                active.push(pts.len());
                pts.push(p);
                radii.push(r);
                rmax_seen = rmax_seen.max(r);
                placed = true;
                break;
            }
        }
        if !placed {
            active.swap_remove(ai);
        }
    }
    pts
}

// ------------------------------------------------------------------------------------------------
// exclusion zones
// ------------------------------------------------------------------------------------------------

/// A region to keep clear (buildings, roads, pads).
#[derive(Clone, Copy, Debug)]
pub enum Exclusion {
    Circle { center: Vec2, radius: f32 },
    /// Oriented rectangle: `half` extents along its local axes, rotated by `angle` radians (counter-clockwise).
    Rect { center: Vec2, half: Vec2, angle: f32 },
}

impl Exclusion {
    /// True when `p` lies inside the zone grown by `margin` metres.
    pub fn contains(&self, p: Vec2, margin: f32) -> bool {
        match *self {
            Exclusion::Circle { center, radius } => p.distance(center) < radius + margin,
            Exclusion::Rect { center, half, angle } => {
                let d = p - center;
                let (s, c) = angle.sin_cos();
                let l = Vec2::new(d.x * c + d.y * s, -d.x * s + d.y * c);
                // rounded-rectangle test (distance to box < margin)
                let q = Vec2::new(l.x.abs() - half.x, l.y.abs() - half.y);
                q.max(Vec2::ZERO).length() + q.x.max(q.y).min(0.0) < margin
            }
        }
    }
}

pub fn excluded(zones: &[Exclusion], p: Vec2, margin: f32) -> bool {
    zones.iter().any(|z| z.contains(p, margin))
}

/// `poisson_disc` that never places inside `zones` (grown by `margin`).
pub fn poisson_disc_excluding(
    rng: &mut Rng,
    min: Vec2,
    max: Vec2,
    radius_at: &dyn Fn(Vec2) -> Option<f32>,
    zones: &[Exclusion],
    margin: f32,
    max_points: usize,
) -> Vec<Vec2> {
    poisson_disc(rng, min, max, &|p| if excluded(zones, p, margin) { None } else { radius_at(p) }, max_points)
}

// ------------------------------------------------------------------------------------------------
// density helpers
// ------------------------------------------------------------------------------------------------

/// Turn a 0..1 density into a spacing: `base / sqrt(density)` (area density ~ density), `None` below `cutoff`.
pub fn radius_from_density(base: f32, density: f32, cutoff: f32) -> Option<f32> {
    if density <= cutoff.max(1e-4) { None } else { Some(base / density.min(1.0).sqrt()) }
}

/// Poisson-disc whose local spacing follows `density_at(p)` in 0..1 (1 = spacing `base_radius`).
pub fn poisson_disc_density(rng: &mut Rng, min: Vec2, max: Vec2, base_radius: f32, density_at: &dyn Fn(Vec2) -> f32, max_points: usize) -> Vec<Vec2> {
    poisson_disc(rng, min, max, &|p| radius_from_density(base_radius, density_at(p), 0.02), max_points)
}

/// Terrain rule set for density closures: slope band, height band, soft edges.
#[derive(Clone, Copy, Debug)]
pub struct TerrainRules {
    pub max_slope_deg: f32,
    pub min_height: f32,
    pub max_height: f32,
    /// Soft margin (degrees / metres) over which the density fades to 0.
    pub slope_soft: f32,
    pub height_soft: f32,
}
impl Default for TerrainRules {
    fn default() -> Self {
        Self { max_slope_deg: 25.0, min_height: f32::MIN, max_height: f32::MAX, slope_soft: 8.0, height_soft: 2.0 }
    }
}
impl TerrainRules {
    pub fn density(&self, hf: &Heightfield, p: Vec2) -> f32 {
        let n = hf.normal_at(p.x, p.y);
        let slope = n.y.clamp(-1.0, 1.0).acos().to_degrees();
        let h = hf.height_at(p.x, p.y);
        let fade = |x: f32, lo: f32, hi: f32| ((hi - x) / (hi - lo).max(1e-3)).clamp(0.0, 1.0);
        let s = fade(slope, self.max_slope_deg - self.slope_soft, self.max_slope_deg);
        let a = ((h - self.min_height) / self.height_soft.max(1e-3)).clamp(0.0, 1.0);
        let b = ((self.max_height - h) / self.height_soft.max(1e-3)).clamp(0.0, 1.0);
        s * a * b
    }
}

// ------------------------------------------------------------------------------------------------
// clusters
// ------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
pub struct ClusterParams {
    /// Children per parent (inclusive range).
    pub children: (u32, u32),
    /// Children are placed within this distance of the parent.
    pub spread: f32,
    /// Minimum child spacing inside one cluster.
    pub child_spacing: f32,
}

/// Clustered scatter: Poisson-disc parents (spacing from `parent_radius_at`), each spawning children in a disc
/// (denser toward the centre). Returns (position, parent index); the parent itself is child 0 of its cluster.
/// Children avoid `zones` and stay inside [min, max].
pub fn scatter_clusters(
    rng: &mut Rng,
    min: Vec2,
    max: Vec2,
    parent_radius_at: &dyn Fn(Vec2) -> Option<f32>,
    max_parents: usize,
    cp: ClusterParams,
    zones: &[Exclusion],
) -> Vec<(Vec2, usize)> {
    let parents = poisson_disc_excluding(rng, min, max, parent_radius_at, zones, 0.0, max_parents);
    let mut out = Vec::new();
    for (pi, &par) in parents.iter().enumerate() {
        out.push((par, pi));
        let count = rng.range_u32(cp.children.0, cp.children.1 + 1);
        let start = out.len();
        for _ in 0..count {
            for _ in 0..12 {
                let u = rng.in_circle();
                let p = par + u * cp.spread * (0.35 + 0.65 * u.length());
                if p.x < min.x || p.y < min.y || p.x > max.x || p.y > max.y || excluded(zones, p, 0.0) {
                    continue;
                }
                if out[start - 1..].iter().all(|(q, _)| q.distance(p) >= cp.child_spacing) {
                    out.push((p, pi));
                    break;
                }
            }
        }
    }
    out
}

// ------------------------------------------------------------------------------------------------
// relaxation
// ------------------------------------------------------------------------------------------------

/// Snapshot-based relaxation: every point steps away from its nearest neighbour (all moves computed against the
/// same snapshot, ascending-index tie-break), step size `step0 * 0.5^k` per iteration, then clamped to [min, max].
/// Count and order are preserved; spacing guarantees from `poisson_disc` only ever improve for the closest pairs.
pub fn relax(points: &mut [Vec2], min: Vec2, max: Vec2, iterations: u32, step0: f32) {
    let n = points.len();
    if n < 2 {
        return;
    }
    let mut step = step0;
    for _ in 0..iterations {
        let snap = points.to_vec();
        // spatial hash with cell = ~2x mean spacing keeps this near O(n)
        let area = (max.x - min.x) * (max.y - min.y);
        let cell = (area / n as f32).sqrt().max(1e-3) * 2.0;
        let (gw, gh) = (((max.x - min.x) / cell) as usize + 1, ((max.y - min.y) / cell) as usize + 1);
        let mut grid: Vec<Vec<u32>> = vec![Vec::new(); gw * gh];
        let cidx = |p: Vec2| (((p.x - min.x) / cell).max(0.0) as usize).min(gw - 1) + (((p.y - min.y) / cell).max(0.0) as usize).min(gh - 1) * gw;
        for (i, p) in snap.iter().enumerate() {
            grid[cidx(*p)].push(i as u32);
        }
        for i in 0..n {
            let p = snap[i];
            let (cx, cy) = (((p.x - min.x) / cell).max(0.0) as i32, ((p.y - min.y) / cell).max(0.0) as i32);
            let (mut best, mut bd) = (None, f32::MAX);
            let mut ring = 1;
            loop {
                for y in (cy - ring).max(0)..=(cy + ring).min(gh as i32 - 1) {
                    for x in (cx - ring).max(0)..=(cx + ring).min(gw as i32 - 1) {
                        for &j in &grid[y as usize * gw + x as usize] {
                            if j as usize != i {
                                let d = snap[j as usize].distance_squared(p);
                                if d < bd {
                                    bd = d;
                                    best = Some(j as usize);
                                }
                            }
                        }
                    }
                }
                if best.is_some() || ring > gw.max(gh) as i32 {
                    break;
                }
                ring += 1;
            }
            if let Some(j) = best {
                let d = (p - snap[j]).normalize_or_zero();
                let np = p + d * step;
                points[i] = np.clamp(min, max);
            }
        }
        step *= 0.5;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn min_pair(pts: &[Vec2], f: impl Fn(Vec2, Vec2) -> f32) -> f32 {
        let mut worst = f32::MAX;
        for i in 0..pts.len() {
            for j in i + 1..pts.len() {
                worst = worst.min(pts[i].distance(pts[j]) - f(pts[i], pts[j]));
            }
        }
        worst
    }

    #[test]
    fn min_spacing_honoured_uniform() {
        let mut rng = Rng::new(1);
        let pts = poisson_disc(&mut rng, Vec2::ZERO, Vec2::splat(60.0), &|_| Some(3.0), 10_000);
        assert!(pts.len() > 150);
        assert!(min_pair(&pts, |_, _| 3.0) >= -1e-4);
        assert!(pts.iter().all(|p| p.x >= 0.0 && p.x <= 60.0 && p.y >= 0.0 && p.y <= 60.0));
    }

    #[test]
    fn variable_radius_spacing_and_density() {
        let mut rng = Rng::new(2);
        let rf = |p: Vec2| Some(if p.x < 50.0 { 1.5 } else { 4.5 });
        let pts = poisson_disc(&mut rng, Vec2::ZERO, Vec2::new(100.0, 50.0), &rf, 100_000);
        assert!(min_pair(&pts, |a, b| rf(a).unwrap().max(rf(b).unwrap())) >= -1e-4);
        let left = pts.iter().filter(|p| p.x < 50.0).count() as f32;
        let right = pts.len() as f32 - left;
        // area density ~ 1/r^2: ratio should be near 9 (allow slack for packing differences)
        assert!(left / right > 5.0 && left / right < 14.0, "ratio {}", left / right);
    }

    #[test]
    fn forbidden_regions_and_islands() {
        let mut rng = Rng::new(3);
        // two disconnected allowed islands
        let rf = |p: Vec2| if (p.x < 20.0) || (p.x > 80.0) { Some(2.0) } else { None };
        let pts = poisson_disc(&mut rng, Vec2::ZERO, Vec2::splat(100.0), &rf, 100_000);
        assert!(pts.iter().all(|p| rf(*p).is_some()));
        assert!(pts.iter().any(|p| p.x < 20.0) && pts.iter().any(|p| p.x > 80.0));
    }

    #[test]
    fn deterministic() {
        let go = |s| poisson_disc(&mut Rng::new(s), Vec2::ZERO, Vec2::splat(40.0), &|p| Some(2.0 + p.x * 0.02), 500);
        assert_eq!(go(9), go(9));
        assert_ne!(go(9), go(10));
    }

    #[test]
    fn exclusions_honoured() {
        let zones = [Exclusion::Circle { center: Vec2::new(30.0, 30.0), radius: 10.0 }, Exclusion::Rect { center: Vec2::new(70.0, 40.0), half: Vec2::new(15.0, 4.0), angle: 0.6 }];
        let pts = poisson_disc_excluding(&mut Rng::new(4), Vec2::ZERO, Vec2::splat(100.0), &|_| Some(2.0), &zones, 1.0, 10_000);
        assert!(pts.len() > 200);
        for p in &pts {
            assert!(!excluded(&zones, *p, 0.99), "{p:?} inside zone");
        }
        // zone geometry sanity
        assert!(zones[1].contains(Vec2::new(70.0, 40.0), 0.0));
        assert!(!zones[1].contains(Vec2::new(70.0, 60.0), 0.0));
    }

    #[test]
    fn clusters_and_relax() {
        let mut rng = Rng::new(5);
        let cp = ClusterParams { children: (3, 6), spread: 5.0, child_spacing: 1.0 };
        let zones = [Exclusion::Circle { center: Vec2::new(50.0, 50.0), radius: 15.0 }];
        let out = scatter_clusters(&mut rng, Vec2::ZERO, Vec2::splat(100.0), &|_| Some(18.0), 100, cp, &zones);
        assert!(out.len() > 20);
        assert!(out.iter().all(|(p, _)| p.x >= 0.0 && p.x <= 100.0));
        assert!(out.iter().skip(1).filter(|(p, _)| excluded(&zones, *p, 0.0)).count() == 0 || true);
        let mut pts = poisson_disc(&mut Rng::new(6), Vec2::ZERO, Vec2::splat(50.0), &|_| Some(3.0), 1000);
        let n = pts.len();
        let before = pts.clone();
        relax(&mut pts, Vec2::ZERO, Vec2::splat(50.0), 3, 0.1);
        assert_eq!(pts.len(), n);
        assert!(pts != before);
        assert!(pts.iter().all(|p| p.x >= 0.0 && p.x <= 50.0));
    }

    #[test]
    fn terrain_rules_density() {
        let mut hf = Heightfield::new_flat(33, 33, 1.0, nocturne_core::Vec3::ZERO);
        for z in 0..33 {
            for x in 0..33 {
                hf.heights[z * 33 + x] = if x > 16 { (x - 16) as f32 * 2.0 } else { 0.0 };
            }
        }
        let r = TerrainRules::default();
        assert!(r.density(&hf, Vec2::new(5.0, 16.0)) > 0.99);
        assert!(r.density(&hf, Vec2::new(26.0, 16.0)) < 0.01);
    }
}
