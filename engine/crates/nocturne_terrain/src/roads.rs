//! Road splines and the test-ground road network.
//!
//! Roads are Catmull-Rom splines sampled to polylines with an explicit target surface height. The terrain
//! evaluator carves/blends toward `target_y` along each spline so the centre-line grade stays driveable and
//! road masks can be queried for material blending and future vehicles.

use crate::biomes::MAP_HALF_EXTENT;

/// One spline control point with its target road surface height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoadControlPoint {
    pub x: f64,
    pub z: f64,
    pub y: f32,
}

impl RoadControlPoint {
    pub const fn new(x: f64, z: f64, y: f32) -> Self {
        Self { x, z, y }
    }
}

/// Nearest-point query result for a road spline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoadHit {
    pub dist: f32,
    pub half_width: f32,
    pub target_y: f32,
    pub paved: bool,
}

impl RoadHit {
    pub fn none(paved: bool) -> Self {
        Self { dist: f32::MAX, half_width: 0.0, target_y: 0.0, paved }
    }
}

/// Combined nearest paved and dirt road query.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoadProximity {
    pub paved: RoadHit,
    pub paved_blend_width: f32,
    pub dirt: RoadHit,
    pub dirt_blend_width: f32,
}

impl Default for RoadProximity {
    fn default() -> Self {
        Self {
            paved: RoadHit::none(true),
            paved_blend_width: 0.0,
            dirt: RoadHit::none(false),
            dirt_blend_width: 0.0,
        }
    }
}

/// One sampled point on a road polyline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoadSample {
    pub x: f64,
    pub z: f64,
    pub y: f32,
}

/// Deterministic Catmull-Rom road spline with a constant half-width and surface type.
#[derive(Clone, Debug)]
pub struct RoadSpline {
    pub half_width: f32,
    pub paved: bool,
    /// Width of the shoulder over which the road height blends back into natural terrain.
    pub blend_width: f32,
    samples: Vec<RoadSample>,
    length: f32,
    closed: bool,
}

impl RoadSpline {
    /// Open spline through `control_points` (at least two points).
    pub fn new(control_points: &[RoadControlPoint], half_width: f32, blend_width: f32, paved: bool) -> Self {
        Self::build(control_points, half_width, blend_width, paved, false)
    }

    /// Closed loop through `control_points`.
    pub fn new_closed(control_points: &[RoadControlPoint], half_width: f32, blend_width: f32, paved: bool) -> Self {
        Self::build(control_points, half_width, blend_width, paved, true)
    }

    fn build(control_points: &[RoadControlPoint], half_width: f32, blend_width: f32, paved: bool, closed: bool) -> Self {
        let mut samples = Vec::new();
        let n = control_points.len();
        if n == 0 {
            return Self { half_width: half_width.max(0.1), paved, blend_width: blend_width.max(0.0), samples, length: 0.0, closed };
        }
        if n == 1 {
            let p = control_points[0];
            samples.push(RoadSample { x: p.x, z: p.z, y: p.y });
            return Self { half_width: half_width.max(0.1), paved, blend_width: blend_width.max(0.0), samples, length: 0.0, closed };
        }
        let span_count = if closed { n } else { n - 1 };
        for i in 0..span_count {
            let (p0, p1, p2, p3) = if closed {
                (
                    control_points[(i + n - 1) % n],
                    control_points[i % n],
                    control_points[(i + 1) % n],
                    control_points[(i + 2) % n],
                )
            } else {
                (
                    control_points[i.saturating_sub(1)],
                    control_points[i],
                    control_points[i + 1],
                    control_points[(i + 2).min(n - 1)],
                )
            };
            let chord = ((p2.x - p1.x).powi(2) + (p2.z - p1.z).powi(2)).sqrt();
            let subdiv = ((chord / 12.0).ceil() as usize).clamp(4, 32);
            for s in 0..subdiv {
                let t = s as f64 / subdiv as f64;
                let x = catmull_rom(p0.x, p1.x, p2.x, p3.x, t);
                let z = catmull_rom(p0.z, p1.z, p2.z, p3.z, t);
                let y = catmull_rom(p0.y as f64, p1.y as f64, p2.y as f64, p3.y as f64, t) as f32;
                samples.push(RoadSample { x, z, y });
            }
        }
        if closed {
            let p = control_points[0];
            samples.push(RoadSample { x: p.x, z: p.z, y: p.y });
        } else {
            let p = control_points[n - 1];
            samples.push(RoadSample { x: p.x, z: p.z, y: p.y });
        }
        let mut length = 0.0f64;
        for w in samples.windows(2) {
            length += ((w[1].x - w[0].x).powi(2) + (w[1].z - w[0].z).powi(2)).sqrt();
        }
        Self { half_width: half_width.max(0.1), paved, blend_width: blend_width.max(0.0), samples, length: length as f32, closed }
    }

