//! Mesh LOD error measurement (CPU, at upload time).
//!
//! The renderer picks a level of detail per instance from a SCREEN-SPACE ERROR target (see `culling.rs`):
//! the object-space error of level k (how far its surface may sit from the full-detail surface) projected to pixels
//! must stay under a tolerance. The level generators in `nocturne_procgen` hand us bare meshes without error values, so
//! the renderer measures them: a two-sided surface distance between LOD 0 and LOD k, using a uniform grid over the
//! triangles of each side and exact point-to-triangle distances. A high percentile is used (a few vertices that a
//! simplifier merged on purpose, such as a bolt head, should not hold the whole mesh at full detail).
//!
//! Informed by `mesh-lod-virtual-geometry--zeux-niagara` (per-level object-space error, selection by projected error
//! `error * scale / distance <= threshold`) and the `temporal-post-performance` brief 3.9 (pixel error `tau_px`,
//! hysteresis). The guides' simplifier error recurrences did not apply: we do not simplify here, we only measure.

use glam::Vec3;
use nocturne_core::MeshData;

/// A level's error is `ERROR_SCALE` x the `ERROR_PERCENTILE` of the vertex distances. Terrain chunks carry a downward
/// skirt (hidden crack filler) whose vertices sit 3 to 8 m from any other level's skirt: 10 to 20 % of the vertices, which a
/// 90th or 95th percentile reports as the whole chunk's error although the visible surface differs by centimetres
/// (measured: 1.4 m at p90, 0.03 to 0.3 m at p80). The 80th percentile excludes them; the 1.5 factor puts ordinary meshes
/// back on a conservative footing (about their 92nd percentile).
pub const ERROR_PERCENTILE: f32 = 0.80;
pub const ERROR_SCALE: f32 = 1.5;

/// Nearest-triangle queries over a mesh through a uniform grid (CSR cell lists).
struct TriGrid {
    tris: Vec<[Vec3; 3]>,
    origin: Vec3,
    cell: f32,
    dims: [i32; 3],
    starts: Vec<u32>,
    items: Vec<u32>,
}

