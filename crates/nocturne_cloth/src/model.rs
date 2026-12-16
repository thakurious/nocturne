//! Cloth rest geometry, topology, energy gradient and wrinkle metrics.

use crate::body::BodyCollider;
use crate::material::ClothMaterial;
use crate::weights::MeshGraph;
use crate::wind::WindField;
use glam::Vec3;
use std::collections::BTreeMap;

/// Simulated time-stepping / collision configuration.
#[derive(Clone, Copy, Debug)]
pub struct PhysicsParams {
    pub gravity: f32,
    pub damping_rate: f32,
    pub body_contact_radius: f32,
    pub body_contact_stiffness: f32,
    pub friction_eps: f32,
    pub aero_rho: f32,
}

impl Default for PhysicsParams {
    fn default() -> Self {
        Self {
            gravity: 9.81,
            damping_rate: 0.0,
            body_contact_radius: 0.006,
            body_contact_stiffness: 1000.0,
            friction_eps: 0.01,
            aero_rho: 1.225,
        }
    }
}

/// Initial guess mode for the NeDO optimizer's per-iteration inertial target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitMode {
    Inertial,
    Adaptive,
    Gravity,
}

/// Time-stepping and post-step cleanup configuration shared by both backends.
#[derive(Clone, Copy, Debug)]
pub struct ClothConfig {
    pub substeps: u32,
    pub iterations: u32,
    pub clearance_margin: f32,
    pub enforce_stretch_clamp: bool,
    pub stretch_lo: f32,
    pub stretch_hi: f32,
    pub stretch_sweeps: u32,
    pub max_log_scale: f32,
    pub initialization: InitMode,
}

impl Default for ClothConfig {
    fn default() -> Self {
        Self {
            substeps: 20,
            iterations: 2,
            clearance_margin: 0.004,
            enforce_stretch_clamp: true,
            stretch_lo: 0.94,
            stretch_hi: 1.04,
            stretch_sweeps: 48,
            max_log_scale: 0.015f32.ln(),
            initialization: InitMode::Adaptive,
        }
    }
}

/// One frame boundary state: pin targets (one per pinned vertex) and colliders.
#[derive(Clone, Debug)]
pub struct Control {
    pub pin_targets: Vec<Vec3>,
    pub colliders: Vec<BodyCollider>,
}

impl Control {
    pub fn lerp(&self, other: &Control, t: f32) -> Control {
        Control {
            pin_targets: self
                .pin_targets
                .iter()
                .zip(&other.pin_targets)
                .map(|(a, b)| a.lerp(*b, t))
                .collect(),
            colliders: self
                .colliders
                .iter()
                .zip(&other.colliders)
                .map(|(a, b)| a.lerp(b, t))
                .collect(),
        }
    }
}

/// Precomputed triangle mesh topology and rest quantities for a cloth garment.
#[derive(Clone, Debug)]
pub struct ClothModel {
    pub rest: Vec<Vec3>,
    pub faces: Vec<[u32; 3]>,
    pub pinned: Vec<bool>,
    pub pin_vertices: Vec<u32>,
    pub edges: Vec<[u32; 2]>,
    pub rest_edge_length: Vec<f32>,
    pub dm_inverse: Vec<[f32; 4]>, // [D00, D01, D10, D11]
    pub face_area: Vec<f32>,
    pub vertex_area: Vec<f32>,
    pub vertex_mass: Vec<f32>,
    pub bending_indices: Vec<[u32; 4]>, // opposite i, opposite j, shared edge k, shared edge l
    pub bending_weight: Vec<f32>,
    pub hinge_length: Vec<f32>,
    pub graph: MeshGraph,
    pub material: ClothMaterial,
    // CSR vertex -> incident faces / hinges (used by the fused WGSL solver).
    pub vf_row: Vec<u32>,
    pub vf_faces: Vec<u32>,
    pub vf_local: Vec<u8>,
    pub vh_row: Vec<u32>,
    pub vh_hinges: Vec<u32>,
    pub vh_local: Vec<u8>,
    /// Greedy edge coloring: edges sorted by color into `edge_color_order`,
    /// with `edge_color_offsets[c]..edge_color_offsets[c+1]` giving each color's slice.
    /// Edges of one color share no vertex, so they can be projected in parallel.
    pub edge_color_order: Vec<u32>,
    pub edge_color_offsets: Vec<u32>,
}

