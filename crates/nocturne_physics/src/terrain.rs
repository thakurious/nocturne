//! Heightfield terrain as a triangle grid. Each cell (ix,iz) is split along its (ix,iz)-(ix+1,iz+1)
//! diagonal into tri 0 = (p00,p01,p11) and tri 1 = (p00,p11,p10); both wind CCW seen from +Y.
//! Block maxima give cheap vertical culling; raycasts walk the grid with a DDA.

use crate::geom::{cast_segment, CastHit, Target};
use glam::Vec3;
use nocturne_core::{Aabb, Heightfield, SurfaceKind};

const BLOCK: usize = 8;

pub struct Terrain {
    pub hf: Heightfield,
    pub surface: SurfaceKind,
    bmax: Vec<f32>,
    bw: usize,
    pub max_h: f32,
}

#[derive(Clone, Copy)]
pub struct Tri {
    pub v: [Vec3; 3],
    pub n: Vec3,
    pub id: u32,
}

impl Terrain {
    pub fn new(hf: Heightfield, surface: SurfaceKind) -> Self {
        let ncx = hf.nx.saturating_sub(1).max(1);
        let ncz = hf.nz.saturating_sub(1).max(1);
        let bw = ncx.div_ceil(BLOCK);
        let bh = ncz.div_ceil(BLOCK);
        let mut bmax = vec![f32::NEG_INFINITY; bw * bh];
        for iz in 0..hf.nz {
            for ix in 0..hf.nx {
                let h = hf.heights[iz * hf.nx + ix] + hf.origin.y;
                // a vertex touches up to 4 blocks
                for dz in 0..2usize {
                    for dx in 0..2usize {
                        if ix < dx || iz < dz {
                            continue;
                        }
                        let cx = (ix - dx).min(ncx - 1) / BLOCK;
                        let cz = (iz - dz).min(ncz - 1) / BLOCK;
                        let b = &mut bmax[cz * bw + cx];
                        if h > *b {
                            *b = h;
                        }
                    }
                }
            }
        }
        let (_, max_h) = hf.min_max_height();
        Terrain { hf, surface, bmax, bw, max_h }
    }

    #[inline]
    pub fn ncx(&self) -> usize {
        self.hf.nx.saturating_sub(1).max(1)
    }
    #[inline]
    pub fn ncz(&self) -> usize {
        self.hf.nz.saturating_sub(1).max(1)
    }

    #[inline]
    pub fn vertex(&self, ix: usize, iz: usize) -> Vec3 {
        let ix = ix.min(self.hf.nx - 1);
        let iz = iz.min(self.hf.nz - 1);
        Vec3::new(
            self.hf.origin.x + ix as f32 * self.hf.cell,
            self.hf.origin.y + self.hf.heights[iz * self.hf.nx + ix],
            self.hf.origin.z + iz as f32 * self.hf.cell,
        )
    }

    #[inline]
    pub fn tri(&self, ix: usize, iz: usize, which: usize) -> Tri {
        let p00 = self.vertex(ix, iz);
        let p10 = self.vertex(ix + 1, iz);
        let p01 = self.vertex(ix, iz + 1);
        let p11 = self.vertex(ix + 1, iz + 1);
        let v = if which == 0 { [p00, p01, p11] } else { [p00, p11, p10] };
        let n = (v[1] - v[0]).cross(v[2] - v[0]).normalize_or_zero();
        let n = if n == Vec3::ZERO { Vec3::Y } else { n };
        Tri { v, n, id: ((iz * self.ncx() + ix) * 2 + which) as u32 }
    }

    /// Inclusive cell range covering the xz extent of `[min,max]`, clamped to the grid.
    #[inline]
    pub fn cell_range(&self, min: Vec3, max: Vec3) -> (usize, usize, usize, usize) {
        let inv = 1.0 / self.hf.cell;
        let f = |v: f32, o: f32, n: usize| -> usize { (((v - o) * inv).floor().max(0.0) as usize).min(n - 1) };
        (
            f(min.x, self.hf.origin.x, self.ncx()),
            f(max.x, self.hf.origin.x, self.ncx()),
            f(min.z, self.hf.origin.z, self.ncz()),
            f(max.z, self.hf.origin.z, self.ncz()),
        )
    }

    /// Upper bound of terrain height under the xz extent of an aabb.
    pub fn max_height_in(&self, min: Vec3, max: Vec3) -> f32 {
        let (x0, x1, z0, z1) = self.cell_range(min, max);
        let mut m = f32::NEG_INFINITY;
        for bz in (z0 / BLOCK)..=(z1 / BLOCK) {
            for bx in (x0 / BLOCK)..=(x1 / BLOCK) {
                m = m.max(self.bmax[bz * self.bw + bx]);
            }
        }
        m
    }

    /// Triangle under world xz (exact same split as collision).
    pub fn tri_at(&self, x: f32, z: f32) -> Tri {
        let inv = 1.0 / self.hf.cell;
        let fx = (x - self.hf.origin.x) * inv;
        let fz = (z - self.hf.origin.z) * inv;
        let ix = (fx.floor().max(0.0) as usize).min(self.ncx() - 1);
        let iz = (fz.floor().max(0.0) as usize).min(self.ncz() - 1);
        let lx = fx - ix as f32;
        let lz = fz - iz as f32;
        self.tri(ix, iz, if lz >= lx { 0 } else { 1 })
    }