impl TriGrid {
    fn new(m: &MeshData) -> Option<Self> {
        let tris: Vec<[Vec3; 3]> = m
            .indices
            .chunks_exact(3)
            .filter(|t| t.iter().all(|&i| (i as usize) < m.positions.len()))
            .map(|t| [Vec3::from_array(m.positions[t[0] as usize]), Vec3::from_array(m.positions[t[1] as usize]), Vec3::from_array(m.positions[t[2] as usize])])
            .collect();
        if tris.is_empty() {
            return None;
        }
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for t in &tris {
            for p in t {
                lo = lo.min(*p);
                hi = hi.max(*p);
            }
        }
        let ext = (hi - lo).max_element().max(1e-4);
        // A surface of T triangles fills about n^2 cells of an n^3 grid: aim for ~3 triangles per occupied cell.
        let n = ((tris.len() as f32 / 3.0).sqrt().ceil() as i32).clamp(2, 48);
        let cell = ext / n as f32;
        let dims = [
            (((hi.x - lo.x) / cell).floor() as i32 + 1).max(1),
            (((hi.y - lo.y) / cell).floor() as i32 + 1).max(1),
            (((hi.z - lo.z) / cell).floor() as i32 + 1).max(1),
        ];
        let mut g = Self { tris, origin: lo, cell, dims, starts: Vec::new(), items: Vec::new() };
        let ncell = (dims[0] * dims[1] * dims[2]) as usize;
        let mut counts = vec![0u32; ncell + 1];
        for pass in 0..2 {
            let mut fill: Vec<u32> = if pass == 1 { g.starts[..ncell].to_vec() } else { Vec::new() };
            for (ti, t) in g.tris.iter().enumerate() {
                let (tl, th) = (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]));
                let (c0, c1) = (g.cell_of(tl), g.cell_of(th));
                for z in c0[2]..=c1[2] {
                    for y in c0[1]..=c1[1] {
                        for x in c0[0]..=c1[0] {
                            let ci = g.cell_index(x, y, z);
                            if pass == 0 {
                                counts[ci] += 1;
                            } else {
                                g.items[fill[ci] as usize] = ti as u32;
                                fill[ci] += 1;
                            }
                        }
                    }
                }
            }
            if pass == 0 {
                let mut sum = 0u32;
                let mut starts = vec![0u32; ncell + 1];
                for (i, c) in counts.iter().enumerate().take(ncell) {
                    starts[i] = sum;
                    sum += c;
                }
                starts[ncell] = sum;
                g.items = vec![0; sum as usize];
                g.starts = starts;
            }
        }
        Some(g)
    }

    #[inline]
    fn cell_of(&self, p: Vec3) -> [i32; 3] {
        let q = (p - self.origin) / self.cell;
        [(q.x.floor() as i32).clamp(0, self.dims[0] - 1), (q.y.floor() as i32).clamp(0, self.dims[1] - 1), (q.z.floor() as i32).clamp(0, self.dims[2] - 1)]
    }

    #[inline]
    fn cell_index(&self, x: i32, y: i32, z: i32) -> usize {
        ((z * self.dims[1] + y) * self.dims[0] + x) as usize
    }

    /// Exact distance from `p` to the nearest triangle (expanding shells of cells until the bound is proven).
    fn distance(&self, p: Vec3) -> f32 {
        let c = self.cell_of(p);
        let max_r = self.dims[0].max(self.dims[1]).max(self.dims[2]);
        let mut best = f32::MAX;
        for r in 0..=max_r {
            for z in (c[2] - r).max(0)..=(c[2] + r).min(self.dims[2] - 1) {
                for y in (c[1] - r).max(0)..=(c[1] + r).min(self.dims[1] - 1) {
                    for x in (c[0] - r).max(0)..=(c[0] + r).min(self.dims[0] - 1) {
                        // Only the shell at Chebyshev radius r.
                        if (x - c[0]).abs().max((y - c[1]).abs()).max((z - c[2]).abs()) != r {
                            continue;
                        }
                        let ci = self.cell_index(x, y, z);
                        for &ti in &self.items[self.starts[ci] as usize..self.starts[ci + 1] as usize] {
                            let t = &self.tris[ti as usize];
                            best = best.min(point_triangle_distance(p, t[0], t[1], t[2]));
                        }
                    }
                }
            }
            // Anything in a farther shell is at least r cells away (p sits inside, or clamped onto, its own cell).
            if best <= r as f32 * self.cell {
                break;
            }
        }
        best
    }
}

/// Distance from point `p` to triangle `abc` (closest point by Voronoi regions).
pub fn point_triangle_distance(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> f32 {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return ap.length();
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return bp.length();
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return (p - (a + ab * (d1 / (d1 - d3)))).length();
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return cp.length();
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return (p - (a + ac * (d2 / (d2 - d6)))).length();
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return (p - (b + (c - b) * w)).length();
    }
    let denom = 1.0 / (va + vb + vc);
    let (v, w) = (vb * denom, vc * denom);
    (p - (a + ab * v + ac * w)).length()
}

fn percentile(v: &mut [f32], q: f32) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v[((v.len() as f32 - 1.0) * q).round() as usize]
}

/// One-sided scaled percentile distance from (at most `max_samples` of) `from`'s vertices to `to`'s surface.
fn one_sided(from: &MeshData, to: &TriGrid, max_samples: usize) -> f32 {
    let n = from.positions.len();
    if n == 0 {
        return 0.0;
    }
    let stride = n.div_ceil(max_samples).max(1);
    let mut d: Vec<f32> = (0..n).step_by(stride).map(|i| to.distance(Vec3::from_array(from.positions[i]))).collect();
    percentile(&mut d, ERROR_PERCENTILE) * ERROR_SCALE
}

/// Object-space error of `coarse` against `fine`: the larger of the two one-sided scaled percentile surface distances.
/// 0 for an identical surface, in the mesh's own units.
pub fn lod_error(fine: &MeshData, coarse: &MeshData) -> f32 {
    let (Some(gf), Some(gc)) = (TriGrid::new(fine), TriGrid::new(coarse)) else { return 0.0 };
    one_sided(fine, &gc, 3000).max(one_sided(coarse, &gf, 3000))
}