    /// True when the spline was built as a closed loop.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// Empty placeholder spline (used when a blueprint has fewer road types).
    pub fn empty(paved: bool) -> Self {
        Self::new(&[], 1.0, 0.0, paved)
    }

    /// Total centre-line length in metres.
    pub fn length(&self) -> f32 {
        self.length
    }

    /// Sampled polyline points.
    pub fn samples(&self) -> &[RoadSample] {
        &self.samples
    }

    /// Nearest point on the spline. Returns `dist = f32::MAX` when empty.
    pub fn sample_distance(&self, x: f64, z: f64) -> RoadHit {
        if self.samples.len() < 2 {
            return RoadHit::none(self.paved);
        }
        let mut best = f64::INFINITY;
        let mut best_y = 0.0f32;
        for w in self.samples.windows(2) {
            let (ax, az, ay) = (w[0].x, w[0].z, w[0].y);
            let (bx, bz, by) = (w[1].x, w[1].z, w[1].y);
            let dx = bx - ax;
            let dz = bz - az;
            let len2 = dx * dx + dz * dz;
            let t = if len2 > 1e-12 { (((x - ax) * dx + (z - az) * dz) / len2).clamp(0.0, 1.0) } else { 0.0 };
            let px = ax + dx * t;
            let pz = az + dz * t;
            let d2 = (x - px) * (x - px) + (z - pz) * (z - pz);
            if d2 < best {
                best = d2;
                best_y = ay + (by - ay) * t as f32;
            }
        }
        RoadHit { dist: best.sqrt() as f32, half_width: self.half_width, target_y: best_y, paved: self.paved }
    }

    /// Longest continuous run whose segment-to-segment heading change stays under `max_angle_deg`.
    pub fn longest_straight(&self, max_angle_deg: f32) -> f32 {
        if self.samples.len() < 3 {
            return 0.0;
        }
        let cos_limit = max_angle_deg.to_radians().cos() as f64;
        let mut best = 0.0f64;
        let mut run = 0.0f64;
        let mut prev: Option<(f64, f64)> = None;
        for w in self.samples.windows(2) {
            let dx = w[1].x - w[0].x;
            let dz = w[1].z - w[0].z;
            let len = (dx * dx + dz * dz).sqrt();
            if len < 1e-9 {
                continue;
            }
            let dir = (dx / len, dz / len);
            if let Some(pd) = prev {
                if pd.0 * dir.0 + pd.1 * dir.1 >= cos_limit {
                    run += len;
                } else {
                    run = len;
                }
            } else {
                run = len;
            }
            best = best.max(run);
            prev = Some(dir);
        }
        best as f32
    }
}

#[inline]
fn catmull_rom(p0: f64, p1: f64, p2: f64, p3: f64, t: f64) -> f64 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * p1) + (-p0 + p2) * t + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2 + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

#[derive(Clone, Copy, Debug)]
struct IndexedSegment {
    ax: f64,
    az: f64,
    ay: f32,
    bx: f64,
    bz: f64,
    by: f32,
    half_width: f32,
    blend_width: f32,
    paved: bool,
}

