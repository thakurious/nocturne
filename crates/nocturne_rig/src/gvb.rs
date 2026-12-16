//! Geodesic Voxel Binding (clean-room SIGGRAPH 2013 approach), rigid-plate
//! island locking, Laplacian weight smoothing and layered-garment weight
//! transfer.

use std::collections::BTreeMap;

use nocturne_core::{Aabb, MeshData, Vec3};

use crate::skeleton::{JointRole, Skeleton};

/// One rigid-island locking rule. Any connected mesh island matched by the
/// rule is bound 100% (`w = [1, 0, 0, 0]`) to a single anchor bone so metal
/// armor plates never deform.
#[derive(Clone, Debug, Default)]
pub struct RigidIslandRule {
    pub name: String,
    /// Explicit anchor joint. When `None`, `anchor_role` or the nearest bone
    /// to the island centroid is used.
    pub anchor_joint: Option<usize>,
    /// Role of the anchor joint (nearest joint with this role wins).
    pub anchor_role: Option<JointRole>,
    /// Vertex indices belonging to the rigid island(s). Any island containing
    /// at least one of these vertices is locked.
    pub vertices: Vec<usize>,
    /// Optional world-space bounds; any island whose centroid lies inside is
    /// locked.
    pub bounds: Option<Aabb>,
}

/// Configuration for [`bind_geodesic_voxel`].
#[derive(Clone, Debug)]
pub struct BindConfig {
    pub voxel_resolution: usize,
    pub falloff_power: f32,
    pub smooth_iterations: usize,
    pub smooth_factor: f32,
    pub max_influences: usize,
    pub rigid_islands: Vec<RigidIslandRule>,
}

impl Default for BindConfig {
    fn default() -> Self {
        Self {
            voxel_resolution: 96,
            falloff_power: 3.0,
            smooth_iterations: 4,
            smooth_factor: 0.45,
            max_influences: 4,
            rigid_islands: Vec::new(),
        }
    }
}

/// Per-vertex skin binding result.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SkinWeights {
    pub joints: Vec<[u16; 4]>,
    pub weights: Vec<[f32; 4]>,
    /// Per-vertex rigid flag: `true` when the vertex belongs to a locked
    /// rigid island (a rigid triangle is one whose three vertices are rigid).
    pub rigid_mask: Vec<bool>,
}

impl SkinWeights {
    pub fn len(&self) -> usize {
        self.joints.len()
    }
    pub fn is_empty(&self) -> bool {
        self.joints.is_empty()
    }
}