impl ClothModel {
    pub fn new(
        rest: Vec<Vec3>,
        faces: Vec<[u32; 3]>,
        pinned: Vec<bool>,
        material: ClothMaterial,
    ) -> Result<Self, String> {
        let n = rest.len();
        if n == 0 {
            return Err("cloth has no vertices".into());
        }
        if pinned.len() != n {
            return Err(format!("pinned length {} != vertex count {n}", pinned.len()));
        }
        if faces.is_empty() {
            return Err("cloth has no faces".into());
        }
        for (fi, f) in faces.iter().enumerate() {
            for &v in f {
                if v as usize >= n {
                    return Err(format!("face {fi} references out-of-range vertex {v}"));
                }
            }
        }
        let mut vertex_area = vec![0.0f32; n];
        let mut dm_inverse = Vec::with_capacity(faces.len());
        let mut face_area = Vec::with_capacity(faces.len());
        let mut edge_map: BTreeMap<(u32, u32), Vec<usize>> = BTreeMap::new();
        for (fid, f) in faces.iter().enumerate() {
            let (i, j, k) = (f[0], f[1], f[2]);
            if i == j || j == k || k == i {
                return Err(format!("degenerate face {fid} with repeated vertex"));
            }
            let p0 = rest[i as usize];
            let p1 = rest[j as usize];
            let p2 = rest[k as usize];
            let first = p1 - p0;
            let second = p2 - p0;
            let cross = first.cross(second);
            let area = 0.5 * cross.length();
            if !(area > 1e-12) || !area.is_finite() {
                return Err(format!("rest triangle {fid} has non-positive area {area}"));
            }
            let basis0 = first.normalize();
            let nrm = cross.normalize();
            let basis1 = nrm.cross(basis0).normalize();
            let dm00 = basis0.dot(first);
            let dm01 = basis0.dot(second);
            let dm10 = basis1.dot(first);
            let dm11 = basis1.dot(second);
            let det = dm00 * dm11 - dm01 * dm10;
            if det.abs() < 1e-20 {
                return Err(format!("singular dm on face {fid}"));
            }
            let inv_det = 1.0 / det;
            dm_inverse.push([dm11 * inv_det, -dm01 * inv_det, -dm10 * inv_det, dm00 * inv_det]);
            face_area.push(area);
            for &v in f {
                vertex_area[v as usize] += area / 3.0;
            }
            for &(ea, eb) in &[(i, j), (j, k), (k, i)] {
                let key = if ea < eb { (ea, eb) } else { (eb, ea) };
                edge_map.entry(key).or_default().push(fid);
            }
        }
        let mut edges = Vec::with_capacity(edge_map.len());
        let mut rest_edge_length = Vec::with_capacity(edge_map.len());
        let mut bending_indices = Vec::new();
        let mut bending_weight = Vec::new();
        let mut hinge_length = Vec::new();
        for (&(u, v), list) in &edge_map {
            if list.len() > 2 {
                return Err(format!("edge ({u},{v}) belongs to {} triangles", list.len()));
            }
            edges.push([u, v]);
            rest_edge_length.push((rest[v as usize] - rest[u as usize]).length());
            if list.len() == 2 {
                let f0 = &faces[list[0]];
                let f1 = &faces[list[1]];
                let find_opp = |f: &[u32; 3]| -> Option<u32> {
                    f.iter().copied().find(|&x| x != u && x != v)
                };
                if let (Some(o0), Some(o1)) = (find_opp(f0), find_opp(f1)) {
                    bending_indices.push([o0, o1, u, v]);
                    let hl = *rest_edge_length.last().unwrap();
                    hinge_length.push(hl);
                    bending_weight.push(material.bend_stiffness * hl);
                }
            }
        }
        let vertex_mass: Vec<f32> = vertex_area.iter().map(|a| a * material.density).collect();
        if vertex_mass.iter().any(|&m| !(m > 0.0) || !m.is_finite()) {
            return Err("non-positive vertex mass (check density / rest geometry)".into());
        }
        let pin_vertices = (0..n as u32).filter(|&i| pinned[i as usize]).collect();
        let graph_edges: Vec<(u32, u32)> = edges.iter().map(|e| (e[0], e[1])).collect();
        let graph = MeshGraph::from_edges(&graph_edges, n);

        // CSR vertex -> faces
        let mut vf_lists: Vec<Vec<(u32, u8)>> = vec![Vec::new(); n];
        for (fid, f) in faces.iter().enumerate() {
            for local in 0..3 {
                vf_lists[f[local] as usize].push((fid as u32, local as u8));
            }
        }
        let mut vf_row = vec![0u32; n + 1];
        let mut vf_faces = Vec::new();
        let mut vf_local = Vec::new();
        for v in 0..n {
            for &(fid, local) in &vf_lists[v] {
                vf_faces.push(fid);
                vf_local.push(local);
            }
            vf_row[v + 1] = vf_faces.len() as u32;
        }

        // CSR vertex -> hinges
        let mut vh_lists: Vec<Vec<(u32, u8)>> = vec![Vec::new(); n];
        for (hid, h) in bending_indices.iter().enumerate() {
            for local in 0..4 {
                vh_lists[h[local] as usize].push((hid as u32, local as u8));
            }
        }
        let mut vh_row = vec![0u32; n + 1];
        let mut vh_hinges = Vec::new();
        let mut vh_local = Vec::new();
        for v in 0..n {
            for &(hid, local) in &vh_lists[v] {
                vh_hinges.push(hid);
                vh_local.push(local);
            }
            vh_row[v + 1] = vh_hinges.len() as u32;
        }

        // Greedy edge coloring for parallel strain-limiter sweeps.
        let mut color_of = vec![u32::MAX; edges.len()];
        let mut used_colors: Vec<Vec<u32>> = Vec::new();
        let mut incident: Vec<Vec<u32>> = vec![Vec::new(); n];
        for (ei, e) in edges.iter().enumerate() {
            let (a, b) = (e[0] as usize, e[1] as usize);
            let mut forbidden = Vec::new();
            for &oe in incident[a].iter().chain(incident[b].iter()) {
                let c = color_of[oe as usize];
                if c != u32::MAX && !forbidden.contains(&c) {
                    forbidden.push(c);
                }
            }
            let mut c = 0u32;
            while forbidden.contains(&c) {
                c += 1;
            }
            color_of[ei] = c;
            while used_colors.len() <= c as usize {
                used_colors.push(Vec::new());
            }
            used_colors[c as usize].push(ei as u32);
            incident[a].push(ei as u32);
            incident[b].push(ei as u32);
        }
        let mut edge_color_order = Vec::with_capacity(edges.len());
        let mut edge_color_offsets = Vec::with_capacity(used_colors.len() + 1);
        edge_color_offsets.push(0);
        for list in &used_colors {
            edge_color_order.extend_from_slice(list);
            edge_color_offsets.push(edge_color_order.len() as u32);
        }

        Ok(Self {
            rest,
            faces,
            pinned,
            pin_vertices,
            edges,
            rest_edge_length,
            dm_inverse,
            face_area,
            vertex_area,
            vertex_mass,
            bending_indices,
            bending_weight,
            hinge_length,
            graph,
            material,
            vf_row,
            vf_faces,
            vf_local,
            vh_row,
            vh_hinges,
            vh_local,
            edge_color_order,
            edge_color_offsets,
        })
    }

