//! Cloth mesh construction helpers and double-sided render-mesh packing.

use glam::{Mat4, Vec2, Vec3};
use nocturne_core::MeshData;

/// Topology + rest geometry + attribute arrays for a cloth garment.
#[derive(Clone, Debug)]
pub struct ClothMesh {
    pub rest: Vec<Vec3>,
    pub faces: Vec<[u32; 3]>,
    pub pinned: Vec<bool>,
    pub uvs: Vec<[f32; 2]>,
    pub colors: Vec<[f32; 4]>,
    pub cols: usize,
    pub rows: usize,
}

impl ClothMesh {
    /// Pin every vertex of row `row` (default top row 0).
    pub fn pin_row(mut self, row: usize) -> Self {
        if row < self.rows {
            for c in 0..self.cols {
                self.pinned[row * self.cols + c] = true;
            }
        }
        self
    }

    /// Pin every vertex of column `col` (default left column 0).
    pub fn pin_col(mut self, col: usize) -> Self {
        if col < self.cols {
            for r in 0..self.rows {
                self.pinned[r * self.cols + col] = true;
            }
        }
        self
    }

    pub fn pin_targets(&self) -> Vec<Vec3> {
        (0..self.rest.len())
            .filter(|&i| self.pinned[i])
            .map(|i| self.rest[i])
            .collect()
    }

    pub fn transform(mut self, m: Mat4) -> Self {
        for p in &mut self.rest {
            *p = m.transform_point3(*p);
        }
        self
    }

    pub fn vertex_count(&self) -> usize {
        self.rest.len()
    }

    pub fn face_count(&self) -> usize {
        self.faces.len()
    }
}

/// Build a rectangular `cols × rows` grid cloth in the XY plane, facing +Z.
///
/// `top_center` is the world-space position of the centre of row 0. Rows hang
/// downward (`-Y`) by `height`; columns span `-X..+X` across `width`.
pub fn build_grid_cloth(
    cols: usize,
    rows: usize,
    width: f32,
    height: f32,
    top_center: Vec3,
) -> ClothMesh {
    let cols = cols.max(2);
    let rows = rows.max(2);
    let mut rest = Vec::with_capacity(cols * rows);
    let mut uvs = Vec::with_capacity(cols * rows);
    for r in 0..rows {
        let fy = r as f32 / (rows - 1) as f32;
        for c in 0..cols {
            let fx = c as f32 / (cols - 1) as f32;
            rest.push(Vec3::new(
                top_center.x + (fx - 0.5) * width,
                top_center.y - fy * height,
                top_center.z,
            ));
            uvs.push([fx, fy]);
        }
    }
    let mut faces = Vec::with_capacity((cols - 1) * (rows - 1) * 2);
    for r in 0..rows - 1 {
        for c in 0..cols - 1 {
            let a = (r * cols + c) as u32;
            let b = a + 1;
            let d = a + cols as u32;
            let e = d + 1;
            faces.push([a, b, d]);
            faces.push([b, e, d]);
        }
    }
    ClothMesh {
        rest,
        faces,
        pinned: vec![false; cols * rows],
        colors: vec![[1.0, 1.0, 1.0, 1.0]; cols * rows],
        uvs,
        cols,
        rows,
    }
}

