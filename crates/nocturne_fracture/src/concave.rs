//! General concave `MeshData` plane slicing and fracture.
//!
//! Slices arbitrary closed (possibly non-convex) triangle meshes with exact triangle-plane clipping,
//! traces the cut boundary into 2D loops, and triangulates even concave caps via ear clipping. This
//! handles L-shaped props, arches, statues and imported meshes that convex Voronoi clipping cannot.

use glam::Vec3;
use nocturne_core::{MeshData, Rng};

#[derive(Clone, Copy, Debug)]
struct TriVert {
    pos: Vec3,
    normal: Vec3,
    tangent: [f32; 4],
    uv: [f32; 2],
    color: [f32; 4],
}

fn finite3(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

fn safe_norm(v: Vec3, fallback: Vec3) -> Vec3 {
    if finite3(v) && v.length_squared() > 1e-12 {
        v.normalize()
    } else {
        fallback
    }
}

fn read_vertex(mesh: &MeshData, idx: usize) -> TriVert {
    let pos = Vec3::from_array(mesh.positions[idx]);
    let normal = mesh
        .normals
        .get(idx)
        .copied()
        .map(Vec3::from_array)
        .filter(|n| finite3(*n) && n.length_squared() > 1e-10)
        .map(|n| n.normalize())
        .unwrap_or(Vec3::Y);
    let tangent = mesh.tangents.get(idx).copied().unwrap_or([1.0, 0.0, 0.0, 1.0]);
    let tangent = if tangent.iter().all(|x| x.is_finite()) {
        tangent
    } else {
        [1.0, 0.0, 0.0, 1.0]
    };
    let uv = mesh.uvs.get(idx).copied().unwrap_or([0.0, 0.0]);
    let uv = if uv[0].is_finite() && uv[1].is_finite() { uv } else { [0.0, 0.0] };
    let color = mesh.colors.get(idx).copied().unwrap_or([1.0, 1.0, 1.0, 1.0]);
    let color = if color.iter().all(|x| x.is_finite()) { color } else { [1.0, 1.0, 1.0, 1.0] };
    TriVert { pos, normal, tangent, uv, color }
}

fn push_vert(out: &mut MeshData, v: &TriVert) -> u32 {
    let idx = out.positions.len() as u32;
    out.positions.push(v.pos.to_array());
    let n = safe_norm(v.normal, Vec3::Y);
    out.normals.push(n.to_array());
    let t = Vec3::new(v.tangent[0], v.tangent[1], v.tangent[2]);
    let t = safe_norm(t, if n.x.abs() < 0.9 { n.cross(Vec3::X) } else { n.cross(Vec3::Z) });
    let mut to = t - n * n.dot(t);
    if to.length_squared() <= 1e-10 {
        to = if n.x.abs() < 0.9 { n.cross(Vec3::X) } else { n.cross(Vec3::Z) };
        to = safe_norm(to, Vec3::Y);
    }
    out.tangents.push([to.x, to.y, to.z, v.tangent[3]]);
    out.uvs.push(v.uv);
    out.colors.push(v.color);
    idx
}

fn push_tri(out: &mut MeshData, a: &TriVert, b: &TriVert, c: &TriVert) {
    let cr = (b.pos - a.pos).cross(c.pos - a.pos);
    if cr.length_squared() <= 1e-20 {
        return;
    }
    let ia = push_vert(out, a);
    let ib = push_vert(out, b);
    let ic = push_vert(out, c);
    out.indices.extend_from_slice(&[ia, ib, ic]);
}

fn lerp_vert(a: &TriVert, b: &TriVert, t: f32) -> TriVert {
    let t = t.clamp(0.0, 1.0);
    let tangent = [
        a.tangent[0] + (b.tangent[0] - a.tangent[0]) * t,
        a.tangent[1] + (b.tangent[1] - a.tangent[1]) * t,
        a.tangent[2] + (b.tangent[2] - a.tangent[2]) * t,
        a.tangent[3],
    ];
    TriVert {
        pos: a.pos.lerp(b.pos, t),
        normal: safe_norm(a.normal.lerp(b.normal, t), a.normal),
        tangent,
        uv: [a.uv[0] + (b.uv[0] - a.uv[0]) * t, a.uv[1] + (b.uv[1] - a.uv[1]) * t],
        color: [
            a.color[0] + (b.color[0] - a.color[0]) * t,
            a.color[1] + (b.color[1] - a.color[1]) * t,
            a.color[2] + (b.color[2] - a.color[2]) * t,
            a.color[3] + (b.color[3] - a.color[3]) * t,
        ],
    }
}

fn clip_triangle_side(
    tri: &[TriVert; 3],
    d: &[f32; 3],
    keep_positive: bool,
    eps: f32,
) -> Option<Vec<TriVert>> {
    let mut out: Vec<TriVert> = Vec::with_capacity(4);
    for i in 0..3 {
        let a = &tri[i];
        let b = &tri[(i + 1) % 3];
        let da = d[i];
        let db = d[(i + 1) % 3];
        let ina = if keep_positive { da >= -eps } else { da <= eps };
        let inb = if keep_positive { db >= -eps } else { db <= eps };
        if ina {
            out.push(*a);
        }
        if ina != inb {
            let denom = da - db;
            let t = if denom.abs() > 1e-14 { (da / denom).clamp(0.0, 1.0) } else { 0.5 };
            out.push(lerp_vert(a, b, t));
        }
    }
    // Remove consecutive duplicate positions left by vertices sitting exactly on the plane.
    let mut cleaned: Vec<TriVert> = Vec::with_capacity(out.len());
    for v in out {
        if cleaned.last().map_or(true, |p| (p.pos - v.pos).length_squared() > 1e-12) {
            cleaned.push(v);
        }
    }
    if cleaned.len() > 1 && (cleaned[0].pos - cleaned[cleaned.len() - 1].pos).length_squared() <= 1e-12 {
        cleaned.pop();
    }
    if cleaned.len() >= 3 {
        Some(cleaned)
    } else {
        None
    }
}

fn push_polygon_fan(out: &mut MeshData, poly: &[TriVert]) {
    if poly.len() < 3 {
        return;
    }
    let p0 = poly[0];
    for i in 1..poly.len() - 1 {
        push_tri(out, &p0, &poly[i], &poly[i + 1]);
    }
}

fn signed_volume_and_centroid(mesh: &MeshData) -> (f64, Vec3) {
    let mut vol = 0.0f64;
    let mut cx = 0.0f64;
    let mut cy = 0.0f64;
    let mut cz = 0.0f64;
    for tri in mesh.indices.chunks_exact(3) {
        let a = Vec3::from_array(mesh.positions[tri[0] as usize]).as_dvec3();
        let b = Vec3::from_array(mesh.positions[tri[1] as usize]).as_dvec3();
        let c = Vec3::from_array(mesh.positions[tri[2] as usize]).as_dvec3();
        let tetra = a.dot(b.cross(c)) / 6.0;
        vol += tetra;
        let q = tetra * 0.25;
        cx += (a.x + b.x + c.x) * q;
        cy += (a.y + b.y + c.y) * q;
        cz += (a.z + b.z + c.z) * q;
    }
    if vol.abs() > 1e-14 {
        let inv = 1.0 / vol;
        (
            vol,
            Vec3::new(
                (cx * inv) as f32,
                (cy * inv) as f32,
                (cz * inv) as f32,
            ),
        )
    } else {
        (vol, Vec3::ZERO)
    }
}

fn plane_basis(normal: Vec3) -> (Vec3, Vec3) {
    let helper = if normal.x.abs() < 0.9 { Vec3::X } else { Vec3::Z };
    let u = safe_norm(normal.cross(helper), Vec3::X);
    let v = normal.cross(u);
    (u, v)
}

fn polygon_area_2d(pts: &[[f32; 2]]) -> f32 {
    let mut area = 0.0f32;
    for i in 0..pts.len() {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        area += a[0] * b[1] - b[0] * a[1];
    }
    area * 0.5
}

fn cross2(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn point_in_tri_2d(p: [f32; 2], a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> bool {
    let c1 = cross2(a, b, p);
    let c2 = cross2(b, c, p);
    let c3 = cross2(c, a, p);
    c1 >= -1e-9 && c2 >= -1e-9 && c3 >= -1e-9
}

fn clean_loop_3d(points: &[Vec3], u: Vec3, v: Vec3) -> Vec<Vec3> {
    let proj = |p: Vec3| [p.dot(u), p.dot(v)];
    let mut out: Vec<Vec3> = Vec::with_capacity(points.len());
    for &p in points {
        let a = proj(p);
        if out.last().map_or(true, |q| {
            let b = proj(*q);
            (b[0] - a[0]).abs() + (b[1] - a[1]).abs() > 1e-7
        }) {
            out.push(p);
        }
    }
    if out.len() > 1 {
        let a = proj(*out.last().unwrap());
        let b = proj(out[0]);
        if (a[0] - b[0]).abs() + (a[1] - b[1]).abs() <= 1e-7 {
            out.pop();
        }
    }
    out
}

/// Ear-clipping triangulation of one simple, already-cleaned (possibly concave) 2D polygon.
fn ear_clip_2d(pts: &[[f32; 2]]) -> Vec<[usize; 3]> {
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    let area = polygon_area_2d(pts);
    let mut order: Vec<usize> = (0..n).collect();
    if area < 0.0 {
        order.reverse();
    }
    let mut tris: Vec<[usize; 3]> = Vec::with_capacity(n - 2);
    let mut guard = 0usize;
    while order.len() > 3 && guard < n * n + 16 {
        guard += 1;
        let m = order.len();
        let mut clipped = false;
        for i in 0..m {
            let i0 = order[(i + m - 1) % m];
            let i1 = order[i];
            let i2 = order[(i + 1) % m];
            let a = pts[i0];
            let b = pts[i1];
            let c = pts[i2];
            if cross2(a, b, c) <= 1e-10 {
                continue;
            }
            let mut contains = false;
            for &j in &order {
                if j == i0 || j == i1 || j == i2 {
                    continue;
                }
                if point_in_tri_2d(pts[j], a, b, c) {
                    contains = true;
                    break;
                }
            }
            if contains {
                continue;
            }
            tris.push([i0, i1, i2]);
            order.remove(i);
            clipped = true;
            break;
        }
        if !clipped {
            break;
        }
    }
    if order.len() == 3 {
        let a = order[0];
        let b = order[1];
        let c = order[2];
        if cross2(pts[a], pts[b], pts[c]).abs() > 1e-12 {
            tris.push([a, b, c]);
        }
    }
    // Stitch remaining triangulation if a degenerate loop stalled (fan fallback for the remainder).
    if order.len() > 3 {
        for i in 1..order.len() - 1 {
            let t = [order[0], order[i], order[i + 1]];
            if cross2(pts[t[0]], pts[t[1]], pts[t[2]]).abs() > 1e-12 {
                tris.push(t);
            }
        }
    }
    tris
}

fn emit_cap(
    out: &mut MeshData,
    loops: &[Vec<Vec3>],
    cap_normal: Vec3,
    u: Vec3,
    v: Vec3,
) {
    for lp in loops {
        let lp_clean = clean_loop_3d(lp, u, v);
        if lp_clean.len() < 3 {
            continue;
        }
        let pts2: Vec<[f32; 2]> = lp_clean.iter().map(|p| [p.dot(u), p.dot(v)]).collect();
        let tris = ear_clip_2d(&pts2);
        if tris.is_empty() {
            continue;
        }
        // Ear clipping runs on the CCW-in-(u,v) order (which has normal +pn = u x v). If the desired
        // cap normal points the other way, reverse each emitted triangle's winding.
        let reverse = cap_normal.dot(u.cross(v)) < 0.0;
        let n = safe_norm(cap_normal, u.cross(v));
        let tangent = {
            let t = u - n * n.dot(u);
            safe_norm(t, v)
        };
        for t in tris {
            let mut tri = [t[0], t[1], t[2]];
            if reverse {
                tri.swap(1, 2);
            }
            let p = [lp_clean[tri[0]], lp_clean[tri[1]], lp_clean[tri[2]]];
            let cr = (p[1] - p[0]).cross(p[2] - p[0]);
            if cr.length_squared() <= 1e-20 {
                continue;
            }
            let gn = if cr.dot(n) >= 0.0 { n } else { -n };
            let base = out.positions.len() as u32;
            for pos in p {
                out.positions.push(pos.to_array());
                out.normals.push(gn.to_array());
                let tv = safe_norm(tangent - gn * gn.dot(tangent), if gn.x.abs() < 0.9 { gn.cross(Vec3::X) } else { gn.cross(Vec3::Z) });
                out.tangents.push([tv.x, tv.y, tv.z, 1.0]);
                out.uvs.push([pos.dot(u), pos.dot(v)]);
                out.colors.push([1.0, 1.0, 1.0, 1.0]);
            }
            out.indices.extend_from_slice(&[base, base + 1, base + 2]);
        }
    }
}

fn trace_loops(segments: &[(Vec3, Vec3)]) -> Vec<Vec<Vec3>> {
    if segments.is_empty() {
        return Vec::new();
    }
    let mut pts: Vec<Vec3> = Vec::new();
    let find_or_add = |p: Vec3, pts: &mut Vec<Vec3>| -> usize {
        for (i, q) in pts.iter().enumerate() {
            if (*q - p).length_squared() <= 1e-10 {
                return i;
            }
        }
        pts.push(p);
        pts.len() - 1
    };
    let mut edges: Vec<(usize, usize)> = Vec::new();
    let mut seen_pairs = std::collections::BTreeSet::new();
    for &(a, b) in segments {
        if (a - b).length_squared() <= 1e-12 {
            continue;
        }
        let ia = find_or_add(a, &mut pts);
        let ib = find_or_add(b, &mut pts);
        if ia == ib {
            continue;
        }
        let key = if ia < ib { (ia, ib) } else { (ib, ia) };
        if seen_pairs.insert(key) {
            edges.push((ia, ib));
        }
    }
    let mut adj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); pts.len()];
    for (ei, &(a, b)) in edges.iter().enumerate() {
        adj[a].push((b, ei));
        adj[b].push((a, ei));
    }
    let mut used = vec![false; edges.len()];
    let mut loops: Vec<Vec<Vec3>> = Vec::new();
    for start_edge in 0..edges.len() {
        if used[start_edge] {
            continue;
        }
        used[start_edge] = true;
        let (a, b) = edges[start_edge];
        let mut loop_ids: Vec<usize> = vec![a, b];
        let mut current = b;
        let mut guard = 0usize;
        while guard < edges.len() + 2 {
            guard += 1;
            let Some((next, ei)) = adj[current].iter().copied().find(|&(_, ei)| !used[ei]) else {
                break;
            };
            used[ei] = true;
            if next == loop_ids[0] {
                break;
            }
            loop_ids.push(next);
            current = next;
        }
        if loop_ids.len() >= 3 {
            let lp: Vec<Vec3> = loop_ids.iter().map(|&i| pts[i]).collect();
            // Keep non-degenerate loops only.
            let mut area = Vec3::ZERO;
            for i in 0..lp.len() {
                area += lp[i].cross(lp[(i + 1) % lp.len()]);
            }
            if area.length_squared() > 1e-14 {
                loops.push(lp);
            }
        }
    }
    loops
}

/// Slice any closed triangle mesh by a plane, returning `(positive, negative)` halves.
///
/// `positive` keeps the side the plane normal points toward and its new cut cap faces `-normal`;
/// `negative` keeps the opposite side with a cap facing `+normal`. Concave cut cross-sections are
/// triangulated with ear clipping so both halves stay closed even for non-convex meshes.
pub fn slice_mesh_by_plane(
    mesh: &MeshData,
    plane_point: Vec3,
    plane_normal: Vec3,
) -> Option<(MeshData, MeshData)> {
    if !finite3(plane_point) || !finite3(plane_normal) || plane_normal.length_squared() <= 1e-12 {
        return None;
    }
    if !mesh.is_consistent() || mesh.indices.len() < 12 {
        return None;
    }
    let pn = plane_normal.normalize();
    let eps = 1e-6f32;
    let mut positive = MeshData::default();
    let mut negative = MeshData::default();
    let mut segments: Vec<(Vec3, Vec3)> = Vec::new();

    for tri in mesh.indices.chunks_exact(3) {
        let v = [
            read_vertex(mesh, tri[0] as usize),
            read_vertex(mesh, tri[1] as usize),
            read_vertex(mesh, tri[2] as usize),
        ];
        if !v.iter().all(|x| finite3(x.pos)) {
            continue;
        }
        let d = [
            pn.dot(v[0].pos - plane_point),
            pn.dot(v[1].pos - plane_point),
            pn.dot(v[2].pos - plane_point),
        ];
        // Intersection segment of this triangle with the plane.
        let all_on_plane = d.iter().all(|x| x.abs() <= eps);
        if !all_on_plane {
            let mut on_pts: Vec<Vec3> = Vec::new();
            for i in 0..3 {
                if d[i].abs() <= eps {
                    on_pts.push(v[i].pos);
                }
                let j = (i + 1) % 3;
                if (d[i] > eps && d[j] < -eps) || (d[i] < -eps && d[j] > eps) {
                    let t = (d[i] / (d[i] - d[j])).clamp(0.0, 1.0);
                    on_pts.push(v[i].pos.lerp(v[j].pos, t));
                }
            }
            let mut unique: Vec<Vec3> = Vec::new();
            for p in on_pts {
                if unique.iter().all(|q| (*q - p).length_squared() > 1e-10) {
                    unique.push(p);
                }
            }
            if unique.len() >= 2 {
                let mut best = (0usize, 1usize, -1.0f32);
                for i in 0..unique.len() {
                    for j in i + 1..unique.len() {
                        let d2 = (unique[i] - unique[j]).length_squared();
                        if d2 > best.2 {
                            best = (i, j, d2);
                        }
                    }
                }
                if best.2 > 1e-12 {
                    segments.push((unique[best.0], unique[best.1]));
                }
            }
        }
        if let Some(poly) = clip_triangle_side(&v, &d, true, eps) {
            push_polygon_fan(&mut positive, &poly);
        }
        if let Some(poly) = clip_triangle_side(&v, &d, false, eps) {
            push_polygon_fan(&mut negative, &poly);
        }
    }

    if positive.triangle_count() > 0 && negative.triangle_count() > 0 {
        let loops = trace_loops(&segments);
        let (u, v) = plane_basis(pn);
        emit_cap(&mut positive, &loops, -pn, u, v);
        emit_cap(&mut negative, &loops, pn, u, v);
    }
    Some((positive, negative))
}

/// One closed, possibly concave piece produced by `fracture_concave_mesh`.
#[derive(Clone, Debug)]
pub struct ConcavePiece {
    /// Recentered closed piece geometry (all attributes preserved, new caps with planar UVs).
    pub mesh: MeshData,
    /// Center of mass in source-local coordinates.
    pub local_centroid: Vec3,
    /// Piece volume in m^3.
    pub volume: f32,
    /// `volume * density` in kg.
    pub mass: f32,
}

/// Output of concave mesh fracture.
#[derive(Clone, Debug)]
pub struct ConcaveFractureResult {
    pub pieces: Vec<ConcavePiece>,
    pub total_volume: f32,
    pub source_volume: f32,
}

impl ConcaveFractureResult {
    pub fn volume_error(&self) -> f32 {
        if self.source_volume > 1e-12 {
            (self.total_volume - self.source_volume).abs() / self.source_volume
        } else {
            0.0
        }
    }
}

fn recenter_mesh(mesh: &MeshData, offset: Vec3) -> MeshData {
    let mut out = mesh.clone();
    for p in &mut out.positions {
        p[0] -= offset.x;
        p[1] -= offset.y;
        p[2] -= offset.z;
    }
    out
}

/// Fracture any closed concave triangle mesh into `piece_count` closed pieces by recursive plane cuts.
///
/// Deterministic from `seed`. Noisy/Voronoi-like cut planes are chosen through the centroid of the
/// largest remaining piece; both resulting halves get ear-clipped concave caps.
pub fn fracture_concave_mesh(
    mesh: &MeshData,
    piece_count: usize,
    seed: u32,
    density: f32,
) -> ConcaveFractureResult {
    if !mesh.is_consistent() || mesh.indices.len() < 12 || piece_count == 0 {
        return ConcaveFractureResult { pieces: Vec::new(), total_volume: 0.0, source_volume: 0.0 };
    }
    let (source_vol_signed, _) = signed_volume_and_centroid(mesh);
    let source_volume = source_vol_signed.abs() as f32;
    let density = if density.is_finite() { density.max(0.0) } else { 1000.0 };
    let mut rng = Rng::new((seed as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x7F4A_7C15_9E37_79B9);
    let mut pieces: Vec<MeshData> = vec![mesh.clone()];
    let max_pieces = piece_count.max(1);
    let mut attempts = 0usize;
    while pieces.len() < max_pieces && attempts < max_pieces * 24 {
        attempts += 1;
        // Pick the largest piece by absolute volume.
        let mut best_idx = 0usize;
        let mut best_vol = -1.0f64;
        for (i, piece) in pieces.iter().enumerate() {
            let (vol, _) = signed_volume_and_centroid(piece);
            if vol.abs() > best_vol {
                best_vol = vol.abs();
                best_idx = i;
            }
        }
        if best_vol <= 1e-10 {
            break;
        }
        let piece = pieces[best_idx].clone();
        let (_, center) = signed_volume_and_centroid(&piece);
        let aabb = piece.aabb();
        let ext = (aabb.max - aabb.min).max(Vec3::splat(1e-4));
        let jitter = Vec3::new(
            rng.range(-0.22, 0.22) * ext.x,
            rng.range(-0.22, 0.22) * ext.y,
            rng.range(-0.22, 0.22) * ext.z,
        );
        let normal = {
            let n = rng.unit_sphere();
            if n.length_squared() > 1e-8 { n.normalize() } else { Vec3::Y }
        };
        let Some((pos, neg)) = slice_mesh_by_plane(&piece, center + jitter, normal) else {
            continue;
        };
        let (vp, _) = signed_volume_and_centroid(&pos);
        let (vn, _) = signed_volume_and_centroid(&neg);
        let vp = vp.abs();
        let vn = vn.abs();
        if pos.triangle_count() < 4 || neg.triangle_count() < 4 || vp <= best_vol * 0.05 || vn <= best_vol * 0.05 {
            continue;
        }
        pieces.remove(best_idx);
        pieces.push(pos);
        pieces.push(neg);
    }
    let mut out = Vec::with_capacity(pieces.len());
    let mut total_volume = 0.0f32;
    for piece in &pieces {
        let (vol_signed, centroid) = signed_volume_and_centroid(piece);
        let volume = vol_signed.abs() as f32;
        if !(volume > 1e-10) || !finite3(centroid) {
            continue;
        }
        let mesh = recenter_mesh(piece, centroid);
        total_volume += volume;
        out.push(ConcavePiece {
            mesh,
            local_centroid: centroid,
            volume,
            mass: volume * density,
        });
    }
    ConcaveFractureResult { pieces: out, total_volume, source_volume }
}