    pub fn vertex_count(&self) -> usize {
        self.rest.len()
    }

    pub fn edge_ratios(&self, positions: &[Vec3]) -> Vec<f32> {
        self.edges
            .iter()
            .zip(&self.rest_edge_length)
            .map(|(e, &rl)| {
                (positions[e[1] as usize] - positions[e[0] as usize]).length() / rl.max(1e-12)
            })
            .collect()
    }
}

#[inline]
pub(crate) fn contact_potential(distance: f32, radius: f32, stiffness: f32) -> (f32, f32) {
    let penetration = (radius - distance).max(0.0);
    let load = stiffness * (penetration / radius) * penetration;
    (load * penetration / 3.0, load)
}

#[inline]
pub(crate) fn friction_work(relative: Vec3, normal: Vec3, load: f32, epsilon: f32) -> Vec3 {
    let tangent = relative - normal * relative.dot(normal);
    let distance = tangent.length();
    let ratio = (distance / epsilon).min(1.0);
    let derivative = if distance < epsilon {
        load * ratio * (2.0 - ratio)
    } else {
        load
    };
    if distance > 0.0 {
        let mut gradient = (tangent / distance) * derivative;
        gradient -= normal * gradient.dot(normal);
        gradient
    } else {
        Vec3::ZERO
    }
}