/// Build a closed `cols × rows` conical/cylindrical skirt around the Y axis.
/// Row 0 (top) sits at `top_y` with `top_radius`; the last row hangs by `height`
/// with `bottom_radius`. The seam sits at the back (-Z).
pub fn build_cylinder_skirt(
    cols: usize,
    rows: usize,
    top_radius: f32,
    bottom_radius: f32,
    height: f32,
    top_center: Vec3,
) -> ClothMesh {
    let cols = cols.max(3);
    let rows = rows.max(2);
    let mut rest = Vec::with_capacity(cols * rows);
    let mut uvs = Vec::with_capacity(cols * rows);
    for r in 0..rows {
        let fy = r as f32 / (rows - 1) as f32;
        let y = top_center.y - fy * height;
        let radius = top_radius + (bottom_radius - top_radius) * fy.powf(0.9);
        for c in 0..cols {
            let theta = std::f32::consts::TAU * c as f32 / cols as f32;
            // theta=0 -> front (+Z); seam at back (theta=pi)
            rest.push(Vec3::new(
                top_center.x + radius * theta.sin(),
                y,
                top_center.z + radius * theta.cos(),
            ));
            uvs.push([c as f32 / cols as f32, fy]);
        }
    }
    let mut faces = Vec::with_capacity(cols * (rows - 1) * 2);
    for r in 0..rows - 1 {
        for c in 0..cols {
            let c1 = (c + 1) % cols;
            let a = (r * cols + c) as u32;
            let b = (r * cols + c1) as u32;
            let d = ((r + 1) * cols + c) as u32;
            let e = ((r + 1) * cols + c1) as u32;
            faces.push([a, d, b]);
            faces.push([b, d, e]);
        }
    }
    ClothMesh {
        rest,
        faces,
        pinned: vec![false; cols * rows],
        colors: vec![[1.0, 1.0, 1.0, 1.0]; cols * rows],
        uvs,
        cols,
        rows,
    }
}

/// Recompute smooth vertex normals from `positions`.
pub fn compute_smooth_normals(positions: &[Vec3], faces: &[[u32; 3]]) -> Vec<Vec3> {
    let n = positions.len();
    let mut normals = vec![Vec3::ZERO; n];
    for f in faces {
        let p0 = positions[f[0] as usize];
        let p1 = positions[f[1] as usize];
        let p2 = positions[f[2] as usize];
        let fnorm = (p1 - p0).cross(p2 - p0);
        for &v in f {
            normals[v as usize] += fnorm;
        }
    }
    for nm in normals.iter_mut() {
        *nm = if nm.length_squared() > 1e-16 { nm.normalize() } else { Vec3::Y };
    }
    normals
}

fn compute_tangents(
    positions: &[Vec3],
    faces: &[[u32; 3]],
    uv: &[[f32; 2]],
    normals: &[Vec3],
) -> Vec<[f32; 4]> {
    let n = positions.len();
    let mut tan = vec![Vec3::ZERO; n];
    let mut bit = vec![Vec3::ZERO; n];
    for f in faces {
        let i0 = f[0] as usize;
        let i1 = f[1] as usize;
        let i2 = f[2] as usize;
        let p0 = positions[i0];
        let e1 = positions[i1] - p0;
        let e2 = positions[i2] - p0;
        let d1 = Vec2::from(uv[i1]) - Vec2::from(uv[i0]);
        let d2 = Vec2::from(uv[i2]) - Vec2::from(uv[i0]);
        let det = d1.x * d2.y - d2.x * d1.y;
        if det.abs() < 1e-12 {
            continue;
        }
        let inv = 1.0 / det;
        let t = (e1 * d2.y - e2 * d1.y) * inv;
        let b = (e2 * d1.x - e1 * d2.x) * inv;
        for &idx in &[i0, i1, i2] {
            tan[idx] += t;
            bit[idx] += b;
        }
    }
    (0..n)
        .map(|i| {
            let nm = normals[i];
            let t = tan[i] - nm * nm.dot(tan[i]);
            let t = if t.length_squared() > 1e-16 { t.normalize() } else { Vec3::X };
            let w = if nm.cross(t).dot(bit[i]) >= 0.0 { 1.0 } else { -1.0 };
            [t.x, t.y, t.z, w]
        })
        .collect()
}