/// Bind `mesh` to `skeleton` with Geodesic Voxel Binding.
///
/// 1. Connected mesh islands are detected through position welding + shared
///    triangle edges. Islands matched by `config.rigid_islands` are locked
///    100% to one anchor bone.
/// 2. The mesh triangles are conservatively rasterized into a padded voxel
///    grid; an exterior flood-fill turns every unvisited cell into solid
///    interior so Dijkstra runs strictly through occupied voxels and can never
///    cross air gaps between limbs or between arms and the ribcage.
/// 3. Each bone's outgoing segments are projected into occupied voxels and a
///    multi-source geodesic Dijkstra computes distance fields; every vertex
///    takes the top-4 closest bones with inverse distance power falloff.
/// 4. `smooth_iterations` graph-Laplacian passes smooth organic weights over
///    mesh connectivity while leaving rigid islands untouched.
pub fn bind_geodesic_voxel(mesh: &MeshData, skeleton: &Skeleton, config: &BindConfig) -> SkinWeights {
    let n = mesh.positions.len();
    let j_count = skeleton.joints.len();
    if n == 0 {
        return SkinWeights::default();
    }
    if j_count == 0 {
        return SkinWeights {
            joints: vec![[0; 4]; n],
            weights: vec![[0.0; 4]; n],
            rigid_mask: vec![false; n],
        };
    }

    let res = config.voxel_resolution.clamp(48, 144);
    let power = if config.falloff_power.is_finite() && config.falloff_power > 0.0 {
        config.falloff_power
    } else {
        3.0
    };
    let smooth_iters = config.smooth_iterations.min(32);
    let smooth_factor = if config.smooth_factor.is_finite() {
        config.smooth_factor.clamp(0.0, 1.0)
    } else {
        0.45
    };
    let max_inf = config.max_influences.clamp(1, 4);
    let k_inf = max_inf;

    // --- Connected islands (position weld + shared edges) --------------------
    let mut uf = UnionFind::new(n);
    let mut aabb = Aabb::EMPTY;
    for p in &mesh.positions {
        let v = Vec3::from_array(*p);
        if v.is_finite() {
            aabb.grow(v);
        }
    }
    let max_extent = if aabb.is_valid() {
        let e = aabb.max - aabb.min;
        e.x.max(e.y).max(e.z)
    } else {
        0.0
    };
    let weld_eps = (max_extent * 1e-5).max(1e-7);
    let mut weld: BTreeMap<(i64, i64, i64), usize> = BTreeMap::new();
    for (i, p) in mesh.positions.iter().enumerate() {
        let v = Vec3::from_array(*p);
        if !v.is_finite() {
            continue;
        }
        let key = (
            (v.x / weld_eps).round() as i64,
            (v.y / weld_eps).round() as i64,
            (v.z / weld_eps).round() as i64,
        );
        if let Some(&first) = weld.get(&key) {
            uf.union(first, i);
        } else {
            weld.insert(key, i);
        }
    }
    for tri in mesh.indices.chunks_exact(3) {
        let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if a < n && b < n && c < n {
            uf.union(a, b);
            uf.union(b, c);
        }
    }
    let mut island_of = vec![0usize; n];
    let mut island_verts: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut island_centroid: BTreeMap<usize, Vec3> = BTreeMap::new();
    let mut island_sum: BTreeMap<usize, (Vec3, usize)> = BTreeMap::new();
    for i in 0..n {
        let root = uf.find(i);
        island_of[i] = root;
        island_verts.entry(root).or_default().push(i);
        let p = Vec3::from_array(mesh.positions[i]);
        if p.is_finite() {
            let e = island_sum.entry(root).or_insert((Vec3::ZERO, 0));
            e.0 += p;
            e.1 += 1;
        }
    }
    for (root, (sum, count)) in island_sum {
        if count > 0 {
            island_centroid.insert(root, sum / count as f32);
        }
    }

    // --- Bone segments for nearest-bone queries ------------------------------
    let segments = skeleton.bone_segments();
    let nearest_joint = |point: Vec3, role: Option<JointRole>| -> usize {
        let mut best_j = 0usize;
        let mut best_d = f32::INFINITY;
        for (j, segs) in segments.iter().enumerate() {
            if let Some(r) = role {
                if skeleton.joints[j].role != r {
                    continue;
                }
            }
            let mut d = f32::INFINITY;
            for &(a, b) in segs {
                d = d.min(point_segment_distance(point, a, b));
            }
            if d < best_d - 1e-12 {
                best_d = d;
                best_j = j;
            }
        }
        if best_d.is_finite() {
            best_j
        } else if let Some(r) = role {
            skeleton.find_joint(r).unwrap_or(0)
        } else {
            0
        }
    };

    // --- Rigid island rules ---------------------------------------------------
    let mut locked_anchor: Vec<Option<usize>> = vec![None; n];
    for rule in &config.rigid_islands {
        let mut roots: Vec<usize> = Vec::new();
        if !rule.vertices.is_empty() {
            for &vi in &rule.vertices {
                if vi < n {
                    let r = island_of[vi];
                    if !roots.contains(&r) {
                        roots.push(r);
                    }
                }
            }
        }
        if let Some(bounds) = rule.bounds {
            for (&root, &c) in &island_centroid {
                if c.is_finite() && bounds.contains_point(c) && !roots.contains(&root) {
                    roots.push(root);
                }
            }
        }
        roots.sort_unstable();
        for root in roots {
            let centroid = island_centroid.get(&root).copied().unwrap_or(Vec3::ZERO);
            let anchor = if let Some(j) = rule.anchor_joint {
                j.min(j_count - 1)
            } else {
                nearest_joint(centroid, rule.anchor_role)
            };
            if let Some(verts) = island_verts.get(&root) {
                for &vi in verts {
                    if locked_anchor[vi].is_none() {
                        locked_anchor[vi] = Some(anchor);
                    }
                }
            }
        }
    }
    let rigid: Vec<bool> = locked_anchor.iter().map(|a| a.is_some()).collect();
    let rigid_anchor: Vec<usize> = locked_anchor.iter().map(|a| a.unwrap_or(0)).collect();

    // --- Voxel rasterization + exterior flood fill ---------------------------
    let mut vertex_voxel: Vec<Option<usize>> = vec![None; n];
    let mut target_voxels: Vec<u32> = Vec::new();

    if aabb.is_valid() && max_extent > 1e-6 {
        let voxel_size = max_extent / (res as f32 - 2.0);
        if voxel_size > 1e-9 {
            let origin = aabb.min - Vec3::splat(voxel_size);
            let extent = aabb.max - aabb.min;
            let nx = (((extent.x / voxel_size).floor() as usize) + 2).clamp(3, res);
            let ny = (((extent.y / voxel_size).floor() as usize) + 2).clamp(3, res);
            let nz = (((extent.z / voxel_size).floor() as usize) + 2).clamp(3, res);
            let total = nx * ny * nz;
            // 0 = empty, 1 = surface, 2 = filled interior, 3 = exterior.
            let mut occ = vec![0u8; total];
            let half = Vec3::splat(voxel_size * 0.5);
            let inv_vox = 1.0 / voxel_size;
            let cell_of = |p: Vec3, dims: (usize, usize, usize)| -> (i32, i32, i32) {
                let r = (p - origin) * inv_vox;
                (
                    (r.x.floor() as i32).clamp(0, dims.0 as i32 - 1),
                    (r.y.floor() as i32).clamp(0, dims.1 as i32 - 1),
                    (r.z.floor() as i32).clamp(0, dims.2 as i32 - 1),
                )
            };
            // Rasterize triangles conservatively with SAT triangle-box overlap.
            for tri in mesh.indices.chunks_exact(3) {
                let (ia, ib, ic) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
                if ia >= n || ib >= n || ic >= n {
                    continue;
                }
                let p0 = Vec3::from_array(mesh.positions[ia]);
                let p1 = Vec3::from_array(mesh.positions[ib]);
                let p2 = Vec3::from_array(mesh.positions[ic]);
                if !p0.is_finite() || !p1.is_finite() || !p2.is_finite() {
                    continue;
                }
                let e0 = p1 - p0;
                let e1 = p2 - p1;
                let e2 = p0 - p2;
                let normal = e0.cross(p2 - p0);
                let mn = p0.min(p1).min(p2);
                let mx = p0.max(p1).max(p2);
                let lo = cell_of(mn, (nx, ny, nz));
                let hi = cell_of(mx, (nx, ny, nz));
                for z in lo.2..=hi.2 {
                    for y in lo.1..=hi.1 {
                        for x in lo.0..=hi.0 {
                            let center = origin
                                + Vec3::new(x as f32 + 0.5, y as f32 + 0.5, z as f32 + 0.5) * voxel_size;
                            if tri_box_overlap(p0, p1, p2, e0, e1, e2, normal, center, half) {
                                let idx = x as usize + nx * (y as usize + ny * z as usize);
                                occ[idx] = 1;
                            }
                        }
                    }
                }
            }
            // Flood fill exterior from every boundary cell (6-connectivity).
            let mut queue: Vec<u32> = Vec::with_capacity(total / 2);
            let push_ext = |idx: usize, occ: &mut [u8], queue: &mut Vec<u32>| {
                if occ[idx] == 0 {
                    occ[idx] = 3;
                    queue.push(idx as u32);
                }
            };
            for z in 0..nz {
                for y in 0..ny {
                    for x in 0..nx {
                        let on_boundary =
                            x == 0 || y == 0 || z == 0 || x + 1 == nx || y + 1 == ny || z + 1 == nz;
                        if on_boundary {
                            let idx = x + nx * (y + ny * z);
                            push_ext(idx, &mut occ, &mut queue);
                        }
                    }
                }
            }
            let mut head = 0usize;
            while head < queue.len() {
                let cur = queue[head] as usize;
                head += 1;
                let x = cur % nx;
                let yz = cur / nx;
                let y = yz % ny;
                let z = yz / ny;
                if x > 0 {
                    push_ext(cur - 1, &mut occ, &mut queue);
                }
                if x + 1 < nx {
                    push_ext(cur + 1, &mut occ, &mut queue);
                }
                if y > 0 {
                    push_ext(cur - nx, &mut occ, &mut queue);
                }
                if y + 1 < ny {
                    push_ext(cur + nx, &mut occ, &mut queue);
                }
                if z > 0 {
                    push_ext(cur - nx * ny, &mut occ, &mut queue);
                }
                if z + 1 < nz {
                    push_ext(cur + nx * ny, &mut occ, &mut queue);
                }
            }
            for c in &mut occ {
                if *c == 0 {
                    *c = 2; // interior
                }
            }
            let dims = (nx, ny, nz);
            let is_occ = |idx: usize| occ[idx] != 3;

            // Total occupied cells check.
            let occ_count = occ.iter().filter(|&&c| c != 3).count();
            if occ_count > 0 {
                // Map vertices to nearest occupied voxel (around their cell).
                let search_nearest = |p: Vec3| -> Option<usize> {
                    let (cx, cy, cz) = cell_of(p, dims);
                    let rf = (p - origin) * inv_vox - Vec3::new(0.5, 0.5, 0.5);
                    let mut best_idx = None;
                    let mut best_d2 = f32::INFINITY;
                    for r in 0..=4i32 {
                        for dz in -r..=r {
                            for dy in -r..=r {
                                for dx in -r..=r {
                                    if dx.abs().max(dy.abs()).max(dz.abs()) != r {
                                        continue;
                                    }
                                    let x = cx + dx;
                                    let y = cy + dy;
                                    let z = cz + dz;
                                    if x < 0
                                        || y < 0
                                        || z < 0
                                        || x >= nx as i32
                                        || y >= ny as i32
                                        || z >= nz as i32
                                    {
                                        continue;
                                    }
                                    let idx = x as usize + nx * (y as usize + ny * z as usize);
                                    if !is_occ(idx) {
                                        continue;
                                    }
                                    let d = Vec3::new(x as f32 - rf.x, y as f32 - rf.y, z as f32 - rf.z);
                                    let d2 = d.length_squared();
                                    if d2 < best_d2 - 1e-9
                                        || ((d2 - best_d2).abs() <= 1e-9
                                            && best_idx.map(|b: usize| idx < b).unwrap_or(true))
                                    {
                                        best_d2 = d2;
                                        best_idx = Some(idx);
                                    }
                                }
                            }
                        }
                        if best_idx.is_some() {
                            break;
                        }
                    }
                    best_idx
                };
                for (i, pos) in mesh.positions.iter().enumerate() {
                    let p = Vec3::from_array(*pos);
                    if p.is_finite() {
                        vertex_voxel[i] = search_nearest(p);
                    }
                }
                for v in vertex_voxel.iter().flatten() {
                    target_voxels.push(*v as u32);
                }
                target_voxels.sort_unstable();
                target_voxels.dedup();
            }

            if !target_voxels.is_empty() {
                // --- Geodesic Dijkstra strictly through occupied voxels ------
                let targets = &target_voxels;
                let t_count = targets.len();
                let mut best_d = vec![[f32::INFINITY; 4]; t_count];
                let mut best_j = vec![[0u16; 4]; t_count];
                let mut dist = vec![f32::INFINITY; total];
                let mut heap = MinHeap::new();

                for bone in 0..j_count {
                    // Seed occupied voxels touched by this bone's segments.
                    let mut seeds: Vec<u32> = Vec::new();
                    for &(a, b) in &segments[bone] {
                        let len = a.distance(b);
                        let steps = ((len / (voxel_size * 0.5)).ceil() as usize).max(1);
                        let samples = if len < 1e-5 { 1 } else { steps + 1 };
                        for s in 0..samples {
                            let t = if samples <= 1 { 0.0 } else { s as f32 / (samples - 1) as f32 };
                            let p = a.lerp(b, t);
                            if !p.is_finite() {
                                continue;
                            }
                            let (cx, cy, cz) = cell_of(p, dims);
                            let idx = cx as usize + nx * (cy as usize + ny * cz as usize);
                            if is_occ(idx) {
                                seeds.push(idx as u32);
                                continue;
                            }
                            // Bone may hug a surface: look in a 3x3x3 neighborhood.
                            let mut found = None;
                            let mut best_d2 = f32::INFINITY;
                            for dz in -1..=1i32 {
                                for dy in -1..=1i32 {
                                    for dx in -1..=1i32 {
                                        let x = cx + dx;
                                        let y = cy + dy;
                                        let z = cz + dz;
                                        if x < 0
                                            || y < 0
                                            || z < 0
                                            || x >= nx as i32
                                            || y >= ny as i32
                                            || z >= nz as i32
                                        {
                                            continue;
                                        }
                                        let ni = x as usize + nx * (y as usize + ny * z as usize);
                                        if !is_occ(ni) {
                                            continue;
                                        }
                                        let d2 = (dx * dx + dy * dy + dz * dz) as f32;
                                        if d2 < best_d2 {
                                            best_d2 = d2;
                                            found = Some(ni as u32);
                                        }
                                    }
                                }
                            }
                            if let Some(si) = found {
                                seeds.push(si);
                            }
                        }
                    }
                    if seeds.is_empty() {
                        continue;
                    }
                    seeds.sort_unstable();
                    seeds.dedup();

                    dist.fill(f32::INFINITY);
                    heap.clear();
                    for &s in &seeds {
                        let idx = s as usize;
                        if dist[idx] > 0.0 {
                            dist[idx] = 0.0;
                            heap.push(0.0, s);
                        }
                    }
                    while let Some((d, cur)) = heap.pop() {
                        let ci = cur as usize;
                        if d > dist[ci] {
                            continue;
                        }
                        let x = (ci % nx) as i32;
                        let yz = ci / nx;
                        let y = (yz % ny) as i32;
                        let z = (yz / ny) as i32;
                        for &(dx, dy, dz, factor) in DIRS_26.iter() {
                            let xx = x + dx;
                            let yy = y + dy;
                            let zz = z + dz;
                            if xx < 0
                                || yy < 0
                                || zz < 0
                                || xx >= nx as i32
                                || yy >= ny as i32
                                || zz >= nz as i32
                            {
                                continue;
                            }
                            let ni = xx as usize + nx * (yy as usize + ny * zz as usize);
                            if !is_occ(ni) {
                                continue;
                            }
                            let nd = d + voxel_size * factor;
                            if nd < dist[ni] {
                                dist[ni] = nd;
                                heap.push(nd, ni as u32);
                            }
                        }
                    }

                    // Feed the top-K bone distances into every target voxel.
                    for (ti, &vox) in targets.iter().enumerate() {
                        let d = dist[vox as usize];
                        if !d.is_finite() || !(d < best_d[ti][k_inf - 1]) {
                            continue;
                        }
                        let mut pos = k_inf;
                        for slot in 0..k_inf {
                            if d < best_d[ti][slot] {
                                pos = slot;
                                break;
                            }
                        }
                        if pos < k_inf {
                            for slot in (pos + 1..k_inf).rev() {
                                best_d[ti][slot] = best_d[ti][slot - 1];
                                best_j[ti][slot] = best_j[ti][slot - 1];
                            }
                            best_d[ti][pos] = d;
                            best_j[ti][pos] = bone as u16;
                        }
                    }
                }

                // --- Initial weights from voxel top-K geodesic distances ----
                let mut dense = vec![0.0f32; n * j_count];
                for (vi, &vox) in vertex_voxel.iter().enumerate() {
                    if rigid[vi] {
                        dense[vi * j_count + rigid_anchor[vi]] = 1.0;
                        continue;
                    }
                    let target = vox.and_then(|v| target_voxels.binary_search(&(v as u32)).ok());
                    let mut any = false;
                    if let Some(ti) = target {
                        let row = &mut dense[vi * j_count..(vi + 1) * j_count];
                        let mut wsum = 0.0f32;
                        for slot in 0..k_inf {
                            let d = best_d[ti][slot];
                            if d.is_finite() {
                                let w = 1.0 / (d.powf(power) + 1e-6);
                                if w.is_finite() && w > 0.0 {
                                    row[best_j[ti][slot] as usize] += w;
                                    wsum += w;
                                    any = true;
                                }
                            }
                        }
                        if any && wsum > 0.0 {
                            for w in row.iter_mut() {
                                *w /= wsum;
                            }
                        }
                    }
                    if !any {
                        fill_euclidean_row(
                            &mut dense[vi * j_count..(vi + 1) * j_count],
                            Vec3::from_array(mesh.positions[vi]),
                            &segments,
                            power,
                            k_inf,
                        );
                    }
                }
                smooth_and_finish(
                    mesh,
                    n,
                    j_count,
                    &rigid,
                    &rigid_anchor,
                    &mut dense,
                    smooth_iters,
                    smooth_factor,
                    k_inf,
                )
            } else {
                fallback_all(mesh, &segments, &rigid, &rigid_anchor, power, k_inf)
            }
        } else {
            fallback_all(mesh, &segments, &rigid, &rigid_anchor, power, k_inf)
        }
    } else {
        fallback_all(mesh, &segments, &rigid, &rigid_anchor, power, k_inf)
    }
}