/// Exact NeDO neo-Hookean triangle stretching energy gradient (w.r.t. a = xj-xi, b = xk-xi),
/// with the C^1 linear extension below det < 1e-20.
#[inline]
pub fn stretching_grad(
    a: Vec3,
    b: Vec3,
    dm: [f32; 4],
    area: f32,
    mu: f32,
    bulk: f32,
    slope: f32,
) -> (Vec3, Vec3) {
    let [d00, d01, d10, d11] = dm;
    let f0 = a * d00 + b * d10;
    let f1 = a * d01 + b * d11;
    let cross = f0.cross(f1);
    let determinant = cross.dot(cross);
    let ratio = determinant.max(1e-20).sqrt();
    let mut derivative = (bulk * (ratio - 1.0) - mu) / (2.0 * ratio);
    if determinant < 1e-20 {
        derivative = slope;
    }
    let p0 = (f0 * mu + f1.cross(cross) * (2.0 * derivative)) * area;
    let p1 = (f1 * mu + cross.cross(f0) * (2.0 * derivative)) * area;
    let g1 = p0 * d00 + p1 * d01;
    let g2 = p0 * d10 + p1 * d11;
    (g1, g2)
}

#[inline]
fn normal_derivative(normal: Vec3, length: f32, gradient: Vec3) -> Vec3 {
    (gradient - normal * normal.dot(gradient)) / length
}

