//! Detail levels for an imported mesh, built with meshoptimizer (`meshopt` crate).
//!
//! Level 0 is the input mesh with its index order optimised for the vertex cache.
//! Each further level simplifies the previous accepted level with the attribute-aware
//! simplifier so UV seams and hard normal edges are respected: vertices that differ in
//! normal or UV are not merged away by an edge collapse that would tear the surface or
//! smear the texture. A level stops at `max_error` (relative to the mesh extents) even
//! when the target ratio is not reached, and a level that did not shrink the mesh by at
//! least 25 percent is dropped. The same input always gives the same output.

use glam::Vec3;
use nocturne_core::MeshData;
use meshopt::{optimize_vertex_cache, optimize_vertex_fetch, simplify_with_update, SimplifyOptions};

/// One vertex in a layout meshoptimizer can compact with `optimize_vertex_fetch`.
#[derive(Clone, Default)]
struct Vert {
    pos: [f32; 3],
    normal: [f32; 3],
    tangent: [f32; 4],
    uv: [f32; 2],
    color: [f32; 4],
}

/// Settings for `build_lods`. `ratios` are target triangle fractions of level 0.
#[derive(Clone, Debug)]
pub struct LodSettings {
    pub ratios: Vec<f32>,
    pub max_error: f32,
    pub lock_border: bool,
}

impl Default for LodSettings {
    fn default() -> Self {
        Self { ratios: vec![0.5, 0.25, 0.1, 0.04], max_error: 0.02, lock_border: false }
    }
}

/// One generated detail level. `error` is the relative error the simplifier reported
/// against its input level (0 for level 0, which is the input itself).
#[derive(Clone, Debug)]
pub struct LodLevel {
    pub mesh: MeshData,
    pub triangles: usize,
    pub error: f32,
}

// Attributes handed to the simplifier: normal xyz, then uv. Colour is carried through
// the vertex list untouched. meshoptimizer's attribute stride is in bytes.
const ATTR_FLOATS: usize = 5;
const ATTR_STRIDE: usize = ATTR_FLOATS * std::mem::size_of::<f32>();
// Normals and UVs both weigh as much as position: a seam in either stops a collapse.
const ATTR_WEIGHTS: [f32; ATTR_FLOATS] = [1.0, 1.0, 1.0, 1.0, 1.0];

/// Build level 0 plus one level per ratio in `settings.ratios`.
pub fn build_lods(mesh: &MeshData, settings: &LodSettings) -> Vec<LodLevel> {
    let base = sanitize(mesh);
    let base_tris = base.triangle_count();
    if base_tris == 0 || base.positions.is_empty() {
        return vec![LodLevel { mesh: base, triangles: 0, error: 0.0 }];
    }
    let mut level0 = base.clone();
    level0.indices = optimize_vertex_cache(&base.indices, base.positions.len());
    let mut out = vec![LodLevel { mesh: level0, triangles: base_tris, error: 0.0 }];

    for &ratio in &settings.ratios {
        let prev = match out.last() {
            Some(p) => p,
            None => break,
        };
        if prev.triangles <= 1 {
            break;
        }
        if !ratio.is_finite() || ratio <= 0.0 || ratio >= 1.0 {
            continue;
        }
        // Targets are fractions of the full-detail mesh, while simplification runs on the
        // previous accepted level, so error does not pile up across ratios.
        let target_tris = ((base_tris as f64) * ratio as f64).floor() as usize;
        if target_tris == 0 || target_tris >= prev.triangles {
            continue;
        }
        let (candidate, error) = simplify_level(&prev.mesh, target_tris, settings);
        let tris = candidate.triangle_count();
        // Not at least 25 percent smaller than the previous level: drop it.
        if tris == 0 || tris * 4 > prev.triangles * 3 {
            continue;
        }
        out.push(LodLevel { mesh: candidate, triangles: tris, error });
    }
    out
}

