//! nav_path: build a NavGrid from a flat heightfield with one wall, find a path around it, report its length.

use glam::Vec3;
use nocturne_ai::nav::{path_length_xz, NavGrid, NavParams};
use nocturne_core::{Heightfield, Obb};
use nocturne_core::SurfaceKind;

pub struct NavPathResult {
    pub found: bool,
    pub waypoints: usize,
    pub length_m: f32,
    pub straight_m: f32,
    pub walkable_ratio: f32,
}

/// Build a 64 m square flat grid with one 12 m wall and route from one side of the wall to the other.
pub fn run() -> Result<NavPathResult, String> {
    let n = 65usize;
    let hf = Heightfield::new_flat(n, n, 1.0, Vec3::new(-32.0, 0.0, -32.0));
    // Wall spans x = -6..6, z = -1..1, from the ground to y = 3.
    let wall = Obb::axis_aligned(Vec3::new(0.0, 1.5, 0.0), Vec3::new(6.0, 1.5, 1.0));
    let params = NavParams { cell_size: 0.5, ..NavParams::default() };
    let nav = NavGrid::build(&hf, &[wall], &params);
    if !nav.is_walkable(Vec3::new(-16.0, 0.0, -12.0)) || !nav.is_walkable(Vec3::new(16.0, 0.0, 12.0)) {
        return Err("start or goal cell is not walkable".into());
    }
    let start = Vec3::new(-16.0, 0.0, -12.0);
    let goal = Vec3::new(16.0, 0.0, 12.0);
    let mut path = Vec::new();
    let found = nav.find_path(start, goal, &mut path);
    if !found || path.len() < 2 {
        return Err(format!("no path found (found={found}, waypoints={})", path.len()));
    }
    for p in &path {
        if !p.is_finite() {
            return Err(format!("non-finite waypoint {p:?}"));
        }
    }
    let length_m = path_length_xz(&path);
    let straight_m = (goal - start).length();
    // Count walkable cells for a quick sanity metric (cell grid is 129 x 129 for a 64 m field at 0.5 m).
    let mut walkable = 0usize;
    let mut total = 0usize;
    let (nx, nz) = nav.dims();
    for iz in 0..nz {
        for ix in 0..nx {
            let p = nav.cell_pos(ix, iz);
            total += 1;
            if nav.is_walkable(p) {
                walkable += 1;
            }
        }
    }
    let _ = SurfaceKind::Sand;
    Ok(NavPathResult {
        found,
        waypoints: path.len(),
        length_m,
        straight_m,
        walkable_ratio: walkable as f32 / total.max(1) as f32,
    })
}

impl NavPathResult {
    pub fn to_json(&self) -> String {
        format!(
            "{{\"sample\":\"nav_path\",\"found\":{},\"waypoints\":{},\"length_m\":{:.3},\"straight_m\":{:.3},\"detour_ratio\":{:.3},\"walkable_ratio\":{:.3}}}",
            self.found,
            self.waypoints,
            self.length_m,
            self.straight_m,
            self.length_m / self.straight_m.max(1e-6),
            self.walkable_ratio
        )
    }
}