const DIRS_26: [(i32, i32, i32, f32); 26] = [
    (-1, -1, -1, 1.7320508),
    (-1, -1, 0, 1.4142135),
    (-1, -1, 1, 1.7320508),
    (-1, 0, -1, 1.4142135),
    (-1, 0, 0, 1.0),
    (-1, 0, 1, 1.4142135),
    (-1, 1, -1, 1.7320508),
    (-1, 1, 0, 1.4142135),
    (-1, 1, 1, 1.7320508),
    (0, -1, -1, 1.4142135),
    (0, -1, 0, 1.0),
    (0, -1, 1, 1.4142135),
    (0, 0, -1, 1.0),
    (0, 0, 1, 1.0),
    (0, 1, -1, 1.4142135),
    (0, 1, 0, 1.0),
    (0, 1, 1, 1.4142135),
    (1, -1, -1, 1.7320508),
    (1, -1, 0, 1.4142135),
    (1, -1, 1, 1.7320508),
    (1, 0, -1, 1.4142135),
    (1, 0, 0, 1.0),
    (1, 0, 1, 1.4142135),
    (1, 1, -1, 1.7320508),
    (1, 1, 0, 1.4142135),
    (1, 1, 1, 1.7320508),
];

fn fallback_all(
    mesh: &MeshData,
    segments: &[Vec<(Vec3, Vec3)>],
    rigid: &[bool],
    rigid_anchor: &[usize],
    power: f32,
    k_inf: usize,
) -> SkinWeights {
    let n = mesh.positions.len();
    let mut out = SkinWeights {
        joints: vec![[0; 4]; n],
        weights: vec![[0.0; 4]; n],
        rigid_mask: rigid.to_vec(),
    };
    let j_count = segments.len();
    if j_count == 0 {
        return out;
    }
    let mut dense = vec![0.0f32; n * j_count];
    for vi in 0..n {
        if rigid[vi] {
            dense[vi * j_count + rigid_anchor[vi]] = 1.0;
            out.joints[vi] = [rigid_anchor[vi] as u16, 0, 0, 0];
            out.weights[vi] = [1.0, 0.0, 0.0, 0.0];
            continue;
        }
        fill_euclidean_row(
            &mut dense[vi * j_count..(vi + 1) * j_count],
            Vec3::from_array(mesh.positions[vi]),
            segments,
            power,
            k_inf,
        );
    }
    let rigid_anchor_vec: Vec<usize> = rigid_anchor.to_vec();
    for vi in 0..n {
        let row = &dense[vi * j_count..(vi + 1) * j_count];
        extract_top4(row, k_inf, &mut out.joints[vi], &mut out.weights[vi]);
        if rigid[vi] {
            out.joints[vi] = [rigid_anchor_vec[vi] as u16, 0, 0, 0];
            out.weights[vi] = [1.0, 0.0, 0.0, 0.0];
        }
    }
    out
}