/// Recompute smooth normals and pack a double-sided [`MeshData`] (front layer plus
/// flipped-winding / negated-normal back layer) for `Renderer::update_mesh`.
/// Returns the mesh and the initial rest tangents so callers can cache and reuse them.
pub fn pack_double_sided_mesh(
    positions: &[Vec3],
    faces: &[[u32; 3]],
    uv: &[[f32; 2]],
    colors: &[[f32; 4]],
    tangents_front: Option<&[[f32; 4]]>,
) -> (MeshData, Vec<[f32; 4]>) {
    let n = positions.len();
    let normals = compute_smooth_normals(positions, faces);
    let tangents: Vec<[f32; 4]> = match tangents_front {
        Some(t) if t.len() == n => t.to_vec(),
        _ => compute_tangents(positions, faces, uv, &normals),
    };
    let mut md = MeshData::default();
    md.positions.reserve(2 * n);
    md.normals.reserve(2 * n);
    md.tangents.reserve(2 * n);
    md.uvs.reserve(2 * n);
    md.colors.reserve(2 * n);
    for i in 0..n {
        md.positions.push(positions[i].to_array());
        md.normals.push(normals[i].to_array());
        md.tangents.push(tangents[i]);
        md.uvs.push(uv[i]);
        md.colors.push(colors[i]);
    }
    for i in 0..n {
        md.positions.push(positions[i].to_array());
        md.normals.push((-normals[i]).to_array());
        let t = tangents[i];
        md.tangents.push([t[0], t[1], t[2], -t[3]]);
        md.uvs.push(uv[i]);
        md.colors.push(colors[i]);
    }
    let v = n as u32;
    for f in faces {
        md.indices.extend_from_slice(&[f[0], f[1], f[2]]);
    }
    for f in faces {
        md.indices.extend_from_slice(&[f[0] + v, f[2] + v, f[1] + v]);
    }
    (md, tangents)
}

/// Update positions/normals of an existing double-sided mesh in place.
pub fn update_double_sided_mesh(md: &mut MeshData, positions: &[Vec3], faces: &[[u32; 3]]) {
    let n = positions.len();
    let normals = compute_smooth_normals(positions, faces);
    for i in 0..n {
        md.positions[i] = positions[i].to_array();
        md.normals[i] = normals[i].to_array();
        md.positions[n + i] = positions[i].to_array();
        md.normals[n + i] = (-normals[i]).to_array();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_counts_and_topology() {
        let g = build_grid_cloth(5, 4, 1.0, 2.0, Vec3::new(0.0, 3.0, 0.5));
        assert_eq!(g.vertex_count(), 20);
        assert_eq!(g.face_count(), (4 - 1) * (5 - 1) * 2);
        for f in &g.faces {
            for &v in f {
                assert!((v as usize) < 20);
            }
        }
        for p in &g.rest {
            assert!(p.y <= 3.0 + 1e-6 && p.y >= 1.0 - 1e-6);
        }
        let pinned = g.pin_row(0);
        assert_eq!(pinned.pinned.iter().filter(|&&p| p).count(), 5);
    }

    #[test]
    fn cylinder_skirt_is_closed_and_valid() {
        let s = build_cylinder_skirt(16, 6, 0.16, 0.3, 0.56, Vec3::new(0.0, 1.0, 0.0));
        assert_eq!(s.vertex_count(), 96);
        assert_eq!(s.face_count(), 16 * 5 * 2);
        let model = crate::ClothModel::new(
            s.rest.clone(),
            s.faces.clone(),
            s.pin_row(0).pinned,
            crate::ClothMaterial::WOOL,
        )
        .unwrap();
        assert!(model.bending_indices.len() > 0);
    }

    #[test]
    fn double_sided_pack_is_consistent() {
        let g = build_grid_cloth(4, 4, 1.0, 1.0, Vec3::new(0.0, 1.0, 0.0));
        let (mut md, tangents) = pack_double_sided_mesh(&g.rest, &g.faces, &g.uvs, &g.colors, None);
        assert!(md.is_consistent());
        assert_eq!(md.vertex_count(), 32);
        assert_eq!(md.triangle_count(), 36);
        assert_eq!(tangents.len(), 16);
        // update in place keeps consistency and flips back normals
        let moved: Vec<Vec3> = g.rest.iter().map(|p| *p + Vec3::new(0.0, 0.0, 0.25)).collect();
        update_double_sided_mesh(&mut md, &moved, &g.faces);
        assert!(md.is_consistent());
        for i in 0..16 {
            assert!((Vec3::from_array(md.normals[i]) + Vec3::from_array(md.normals[16 + i])).length() < 1e-6);
        }
    }
}
