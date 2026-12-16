//! Deterministic 3D Voronoi fracture-site generation and Sutherland-Hodgman convex clipping.
//!
//! The source mesh is decomposed into outward-oriented convex polygon faces. Each shard cell starts
//! as a copy of the source polyhedron and is clipped by the bisector half-spaces against every other
//! seed. Clipped original faces keep their source UVs and are tagged as exterior; every new bisector
//! cap is tagged as an interior fracture face with orthonormal planar UVs in metres (zero stretch).

use crate::config::{FractureMode, FractureOptions};
use crate::shard::{build_shard, FractureResult, FractureShard};
use glam::Vec3;
use nocturne_core::{Aabb, MeshData, Rng};

/// Fracture-site distribution strategy. All patterns are deterministic for a given `seed`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FracturePattern {
    /// Evenly scattered jittered 3D Voronoi seeds (Latin-hypercube stratified).
    Uniform,
    /// Dense small splinters near `local_point`, with larger structural chunks farther away.
    ImpactClustered { local_point: Vec3, concentration: f32 },
    /// Anisotropic Voronoi metric stretched along `grain_axis`, producing long jagged splinters.
    WoodSplinters { grain_axis: Vec3, anisotropy: f32 },
    /// Seeds arranged in horizontal bedding courses for blocky masonry rubble.
    StoneMasonry { courses: u32 },
}

#[derive(Clone, Debug)]
pub(crate) struct FaceVertex {
    pub pos: Vec3,
    pub normal: Vec3,
    pub uv: [f32; 2],
}

#[derive(Clone, Debug)]
pub(crate) struct PolyFace {
    pub verts: Vec<FaceVertex>,
    pub normal: Vec3,
    pub interior: bool,
    /// For interior bisector caps: the Voronoi seed site on the other side of the cut plane.
    pub neighbor: Option<usize>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ConvexPolyhedron {
    pub faces: Vec<PolyFace>,
}

impl ConvexPolyhedron {
    fn aabb(&self) -> Aabb {
        let mut b = Aabb::EMPTY;
        for face in &self.faces {
            for v in &face.verts {
                b.grow(v.pos);
            }
        }
        b
    }

    fn centroid_of_vertices(&self) -> Vec3 {
        let mut sum = Vec3::ZERO;
        let mut n = 0usize;
        for face in &self.faces {
            for v in &face.verts {
                if v.pos.is_finite() {
                    sum += v.pos;
                    n += 1;
                }
            }
        }
        if n > 0 {
            sum / n as f32
        } else {
            Vec3::ZERO
        }
    }