fn fill_euclidean_row(row: &mut [f32], p: Vec3, segments: &[Vec<(Vec3, Vec3)>], power: f32, k_inf: usize) {
    for w in row.iter_mut() {
        *w = 0.0;
    }
    let j_count = segments.len();
    if j_count == 0 {
        return;
    }
    if !p.is_finite() {
        row[0] = 1.0;
        return;
    }
    let mut dists = vec![f32::INFINITY; j_count];
    for (j, segs) in segments.iter().enumerate() {
        let mut d = f32::INFINITY;
        for &(a, b) in segs {
            d = d.min(point_segment_distance(p, a, b));
        }
        dists[j] = d;
    }
    let mut order: Vec<usize> = (0..j_count).collect();
    order.sort_by(|&a, &b| {
        dists[a]
            .partial_cmp(&dists[b])
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.cmp(&b))
    });
    let mut wsum = 0.0f32;
    for &j in order.iter().take(k_inf) {
        let d = dists[j];
        if d.is_finite() {
            let w = 1.0 / (d.powf(power) + 1e-6);
            if w.is_finite() && w > 0.0 {
                row[j] = w;
                wsum += w;
            }
        }
    }
    if wsum > 0.0 {
        for w in row.iter_mut() {
            *w /= wsum;
        }
    } else {
        row[0] = 1.0;
    }
}