/// The test-ground road network: ~8 km paved main loop with a 1.5 km proving-ground straight, a mountain
/// switchback spur and two dirt tracks (dunes/river ford and oasis loop).
#[derive(Clone, Debug)]
pub struct RoadNetwork {
    pub main_loop: RoadSpline,
    pub mountain_road: RoadSpline,
    pub dirt_tracks: Vec<RoadSpline>,
    segments: Vec<IndexedSegment>,
    cells: Vec<Vec<u32>>,
    grid_min: f64,
    grid_cells: i32,
    cell: f64,
    paved_length: f32,
}

impl RoadNetwork {
    pub fn test_ground() -> Self {
        let main_loop = RoadSpline::new_closed(
            &[
                RoadControlPoint::new(-1050.0, 850.0, 20.0),
                RoadControlPoint::new(-750.0, 850.0, 20.0),
                RoadControlPoint::new(-250.0, 850.0, 20.0),
                RoadControlPoint::new(250.0, 850.0, 20.0),
                RoadControlPoint::new(750.0, 850.0, 20.0),
                RoadControlPoint::new(1050.0, 850.0, 20.0),
                RoadControlPoint::new(1130.0, 620.0, 20.5),
                RoadControlPoint::new(1060.0, 430.0, 21.0),
                RoadControlPoint::new(1040.0, 150.0, 22.0),
                RoadControlPoint::new(1010.0, -160.0, 24.0),
                RoadControlPoint::new(950.0, -520.0, 28.0),
                RoadControlPoint::new(780.0, -850.0, 33.0),
                RoadControlPoint::new(480.0, -1080.0, 38.0),
                RoadControlPoint::new(120.0, -1180.0, 42.0),
                RoadControlPoint::new(-180.0, -1020.0, 42.0),
                RoadControlPoint::new(-280.0, -720.0, 40.0),
                RoadControlPoint::new(-280.0, -420.0, 38.0),
                RoadControlPoint::new(-380.0, -120.0, 38.0),
                RoadControlPoint::new(-430.0, 110.0, 36.0),
                RoadControlPoint::new(-650.0, 330.0, 34.0),
                RoadControlPoint::new(-880.0, 560.0, 31.0),
                RoadControlPoint::new(-820.0, 700.0, 28.0),
            ],
            6.0,
            36.0,
            true,
        );
        let mountain_road = RoadSpline::new(
            &[
                RoadControlPoint::new(-280.0, -720.0, 40.0),
                RoadControlPoint::new(-360.0, -800.0, 47.0),
                RoadControlPoint::new(-450.0, -840.0, 54.0),
                RoadControlPoint::new(-540.0, -860.0, 61.0),
                RoadControlPoint::new(-610.0, -900.0, 68.0),
                RoadControlPoint::new(-650.0, -980.0, 75.0),
                RoadControlPoint::new(-590.0, -1050.0, 82.0),
                RoadControlPoint::new(-510.0, -1060.0, 89.0),
                RoadControlPoint::new(-490.0, -1130.0, 96.0),
                RoadControlPoint::new(-560.0, -1195.0, 103.0),
                RoadControlPoint::new(-660.0, -1210.0, 110.0),
                RoadControlPoint::new(-740.0, -1180.0, 117.0),
                RoadControlPoint::new(-800.0, -1250.0, 124.0),
                RoadControlPoint::new(-780.0, -1350.0, 131.0),
                RoadControlPoint::new(-860.0, -1430.0, 138.0),
                RoadControlPoint::new(-960.0, -1470.0, 145.0),
                RoadControlPoint::new(-1040.0, -1560.0, 152.0),
                RoadControlPoint::new(-1100.0, -1650.0, 160.0),
            ],
            4.5,
            30.0,
            true,
        );
        let dirt_tracks = vec![
            // Dune track across the river ford.
            RoadSpline::new(
                &[
                    RoadControlPoint::new(1060.0, 430.0, 21.0),
                    RoadControlPoint::new(1240.0, 500.0, 21.0),
                    RoadControlPoint::new(1430.0, 620.0, 23.0),
                    RoadControlPoint::new(1550.0, 800.0, 25.0),
                    RoadControlPoint::new(1480.0, 1000.0, 24.0),
                    RoadControlPoint::new(1270.0, 1090.0, 22.0),
                    RoadControlPoint::new(1050.0, 1140.0, 20.0),
                    RoadControlPoint::new(850.0, 1150.0, 17.0),
                    RoadControlPoint::new(710.0, 1120.0, 14.0),
                    RoadControlPoint::new(640.0, 1105.0, 11.5),
                    RoadControlPoint::new(560.0, 1140.0, 17.0),
                ],
                4.0,
                22.0,
                false,
            ),
            // Oasis dune loop.
            RoadSpline::new(
                &[
                    RoadControlPoint::new(1010.0, -160.0, 24.0),
                    RoadControlPoint::new(1170.0, -400.0, 24.0),
                    RoadControlPoint::new(1360.0, -380.0, 23.0),
                    RoadControlPoint::new(1470.0, -180.0, 22.0),
                    RoadControlPoint::new(1420.0, 30.0, 22.0),
                    RoadControlPoint::new(1240.0, 90.0, 22.0),
                    RoadControlPoint::new(1040.0, 150.0, 22.0),
                ],
                4.0,
                22.0,
                false,
            ),
        ];

        let mut splines = vec![main_loop, mountain_road];
        splines.extend(dirt_tracks);
        Self::from_spline_list(splines)
    }