    pub fn raycast(&self, o: Vec3, d: Vec3, max_t: f32) -> Option<(f32, Vec3)> {
        let mut t0 = 0.0f32;
        let mut t1 = max_t;
        let mn = Vec3::new(self.hf.origin.x, 0.0, self.hf.origin.z);
        let mx = Vec3::new(self.hf.origin.x + self.hf.size_x(), 0.0, self.hf.origin.z + self.hf.size_z());
        for ax in [0usize, 2] {
            if d[ax].abs() < 1e-12 {
                if o[ax] < mn[ax] || o[ax] > mx[ax] {
                    return None;
                }
            } else {
                let a = (mn[ax] - o[ax]) / d[ax];
                let b = (mx[ax] - o[ax]) / d[ax];
                t0 = t0.max(a.min(b));
                t1 = t1.min(a.max(b));
            }
        }
        if o.y > self.max_h {
            if d.y >= 0.0 {
                return None;
            }
            t0 = t0.max((self.max_h - o.y) / d.y);
        }
        if t0 > t1 {
            return None;
        }
        let p = o + d * t0;
        let inv = 1.0 / self.hf.cell;
        let fx = (p.x - self.hf.origin.x) * inv;
        let fz = (p.z - self.hf.origin.z) * inv;
        let mut ix = (fx.floor().max(0.0) as i64).min(self.ncx() as i64 - 1);
        let mut iz = (fz.floor().max(0.0) as i64).min(self.ncz() as i64 - 1);
        let step_x: i64 = if d.x > 0.0 { 1 } else { -1 };
        let step_z: i64 = if d.z > 0.0 { 1 } else { -1 };
        let big = f32::INFINITY;
        let mut tmax_x = if d.x.abs() < 1e-12 {
            big
        } else {
            let bx = self.hf.origin.x + (ix + (step_x > 0) as i64) as f32 * self.hf.cell;
            (bx - o.x) / d.x
        };
        let mut tmax_z = if d.z.abs() < 1e-12 {
            big
        } else {
            let bz = self.hf.origin.z + (iz + (step_z > 0) as i64) as f32 * self.hf.cell;
            (bz - o.z) / d.z
        };
        let dtx = if d.x.abs() < 1e-12 { big } else { self.hf.cell / d.x.abs() };
        let dtz = if d.z.abs() < 1e-12 { big } else { self.hf.cell / d.z.abs() };
        let mut best: Option<(f32, Vec3)> = None;
        let mut limit = t1;
        loop {
            for w in 0..2 {
                let tri = self.tri(ix as usize, iz as usize, w);
                if let Some(t) = crate::geom::ray_triangle(o, d, tri.v[0], tri.v[1], tri.v[2], limit) {
                    if best.map_or(true, |b| t < b.0) {
                        let n = if tri.n.dot(d) > 0.0 { -tri.n } else { tri.n };
                        best = Some((t, n));
                        limit = t;
                    }
                }
            }
            let t_exit = tmax_x.min(tmax_z);
            if best.is_some() && limit <= t_exit {
                break;
            }
            if t_exit > t1 {
                break;
            }
            if tmax_x < tmax_z {
                ix += step_x;
                tmax_x += dtx;
            } else {
                iz += step_z;
                tmax_z += dtz;
            }
            if ix < 0 || iz < 0 || ix >= self.ncx() as i64 || iz >= self.ncz() as i64 {
                break;
            }
        }
        best
    }

    /// Sweep a capsule/sphere (segment a-b, radius) along unit `dir`.
    pub fn cast(&self, a: Vec3, b: Vec3, radius: f32, dir: Vec3, max_t: f32) -> Option<CastHit> {
        let mut best: Option<CastHit> = None;
        let mut best_t = max_t;
        let chunk = 4.0f32;
        let mut s = 0.0f32;
        loop {
            let e = (s + chunk).min(max_t);
            let mut bb = Aabb::EMPTY;
            for off in [dir * s, dir * e] {
                bb.grow(a + off);
                bb.grow(b + off);
            }
            let bb = bb.expanded(radius + 0.02);
            if self.max_height_in(bb.min, bb.max) >= bb.min.y {
                let (x0, x1, z0, z1) = self.cell_range(bb.min, bb.max);
                for iz in z0..=z1 {
                    for ix in x0..=x1 {
                        for w in 0..2 {
                            let tri = self.tri(ix, iz, w);
                            let ymin = tri.v[0].y.min(tri.v[1].y).min(tri.v[2].y);
                            if ymin > bb.max.y {
                                continue;
                            }
                            let tg = Target::Tri { a: tri.v[0], b: tri.v[1], c: tri.v[2], n: tri.n };
                            if let Some(h) = cast_segment(a, b, radius, dir, best_t, &tg) {
                                if h.t <= best_t {
                                    best_t = h.t;
                                    best = Some(h);
                                }
                            }
                        }
                    }
                }
            }
            if best.is_some() && best_t <= e {
                break;
            }
            if e >= max_t {
                break;
            }
            s = e;
        }
        best
    }

    /// True if the segment a-b inflated by `radius` touches the terrain.
    pub fn overlaps_capsule(&self, a: Vec3, b: Vec3, radius: f32) -> bool {
        let mut bb = Aabb::EMPTY;
        bb.grow(a);
        bb.grow(b);
        let bb = bb.expanded(radius);
        if self.max_height_in(bb.min, bb.max) < bb.min.y {
            return false;
        }
        let (x0, x1, z0, z1) = self.cell_range(bb.min, bb.max);
        for iz in z0..=z1 {
            for ix in x0..=x1 {
                for w in 0..2 {
                    let tri = self.tri(ix, iz, w);
                    let tg = Target::Tri { a: tri.v[0], b: tri.v[1], c: tri.v[2], n: tri.n };
                    if crate::geom::seg_dist(a, b, &tg).d <= radius {
                        return true;
                    }
                }
            }
        }
        false
    }
}