/// Errors for every level of a chain (`[0, e1, e2, ..]`), forced non-decreasing so selection is monotone.
pub fn lod_errors(lods: &[&MeshData]) -> Vec<f32> {
    let mut out = vec![0.0f32];
    for k in 1..lods.len() {
        let e = lod_error(lods[0], lods[k]);
        out.push(e.max(*out.last().unwrap()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uv_sphere(r: f32, seg: usize, ring: usize) -> MeshData {
        let mut m = MeshData::default();
        for j in 0..=ring {
            let th = std::f32::consts::PI * j as f32 / ring as f32;
            for i in 0..=seg {
                let ph = std::f32::consts::TAU * i as f32 / seg as f32;
                m.positions.push([r * th.sin() * ph.cos(), r * th.cos(), r * th.sin() * ph.sin()]);
            }
        }
        for j in 0..ring {
            for i in 0..seg {
                let a = (j * (seg + 1) + i) as u32;
                let b = a + (seg + 1) as u32;
                m.indices.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
            }
        }
        m
    }

    #[test]
    fn point_triangle_distance_regions() {
        let (a, b, c) = (Vec3::ZERO, Vec3::X, Vec3::Y);
        assert!((point_triangle_distance(Vec3::new(0.25, 0.25, 1.0), a, b, c) - 1.0).abs() < 1e-6, "face region");
        assert!((point_triangle_distance(Vec3::new(-1.0, -1.0, 0.0), a, b, c) - 2f32.sqrt()).abs() < 1e-6, "vertex region");
        assert!((point_triangle_distance(Vec3::new(0.5, -1.0, 0.0), a, b, c) - 1.0).abs() < 1e-6, "edge region");
        assert!((point_triangle_distance(Vec3::new(1.0, 1.0, 0.0), a, b, c) - 0.5f32.sqrt()).abs() < 1e-6, "hypotenuse");
        assert!(point_triangle_distance(Vec3::new(0.2, 0.2, 0.0), a, b, c) < 1e-6, "inside");
    }

    #[test]
    fn identical_and_subdivided_surfaces_have_zero_error() {
        let s = uv_sphere(1.0, 16, 12);
        assert!(lod_error(&s, &s) < 1e-5);
        // A flat quad as 2 triangles vs 32 triangles over the same plane.
        let quad = |n: usize| {
            let mut m = MeshData::default();
            for j in 0..=n {
                for i in 0..=n {
                    m.positions.push([i as f32 / n as f32, 0.0, j as f32 / n as f32]);
                }
            }
            for j in 0..n {
                for i in 0..n {
                    let a = (j * (n + 1) + i) as u32;
                    let b = a + (n + 1) as u32;
                    m.indices.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
                }
            }
            m
        };
        assert!(lod_error(&quad(1), &quad(4)) < 1e-5);
    }

    #[test]
    fn offset_surface_error_equals_offset() {
        let a = uv_sphere(1.0, 24, 16);
        let mut b = a.clone();
        for p in &mut b.positions {
            p[1] += 0.05;
        }
        let e = lod_error(&a, &b) / ERROR_SCALE;
        assert!((e - 0.05).abs() < 0.02, "{e}");
    }

    #[test]
    fn coarser_sphere_has_larger_error_and_chain_is_monotone() {
        let (l0, l1, l2) = (uv_sphere(1.0, 48, 32), uv_sphere(1.0, 16, 12), uv_sphere(1.0, 8, 6));
        let (e1, e2) = (lod_error(&l0, &l1), lod_error(&l0, &l2));
        assert!(e1 > 0.0 && e2 > e1, "{e1} {e2}");
        // Chord error of a regular polygon with n segments is r(1 - cos(pi/n)): 8 segments -> 0.076; the reported value is the
        // 80th percentile times 1.5, so it lands in the same range.
        assert!(e2 < 0.18 && e2 > 0.02, "{e2}");
        let chain = lod_errors(&[&l0, &l2, &l1]);
        assert!(chain[0] == 0.0 && chain[1] <= chain[2], "{chain:?}");
    }

    #[test]
    fn empty_and_degenerate_inputs_do_not_panic() {
        let empty = MeshData::default();
        let s = uv_sphere(1.0, 8, 6);
        assert_eq!(lod_error(&empty, &s), 0.0);
        assert_eq!(lod_error(&s, &empty), 0.0);
    }
}