/// Dihedral hinge energy gradient. Returns `(g_i, g_j, g_k, g_l)` for hinge
/// `(i, j, k, l)` where `(k, l)` is the shared edge. Exact for
/// `E = 0.5 * weight * angle^2` with the angle measured from flat.
pub fn bending_grad(x0: Vec3, x1: Vec3, x2: Vec3, x3: Vec3, weight: f32) -> (Vec3, Vec3, Vec3, Vec3) {
    let a = x2 - x0;
    let b = x3 - x0;
    let c = x3 - x1;
    let d = x2 - x1;
    let first = a.cross(b);
    let second = c.cross(d);
    let edge = x3 - x2;
    let al = first.length();
    let bl = second.length();
    let el = edge.length();
    if al < 1e-6 || bl < 1e-6 || el < 1e-6 {
        return (Vec3::ZERO, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
    }
    let n1 = first / al;
    let n2 = second / bl;
    let tangent = edge / el;
    let cr = n1.cross(n2);
    let cosine = n1.dot(n2);
    let sine = tangent.dot(cr);
    let angle = sine.atan2(cosine);
    let scale = weight * angle / (cosine * cosine + sine * sine).max(1e-12);
    let dc = -sine * scale;
    let ds = cosine * scale;
    let g1 = normal_derivative(n1, al, n2 * dc + n2.cross(tangent) * ds);
    let g2 = normal_derivative(n2, bl, n1 * dc + tangent.cross(n1) * ds);
    let ge = normal_derivative(tangent, el, cr * ds);
    let ga = b.cross(g1);
    let gb = g1.cross(a);
    let gc = d.cross(g2);
    let gd = g2.cross(c);
    let gi = -ga - gb;
    let gj = -gc - gd;
    let gk = ga + gd - ge;
    let gl = gb + gc + ge;
    (gi, gj, gk, gl)
}

/// Signed dihedral angle and its per-vertex gradient `(g_i, g_j, g_k, g_l)` for the
/// same hinge convention as [`bending_grad`].
pub fn dihedral_angle_grad(x0: Vec3, x1: Vec3, x2: Vec3, x3: Vec3) -> (f32, [Vec3; 4]) {
    let a = x2 - x0;
    let b = x3 - x0;
    let c = x3 - x1;
    let d = x2 - x1;
    let first = a.cross(b);
    let second = c.cross(d);
    let edge = x3 - x2;
    let al = first.length();
    let bl = second.length();
    let el = edge.length();
    if al < 1e-6 || bl < 1e-6 || el < 1e-6 {
        return (0.0, [Vec3::ZERO; 4]);
    }
    let n1 = first / al;
    let n2 = second / bl;
    let tangent = edge / el;
    let cr = n1.cross(n2);
    let cosine = n1.dot(n2);
    let sine = tangent.dot(cr);
    let angle = sine.atan2(cosine);
    let (gi, gj, gk, gl) = bending_grad(x0, x1, x2, x3, 1.0);
    if angle.abs() < 1e-6 {
        return (angle, [Vec3::ZERO; 4]);
    }
    let inv = 1.0 / angle;
    (angle, [gi * inv, gj * inv, gk * inv, gl * inv])
}

/// Fast dihedral angle and angle gradient `(angle, g_i, g_j, g_k, g_l)` used by XPBD.
/// Identical mathematically to [`dihedral_angle_grad`], with the angle scale folded in.
#[inline]
pub fn dihedral_angle_grad_fast(x0: Vec3, x1: Vec3, x2: Vec3, x3: Vec3) -> (f32, [Vec3; 4]) {
    let a = x2 - x0;
    let b = x3 - x0;
    let c = x3 - x1;
    let d = x2 - x1;
    let first = a.cross(b);
    let second = c.cross(d);
    let edge = x3 - x2;
    let al = first.length();
    let bl = second.length();
    let el = edge.length();
    if al < 1e-6 || bl < 1e-6 || el < 1e-6 {
        return (0.0, [Vec3::ZERO; 4]);
    }
    let inv_al = 1.0 / al;
    let inv_bl = 1.0 / bl;
    let inv_el = 1.0 / el;
    let n1 = first * inv_al;
    let n2 = second * inv_bl;
    let tangent = edge * inv_el;
    let cr = n1.cross(n2);
    let cosine = n1.dot(n2);
    let sine = tangent.dot(cr);
    let angle = sine.atan2(cosine);
    let scale = 1.0 / (cosine * cosine + sine * sine).max(1e-12);
    let dc = -sine * scale;
    let ds = cosine * scale;
    let t1 = n2 * dc + n2.cross(tangent) * ds;
    let g1 = (t1 - n1 * n1.dot(t1)) * inv_al;
    let t2 = n1 * dc + tangent.cross(n1) * ds;
    let g2 = (t2 - n2 * n2.dot(t2)) * inv_bl;
    let t3 = cr * ds;
    let ge = (t3 - tangent * tangent.dot(t3)) * inv_el;
    let ga = b.cross(g1);
    let gb = g1.cross(a);
    let gc = d.cross(g2);
    let gd = g2.cross(c);
    (angle, [-ga - gb, -gc - gd, ga + gd - ge, gb + gc + ge])
}

/// Computes the total NeDO incremental-potential gradient into `grad` (len = vertices).
#[allow(clippy::too_many_arguments)]
pub fn compute_gradient(
    model: &ClothModel,
    params: &PhysicsParams,
    x: &[Vec3],
    inertial: &[Vec3],
    current: &[Vec3],
    velocity: &[Vec3],
    dt: f32,
    time: f32,
    colliders: &[BodyCollider],
    prev_colliders: &[BodyCollider],
    wind: &WindField,
    grad: &mut [Vec3],
) {
    let n = x.len();
    let inv_dt2 = 1.0 / (dt * dt);
    let mass = &model.vertex_mass;
    for i in 0..n {
        let displacement = x[i] - inertial[i];
        let mut g = displacement * (mass[i] * inv_dt2);
        g.y += params.gravity * mass[i];
        grad[i] = g;
    }
    // Body contact + friction (every vertex against every body shape).
    if !colliders.is_empty() {
        let epsilon = params.friction_eps * dt;
        let radius = params.body_contact_radius;
        let stiffness = params.body_contact_stiffness;
        let friction = model.material.friction;
        for i in 0..n {
            let xi = x[i];
            let ci = current[i];
            let mut acc_g = Vec3::ZERO;
            for (idx, cs) in colliders.iter().enumerate() {
                let ps = prev_colliders.get(idx);
                let (gap, normal, body_disp) = cs.contact_info(xi, ps);
                let (_, load) = contact_potential(gap, radius, stiffness);
                if load > 0.0 {
                    acc_g -= normal * load;
                    let relative = xi - ci - body_disp;
                    acc_g += friction_work(relative, normal, friction * load, epsilon);
                }
            }
            grad[i] += acc_g;
        }
    }
    // Wind: quadratic normal drag + tangential shear per face, distributed equally to the 3 vertices.
    if params.aero_rho > 0.0 {
        let drag = model.material.drag;
        let lift = model.material.lift;
        for f in &model.faces {
            let (i, j, k) = (f[0] as usize, f[1] as usize, f[2] as usize);
            let e1 = x[j] - x[i];
            let e2 = x[k] - x[i];
            let cross = e1.cross(e2);
            let twice_area = cross.length();
            if twice_area < 1e-10 {
                continue;
            }
            let area = 0.5 * twice_area;
            let normal = cross / twice_area;
            let centroid = (x[i] + x[j] + x[k]) / 3.0;
            let vtri = (velocity[i] + velocity[j] + velocity[k]) / 3.0;
            let vrel = wind.sample(centroid, time) - vtri;
            let speed = vrel.length();
            let vn = vrel.dot(normal);
            let vt = vrel - normal * vn;
            let force = (normal * (drag * vn) + vt * lift) * (0.5 * params.aero_rho * area * speed);
            let share = force / 3.0;
            grad[i] -= share;
            grad[j] -= share;
            grad[k] -= share;
        }
    }
    // Stretching
    let mat = model.material;
    let mu = mat.stretch_stiffness;
    let bulk = mat.bulk();
    let slope = mat.slope();
    for (fi, f) in model.faces.iter().enumerate() {
        let (i, j, k) = (f[0] as usize, f[1] as usize, f[2] as usize);
        let (g1, g2) = stretching_grad(
            x[j] - x[i],
            x[k] - x[i],
            model.dm_inverse[fi],
            model.face_area[fi],
            mu,
            bulk,
            slope,
        );
        grad[i] -= g1 + g2;
        grad[j] += g1;
        grad[k] += g2;
    }
    // Bending
    for (hi, h) in model.bending_indices.iter().enumerate() {
        let (i, j, k, l) = (h[0] as usize, h[1] as usize, h[2] as usize, h[3] as usize);
        let (gi, gj, gk, gl) = bending_grad(x[i], x[j], x[k], x[l], model.bending_weight[hi]);
        grad[i] += gi;
        grad[j] += gj;
        grad[k] += gk;
        grad[l] += gl;
    }
}

/// Hard post-step SDF clearance projection (margin metres) against all colliders.
pub fn project_clearance(x: &mut [Vec3], colliders: &[BodyCollider], margin: f32) {
    crate::body::project_clearance_bodies(x, colliders, margin);
}

/// Fold / wrinkle quality metrics from current geometry.
#[derive(Clone, Copy, Debug, Default)]
pub struct ClothMetrics {
    pub max_edge_ratio: f32,
    pub min_edge_ratio: f32,
    pub mean_edge_ratio: f32,
    pub fold_angle_mean_deg: f32,
    pub fold_angle_std_deg: f32,
    pub fold_angle_p95_deg: f32,
    pub fold_count: u32,
    pub curvature_rms: f32,
}

pub fn measure_cloth(model: &ClothModel, positions: &[Vec3]) -> ClothMetrics {
    let ratios = model.edge_ratios(positions);
    let mut min_r = f32::INFINITY;
    let mut max_r = 0.0f32;
    let mut sum_r = 0.0f64;
    for &r in &ratios {
        min_r = min_r.min(r);
        max_r = max_r.max(r);
        sum_r += r as f64;
    }
    let mut angles = Vec::with_capacity(model.bending_indices.len());
    for h in &model.bending_indices {
        let x0 = positions[h[0] as usize];
        let x1 = positions[h[1] as usize];
        let x2 = positions[h[2] as usize];
        let x3 = positions[h[3] as usize];
        let first = (x2 - x0).cross(x3 - x0);
        let second = (x3 - x1).cross(x2 - x1);
        if first.length_squared() > 1e-20 && second.length_squared() > 1e-20 {
            let n1 = first.normalize();
            let n2 = second.normalize();
            let edge = x3 - x2;
            let el = edge.length();
            let tangent = if el > 1e-8 { edge / el } else { Vec3::Z };
            let sine = tangent.dot(n1.cross(n2));
            let cosine = n1.dot(n2);
            angles.push(sine.atan2(cosine).abs().to_degrees());
        }
    }
    let (mean, std, p95, count) = if angles.is_empty() {
        (0.0, 0.0, 0.0, 0)
    } else {
        let mean = angles.iter().sum::<f32>() / angles.len() as f32;
        let var = angles.iter().map(|a| (a - mean) * (a - mean)).sum::<f32>() / angles.len() as f32;
        let mut sorted = angles.clone();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let p95 = sorted[((sorted.len() as f32 * 0.95) as usize).min(sorted.len() - 1)];
        let count = angles.iter().filter(|&&a| a > 8.0).count() as u32;
        (mean, var.sqrt(), p95, count)
    };
    let mut sum_curv = 0.0f64;
    let mut cnt = 0u32;
    for v in 0..positions.len() {
        let s = model.graph.row_ptr[v] as usize;
        let e = model.graph.row_ptr[v + 1] as usize;
        for &u in &model.graph.neighbors[s..e] {
            if u as usize > v && (u as usize) < positions.len() {
                let d = (model.rest[u as usize] - model.rest[v]).length();
                let dn = (positions[u as usize] - positions[v]).length();
                if d > 1e-6 {
                    let c = (dn - d) / (d * d);
                    sum_curv += (c * c) as f64;
                    cnt += 1;
                }
            }
        }
    }
    ClothMetrics {
        max_edge_ratio: max_r,
        min_edge_ratio: if min_r.is_finite() { min_r } else { 0.0 },
        mean_edge_ratio: if ratios.is_empty() { 0.0 } else { (sum_r / ratios.len() as f64) as f32 },
        fold_angle_mean_deg: mean,
        fold_angle_std_deg: std,
        fold_angle_p95_deg: p95,
        fold_count: count,
        curvature_rms: if cnt > 0 { (sum_curv / cnt as f64).sqrt() as f32 } else { 0.0 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad_model() -> ClothModel {
        let rest = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.5, 0.0, 0.0),
            Vec3::new(0.5, 0.5, 0.0),
            Vec3::new(0.0, 0.5, 0.0),
        ];
        let faces = vec![[0, 1, 2], [0, 2, 3]];
        ClothModel::new(rest, faces, vec![false; 4], ClothMaterial::BANNER_CANVAS).unwrap()
    }

    #[test]
    fn gradient_matches_finite_difference() {
        let model = quad_model();
        assert_eq!(model.bending_indices.len(), 1);
        let mut x = vec![
            Vec3::new(0.02, -0.03, 0.15),
            Vec3::new(0.52, 0.04, 0.08),
            Vec3::new(0.55, 0.52, -0.02),
            Vec3::new(-0.02, 0.47, 0.22),
        ];
        let inertial = x.clone();
        let params = PhysicsParams {
            gravity: 0.0,
            aero_rho: 0.0,
            body_contact_stiffness: 0.0,
            ..Default::default()
        };
        let dt = 1.0 / 60.0;
        let wind = WindField::steady(Vec3::ZERO);
        let mut grad = vec![Vec3::ZERO; 4];
        let mat = model.material;
        let mu = mat.stretch_stiffness;
        let bulk = mat.bulk();
        let slope = mat.slope();
        let energy = |x: &[Vec3]| -> f32 {
            let mut e = 0.0f32;
            for i in 0..4 {
                let d = x[i] - inertial[i];
                e += model.vertex_mass[i] * d.dot(d) / (2.0 * dt * dt);
            }
            let [d00, d01, d10, d11] = model.dm_inverse[0];
            let a = x[1] - x[0];
            let b = x[2] - x[0];
            let f0 = a * d00 + b * d10;
            let f1 = a * d01 + b * d11;
            let cross = f0.cross(f1);
            let determinant = cross.dot(cross);
            let ratio = determinant.max(1e-20).sqrt();
            let invariant = f0.dot(f0) + f1.dot(f1);
            let mut density = 0.5 * mu * (invariant - 2.0 * ratio)
                + 0.5 * bulk * (ratio - 1.0) * (ratio - 1.0);
            if determinant < 1e-20 {
                density += slope * (determinant - 1e-20);
            }
            e += model.face_area[0] * density;
            let [d00b, d01b, d10b, d11b] = model.dm_inverse[1];
            let a2 = x[2] - x[0];
            let b2 = x[3] - x[0];
            let f0b = a2 * d00b + b2 * d10b;
            let f1b = a2 * d01b + b2 * d11b;
            let crossb = f0b.cross(f1b);
            let detb = crossb.dot(crossb);
            let ratiob = detb.max(1e-20).sqrt();
            let invb = f0b.dot(f0b) + f1b.dot(f1b);
            let mut densb = 0.5 * mu * (invb - 2.0 * ratiob)
                + 0.5 * bulk * (ratiob - 1.0) * (ratiob - 1.0);
            if detb < 1e-20 {
                densb += slope * (detb - 1e-20);
            }
            e += model.face_area[1] * densb;
            let h = model.bending_indices[0];
            let x0 = x[h[0] as usize];
            let x1 = x[h[1] as usize];
            let x2 = x[h[2] as usize];
            let x3 = x[h[3] as usize];
            let first = (x2 - x0).cross(x3 - x0);
            let second = (x3 - x1).cross(x2 - x1);
            if first.length() > 1e-6 && second.length() > 1e-6 && (x3 - x2).length() > 1e-6 {
                let n1 = first.normalize();
                let n2 = second.normalize();
                let tangent = (x3 - x2).normalize();
                let angle = tangent.dot(n1.cross(n2)).atan2(n1.dot(n2));
                e += 0.5 * model.bending_weight[0] * angle * angle;
            }
            e
        };
        compute_gradient(
            &model,
            &params,
            &x,
            &inertial,
            &x,
            &vec![Vec3::ZERO; 4],
            dt,
            0.0,
            &[],
            &[],
            &wind,
            &mut grad,
        );
        let eps = 1e-4f32;
        let mut max_err = 0.0f32;
        let mut max_mag = 0.0f32;
        for i in 0..4 {
            for c in 0..3 {
                let orig = x[i][c];
                x[i][c] = orig + eps;
                let ep = energy(&x);
                x[i][c] = orig - eps;
                let em = energy(&x);
                x[i][c] = orig;
                let fd = (ep - em) / (2.0 * eps);
                let an = grad[i][c];
                max_err = max_err.max((fd - an).abs());
                max_mag = max_mag.max(fd.abs().max(an.abs()));
            }
        }
        assert!(max_err < 1e-3 * max_mag.max(1e-6), "gradient mismatch max_err {max_err} mag {max_mag}");
    }

    #[test]
    fn dihedral_angle_grad_matches_bending_grad() {
        let x = [
            Vec3::new(0.02, -0.03, 0.15),
            Vec3::new(-0.02, 0.47, 0.22),
            Vec3::new(0.52, 0.04, 0.08),
            Vec3::new(0.55, 0.52, -0.02),
        ];
        let (angle, g) = dihedral_angle_grad(x[0], x[1], x[2], x[3]);
        let (gi, gj, gk, gl) = bending_grad(x[0], x[1], x[2], x[3], 1.0);
        let expect = [gi, gj, gk, gl];
        for i in 0..4 {
            assert!((g[i] * angle - expect[i]).length() < 1e-4);
        }
    }

    #[test]
    fn edge_coloring_is_vertex_disjoint() {
        let model = quad_model();
        let nc = model.edge_color_offsets.len() - 1;
        for c in 0..nc {
            let s = model.edge_color_offsets[c] as usize;
            let e = model.edge_color_offsets[c + 1] as usize;
            let mut seen = Vec::new();
            for &ei in &model.edge_color_order[s..e] {
                let edge = model.edges[ei as usize];
                for v in edge {
                    assert!(!seen.contains(&v), "color {c} reuses vertex {v}");
                    seen.push(v);
                }
            }
        }
    }
}