#[allow(clippy::too_many_arguments)]
fn smooth_and_finish(
    mesh: &MeshData,
    n: usize,
    j_count: usize,
    rigid: &[bool],
    rigid_anchor: &[usize],
    dense: &mut Vec<f32>,
    smooth_iters: usize,
    smooth_factor: f32,
    k_inf: usize,
) -> SkinWeights {
    // Unique undirected edges from triangle connectivity.
    let mut edges: Vec<(u32, u32)> = Vec::with_capacity(mesh.indices.len());
    for tri in mesh.indices.chunks_exact(3) {
        let ids = [tri[0], tri[1], tri[2]];
        for e in 0..3 {
            let a = ids[e] as usize;
            let b = ids[(e + 1) % 3] as usize;
            if a < n && b < n && a != b {
                edges.push(if a < b { (a as u32, b as u32) } else { (b as u32, a as u32) });
            }
        }
    }
    edges.sort_unstable();
    edges.dedup();

    for _ in 0..smooth_iters {
        if smooth_factor <= 0.0 || edges.is_empty() {
            break;
        }
        let mut sums = vec![0.0f32; n * j_count];
        let mut deg = vec![0u32; n];
        for &(ua, vb) in &edges {
            let u = ua as usize;
            let v = vb as usize;
            if rigid[u] || rigid[v] {
                continue;
            }
            deg[u] += 1;
            deg[v] += 1;
            let wv_off = v * j_count;
            let su_off = u * j_count;
            for j in 0..j_count {
                sums[su_off + j] += dense[wv_off + j];
            }
            let wu_off = u * j_count;
            let sv_off = v * j_count;
            for j in 0..j_count {
                sums[sv_off + j] += dense[wu_off + j];
            }
        }
        let mut next = dense.clone();
        for v in 0..n {
            if rigid[v] || deg[v] == 0 {
                continue;
            }
            let inv = 1.0 / deg[v] as f32;
            let off = v * j_count;
            for j in 0..j_count {
                let avg = sums[off + j] * inv;
                next[off + j] = (1.0 - smooth_factor) * dense[off + j] + smooth_factor * avg;
            }
        }
        *dense = next;
    }

    let mut out = SkinWeights {
        joints: vec![[0; 4]; n],
        weights: vec![[0.0; 4]; n],
        rigid_mask: rigid.to_vec(),
    };
    for vi in 0..n {
        if rigid[vi] {
            out.joints[vi] = [rigid_anchor[vi] as u16, 0, 0, 0];
            out.weights[vi] = [1.0, 0.0, 0.0, 0.0];
            continue;
        }
        let off = vi * j_count;
        extract_top4(&dense[off..off + j_count], k_inf, &mut out.joints[vi], &mut out.weights[vi]);
    }
    out
}