/// Make the input safe for meshoptimizer: matching attribute lengths, finite positions,
/// indices in range, no degenerate triangles.
fn sanitize(mesh: &MeshData) -> MeshData {
    let mut m = mesh.clone();
    m.fill_missing();
    let n = m.positions.len();
    let mut keep = Vec::with_capacity(m.indices.len());
    for tri in m.indices.chunks_exact(3) {
        let ids = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
        if ids.iter().any(|&i| i >= n) {
            continue;
        }
        if ids.iter().any(|&i| m.positions[i].iter().any(|c| !c.is_finite())) {
            continue;
        }
        if ids[0] == ids[1] || ids[1] == ids[2] || ids[0] == ids[2] {
            continue;
        }
        let a = Vec3::from_array(m.positions[ids[0]]);
        let b = Vec3::from_array(m.positions[ids[1]]);
        let c = Vec3::from_array(m.positions[ids[2]]);
        if (b - a).cross(c - a).length() < 1e-12 {
            continue;
        }
        keep.extend_from_slice(tri);
    }
    m.indices = keep;
    m
}

fn simplify_level(mesh: &MeshData, target_tris: usize, settings: &LodSettings) -> (MeshData, f32) {
    let n = mesh.positions.len();
    let mut verts: Vec<Vert> = (0..n)
        .map(|i| Vert {
            pos: mesh.positions[i],
            normal: mesh.normals[i],
            tangent: mesh.tangents[i],
            uv: mesh.uvs[i],
            color: mesh.colors[i],
        })
        .collect();
    let mut positions: Vec<[f32; 3]> = verts.iter().map(|v| v.pos).collect();
    let mut attributes = Vec::with_capacity(n * ATTR_FLOATS);
    for v in &verts {
        attributes.extend_from_slice(&v.normal);
        attributes.extend_from_slice(&v.uv);
    }
    let mut indices = mesh.indices.clone();
    if indices.len() < 6 || n == 0 {
        return (MeshData::default(), 0.0);
    }
    let target_count = (target_tris.saturating_mul(3)).max(3).min(indices.len() - 1);
    let mut opts = SimplifyOptions::ErrorClamped;
    if settings.lock_border {
        opts |= SimplifyOptions::LockBorder;
    }
    let max_error = if settings.max_error.is_finite() { settings.max_error.max(0.0) } else { 0.0 };
    let mut reported = 0.0f32;
    let written = simplify_with_update(
        &mut indices,
        &mut positions,
        &mut attributes,
        &ATTR_WEIGHTS,
        ATTR_STRIDE,
        None,
        target_count,
        max_error,
        opts,
        Some(&mut reported),
    );
    // The call writes the new index list over the front of the slice and returns its
    // length; the tail is stale and must go.
    indices.truncate(written);
    if !reported.is_finite() || reported < 0.0 {
        reported = 0.0;
    }

    // The simplifier moves vertices and interpolates attributes in place; write those
    // back and restore unit normals before touching the tangents.
    for (i, v) in verts.iter_mut().enumerate() {
        v.pos = positions[i];
        let nrm = Vec3::new(attributes[i * ATTR_FLOATS], attributes[i * ATTR_FLOATS + 1], attributes[i * ATTR_FLOATS + 2]);
        v.normal = nrm.normalize_or(Vec3::Y).to_array();
        v.uv = [attributes[i * ATTR_FLOATS + 3], attributes[i * ATTR_FLOATS + 4]];
        v.tangent = orthonormal_tangent(v.tangent, v.normal);
    }

    let mut clean = Vec::with_capacity(indices.len());
    for tri in indices.chunks_exact(3) {
        let ids = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
        if ids.iter().any(|&i| i >= n) {
            continue;
        }
        if ids[0] == ids[1] || ids[1] == ids[2] || ids[0] == ids[2] {
            continue;
        }
        let a = Vec3::from_array(verts[ids[0]].pos);
        let b = Vec3::from_array(verts[ids[1]].pos);
        let c = Vec3::from_array(verts[ids[2]].pos);
        // Same threshold the acceptance tests call degenerate: a collapse can leave slivers
        // whose area is a few square micrometres on a metre-sized prop.
        if (b - a).cross(c - a).length() < 1e-10 {
            continue;
        }
        clean.extend_from_slice(tri);
    }
    if clean.is_empty() {
        return (MeshData::default(), reported);
    }

    // Drop unused vertices, then order indices for the post-transform vertex cache.
    let compact = optimize_vertex_fetch(&mut clean, &verts);
    let ordered = optimize_vertex_cache(&clean, compact.len());

    let mut out = MeshData {
        positions: Vec::with_capacity(compact.len()),
        normals: Vec::with_capacity(compact.len()),
        tangents: Vec::with_capacity(compact.len()),
        uvs: Vec::with_capacity(compact.len()),
        colors: Vec::with_capacity(compact.len()),
        indices: ordered,
    };
    for v in &compact {
        out.positions.push(v.pos);
        out.normals.push(v.normal);
        out.tangents.push(v.tangent);
        out.uvs.push(v.uv);
        out.colors.push(v.color);
    }
    (out, reported)
}

