//! The Poly Haven props in `assets/props/` and the detail levels built from them.
//!
//! Each prop is a `.glb` made by `tools/fetch_polyhaven.py convert`: source geometry plus
//! three embedded PNG textures. These tests are the acceptance checks for the import
//! pipeline and for `nocturne_asset::lod`; they read the real files, so they need the assets
//! directory to be present.

use glam::Vec3;
use nocturne_asset::{build_lods, load_glb_file, model_bounds, ImportedModel, LodSettings};
use nocturne_core::MeshData;
use std::path::{Path, PathBuf};

fn props_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../assets/props")
}

/// Every `assets/props/<id>/<id>.glb`, sorted by id so failures are reproducible.
fn prop_files() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(dir) = std::fs::read_dir(props_root()) else {
        return out;
    };
    for entry in dir.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Ok(files) = std::fs::read_dir(&path) else { continue };
        for file in files.flatten() {
            let p = file.path();
            if p.extension().and_then(|e| e.to_str()) == Some("glb") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

fn load_props() -> Vec<(String, ImportedModel)> {
    let files = prop_files();
    assert!(files.len() >= 10, "only {} props under {}", files.len(), props_root().display());
    files
        .iter()
        .map(|path| {
            let id = path.file_stem().and_then(|s| s.to_str()).unwrap_or("?").to_string();
            let model = load_glb_file(path).unwrap_or_else(|e| panic!("load {}: {e}", path.display()));
            (id, model)
        })
        .collect()
}

/// Merge the model's parts per material so each prop becomes one mesh per texture set.
/// Parts keep their node transforms, which is what the renderer draws.
fn meshes_by_material(model: &ImportedModel) -> Vec<(usize, MeshData)> {
    let mut groups: Vec<(usize, MeshData)> = Vec::new();
    for part in &model.parts {
        let m = part.local.matrix();
        match groups.iter_mut().find(|(mat, _)| *mat == part.material) {
            Some((_, mesh)) => mesh.append(&part.mesh, &m),
            None => {
                let mut mesh = MeshData::default();
                mesh.append(&part.mesh, &m);
                groups.push((part.material, mesh));
            }
        }
    }
    groups
}

fn longest_dimension(mesh: &MeshData) -> f32 {
    let b = mesh.aabb();
    (b.max - b.min).max_element()
}

/// Problems with one level's geometry, as readable strings.
fn validity_problems(mesh: &MeshData, label: &str) -> Vec<String> {
    let mut out = Vec::new();
    if !mesh.is_consistent() {
        out.push(format!("{label}: attribute arrays disagree with positions or an index is out of range"));
        return out;
    }
    if mesh.triangle_count() == 0 {
        out.push(format!("{label}: no triangles"));
    }
    let n = mesh.positions.len();
    let mut bad_normals = 0;
    let mut bad_tangents = 0;
    let mut bad_uvs = 0;
    for i in 0..n {
        let nrm = Vec3::from_array(mesh.normals[i]);
        if !nrm.is_finite() || (nrm.length() - 1.0).abs() > 0.01 {
            bad_normals += 1;
        }
        let tan = Vec3::new(mesh.tangents[i][0], mesh.tangents[i][1], mesh.tangents[i][2]);
        let perpendicular = nrm.dot(tan).abs();
        if !tan.is_finite() || (tan.length() - 1.0).abs() > 0.01 || perpendicular > 0.01 {
            bad_tangents += 1;
        }
        let uv = mesh.uvs[i];
        if !uv[0].is_finite() || !uv[1].is_finite() || uv[0].abs() > 8.0 || uv[1].abs() > 8.0 {
            bad_uvs += 1;
        }
    }
    if bad_normals > 0 {
        out.push(format!("{label}: {bad_normals} normals are not unit length"));
    }
    if bad_tangents > 0 {
        out.push(format!("{label}: {bad_tangents} tangents are not unit length or not perpendicular to the normal"));
    }
    if bad_uvs > 0 {
        out.push(format!("{label}: {bad_uvs} uvs are non-finite or far outside 0..1"));
    }
    let mut degenerate = 0;
    for tri in mesh.indices.chunks_exact(3) {
        let ids = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
        if ids[0] == ids[1] || ids[1] == ids[2] || ids[0] == ids[2] {
            degenerate += 1;
            continue;
        }
        let a = Vec3::from_array(mesh.positions[ids[0]]);
        let b = Vec3::from_array(mesh.positions[ids[1]]);
        let c = Vec3::from_array(mesh.positions[ids[2]]);
        if (b - a).cross(c - a).length() < 1e-10 {
            degenerate += 1;
        }
    }
    if degenerate > 0 {
        out.push(format!("{label}: {degenerate} degenerate triangles"));
    }
    out
}

// --- nearest-surface distance ---------------------------------------------------------------------

/// Distance from `p` to triangle `abc` (closest point by Voronoi region).
fn point_triangle_distance(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> f32 {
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

/// Uniform grid over a mesh's triangles, for exact nearest-surface queries.
struct SurfaceGrid {
    tris: Vec<[Vec3; 3]>,
    origin: Vec3,
    cell: f32,
    dims: [i32; 3],
    starts: Vec<u32>,
    items: Vec<u32>,
}

impl SurfaceGrid {
    fn new(mesh: &MeshData) -> Option<Self> {
        let tris: Vec<[Vec3; 3]> = mesh
            .indices
            .chunks_exact(3)
            .filter(|t| t.iter().all(|&i| (i as usize) < mesh.positions.len()))
            .map(|t| {
                [
                    Vec3::from_array(mesh.positions[t[0] as usize]),
                    Vec3::from_array(mesh.positions[t[1] as usize]),
                    Vec3::from_array(mesh.positions[t[2] as usize]),
                ]
            })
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
        let n = ((tris.len() as f32 / 3.0).sqrt().ceil() as i32).clamp(2, 64);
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
                let mut starts = vec![0u32; ncell + 1];
                let mut sum = 0u32;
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

    fn cell_of(&self, p: Vec3) -> [i32; 3] {
        let q = (p - self.origin) / self.cell;
        [
            (q.x.floor() as i32).clamp(0, self.dims[0] - 1),
            (q.y.floor() as i32).clamp(0, self.dims[1] - 1),
            (q.z.floor() as i32).clamp(0, self.dims[2] - 1),
        ]
    }

    fn cell_index(&self, x: i32, y: i32, z: i32) -> usize {
        ((z * self.dims[1] + y) * self.dims[0] + x) as usize
    }

    fn distance(&self, p: Vec3) -> f32 {
        let c = self.cell_of(p);
        let max_r = self.dims[0].max(self.dims[1]).max(self.dims[2]);
        let mut best = f32::MAX;
        for r in 0..=max_r {
            for z in (c[2] - r).max(0)..=(c[2] + r).min(self.dims[2] - 1) {
                for y in (c[1] - r).max(0)..=(c[1] + r).min(self.dims[1] - 1) {
                    for x in (c[0] - r).max(0)..=(c[0] + r).min(self.dims[0] - 1) {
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
            if best <= r as f32 * self.cell {
                break;
            }
        }
        best
    }
}

/// Largest distance from any of (at most `max_samples`) of `coarse`'s vertices to `fine`'s surface.
fn farthest_vertex(coarse: &MeshData, fine: &SurfaceGrid, max_samples: usize) -> f32 {
    let n = coarse.positions.len();
    if n == 0 {
        return 0.0;
    }
    let stride = n.div_ceil(max_samples).max(1);
    (0..n).step_by(stride).map(|i| fine.distance(Vec3::from_array(coarse.positions[i]))).fold(0.0f32, f32::max)
}

// --- tests ---------------------------------------------------------------------------------------

#[test]
fn every_prop_loads_with_three_textures() {
    let props = load_props();
    for (id, model) in &props {
        assert!(!model.parts.is_empty(), "{id}: no parts");
        assert!(!model.materials.is_empty(), "{id}: no materials");
        for (i, mat) in model.materials.iter().enumerate() {
            assert!(mat.albedo.is_some(), "{id}: material {i} ({}) has no albedo", mat.name);
            assert!(mat.normal.is_some(), "{id}: material {i} ({}) has no normal map", mat.name);
            assert!(mat.orm.is_some(), "{id}: material {i} ({}) has no ORM map", mat.name);
            let albedo = mat.albedo.as_ref().unwrap();
            assert!(
                matches!(albedo.kind, nocturne_core::TextureKind::Srgb),
                "{id}: albedo must be sRGB"
            );
            assert!(matches!(mat.normal.as_ref().unwrap().kind, nocturne_core::TextureKind::Linear));
            assert!(matches!(mat.orm.as_ref().unwrap().kind, nocturne_core::TextureKind::Linear));
            assert!(albedo.width >= 256 && albedo.height >= 256, "{id}: albedo {}x{} too small", albedo.width, albedo.height);
        }
    }
    println!("{} props loaded", props.len());
}

#[test]
fn prop_bounds_are_in_metres_and_sane() {
    let mut lines = Vec::new();
    for (id, model) in load_props() {
        let b = model_bounds(&model);
        let size = b.max - b.min;
        let largest = size.max_element();
        assert!(largest >= 0.2, "{id}: largest dimension {largest:.3} m is below 0.2 m");
        assert!(largest <= 8.0, "{id}: largest dimension {largest:.3} m is above 8 m");
        for c in [size.x, size.y, size.z] {
            assert!(c.is_finite() && c >= 0.0, "{id}: bounding box size {size:?} is not sane");
        }
        lines.push(format!("{id}: {:.3} x {:.3} x {:.3} m", size.x, size.y, size.z));
    }
    for l in &lines {
        println!("{l}");
    }
}

#[test]
fn prop_normals_are_unit_length() {
    for (id, model) in load_props() {
        let mut worst = 0.0f32;
        for part in &model.parts {
            for n in &part.mesh.normals {
                let len = Vec3::from_array(*n).length();
                worst = worst.max((len - 1.0).abs());
            }
        }
        assert!(worst <= 0.01, "{id}: a normal is {:.4} away from unit length", worst);
    }
}

#[test]
fn detail_levels_are_valid_and_shrink() {
    let settings = LodSettings::default();
    for (id, model) in load_props() {
        let groups = meshes_by_material(&model);
        let total: usize = groups.iter().map(|(_, m)| m.triangle_count()).sum();
        let mut biggest_levels = 0;
        for (mat, mesh) in &groups {
            let tris = mesh.triangle_count();
            let lods = build_lods(mesh, &settings);
            let mut problems = Vec::new();
            for (level, lod) in lods.iter().enumerate() {
                problems.extend(validity_problems(&lod.mesh, &format!("{id} mat {mat} level {level}")));
                assert_eq!(lod.triangles, lod.mesh.triangle_count(), "{id} mat {mat} level {level}: triangle count mismatch");
                if level > 0 {
                    assert!(
                        lod.triangles < lods[level - 1].triangles,
                        "{id} mat {mat}: level {level} ({}) is not smaller than level {} ({})",
                        lod.triangles,
                        level - 1,
                        lods[level - 1].triangles
                    );
                    assert!(
                        lod.triangles * 4 <= lods[level - 1].triangles * 3,
                        "{id} mat {mat}: level {level} is not 25 percent smaller than level {}",
                        level - 1
                    );
                }
            }
            assert!(problems.is_empty(), "{}", problems.join("\n"));
            if tris > 2000 {
                biggest_levels = biggest_levels.max(lods.len());
            }
            // Same input, same output.
            let again = build_lods(mesh, &settings);
            assert_eq!(lods.len(), again.len(), "{id} mat {mat}: level count is not repeatable");
            for (a, b) in lods.iter().zip(again.iter()) {
                assert_eq!(a.mesh.positions, b.mesh.positions, "{id} mat {mat}: positions differ between runs");
                assert_eq!(a.mesh.normals, b.mesh.normals, "{id} mat {mat}: normals differ between runs");
                assert_eq!(a.mesh.tangents, b.mesh.tangents, "{id} mat {mat}: tangents differ between runs");
                assert_eq!(a.mesh.uvs, b.mesh.uvs, "{id} mat {mat}: uvs differ between runs");
                assert_eq!(a.mesh.indices, b.mesh.indices, "{id} mat {mat}: indices differ between runs");
                assert_eq!(a.error.to_bits(), b.error.to_bits(), "{id} mat {mat}: error differs between runs");
            }
        }
        if total > 2000 {
            assert!(biggest_levels >= 2, "{id}: {total} triangles but fewer than 2 detail levels");
        }
    }
}

#[test]
fn detail_level_vertices_stay_near_the_original_surface() {
    let settings = LodSettings::default();
    let mut lines = Vec::new();
    for (id, model) in load_props() {
        for (mat, mesh) in meshes_by_material(&model) {
            let size = longest_dimension(&mesh);
            let Some(grid) = SurfaceGrid::new(&mesh) else { continue };
            for (level, lod) in build_lods(&mesh, &settings).iter().enumerate().skip(1) {
                let worst = farthest_vertex(&lod.mesh, &grid, 2000);
                let share = worst / size;
                lines.push(format!("{id} mat {mat} level {level}: {:.4} m = {:.2}% of {:.3} m", worst, share * 100.0, size));
                assert!(
                    share < 0.03,
                    "{id} mat {mat} level {level}: a vertex sits {worst:.4} m from the original surface, {:.2}% of the {size:.3} m size",
                    share * 100.0
                );
            }
        }
    }
    for l in &lines {
        println!("{l}");
    }
}

fn cube() -> MeshData {
    let mut m = MeshData::default();
    let corners = [
        [-0.5f32, -0.5, -0.5],
        [0.5, -0.5, -0.5],
        [0.5, 0.5, -0.5],
        [-0.5, 0.5, -0.5],
        [-0.5, -0.5, 0.5],
        [0.5, -0.5, 0.5],
        [0.5, 0.5, 0.5],
        [-0.5, 0.5, 0.5],
    ];
    let faces = [
        ([0, 3, 2, 1], [0.0f32, 0.0, -1.0]),
        ([4, 5, 6, 7], [0.0, 0.0, 1.0]),
        ([0, 1, 5, 4], [0.0, -1.0, 0.0]),
        ([1, 2, 6, 5], [1.0, 0.0, 0.0]),
        ([2, 3, 7, 6], [0.0, 1.0, 0.0]),
        ([3, 0, 4, 7], [-1.0, 0.0, 0.0]),
    ];
    for (ids, normal) in faces {
        let base = m.positions.len() as u32;
        // Any direction in the face plane will do, as long as it is not along the normal.
        let up = if normal[1].abs() > 0.5 { Vec3::X } else { Vec3::Y };
        let axis = Vec3::from_array(normal);
        let tangent = (up - axis * axis.dot(up)).normalize();
        for (k, i) in ids.iter().enumerate() {
            m.positions.push(corners[*i]);
            m.normals.push(normal);
            m.tangents.push([tangent.x, tangent.y, tangent.z, 1.0]);
            m.uvs.push([(k == 1 || k == 2) as u8 as f32, (k >= 2) as u8 as f32]);
            m.colors.push([1.0, 1.0, 1.0, 1.0]);
        }
        m.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    m
}

/// A cube whose six faces are each an n x n quad grid, all with the same flat normal:
/// the case where a box has interior vertices to remove without changing its shape.
fn subdivided_cube(n: usize) -> MeshData {
    let mut m = MeshData::default();
    // (origin at the face's minimum corner, u axis 1 m long, v axis 1 m long, outward normal)
    let faces: [(Vec3, Vec3, Vec3, Vec3); 6] = [
        (Vec3::new(-0.5, -0.5, 0.5), Vec3::X, Vec3::Y, Vec3::Z),
        (Vec3::new(-0.5, -0.5, -0.5), Vec3::X, Vec3::Y, -Vec3::Z),
        (Vec3::new(0.5, -0.5, -0.5), Vec3::Z, Vec3::Y, Vec3::X),
        (Vec3::new(-0.5, -0.5, -0.5), Vec3::Z, Vec3::Y, -Vec3::X),
        (Vec3::new(-0.5, 0.5, -0.5), Vec3::X, Vec3::Z, Vec3::Y),
        (Vec3::new(-0.5, -0.5, -0.5), Vec3::X, Vec3::Z, -Vec3::Y),
    ];
    for (origin, u_axis, v_axis, normal) in faces {
        let base = m.positions.len() as u32;
        for j in 0..=n {
            for i in 0..=n {
                let (u, v) = (i as f32 / n as f32, j as f32 / n as f32);
                let p = origin + u_axis * u + v_axis * v;
                m.positions.push(p.to_array());
                m.normals.push(normal.to_array());
                m.tangents.push([u_axis.x, u_axis.y, u_axis.z, 1.0]);
                m.uvs.push([u, v]);
                m.colors.push([1.0, 1.0, 1.0, 1.0]);
            }
        }
        for j in 0..n {
            for i in 0..n {
                let a = base + (j * (n + 1) + i) as u32;
                let b = a + (n + 1) as u32;
                m.indices.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
            }
        }
    }
    m
}

#[test]
fn cube_keeps_its_shape_when_simplified() {
    // A 12-triangle hard-edged cube: cutting a corner would move the surface by a quarter of
    // the box, far beyond the 2 percent budget, so it must survive intact.
    let c = cube();
    assert_eq!(c.triangle_count(), 12);
    let lods = build_lods(&c, &LodSettings::default());
    assert_eq!(lods[0].triangles, 12);
    let grid = SurfaceGrid::new(&c).unwrap();
    for lod in &lods {
        assert!(validity_problems(&lod.mesh, "cube").is_empty(), "{:?}", validity_problems(&lod.mesh, "cube"));
        let size = lod.mesh.aabb().max - lod.mesh.aabb().min;
        assert!((size - Vec3::splat(1.0)).abs().max_element() < 0.05, "cube level {} spans {size:?}", lod.triangles);
        let worst = farthest_vertex(&lod.mesh, &grid, 24);
        assert!(worst < 0.02, "cube level {} strays {worst:.4} m from the original", lod.triangles);
    }

    // A subdivided cube has redundant vertices on flat faces: those may go, the box may not.
    let sub = subdivided_cube(8);
    assert_eq!(sub.triangle_count(), 6 * 64 * 2);
    let lods = build_lods(&sub, &LodSettings::default());
    let last = lods.last().unwrap();
    assert!(last.triangles * 4 <= sub.triangle_count(), "subdivided cube kept {} triangles", last.triangles);
    let grid = SurfaceGrid::new(&sub).unwrap();
    for lod in &lods {
        assert!(validity_problems(&lod.mesh, "sub cube").is_empty(), "{:?}", validity_problems(&lod.mesh, "sub cube"));
        let b = lod.mesh.aabb();
        let size = b.max - b.min;
        assert!((size - Vec3::splat(1.0)).abs().max_element() < 0.05, "sub cube level {} spans {size:?}", lod.triangles);
        let worst = farthest_vertex(&lod.mesh, &grid, 500);
        assert!(worst < 0.02, "sub cube level {} strays {worst:.4} m", lod.triangles);
    }
}

fn flat_grid(n: usize) -> MeshData {
    let mut m = MeshData::default();
    for j in 0..=n {
        for i in 0..=n {
            let (u, v) = (i as f32 / n as f32, j as f32 / n as f32);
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
fn flat_grid_simplifies_below_five_percent_with_tiny_error() {
    let g = flat_grid(64);
    assert_eq!(g.triangle_count(), 8192);
    let lods = build_lods(&g, &LodSettings::default());
    let last = lods.last().unwrap();
    assert!(last.triangles * 20 <= 8192, "flat grid kept {} triangles", last.triangles);
    assert!(last.error < 0.001, "flat grid ended with error {}", last.error);
    for lod in &lods {
        assert!(validity_problems(&lod.mesh, "grid").is_empty(), "{:?}", validity_problems(&lod.mesh, "grid"));
    }
    // A plane has no relief, so nothing may leave the plane.
    for lod in &lods {
        for p in &lod.mesh.positions {
            assert!(p[1].abs() < 1e-4, "flat grid vertex left the plane: {p:?}");
        }
    }
}

#[test]
fn props_directory_stays_under_the_size_limit() {
    let mut total = 0u64;
    for path in prop_files() {
        total += std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    }
    let mb = total as f64 / 1.0e6;
    println!("assets/props: {mb:.1} MB of .glb");
    assert!(mb < 150.0, "assets/props is {mb:.1} MB, over the 150 MB limit");
    // LICENSES.md sits beside every .glb.
    for path in prop_files() {
        let licence: &Path = &path.with_file_name("LICENSES.md");
        assert!(licence.exists(), "{} has no LICENSES.md", path.display());
        let text = std::fs::read_to_string(licence).unwrap_or_default();
        assert!(text.contains("CC0 1.0"), "{} does not name CC0", licence.display());
        assert!(text.contains("polyhaven.com/a/"), "{} has no source URL", licence.display());
    }
}