fn extract_top4(row: &[f32], k_inf: usize, joints: &mut [u16; 4], weights: &mut [f32; 4]) {
    let mut top_w = [0.0f32; 4];
    let mut top_j = [0u16; 4];
    for (j, &w) in row.iter().enumerate() {
        if !w.is_finite() || w <= 0.0 {
            continue;
        }
        let mut pos = k_inf;
        for slot in 0..k_inf {
            if w > top_w[slot] {
                pos = slot;
                break;
            }
        }
        if pos < k_inf {
            for slot in (pos + 1..k_inf).rev() {
                top_w[slot] = top_w[slot - 1];
                top_j[slot] = top_j[slot - 1];
            }
            top_w[pos] = w;
            top_j[pos] = j as u16;
        }
    }
    let sum: f32 = top_w.iter().sum();
    if sum > 0.0 && sum.is_finite() {
        for k in 0..4 {
            if k < k_inf && top_w[k] > 0.0 {
                joints[k] = top_j[k];
                weights[k] = top_w[k] / sum;
            } else {
                joints[k] = 0;
                weights[k] = 0.0;
            }
        }
    } else {
        *joints = [0; 4];
        *weights = [1.0, 0.0, 0.0, 0.0];
    }
}

/// Smoothly transfer weights from an underlying rigged body mesh onto draped
/// garment geometry. Every garment vertex samples the closest point on the
/// body surface (barycentric interpolation of the body's joint weights) and
/// then a light Laplacian smoothing pass keeps the garment cloth smooth.
pub fn transfer_weights_from_body(
    garment: &MeshData,
    body: &MeshData,
    body_weights: &SkinWeights,
) -> SkinWeights {
    let n = garment.positions.len();
    if n == 0 {
        return SkinWeights::default();
    }
    let body_n = body.positions.len();
    if body_n == 0 || body_weights.joints.len() != body_n || body_weights.weights.len() != body_n {
        return SkinWeights {
            joints: vec![[0; 4]; n],
            weights: vec![[1.0, 0.0, 0.0, 0.0]; n],
            rigid_mask: vec![false; n],
        };
    }
    let mut max_joint = 0usize;
    for j in &body_weights.joints {
        for &x in j.iter() {
            max_joint = max_joint.max(x as usize);
        }
    }
    let j_count = (max_joint + 1).clamp(1, 1024);

    // Build spatial hash grid of body triangles.
    let mut body_aabb = Aabb::EMPTY;
    for p in &body.positions {
        let v = Vec3::from_array(*p);
        if v.is_finite() {
            body_aabb.grow(v);
        }
    }
    let mut body_tris: Vec<(usize, usize, usize)> = Vec::new();
    for tri in body.indices.chunks_exact(3) {
        let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if a >= body_n || b >= body_n || c >= body_n {
            continue;
        }
        let pa = Vec3::from_array(body.positions[a]);
        let pb = Vec3::from_array(body.positions[b]);
        let pc = Vec3::from_array(body.positions[c]);
        if !pa.is_finite() || !pb.is_finite() || !pc.is_finite() {
            continue;
        }
        if (pb - pa).cross(pc - pa).length_squared() < 1e-18 {
            continue;
        }
        body_tris.push((a, b, c));
    }

    let extent = if body_aabb.is_valid() { body_aabb.max - body_aabb.min } else { Vec3::ONE };
    let max_extent = extent.x.max(extent.y).max(extent.z);
    let cell = (max_extent / 32.0).max(1e-4);
    let dims = (
        ((extent.x / cell).ceil() as usize + 1).clamp(1, 33),
        ((extent.y / cell).ceil() as usize + 1).clamp(1, 33),
        ((extent.z / cell).ceil() as usize + 1).clamp(1, 33),
    );
    let origin = if body_aabb.is_valid() { body_aabb.min } else { Vec3::ZERO };
    let cell_of = |p: Vec3| -> (i32, i32, i32) {
        let r = (p - origin) / cell;
        (
            (r.x.floor() as i32).clamp(0, dims.0 as i32 - 1),
            (r.y.floor() as i32).clamp(0, dims.1 as i32 - 1),
            (r.z.floor() as i32).clamp(0, dims.2 as i32 - 1),
        )
    };
    let key = |x: i32, y: i32, z: i32| -> u32 { (x + dims.0 as i32 * (y + dims.1 as i32 * z)) as u32 };
    let mut grid: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for (ti, &(a, b, c)) in body_tris.iter().enumerate() {
        let pa = Vec3::from_array(body.positions[a]);
        let pb = Vec3::from_array(body.positions[b]);
        let pc = Vec3::from_array(body.positions[c]);
        let lo = cell_of(pa.min(pb).min(pc));
        let hi = cell_of(pa.max(pb).max(pc));
        for z in lo.2..=hi.2 {
            for y in lo.1..=hi.1 {
                for x in lo.0..=hi.0 {
                    grid.entry(key(x, y, z)).or_default().push(ti as u32);
                }
            }
        }
    }

    let mut dense = vec![0.0f32; n * j_count];
    let max_ring = (dims.0.max(dims.1).max(dims.2) + 1) as i32;
    for (vi, pos) in garment.positions.iter().enumerate() {
        let p = Vec3::from_array(*pos);
        if !p.is_finite() || body_tris.is_empty() {
            dense[vi * j_count] = 1.0;
            continue;
        }
        let (cx, cy, cz) = cell_of(p);
        let mut best_dist = f32::INFINITY;
        let mut best_tri: Option<(usize, [f32; 3])> = None;
        let mut first_found_ring: Option<i32> = None;
        for r in 0..=max_ring {
            if let Some(fr) = first_found_ring {
                if r > fr + 1 {
                    break;
                }
            }
            for dz in -r..=r {
                for dy in -r..=r {
                    for dx in -r..=r {
                        if dx.abs().max(dy.abs()).max(dz.abs()) != r {
                            continue;
                        }
                        let x = cx + dx;
                        let y = cy + dy;
                        let z = cz + dz;
                        if x < 0
                            || y < 0
                            || z < 0
                            || x >= dims.0 as i32
                            || y >= dims.1 as i32
                            || z >= dims.2 as i32
                        {
                            continue;
                        }
                        if let Some(list) = grid.get(&key(x, y, z)) {
                            for &ti in list {
                                let (a, b, c) = body_tris[ti as usize];
                                let pa = Vec3::from_array(body.positions[a]);
                                let pb = Vec3::from_array(body.positions[b]);
                                let pc = Vec3::from_array(body.positions[c]);
                                if let Some((closest, bary)) = closest_point_on_triangle(p, pa, pb, pc) {
                                    let d = closest.distance(p);
                                    if d < best_dist - 1e-9
                                        || ((d - best_dist).abs() <= 1e-9
                                            && best_tri.map(|(bt, _)| (ti as usize) < bt).unwrap_or(true))
                                    {
                                        best_dist = d;
                                        best_tri = Some((ti as usize, bary));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if best_tri.is_some() && first_found_ring.is_none() {
                first_found_ring = Some(r);
            }
        }
        let row = &mut dense[vi * j_count..(vi + 1) * j_count];
        if let Some((ti, bary)) = best_tri {
            let (a, b, c) = body_tris[ti];
            let ids = [a, b, c];
            for k in 0..3 {
                let bw = bary[k];
                if !(bw > 0.0) || !bw.is_finite() {
                    continue;
                }
                let bi = ids[k];
                let bj = body_weights.joints[bi];
                let bweights = body_weights.weights[bi];
                for t in 0..4 {
                    let w = bweights[t];
                    if w.is_finite() && w > 0.0 {
                        let j = bj[t] as usize;
                        if j < j_count {
                            row[j] += bw * w;
                        }
                    }
                }
            }
        }
        let sum: f32 = row.iter().sum();
        if sum > 0.0 && sum.is_finite() {
            for w in row.iter_mut() {
                *w /= sum;
            }
        } else {
            row[0] = 1.0;
        }
    }

    // Light Laplacian smoothing over garment connectivity.
    let mut edges: Vec<(u32, u32)> = Vec::new();
    for tri in garment.indices.chunks_exact(3) {
        let ids = [tri[0], tri[1], tri[2]];
        for e in 0..3 {
            let a = ids[e] as usize;
            let b = ids[(e + 1) % 3] as usize;
            if a < n && b < n && a != b {
                edges.push(if a < b { (a as u32, b as u32) } else { (b as u32, a as u32) });
            }
        }
    }
    edges.sort_unstable();
    edges.dedup();
    for _ in 0..3 {
        if edges.is_empty() {
            break;
        }
        let mut sums = vec![0.0f32; n * j_count];
        let mut deg = vec![0u32; n];
        for &(ua, vb) in &edges {
            let u = ua as usize;
            let v = vb as usize;
            deg[u] += 1;
            deg[v] += 1;
            for j in 0..j_count {
                sums[u * j_count + j] += dense[v * j_count + j];
            }
            for j in 0..j_count {
                sums[v * j_count + j] += dense[u * j_count + j];
            }
        }
        let mut next = dense.clone();
        for v in 0..n {
            if deg[v] == 0 {
                continue;
            }
            let inv = 1.0 / deg[v] as f32;
            for j in 0..j_count {
                let idx = v * j_count + j;
                next[idx] = 0.6 * dense[idx] + 0.4 * (sums[idx] * inv);
            }
        }
        dense = next;
    }

    let mut out = SkinWeights {
        joints: vec![[0; 4]; n],
        weights: vec![[0.0; 4]; n],
        rigid_mask: vec![false; n],
    };
    for vi in 0..n {
        let row = &dense[vi * j_count..(vi + 1) * j_count];
        extract_top4(row, 4, &mut out.joints[vi], &mut out.weights[vi]);
    }
    out
}

fn point_segment_distance(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let ab = b - a;
    let denom = ab.length_squared();
    if denom < 1e-12 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / denom).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

/// Closest point on triangle + barycentric coordinates.
fn closest_point_on_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<(Vec3, [f32; 3])> {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return Some((a, [1.0, 0.0, 0.0]));
    }
    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return Some((b, [0.0, 1.0, 0.0]));
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let denom = d1 - d3;
        if denom.abs() < 1e-12 {
            return Some((a, [1.0, 0.0, 0.0]));
        }
        let v = d1 / denom;
        return Some((a + ab * v, [1.0 - v, v, 0.0]));
    }
    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return Some((c, [0.0, 0.0, 1.0]));
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let denom = d2 - d6;
        if denom.abs() < 1e-12 {
            return Some((a, [1.0, 0.0, 0.0]));
        }
        let w = d2 / denom;
        return Some((a + ac * w, [1.0 - w, 0.0, w]));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let denom = (d4 - d3) + (d5 - d6);
        if denom.abs() < 1e-12 {
            return Some((b, [0.0, 1.0, 0.0]));
        }
        let w = (d4 - d3) / denom;
        return Some((b + (c - b) * w, [0.0, 1.0 - w, w]));
    }
    let denom = va + vb + vc;
    if denom.abs() < 1e-15 {
        return None;
    }
    let inv = 1.0 / denom;
    let v = vb * inv;
    let w = vc * inv;
    Some((a + ab * v + ac * w, [1.0 - v - w, v, w]))
}

/// Conservative triangle vs axis-aligned voxel box overlap (SAT, 13 axes).
#[allow(clippy::too_many_arguments)]
fn tri_box_overlap(
    p0: Vec3,
    p1: Vec3,
    p2: Vec3,
    e0: Vec3,
    e1: Vec3,
    e2: Vec3,
    normal: Vec3,
    center: Vec3,
    half: Vec3,
) -> bool {
    let v0 = p0 - center;
    let v1 = p1 - center;
    let v2 = p2 - center;
    // 3 box axes.
    for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
        let a = v0.dot(axis);
        let b = v1.dot(axis);
        let c = v2.dot(axis);
        let h = half.dot(axis.abs());
        let mn = a.min(b).min(c);
        let mx = a.max(b).max(c);
        if mn > h || mx < -h {
            return false;
        }
    }
    // Triangle plane normal.
    let h_n = half.x * normal.x.abs() + half.y * normal.y.abs() + half.z * normal.z.abs();
    if normal.dot(v0).abs() > h_n {
        return false;
    }
    // 9 cross products of triangle edges with box axes.
    for edge in [e0, e1, e2] {
        for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
            let a = edge.cross(axis);
            let p0d = a.dot(v0);
            let p1d = a.dot(v1);
            let p2d = a.dot(v2);
            let mn = p0d.min(p1d).min(p2d);
            let mx = p0d.max(p1d).max(p2d);
            let r = half.x * a.x.abs() + half.y * a.y.abs() + half.z * a.z.abs();
            if mn > r || mx < -r {
                return false;
            }
        }
    }
    true
}

struct UnionFind {
    parent: Vec<u32>,
    rank: Vec<u8>,
}

impl UnionFind {
    fn new(n: usize) -> Self {
        Self { parent: (0..n as u32).collect(), rank: vec![0; n] }
    }
    fn find(&mut self, mut x: usize) -> usize {
        let mut root = x;
        while self.parent[root] as usize != root {
            root = self.parent[root] as usize;
        }
        while self.parent[x] as usize != x {
            let next = self.parent[x] as usize;
            self.parent[x] = root as u32;
            x = next;
        }
        root
    }
    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra == rb {
            return;
        }
        if self.rank[ra] < self.rank[rb] {
            self.parent[ra] = rb as u32;
        } else if self.rank[ra] > self.rank[rb] {
            self.parent[rb] = ra as u32;
        } else {
            self.parent[rb] = ra as u32;
            self.rank[ra] += 1;
        }
    }
}

struct MinHeap {
    data: Vec<(f32, u32)>,
}

impl MinHeap {
    fn new() -> Self {
        Self { data: Vec::with_capacity(4096) }
    }
    fn clear(&mut self) {
        self.data.clear();
    }
    fn push(&mut self, dist: f32, idx: u32) {
        let mut i = self.data.len();
        self.data.push((dist, idx));
        while i > 0 {
            let parent = (i - 1) / 2;
            if Self::less(self.data[i], self.data[parent]) {
                self.data.swap(i, parent);
                i = parent;
            } else {
                break;
            }
        }
    }
    fn pop(&mut self) -> Option<(f32, u32)> {
        if self.data.is_empty() {
            return None;
        }
        let top = self.data[0];
        let last = self.data.pop()?;
        if !self.data.is_empty() {
            self.data[0] = last;
            let mut i = 0usize;
            let n = self.data.len();
            loop {
                let l = 2 * i + 1;
                if l >= n {
                    break;
                }
                let r = l + 1;
                let m = if r < n && Self::less(self.data[r], self.data[l]) { r } else { l };
                if Self::less(self.data[m], self.data[i]) {
                    self.data.swap(i, m);
                    i = m;
                } else {
                    break;
                }
            }
        }
        Some(top)
    }
    fn less(a: (f32, u32), b: (f32, u32)) -> bool {
        if a.0 < b.0 {
            true
        } else if a.0 > b.0 {
            false
        } else {
            a.1 < b.1
        }
    }
}