/// Re-orthogonalise a tangent against a (possibly updated) normal and keep it unit length.
fn orthonormal_tangent(t: [f32; 4], n: [f32; 3]) -> [f32; 4] {
    let n = Vec3::from_array(n);
    let mut v = Vec3::new(t[0], t[1], t[2]);
    if !v.is_finite() {
        v = Vec3::ZERO;
    }
    v -= n * n.dot(v);
    if v.length_squared() < 1e-8 {
        // Any direction perpendicular to the normal will do when the old tangent vanished.
        v = if n.x.abs() < 0.9 { Vec3::X.cross(n) } else { Vec3::Y.cross(n) };
    }
    let v = v.normalize();
    let w = if t[3].is_finite() && t[3] < 0.0 { -1.0 } else { 1.0 };
    [v.x, v.y, v.z, w]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(n: usize) -> MeshData {
        let mut m = MeshData::default();
        for j in 0..=n {
            for i in 0..=n {
                let u = i as f32 / n as f32;
                let v = j as f32 / n as f32;
                m.positions.push([u, 0.0, v]);
                m.normals.push([0.0, 1.0, 0.0]);
                m.tangents.push([1.0, 0.0, 0.0, 1.0]);
                m.uvs.push([u, v]);
                m.colors.push([1.0, 1.0, 1.0, 1.0]);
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
    }

    #[test]
    fn empty_and_degenerate_inputs_return_level_zero_only() {
        let empty = MeshData::default();
        let l = build_lods(&empty, &LodSettings::default());
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].triangles, 0);

        let mut bad = grid(2);
        bad.indices.extend_from_slice(&[0, 0, 1, 1, 2, 99]);
        let l = build_lods(&bad, &LodSettings::default());
        assert_eq!(l[0].triangles, 8);
        assert!(l[0].mesh.is_consistent());
    }

    #[test]
    fn flat_grid_simplifies_to_a_few_triangles_with_tiny_error() {
        let m = grid(64);
        assert_eq!(m.triangle_count(), 8192);
        let lods = build_lods(&m, &LodSettings::default());
        let last = lods.last().unwrap();
        assert!(last.triangles * 20 < 8192, "triangles {}", last.triangles);
        assert!(last.error < 0.001, "error {}", last.error);
    }

    #[test]
    fn settings_control_ratio_and_error_cap() {
        let m = grid(32);
        let strict = LodSettings { ratios: vec![0.5, 0.25, 0.1, 0.04], max_error: 0.0001, lock_border: false };
        let a = build_lods(&m, &LodSettings::default());
        let b = build_lods(&m, &strict);
        assert!(a.len() >= 2);
        // Strict error keeps levels no coarser than the default chain allows.
        assert!(b.last().unwrap().triangles >= a.last().unwrap().triangles);
        let lock = LodSettings { lock_border: true, ..LodSettings::default() };
        let l = build_lods(&m, &lock);
        assert!(!l.is_empty());
    }

    #[test]
    fn deterministic_output() {
        let m = grid(16);
        let a = build_lods(&m, &LodSettings::default());
        let b = build_lods(&m, &LodSettings::default());
        assert_eq!(a.len(), b.len());
        for (x, y) in a.iter().zip(b.iter()) {
            assert_eq!(x.mesh.positions, y.mesh.positions);
            assert_eq!(x.mesh.normals, y.mesh.normals);
            assert_eq!(x.mesh.tangents, y.mesh.tangents);
            assert_eq!(x.mesh.uvs, y.mesh.uvs);
            assert_eq!(x.mesh.indices, y.mesh.indices);
            assert_eq!(x.triangles, y.triangles);
            assert_eq!(x.error.to_bits(), y.error.to_bits());
        }
    }
}