    fn contains_point(&self, p: Vec3) -> bool {
        if !p.is_finite() {
            return false;
        }
        let eps = 1e-4;
        self.faces
            .iter()
            .all(|f| f.verts.first().map_or(true, |v0| (p - v0.pos).dot(f.normal) <= eps))
    }
}

fn finite_vec3(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

fn safe_normalize(v: Vec3, fallback: Vec3) -> Vec3 {
    if finite_vec3(v) && v.length_squared() > 1e-12 {
        v.normalize()
    } else {
        fallback
    }
}

/// Build a centered box `MeshData` with CCW outward faces and UVs measured in metres.
pub fn box_mesh(size: Vec3) -> MeshData {
    let sx = if size.x.is_finite() { size.x.abs().max(1e-3) } else { 1.0 };
    let sy = if size.y.is_finite() { size.y.abs().max(1e-3) } else { 1.0 };
    let sz = if size.z.is_finite() { size.z.abs().max(1e-3) } else { 1.0 };
    let h = Vec3::new(sx, sy, sz) * 0.5;
    let p = |x: f32, y: f32, z: f32| Vec3::new(x * h.x, y * h.y, z * h.z);

    let faces: [(Vec3, [Vec3; 4], Vec3); 6] = [
        (
            Vec3::X,
            [p(1.0, -1.0, 1.0), p(1.0, -1.0, -1.0), p(1.0, 1.0, -1.0), p(1.0, 1.0, 1.0)],
            -Vec3::Z,
        ),
        (
            -Vec3::X,
            [p(-1.0, -1.0, -1.0), p(-1.0, -1.0, 1.0), p(-1.0, 1.0, 1.0), p(-1.0, 1.0, -1.0)],
            Vec3::Z,
        ),
        (
            Vec3::Y,
            [p(-1.0, 1.0, 1.0), p(1.0, 1.0, 1.0), p(1.0, 1.0, -1.0), p(-1.0, 1.0, -1.0)],
            Vec3::X,
        ),
        (
            -Vec3::Y,
            [p(-1.0, -1.0, -1.0), p(1.0, -1.0, -1.0), p(1.0, -1.0, 1.0), p(-1.0, -1.0, 1.0)],
            Vec3::X,
        ),
        (
            Vec3::Z,
            [p(-1.0, -1.0, 1.0), p(1.0, -1.0, 1.0), p(1.0, 1.0, 1.0), p(-1.0, 1.0, 1.0)],
            Vec3::X,
        ),
        (
            -Vec3::Z,
            [p(1.0, -1.0, -1.0), p(-1.0, -1.0, -1.0), p(-1.0, 1.0, -1.0), p(1.0, 1.0, -1.0)],
            Vec3::X,
        ),
    ];

    let mut mesh = MeshData::default();
    for (normal, corners, u_axis) in faces {
        let n = normal.normalize();
        let u = u_axis.normalize();
        let v = n.cross(u);
        let base = mesh.positions.len() as u32;
        for corner in corners {
            mesh.positions.push(corner.to_array());
            mesh.normals.push(n.to_array());
            mesh.tangents.push([u.x, u.y, u.z, 1.0]);
            mesh.uvs.push([corner.dot(u), corner.dot(v)]);
            mesh.colors.push([1.0, 1.0, 1.0, 1.0]);
        }
        mesh.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    mesh
}

fn polygon_normal(verts: &[FaceVertex]) -> Vec3 {
    let n = verts.len();
    if n < 3 {
        return Vec3::ZERO;
    }
    let mut area = Vec3::ZERO;
    for i in 0..n {
        let a = verts[i].pos;
        let b = verts[(i + 1) % n].pos;
        area += a.cross(b);
    }
    area * 0.5
}

fn clean_face_verts(verts: &mut Vec<FaceVertex>) {
    if verts.is_empty() {
        return;
    }
    let mut out: Vec<FaceVertex> = Vec::with_capacity(verts.len());
    for v in verts.drain(..) {
        if out.last().map_or(true, |prev: &FaceVertex| (prev.pos - v.pos).length_squared() > 1e-10) {
            out.push(v);
        }
    }
    if out.len() > 1 {
        let first = out[0].pos;
        let last = out[out.len() - 1].pos;
        if (first - last).length_squared() <= 1e-10 {
            out.pop();
        }
    }
    *verts = out;
}

/// Convert a closed convex `MeshData` into outward-oriented polygon faces.
pub(crate) fn polyhedron_from_mesh(mesh: &MeshData) -> Option<ConvexPolyhedron> {
    let n = mesh.positions.len();
    if n < 3 || mesh.indices.len() < 12 || !mesh.is_consistent() {
        return None;
    }
    let mut faces: Vec<PolyFace> = Vec::new();
    for tri in mesh.indices.chunks_exact(3) {
        let i0 = tri[0] as usize;
        let i1 = tri[1] as usize;
        let i2 = tri[2] as usize;
        if i0 >= n || i1 >= n || i2 >= n || i0 == i1 || i1 == i2 || i0 == i2 {
            continue;
        }
        let p0 = Vec3::from_array(mesh.positions[i0]);
        let p1 = Vec3::from_array(mesh.positions[i1]);
        let p2 = Vec3::from_array(mesh.positions[i2]);
        if !finite_vec3(p0) || !finite_vec3(p1) || !finite_vec3(p2) {
            continue;
        }
        let cr = (p1 - p0).cross(p2 - p0);
        if cr.length_squared() <= 1e-16 {
            continue;
        }
        let geom_n = cr.normalize();
        let make_v = |idx: usize, pos: Vec3| -> FaceVertex {
            let normal = mesh
                .normals
                .get(idx)
                .copied()
                .map(Vec3::from_array)
                .filter(|v| finite_vec3(*v) && v.length_squared() > 1e-10)
                .map(|v| v.normalize())
                .unwrap_or(geom_n);
            let uv = mesh.uvs.get(idx).copied().unwrap_or([0.0, 0.0]);
            let uv = if uv[0].is_finite() && uv[1].is_finite() { uv } else { [0.0, 0.0] };
            FaceVertex { pos, normal, uv }
        };
        faces.push(PolyFace {
            verts: vec![make_v(i0, p0), make_v(i1, p1), make_v(i2, p2)],
            normal: geom_n,
            interior: false,
            neighbor: None,
        });
    }
    if faces.len() < 4 {
        return None;
    }
    let mut poly = ConvexPolyhedron { faces };
    let (vol, _) = signed_volume_centroid(&poly);
    if !vol.is_finite() || vol.abs() <= 1e-10 {
        return None;
    }
    if vol < 0.0 {
        flip_polyhedron(&mut poly);
    }
    Some(poly)
}

pub(crate) fn flip_polyhedron(poly: &mut ConvexPolyhedron) {
    for face in &mut poly.faces {
        face.verts.reverse();
        face.normal = -face.normal;
        for v in &mut face.verts {
            v.normal = -v.normal;
        }
    }
}

/// Signed volume (m^3) and centroid of an outward-oriented convex polyhedron.
pub(crate) fn signed_volume_centroid(poly: &ConvexPolyhedron) -> (f64, Vec3) {
    let mut vol = 0.0f64;
    let mut cx = 0.0f64;
    let mut cy = 0.0f64;
    let mut cz = 0.0f64;
    for face in &poly.faces {
        if face.verts.len() < 3 {
            continue;
        }
        let a = face.verts[0].pos;
        let (ax, ay, az) = (a.x as f64, a.y as f64, a.z as f64);
        for i in 1..face.verts.len() - 1 {
            let b = face.verts[i].pos;
            let c = face.verts[i + 1].pos;
            let (bx, by, bz) = (b.x as f64, b.y as f64, b.z as f64);
            let (cx2, cy2, cz2) = (c.x as f64, c.y as f64, c.z as f64);
            let bxc = by * cz2 - bz * cy2;
            let byc = bz * cx2 - bx * cz2;
            let bzc = bx * cy2 - by * cx2;
            let tetra = (ax * bxc + ay * byc + az * bzc) / 6.0;
            vol += tetra;
            let q = tetra * 0.25;
            cx += (ax + bx + cx2) * q;
            cy += (ay + by + cy2) * q;
            cz += (az + bz + cz2) * q;
        }
    }
    if vol.abs() > 1e-14 {
        let inv = 1.0 / vol;
        (
            vol,
            Vec3::new((cx * inv) as f32, (cy * inv) as f32, (cz * inv) as f32),
        )
    } else {
        (vol, Vec3::ZERO)
    }
}

/// Clip a convex polyhedron to the half-space `n . p <= d` with a Sutherland-Hodgman polygon pass.
/// The newly exposed cross-section becomes an interior fracture face with metre-scale planar UVs.
fn clip_polyhedron(
    cell: &ConvexPolyhedron,
    plane_n: Vec3,
    plane_d: f32,
    cap_neighbor: Option<usize>,
) -> Option<ConvexPolyhedron> {
    if !finite_vec3(plane_n) || !plane_d.is_finite() {
        return Some(cell.clone());
    }
    let len = plane_n.length();
    if len <= 1e-12 {
        return Some(cell.clone());
    }
    let n = plane_n / len;
    let d = plane_d / len;
    let eps = 1e-6f32;

    let mut changed = false;
    let mut out_faces: Vec<PolyFace> = Vec::with_capacity(cell.faces.len() + 1);
    let mut cut_pts: Vec<Vec3> = Vec::new();

    for face in &cell.faces {
        let mut all_in = true;
        let mut all_out = true;
        for v in &face.verts {
            let dist = n.dot(v.pos) - d;
            if dist > eps {
                all_in = false;
            } else {
                all_out = false;
            }
        }
        if all_out {
            changed = true;
            continue;
        }
        if all_in {
            out_faces.push(face.clone());
            continue;
        }
        changed = true;
        let m = face.verts.len();
        let mut nv: Vec<FaceVertex> = Vec::with_capacity(m + 1);
        for i in 0..m {
            let a = &face.verts[i];
            let b = &face.verts[(i + 1) % m];
            let da = n.dot(a.pos) - d;
            let db = n.dot(b.pos) - d;
            let a_in = da <= eps;
            let b_in = db <= eps;
            if a_in {
                nv.push(a.clone());
            }
            if a_in != b_in {
                let denom = da - db;
                let t = if denom.abs() > 1e-12 { (da / denom).clamp(0.0, 1.0) } else { 0.5 };
                let p = a.pos.lerp(b.pos, t);
                let uv = [a.uv[0] + (b.uv[0] - a.uv[0]) * t, a.uv[1] + (b.uv[1] - a.uv[1]) * t];
                let mut nrm = a.normal.lerp(b.normal, t);
                if !finite_vec3(nrm) || nrm.length_squared() <= 1e-10 {
                    nrm = face.normal;
                } else {
                    nrm = nrm.normalize();
                }
                nv.push(FaceVertex { pos: p, normal: nrm, uv });
                cut_pts.push(p);
            }
        }
        clean_face_verts(&mut nv);
        if nv.len() >= 3 {
            let area = polygon_normal(&nv);
            if area.length_squared() > 1e-18 {
                out_faces.push(PolyFace {
                    verts: nv,
                    normal: face.normal,
                    interior: face.interior,
                    neighbor: face.neighbor,
                });
            }
        }
    }

    if !changed {
        return Some(cell.clone());
    }
    if out_faces.is_empty() {
        return None;
    }

    // Deduplicate the intersection points and build the cap polygon around the plane normal.
    let mut cap_pts: Vec<Vec3> = Vec::new();
    for p in cut_pts {
        if !finite_vec3(p) {
            continue;
        }
        if !cap_pts.iter().any(|q| (*q - p).length_squared() <= 1e-10) {
            cap_pts.push(p);
        }
    }
    if cap_pts.len() >= 3 {
        let u = if n.x.abs() < 0.9 {
            Vec3::X.cross(n).normalize_or_zero()
        } else {
            Vec3::Z.cross(n).normalize_or_zero()
        };
        let u = if u.length_squared() > 0.5 { u } else { Vec3::Y.cross(n).normalize_or_zero() };
        let v = n.cross(u);
        let mut avg = Vec3::ZERO;
        for &p in &cap_pts {
            avg += p;
        }
        avg /= cap_pts.len() as f32;
        cap_pts.sort_by(|a, b| {
            let da = *a - avg;
            let db = *b - avg;
            let aa = da.dot(v).atan2(da.dot(u));
            let bb = db.dot(v).atan2(db.dot(u));
            aa.partial_cmp(&bb).unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut verts: Vec<FaceVertex> = cap_pts
            .iter()
            .map(|&p| FaceVertex { pos: p, normal: n, uv: [p.dot(u), p.dot(v)] })
            .collect();
        clean_face_verts(&mut verts);
        if verts.len() >= 3 {
            let area = polygon_normal(&verts);
            if area.dot(n) < 0.0 {
                verts.reverse();
            }
            let area = polygon_normal(&verts);
            if area.dot(n).abs() > 1e-12 {
                out_faces.push(PolyFace {
                    verts,
                    normal: n,
                    interior: true,
                    neighbor: cap_neighbor,
                });
            }
        }
    }

    Some(ConvexPolyhedron { faces: out_faces })
}

fn shuffled_strata(rng: &mut Rng, count: usize) -> Vec<f32> {
    let n = count.max(1);
    let mut order: Vec<usize> = (0..n).collect();
    for i in (1..n).rev() {
        let j = rng.index(i + 1);
        order.swap(i, j);
    }
    order
        .into_iter()
        .map(|k| (k as f32 + rng.range(0.08, 0.92)) / n as f32)
        .collect()
}

fn box_point(bounds: Aabb, margin: f32, u: Vec3) -> Vec3 {
    let lo = bounds.min + Vec3::splat(margin);
    let hi = bounds.max - Vec3::splat(margin);
    let hi = hi.max(lo);
    Vec3::new(
        lo.x + (hi.x - lo.x) * u.x.clamp(0.0, 1.0),
        lo.y + (hi.y - lo.y) * u.y.clamp(0.0, 1.0),
        lo.z + (hi.z - lo.z) * u.z.clamp(0.0, 1.0),
    )
}

fn sample_inside(
    poly: &ConvexPolyhedron,
    bounds: Aabb,
    centroid: Vec3,
    margin: f32,
    rng: &mut Rng,
) -> Vec3 {
    for _ in 0..64 {
        let p = box_point(bounds, margin, Vec3::new(rng.f32(), rng.f32(), rng.f32()));
        if poly.contains_point(p) {
            return p;
        }
    }
    for _ in 0..32 {
        let p = box_point(bounds, margin, Vec3::new(rng.f32(), rng.f32(), rng.f32()));
        let t = rng.range(0.15, 0.85);
        let q = centroid + (p - centroid) * t;
        if poly.contains_point(q) {
            return q;
        }
    }
    centroid
}

fn is_distinct(seeds: &[Vec3], p: Vec3, min_sep: f32) -> bool {
    let sep2 = min_sep * min_sep;
    seeds.iter().all(|s| (*s - p).length_squared() >= sep2)
}

fn metrics_mul(pattern: FracturePattern, v: Vec3) -> Vec3 {
    match pattern {
        FracturePattern::WoodSplinters { grain_axis, anisotropy } => {
            let g = safe_normalize(grain_axis, Vec3::Y);
            let a = if anisotropy.is_finite() { anisotropy.clamp(1.0, 8.0) } else { 1.0 };
            if (a - 1.0).abs() <= 1e-4 {
                return v;
            }
            let w = 1.0 / (a * a);
            v + g * (g.dot(v) * (w - 1.0))
        }
        _ => v,
    }
}

fn generate_seeds(
    poly: &ConvexPolyhedron,
    count: usize,
    pattern: FracturePattern,
    seed: u32,
) -> Vec<Vec3> {
    if count == 0 {
        return Vec::new();
    }
    let bounds = poly.aabb();
    if !bounds.is_valid() {
        return vec![Vec3::ZERO; count];
    }
    let centroid = poly.centroid_of_vertices();
    let ext = bounds.max - bounds.min;
    let min_ext = ext.min_element().max(1e-4);
    let margin = (min_ext * 0.012).min(ext.min_element() * 0.2);
    let diagonal = ext.length().max(1e-4);
    let base_sep = min_ext * 0.012;
    let mut rng = Rng::new((seed as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03);
    let mut seeds: Vec<Vec3> = Vec::with_capacity(count);

    match pattern {
        FracturePattern::Uniform | FracturePattern::WoodSplinters { .. } => {
            let xs = shuffled_strata(&mut rng, count);
            let ys = shuffled_strata(&mut rng, count);
            let zs = shuffled_strata(&mut rng, count);
            for i in 0..count {
                let try_u = Vec3::new(xs[i], ys[i], zs[i]);
                let mut p = box_point(bounds, margin, try_u);
                if !poly.contains_point(p) {
                    p = sample_inside(poly, bounds, centroid, margin, &mut rng);
                }
                let mut attempts = 0;
                while !is_distinct(&seeds, p, base_sep) && attempts < 24 {
                    p = sample_inside(poly, bounds, centroid, margin, &mut rng);
                    attempts += 1;
                }
                if !is_distinct(&seeds, p, base_sep * 0.05) {
                    let mut tries = 0;
                    while !is_distinct(&seeds, p, 1e-4) && tries < 64 {
                        p = sample_inside(poly, bounds, centroid, margin, &mut rng);
                        tries += 1;
                    }
                }
                seeds.push(p);
            }
        }
        FracturePattern::ImpactClustered { local_point, concentration } => {
            let conc = if concentration.is_finite() { concentration.clamp(0.25, 4.0) } else { 1.0 };
            let mut lp = if finite_vec3(local_point) { local_point } else { centroid };
            if !poly.contains_point(lp) {
                for _ in 0..40 {
                    lp = lp.lerp(centroid, 0.25);
                    if poly.contains_point(lp) {
                        break;
                    }
                }
                if !poly.contains_point(lp) {
                    lp = centroid;
                }
            }
            let near_frac = (0.5 + 0.12 * conc).clamp(0.5, 0.82);
            let mut near_count = ((count as f32) * near_frac).round() as usize;
            if count > 1 {
                near_count = near_count.clamp(1, count - 1);
            } else {
                near_count = count;
            }
            let near_radius = (0.34 / (1.0 + 0.55 * conc)) * min_ext;
            let near_sep = base_sep * 0.65;
            let toward_center = safe_normalize(centroid - lp, Vec3::ZERO);

            for _ in 0..near_count {
                let mut placed = None;
                for attempt in 0..120usize {
                    let mut dir = rng.unit_sphere();
                    let bias = if attempt > 40 { 0.75 } else { 0.3 };
                    dir = safe_normalize(dir + toward_center * bias, dir);
                    let frac = rng.f32().powf(0.55 + 0.35 * conc).max(0.03);
                    let p = lp + dir * (near_radius * frac);
                    if bounds.contains_point(p)
                        && poly.contains_point(p)
                        && is_distinct(&seeds, p, if attempt < 80 { near_sep } else { 1e-4 })
                    {
                        placed = Some(p);
                        break;
                    }
                }
                let p = placed.unwrap_or_else(|| {
                    let dir = safe_normalize(rng.unit_sphere() + toward_center * 0.7, Vec3::Y);
                    let p = lp + dir * (near_radius * 0.25);
                    if poly.contains_point(p) { p } else { sample_inside(poly, bounds, centroid, margin, &mut rng) }
                });
                seeds.push(p);
            }

            let far_count = count.saturating_sub(seeds.len());
            let far_min_dist = 0.22 * diagonal;
            let far_min_dist2 = far_min_dist * far_min_dist;
            let xs = shuffled_strata(&mut rng, far_count.max(1));
            let ys = shuffled_strata(&mut rng, far_count.max(1));
            let zs = shuffled_strata(&mut rng, far_count.max(1));
            for i in 0..far_count {
                let mut p = if i < xs.len() {
                    let q = box_point(bounds, margin, Vec3::new(xs[i], ys[i], zs[i]));
                    if poly.contains_point(q) { q } else { sample_inside(poly, bounds, centroid, margin, &mut rng) }
                } else {
                    sample_inside(poly, bounds, centroid, margin, &mut rng)
                };
                let mut tries = 0;
                while ((p - lp).length_squared() < far_min_dist2 || !is_distinct(&seeds, p, base_sep)) && tries < 48 {
                    p = sample_inside(poly, bounds, centroid, margin, &mut rng);
                    tries += 1;
                }
                if !is_distinct(&seeds, p, 1e-4) {
                    for _ in 0..64 {
                        p = sample_inside(poly, bounds, centroid, margin, &mut rng);
                        if is_distinct(&seeds, p, 1e-4) {
                            break;
                        }
                    }
                }
                seeds.push(p);
            }
        }
        FracturePattern::StoneMasonry { courses } => {
            let max_courses = count.max(1) as u32;
            let courses = courses.clamp(1, max_courses) as usize;
            let base = count / courses;
            let rem = count % courses;
            let inner_h = (ext.y - 2.0 * margin).max(1e-4);
            let course_h = inner_h / courses as f32;
            for c in 0..courses {
                let n_c = base + usize::from(c < rem);
                if n_c == 0 {
                    continue;
                }
                let xs = shuffled_strata(&mut rng, n_c);
                let zs = shuffled_strata(&mut rng, n_c);
                let y_base = bounds.min.y + margin + (c as f32 + 0.5) * course_h;
                for k in 0..n_c {
                    let y = (y_base + rng.range(-0.16, 0.16) * course_h)
                        .clamp(bounds.min.y + margin, bounds.max.y - margin);
                    let u = Vec3::new(xs[k], 0.5, zs[k]);
                    let mut p = Vec3::new(
                        box_point(bounds, margin, u).x,
                        y,
                        box_point(bounds, margin, u).z,
                    );
                    if !poly.contains_point(p) {
                        p = sample_inside(poly, bounds, centroid, margin, &mut rng);
                    }
                    if !is_distinct(&seeds, p, base_sep * 0.25) {
                        let mut tries = 0;
                        while !is_distinct(&seeds, p, base_sep * 0.25) && tries < 24 {
                            p = sample_inside(poly, bounds, centroid, margin, &mut rng);
                            tries += 1;
                        }
                    }
                    if !is_distinct(&seeds, p, 1e-4) {
                        for _ in 0..64 {
                            p = sample_inside(poly, bounds, centroid, margin, &mut rng);
                            if is_distinct(&seeds, p, 1e-4) {
                                break;
                            }
                        }
                    }
                    seeds.push(p);
                }
            }
        }
    }
    seeds
}

/// Fracture a convex source polyhedron into Voronoi shards (shared by solid + hollow paths).
pub(crate) fn fracture_source_polyhedron(
    source: &ConvexPolyhedron,
    shard_count: usize,
    pattern: FracturePattern,
    seed: u32,
    density: f32,
    options: &FractureOptions,
    noise_seed: u64,
) -> Vec<FractureShard> {
    if shard_count == 0 {
        return Vec::new();
    }
    let seeds = generate_seeds(source, shard_count, pattern, seed);
    let seed_count = seeds.len();
    let mut built: Vec<(usize, FractureShard)> = Vec::with_capacity(seed_count);
    for i in 0..seed_count {
        let mut cell = source.clone();
        let mut empty = false;
        for j in 0..seed_count {
            if i == j {
                continue;
            }
            let diff = seeds[j] - seeds[i];
            if diff.length_squared() <= 1e-12 {
                continue;
            }
            let n = metrics_mul(pattern, diff);
            if n.length_squared() <= 1e-12 {
                continue;
            }
            let mid = (seeds[i] + seeds[j]) * 0.5;
            let d = n.dot(mid);
            match clip_polyhedron(&cell, n, d, Some(j)) {
                Some(next) => cell = next,
                None => {
                    empty = true;
                    break;
                }
            }
        }
        if empty {
            continue;
        }
        if let Some(shard) = build_shard(cell, density, options, noise_seed) {
            built.push((i, shard));
        }
    }

    // Remap seed-site contact neighbors to compact shard indices (skipping degenerate/empty cells).
    let mut seed_to_shard = vec![None; seed_count];
    for (shard_idx, (site, _)) in built.iter().enumerate() {
        if *site < seed_count {
            seed_to_shard[*site] = Some(shard_idx);
        }
    }
    let mut shards = Vec::with_capacity(built.len());
    for (shard_idx, (_, mut shard)) in built.into_iter().enumerate() {
        let remapped: Vec<_> = shard
            .contacts
            .iter()
            .filter_map(|c| {
                let mapped = seed_to_shard.get(c.neighbor).copied().flatten();
                match mapped {
                    Some(idx) if idx != shard_idx => {
                        let mut next = *c;
                        next.neighbor = idx;
                        Some(next)
                    }
                    _ => None,
                }
            })
            .collect();
        shard.contacts = remapped;
        shards.push(shard);
    }
    shards
}

/// Fracture any closed convex `MeshData` into `shard_count` convex Voronoi shards.
///
/// `density` is kg/m^3 and populates `FractureShard::mass = volume * density`.
/// Returns an empty result (never panics) for degenerate or non-convex input.
pub fn fracture_mesh(
    mesh: &MeshData,
    shard_count: usize,
    pattern: FracturePattern,
    seed: u32,
    density: f32,
) -> FractureResult {
    fracture_mesh_with_options(mesh, shard_count, pattern, seed, density, FractureOptions::default())
}

/// Fracture a closed convex `MeshData` with interior relief / topology options.
///
/// When `options.mode` is `FractureMode::HollowShell`, the mesh AABB is fractured as a hollow plank shell.
pub fn fracture_mesh_with_options(
    mesh: &MeshData,
    shard_count: usize,
    pattern: FracturePattern,
    seed: u32,
    density: f32,
    options: FractureOptions,
) -> FractureResult {
    if let FractureMode::HollowShell { wall_thickness } = options.mode {
        let aabb = mesh.aabb();
        if aabb.is_valid() {
            let size = aabb.max - aabb.min;
            return crate::hollow::fracture_hollow_box_with_options(
                size,
                wall_thickness,
                shard_count,
                pattern,
                seed,
                density,
                options,
            );
        }
    }
    let Some(source) = polyhedron_from_mesh(mesh) else {
        return FractureResult { shards: Vec::new(), total_volume: 0.0, source_volume: 0.0 };
    };
    let (source_vol_signed, _) = signed_volume_centroid(&source);
    let source_volume = source_vol_signed.abs() as f32;
    if shard_count == 0 {
        return FractureResult { shards: Vec::new(), total_volume: 0.0, source_volume };
    }
    let noise_seed = (seed as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xA076_1D64_78BD_642F;
    let shards = fracture_source_polyhedron(
        &source,
        shard_count,
        pattern,
        seed,
        density,
        &options,
        noise_seed,
    );
    let total_volume: f32 = shards.iter().map(|s| s.volume).sum();
    FractureResult { shards, total_volume, source_volume }
}

/// Convenience wrapper: fracture a centered box of full extents `size` (metres).
pub fn fracture_box(
    size: Vec3,
    shard_count: usize,
    pattern: FracturePattern,
    seed: u32,
    density: f32,
) -> FractureResult {
    let mesh = box_mesh(size);
    fracture_mesh(&mesh, shard_count, pattern, seed, density)
}

/// Convenience wrapper: fracture a centered box with relief/topology options.
pub fn fracture_box_with_options(
    size: Vec3,
    shard_count: usize,
    pattern: FracturePattern,
    seed: u32,
    density: f32,
    options: FractureOptions,
) -> FractureResult {
    let mesh = box_mesh(size);
    fracture_mesh_with_options(&mesh, shard_count, pattern, seed, density, options)
}
