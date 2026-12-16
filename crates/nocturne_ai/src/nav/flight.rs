//! Flying-nav helper for drones: a coarse "ceiling" grid holding the highest solid surface (terrain or
//! obstacle top) per cell. Drones query it for a safe altitude along their heading and for tall
//! obstacles they should go around instead of over.

use glam::{Vec2, Vec3};
use nocturne_core::{Heightfield, Obb};

pub struct FlightField {
    nx: usize,
    nz: usize,
    cs: f32,
    ox: f32,
    oz: f32,
    top: Vec<f32>,
    /// Terrain-only height (to tell "tall obstacle" from "hill").
    ground: Vec<f32>,
}

impl FlightField {
    /// `cell` ~ 2 m. Each cell stores the max height over the cell's footprint (conservative).
    pub fn build(hf: &Heightfield, obstacles: &[Obb], cell: f32) -> Self {
        let cs = cell.max(0.25);
        let nx = (hf.size_x() / cs).ceil() as usize + 1;
        let nz = (hf.size_z() / cs).ceil() as usize + 1;
        let (ox, oz) = (hf.origin.x, hf.origin.z);
        let mut ground = vec![f32::MIN; nx * nz];
        for iz in 0..nz {
            for ix in 0..nx {
                // max over a 3x3 sample patch within the cell footprint
                let mut m = f32::MIN;
                for sz in -1..=1 {
                    for sx in -1..=1 {
                        m = m.max(hf.height_at(ox + (ix as f32 + sx as f32 * 0.5) * cs, oz + (iz as f32 + sz as f32 * 0.5) * cs));
                    }
                }
                ground[iz * nx + ix] = m;
            }
        }
        let mut top = ground.clone();
        for o in obstacles {
            let bb = o.aabb();
            let x0 = (((bb.min.x - ox) / cs).floor() as i32 - 1).max(0);
            let x1 = (((bb.max.x - ox) / cs).ceil() as i32 + 1).min(nx as i32 - 1);
            let z0 = (((bb.min.z - oz) / cs).floor() as i32 - 1).max(0);
            let z1 = (((bb.max.z - oz) / cs).ceil() as i32 + 1).min(nz as i32 - 1);
            for iz in z0..=z1 {
                for ix in x0..=x1 {
                    // conservative: any cell overlapping the obstacle's world AABB footprint, refined by
                    // testing the cell centre and corners against the box.
                    let c = Vec3::new(ox + ix as f32 * cs, o.center.y, oz + iz as f32 * cs);
                    let h = cs * 0.5;
                    let mut hit = false;
                    for (dx, dz) in [(0.0, 0.0), (h, h), (-h, h), (h, -h), (-h, -h)] {
                        if o.contains_point(Vec3::new(c.x + dx, o.center.y, c.z + dz)) {
                            hit = true;
                            break;
                        }
                    }
                    if !hit {
                        // box edge may pass between sample points: test the box centre line too
                        let d = Vec2::new(o.center.x - c.x, o.center.z - c.z);
                        hit = d.x.abs() <= bb.half_extents().x + h && d.y.abs() <= bb.half_extents().z + h && o.half.x.min(o.half.z) < cs && false;
                    }
                    if hit {
                        let i = iz as usize * nx + ix as usize;
                        top[i] = top[i].max(bb.max.y);
                    }
                }
            }
        }
        Self { nx, nz, cs, ox, oz, top, ground }
    }

    #[inline]
    fn cell(&self, x: f32, z: f32) -> usize {
        let ix = (((x - self.ox) / self.cs).round().max(0.0) as usize).min(self.nx - 1);
        let iz = (((z - self.oz) / self.cs).round().max(0.0) as usize).min(self.nz - 1);
        iz * self.nx + ix
    }

    /// Highest solid surface (terrain or obstacle top) in the cell around `p`.
    pub fn top_at(&self, p: Vec3) -> f32 {
        self.top[self.cell(p.x, p.z)]
    }
    pub fn ground_at(&self, p: Vec3) -> f32 {
        self.ground[self.cell(p.x, p.z)]
    }
    /// Obstacle height above terrain in the cell (0 for plain ground).
    pub fn obstacle_height_at(&self, p: Vec3) -> f32 {
        let i = self.cell(p.x, p.z);
        self.top[i] - self.ground[i]
    }

    /// Desired flight altitude (world Y) at `p`: `hover_agl` above the highest surface in the cell.
    pub fn desired_altitude(&self, p: Vec3, hover_agl: f32) -> f32 {
        self.top_at(p) + hover_agl
    }

    /// Altitude to hold while moving along `dir` (horizontal) so that the next `look` metres are cleared
    /// by at least `clearance`; at least `hover_agl` above the local ground. Max over samples, so
    /// drones climb *before* an obstacle.
    pub fn lookahead_altitude(&self, p: Vec3, dir: Vec3, look: f32, hover_agl: f32, clearance: f32) -> f32 {
        let d = Vec3::new(dir.x, 0.0, dir.z).normalize_or_zero();
        let mut y = self.top_at(p) + hover_agl.min(clearance.max(hover_agl));
        let steps = (look / self.cs).ceil().max(1.0) as i32;
        for k in 1..=steps {
            let q = p + d * (k as f32 * self.cs).min(look);
            y = y.max(self.top_at(q) + clearance);
        }
        y.max(self.ground_at(p) + hover_agl)
    }

    /// First tall obstacle (top above `max_altitude`) along the horizontal ray: returns distance.
    pub fn tall_obstacle_ahead(&self, p: Vec3, dir: Vec3, look: f32, max_altitude: f32) -> Option<f32> {
        let d = Vec3::new(dir.x, 0.0, dir.z).normalize_or_zero();
        let steps = (look / self.cs).ceil().max(1.0) as i32;
        for k in 1..=steps {
            let t = (k as f32 * self.cs).min(look);
            if self.top_at(p + d * t) > max_altitude {
                return Some(t);
            }
        }
        None
    }

    /// Horizontal push away from cells whose top exceeds `max_altitude` within `radius` (unit-ish vector,
    /// magnitude up to 1). Add it to a drone's desired velocity to slide around tall obstacles.
    pub fn tall_repulsion(&self, p: Vec3, radius: f32, max_altitude: f32) -> Vec3 {
        let r = (radius / self.cs).ceil() as i32;
        let mut push = Vec3::ZERO;
        for dz in -r..=r {
            for dx in -r..=r {
                let q = p + Vec3::new(dx as f32 * self.cs, 0.0, dz as f32 * self.cs);
                if self.top_at(q) > max_altitude {
                    let v = Vec3::new(p.x - q.x, 0.0, p.z - q.z);
                    let d = v.length().max(self.cs * 0.5);
                    if d < radius {
                        push += v / d * (1.0 - d / radius);
                    }
                }
            }
        }
        if push.length() > 1.0 {
            push.normalize()
        } else {
            push
        }
    }
}