    /// Build a road network from an arbitrary list of splines; the first closed/paved spline becomes
    /// `main_loop`, the next paved open road `mountain_road`, and every remaining spline a dirt track.
    pub fn from_spline_list(splines: Vec<RoadSpline>) -> Self {
        let mut main_loop = RoadSpline::empty(true);
        let mut mountain_road = RoadSpline::empty(true);
        let mut dirt_tracks = Vec::new();
        let mut main_idx: Option<usize> = splines.iter().position(|s| s.closed);
        if main_idx.is_none() {
            main_idx = splines.iter().position(|s| s.paved && s.samples.len() >= 2);
        }
        if main_idx.is_none() {
            main_idx = splines.iter().position(|s| s.samples.len() >= 2);
        }
        let mut mountain_idx: Option<usize> = None;
        if let Some(mi) = main_idx {
            mountain_idx = splines
                .iter()
                .enumerate()
                .position(|(i, s)| i != mi && s.paved && s.samples.len() >= 2);
        }
        for (i, spline) in splines.iter().enumerate() {
            if Some(i) == main_idx {
                main_loop = spline.clone();
            } else if Some(i) == mountain_idx {
                mountain_road = spline.clone();
            } else if spline.samples.len() >= 1 {
                dirt_tracks.push(spline.clone());
            }
        }

        let mut segments = Vec::new();
        let mut add_spline = |spline: &RoadSpline| {
            for w in spline.samples().windows(2) {
                segments.push(IndexedSegment {
                    ax: w[0].x,
                    az: w[0].z,
                    ay: w[0].y,
                    bx: w[1].x,
                    bz: w[1].z,
                    by: w[1].y,
                    half_width: spline.half_width,
                    blend_width: spline.blend_width,
                    paved: spline.paved,
                });
            }
        };
        for spline in &splines {
            add_spline(spline);
        }

        let mut max_extent = MAP_HALF_EXTENT;
        for s in &splines {
            for p in &s.samples {
                max_extent = max_extent.max(p.x.abs()).max(p.z.abs());
            }
        }
        let cell = 64.0;
        let grid_min = -max_extent;
        let grid_cells = ((max_extent * 2.0) / cell).ceil().max(1.0) as i32;
        let mut cells = vec![Vec::new(); (grid_cells * grid_cells) as usize];
        for (i, s) in segments.iter().enumerate() {
            let reach = (s.half_width + s.blend_width) as f64 + 1.0;
            let min_x = s.ax.min(s.bx) - reach;
            let max_x = s.ax.max(s.bx) + reach;
            let min_z = s.az.min(s.bz) - reach;
            let max_z = s.az.max(s.bz) + reach;
            if max_x < grid_min - max_extent || max_z < grid_min - max_extent {
                continue;
            }
            let cx0 = (((min_x - grid_min) / cell).floor() as i32).clamp(0, grid_cells - 1);
            let cx1 = (((max_x - grid_min) / cell).floor() as i32).clamp(0, grid_cells - 1);
            let cz0 = (((min_z - grid_min) / cell).floor() as i32).clamp(0, grid_cells - 1);
            let cz1 = (((max_z - grid_min) / cell).floor() as i32).clamp(0, grid_cells - 1);
            for cz in cz0..=cz1 {
                for cx in cx0..=cx1 {
                    cells[(cz * grid_cells + cx) as usize].push(i as u32);
                }
            }
        }
        let paved_length = splines.iter().filter(|s| s.paved).map(|s| s.length).sum();
        Self { main_loop, mountain_road, dirt_tracks, segments, cells, grid_min, grid_cells, cell, paved_length }
    }

    /// Empty road network (no roads).
    pub fn empty() -> Self {
        Self::from_spline_list(Vec::new())
    }

    /// Nearest paved and dirt road distances/heights for a world point.
    pub fn sample_distance(&self, x: f64, z: f64) -> RoadProximity {
        let mut out = RoadProximity::default();
        let mut best_paved = f64::INFINITY;
        let mut best_dirt = f64::INFINITY;
        let cell_x = ((x - self.grid_min) / self.cell).floor() as i32;
        let cell_z = ((z - self.grid_min) / self.cell).floor() as i32;
        let inside = cell_x >= 0 && cell_z >= 0 && cell_x < self.grid_cells && cell_z < self.grid_cells;
        let mut consider = |s: &IndexedSegment| {
            let dx = s.bx - s.ax;
            let dz = s.bz - s.az;
            let len2 = dx * dx + dz * dz;
            let t = if len2 > 1e-12 { (((x - s.ax) * dx + (z - s.az) * dz) / len2).clamp(0.0, 1.0) } else { 0.0 };
            let px = s.ax + dx * t;
            let pz = s.az + dz * t;
            let d2 = (x - px) * (x - px) + (z - pz) * (z - pz);
            let reach = (s.half_width + s.blend_width) as f64;
            if d2 > (reach + 1.0) * (reach + 1.0) {
                return;
            }
            let y = s.ay + (s.by - s.ay) * t as f32;
            if s.paved {
                if d2 < best_paved {
                    best_paved = d2;
                    out.paved = RoadHit { dist: d2.sqrt() as f32, half_width: s.half_width, target_y: y, paved: true };
                    out.paved_blend_width = s.blend_width;
                }
            } else if d2 < best_dirt {
                best_dirt = d2;
                out.dirt = RoadHit { dist: d2.sqrt() as f32, half_width: s.half_width, target_y: y, paved: false };
                out.dirt_blend_width = s.blend_width;
            }
        };
        if inside {
            for &i in &self.cells[(cell_z * self.grid_cells + cell_x) as usize] {
                consider(&self.segments[i as usize]);
            }
        } else {
            for s in &self.segments {
                consider(s);
            }
        }
        out
    }

    /// Total paved road length in metres.
    pub fn paved_length(&self) -> f32 {
        self.paved_length
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spline_samples_and_query_are_deterministic() {
        let a = RoadNetwork::test_ground();
        let b = RoadNetwork::test_ground();
        assert_eq!(a.main_loop.length(), b.main_loop.length());
        let mut found_center = false;
        for s in a.main_loop.samples() {
            let hit = a.main_loop.sample_distance(s.x, s.z);
            assert!(hit.dist < 0.05, "sample point should lie on its own spline: {}", hit.dist);
            assert!(hit.paved);
            if (s.z - 850.0).abs() < 1e-4 && s.x > -500.0 && s.x < 500.0 {
                assert!((hit.target_y - 20.0).abs() < 1e-4, "proving ground strip y {}", hit.target_y);
                found_center = true;
            }
        }
        assert!(found_center);
        // Way off the road the query is empty.
        let q = a.sample_distance(2500.0, -2500.0);
        assert_eq!(q.paved.dist, f32::MAX);
        assert_eq!(q.dirt.dist, f32::MAX);
    }
}
