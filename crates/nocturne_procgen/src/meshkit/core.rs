//! meshkit::core: transforms, merging, shading, tangents, colour, UV projection, subdivision, displacement,
//! analysis. Everything works on `nocturne_core::MeshData` through the `MeshExt` extension trait.
//!
//! Conventions: right-handed, +Y up, -Z forward, metres. Triangles are CCW seen from outside.
//! Vertex colour: rgb = albedo tint, a = baked AO (1 = open) or wind weight on vegetation.
//! No guide covers hard-surface modelling in code; the crease-angle shading is the standard "weighted vertex
//! normals with a smoothing threshold" technique written from scratch.

use glam::{Mat3, Mat4, Quat, Vec2, Vec3};
use nocturne_core::{Aabb, MeshData};
use std::collections::HashMap;

pub type Mesh = MeshData;

/// Chainable transform: `Xf::at(0.,1.,0.).rot_y(0.5).scale(..)` means T * R * S (rotate/scale about the
/// object's own origin, then place). Used everywhere in kit code.
#[derive(Clone, Copy, Debug)]
pub struct Xf(pub Mat4);

impl Default for Xf {
    fn default() -> Self {
        Xf::ID
    }
}

impl Xf {
    pub const ID: Xf = Xf(Mat4::IDENTITY);
    pub fn at(x: f32, y: f32, z: f32) -> Xf {
        Xf(Mat4::from_translation(Vec3::new(x, y, z)))
    }
    pub fn pos(p: Vec3) -> Xf {
        Xf(Mat4::from_translation(p))
    }
    pub fn from_transform(t: &nocturne_core::Transform) -> Xf {
        Xf(t.matrix())
    }
    /// Origin at `a`, local +Y pointing at `b` (for struts); length = |b-a|.
    pub fn between(a: Vec3, b: Vec3) -> Xf {
        let d = (b - a).normalize_or_zero();
        let q = if d.length_squared() < 0.5 { Quat::IDENTITY } else { Quat::from_rotation_arc(Vec3::Y, d) };
        Xf(Mat4::from_rotation_translation(q, a))
    }
    pub fn rot_x(self, a: f32) -> Xf {
        Xf(self.0 * Mat4::from_rotation_x(a))
    }
    pub fn rot_y(self, a: f32) -> Xf {
        Xf(self.0 * Mat4::from_rotation_y(a))
    }
    pub fn rot_z(self, a: f32) -> Xf {
        Xf(self.0 * Mat4::from_rotation_z(a))
    }
    pub fn quat(self, q: Quat) -> Xf {
        Xf(self.0 * Mat4::from_quat(q))
    }
    pub fn scale(self, s: Vec3) -> Xf {
        Xf(self.0 * Mat4::from_scale(s))
    }
    pub fn uscale(self, s: f32) -> Xf {
        Xf(self.0 * Mat4::from_scale(Vec3::splat(s)))
    }
    /// Translate in the local frame (after the rotations so far).
    pub fn mv(self, x: f32, y: f32, z: f32) -> Xf {
        Xf(self.0 * Mat4::from_translation(Vec3::new(x, y, z)))
    }
    pub fn then(self, o: Xf) -> Xf {
        Xf(self.0 * o.0)
    }
    pub fn to_transform(self) -> nocturne_core::Transform {
        let (s, r, t) = self.0.to_scale_rotation_translation();
        nocturne_core::Transform { pos: t, rot: r, scale: s }
    }
}

impl From<Mat4> for Xf {
    fn from(m: Mat4) -> Xf {
        Xf(m)
    }
}

#[inline]
fn qkey(p: [f32; 3]) -> (i32, i32, i32) {
    ((p[0] * 1024.0).round() as i32, (p[1] * 1024.0).round() as i32, (p[2] * 1024.0).round() as i32)
}

#[inline]
fn v3(p: [f32; 3]) -> Vec3 {
    Vec3::from_array(p)
}

/// Extension methods on MeshData.
pub trait MeshExt {
    fn transformed(&self, xf: &Mat4) -> Mesh;
    fn merge(&mut self, other: &Mesh);
    fn merge_xf(&mut self, other: &Mesh, xf: &Mat4);
    /// Mirror across the plane through the origin perpendicular to `axis` (0=x, 1=y, 2=z); winding is fixed.
    fn mirrored(&self, axis: usize) -> Mesh;
    fn array_linear(&self, count: usize, step: Vec3) -> Mesh;
    fn array_radial(&self, count: usize, axis: Vec3, center: Vec3) -> Mesh;
    /// 1 -> 4 midpoint subdivision (attributes interpolated, normals renormalised).
    fn subdivided(&self) -> Mesh;
    /// Move each vertex along its normal by `f(position, normal)` and recompute smooth normals.
    fn displaced(&self, f: &dyn Fn(Vec3, Vec3) -> f32) -> Mesh;
    fn flip_winding(&mut self);
    fn shade_flat(&mut self);
    fn shade_smooth(&mut self);
    /// Smooth across faces whose normals differ by less than `deg`, hard edges elsewhere.
    fn shade_crease(&mut self, deg: f32);
    fn recompute_tangents(&mut self);
    fn weld(&mut self);
    fn fill_color(&mut self, rgba: [f32; 4]);
    fn tint(&mut self, rgb: [f32; 3]);
    fn set_alpha(&mut self, a: f32);
    fn color_fn(&mut self, f: &dyn Fn(Vec3, Vec3, [f32; 4]) -> [f32; 4]);
    /// Blend colour from `c0` at y0 to `c1` at y1 (clamped).
    fn gradient_y(&mut self, y0: f32, y1: f32, c0: [f32; 4], c1: [f32; 4]);
    /// Multiply alpha by an analytic ground/cavity term: 1 at y >= `height`, 1-strength at y <= `y0`.
    fn ao_ground(&mut self, y0: f32, height: f32, strength: f32);
    fn uv_planar(&mut self, axis: usize, scale: f32);
    /// Per-triangle dominant-axis projection (unwelds).
    fn uv_box(&mut self, scale: f32);
    fn uv_cylindrical(&mut self, axis: usize, scale: f32);
    fn bounds(&self) -> Aabb;
    fn tri_count(&self) -> usize;
    fn signed_volume(&self) -> f32;
    fn surface_area(&self) -> f32;
    /// Full validity check: consistent arrays, finite, unit normals, valid tangents, non-degenerate indices.
    fn validate(&self) -> Result<(), String>;
    /// Vertex-clustering decimation for fallback LODs: vertices snap to a `cell` m grid, triangles that collapse vanish.
    fn decimated(&self, cell: f32) -> Mesh;
    /// Run the AO bake with ray count `rays` and max distance (metres). Brute force + BVH; use on hero pieces.
    fn bake_ao(&mut self, rays: usize, max_dist: f32, strength: f32);
}

fn finish_attribs(m: &mut Mesh) {
    m.fill_missing();
}

impl MeshExt for Mesh {
    fn transformed(&self, xf: &Mat4) -> Mesh {
        let mut out = Mesh::default();
        out.merge_xf(self, xf);
        out
    }

    fn merge(&mut self, other: &Mesh) {
        self.append(other, &Mat4::IDENTITY);
    }

    fn merge_xf(&mut self, other: &Mesh, xf: &Mat4) {
        let det = xf.determinant();
        let start = self.indices.len();
        let vstart = self.positions.len();
        self.append(other, xf);
        if det < 0.0 {
            for t in self.indices[start..].chunks_exact_mut(3) {
                t.swap(1, 2);
            }
            for tg in self.tangents[vstart..].iter_mut() {
                tg[3] = -tg[3];
            }
        }
    }

    fn mirrored(&self, axis: usize) -> Mesh {
        let mut s = Vec3::ONE;
        s[axis] = -1.0;
        self.transformed(&Mat4::from_scale(s))
    }

    fn array_linear(&self, count: usize, step: Vec3) -> Mesh {
        let mut out = Mesh::default();
        for i in 0..count {
            out.merge_xf(self, &Mat4::from_translation(step * i as f32));
        }
        out
    }

    fn array_radial(&self, count: usize, axis: Vec3, center: Vec3) -> Mesh {
        let mut out = Mesh::default();
        for i in 0..count {
            let q = Quat::from_axis_angle(axis.normalize(), std::f32::consts::TAU * i as f32 / count as f32);
            let m = Mat4::from_translation(center) * Mat4::from_quat(q) * Mat4::from_translation(-center);
            out.merge_xf(self, &m);
        }
        out
    }

    fn subdivided(&self) -> Mesh {
        let mut out = Mesh::default();
        let mut mid: HashMap<(u32, u32), u32> = HashMap::new();
        // keep original vertices
        out.positions = self.positions.clone();
        out.normals = self.normals.clone();
        out.tangents = self.tangents.clone();
        out.uvs = self.uvs.clone();
        out.colors = self.colors.clone();
        for t in self.indices.chunks_exact(3) {
            let mut m = [0u32; 3];
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                let key = (a.min(b), a.max(b));
                m[k] = *mid.entry(key).or_insert_with(|| {
                    let (a, b) = (a as usize, b as usize);
                    let id = out.positions.len() as u32;
                    out.positions.push(((v3(self.positions[a]) + v3(self.positions[b])) * 0.5).to_array());
                    out.normals.push((v3(self.normals[a]) + v3(self.normals[b])).normalize_or_zero().to_array());
                    let (ta, tb) = (self.tangents[a], self.tangents[b]);
                    out.tangents.push([(ta[0] + tb[0]) * 0.5, (ta[1] + tb[1]) * 0.5, (ta[2] + tb[2]) * 0.5, ta[3]]);
                    out.uvs.push([(self.uvs[a][0] + self.uvs[b][0]) * 0.5, (self.uvs[a][1] + self.uvs[b][1]) * 0.5]);
                    let (ca, cb) = (self.colors[a], self.colors[b]);
                    out.colors.push([
                        (ca[0] + cb[0]) * 0.5,
                        (ca[1] + cb[1]) * 0.5,
                        (ca[2] + cb[2]) * 0.5,
                        (ca[3] + cb[3]) * 0.5,
                    ]);
                    id
                });
            }
            out.indices.extend_from_slice(&[t[0], m[0], m[2], m[0], t[1], m[1], m[2], m[1], t[2], m[0], m[1], m[2]]);
        }
        out
    }

    fn displaced(&self, f: &dyn Fn(Vec3, Vec3) -> f32) -> Mesh {
        let mut out = self.clone();
        for i in 0..out.positions.len() {
            let p = v3(out.positions[i]);
            let n = v3(out.normals[i]);
            out.positions[i] = (p + n * f(p, n)).to_array();
        }
        out.shade_smooth();
        out.recompute_tangents();
        out
    }

    fn flip_winding(&mut self) {
        for t in self.indices.chunks_exact_mut(3) {
            t.swap(1, 2);
        }
        for n in self.normals.iter_mut() {
            *n = [-n[0], -n[1], -n[2]];
        }
        for t in self.tangents.iter_mut() {
            t[3] = -t[3];
        }
    }

    fn shade_flat(&mut self) {
        let mut out = Mesh::default();
        for t in self.indices.chunks_exact(3) {
            let (a, b, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
            let n = (v3(self.positions[b]) - v3(self.positions[a]))
                .cross(v3(self.positions[c]) - v3(self.positions[a]))
                .normalize_or_zero();
            let n = if n == Vec3::ZERO { Vec3::Y } else { n };
            let base = out.positions.len() as u32;
            for &i in &[a, b, c] {
                out.positions.push(self.positions[i]);
                out.normals.push(n.to_array());
                out.tangents.push(self.tangents[i]);
                out.uvs.push(self.uvs[i]);
                out.colors.push(self.colors[i]);
            }
            out.indices.extend_from_slice(&[base, base + 1, base + 2]);
        }
        *self = out;
        self.recompute_tangents();
    }

    fn shade_smooth(&mut self) {
        self.shade_crease(181.0);
    }

    fn shade_crease(&mut self, deg: f32) {
        finish_attribs(self);
        let tn = self.indices.len() / 3;
        let cos_t = deg.to_radians().cos();
        let mut fnorm = vec![Vec3::ZERO; tn];
        // angle-weighted corner contributions
        let mut groups: HashMap<(i32, i32, i32), Vec<u32>> = HashMap::new();
        for (ti, t) in self.indices.chunks_exact(3).enumerate() {
            let (a, b, c) = (v3(self.positions[t[0] as usize]), v3(self.positions[t[1] as usize]), v3(self.positions[t[2] as usize]));
            fnorm[ti] = (b - a).cross(c - a).normalize_or_zero();
            if fnorm[ti] == Vec3::ZERO {
                continue;
            }
            for k in 0..3 {
                groups.entry(qkey(self.positions[t[k] as usize])).or_default().push((ti * 3 + k) as u32);
            }
        }
        let corner_angle = |s: &Mesh, ci: usize| -> f32 {
            let ti = ci / 3;
            let k = ci % 3;
            let t = &s.indices[ti * 3..ti * 3 + 3];
            let p = v3(s.positions[t[k] as usize]);
            let a = (v3(s.positions[t[(k + 1) % 3] as usize]) - p).normalize_or_zero();
            let b = (v3(s.positions[t[(k + 2) % 3] as usize]) - p).normalize_or_zero();
            a.dot(b).clamp(-1.0, 1.0).acos()
        };
        let mut out = Mesh::default();
        out.positions.reserve(self.indices.len());
        for (ti, t) in self.indices.chunks_exact(3).enumerate() {
            let base = out.positions.len() as u32;
            for k in 0..3 {
                let vi = t[k] as usize;
                let mut n = Vec3::ZERO;
                if fnorm[ti] != Vec3::ZERO {
                    if let Some(g) = groups.get(&qkey(self.positions[vi])) {
                        for &ci in g {
                            let ci = ci as usize;
                            let f2 = fnorm[ci / 3];
                            if f2.dot(fnorm[ti]) >= cos_t - 1e-5 {
                                n += f2 * corner_angle(self, ci);
                            }
                        }
                    }
                }
                let n = n.normalize_or_zero();
                let n = if n == Vec3::ZERO { if fnorm[ti] != Vec3::ZERO { fnorm[ti] } else { Vec3::Y } } else { n };
                out.positions.push(self.positions[vi]);
                out.normals.push(n.to_array());
                out.tangents.push(self.tangents[vi]);
                out.uvs.push(self.uvs[vi]);
                out.colors.push(self.colors[vi]);
            }
            out.indices.extend_from_slice(&[base, base + 1, base + 2]);
        }
        *self = out;
        self.weld();
        self.recompute_tangents();
    }

    fn recompute_tangents(&mut self) {
        let n = self.positions.len();
        let mut t1 = vec![Vec3::ZERO; n];
        let mut t2 = vec![Vec3::ZERO; n];
        for t in self.indices.chunks_exact(3) {
            let (i0, i1, i2) = (t[0] as usize, t[1] as usize, t[2] as usize);
            let (p0, p1, p2) = (v3(self.positions[i0]), v3(self.positions[i1]), v3(self.positions[i2]));
            let (u0, u1, u2) = (Vec2::from_array(self.uvs[i0]), Vec2::from_array(self.uvs[i1]), Vec2::from_array(self.uvs[i2]));
            let (e1, e2) = (p1 - p0, p2 - p0);
            let (d1, d2) = (u1 - u0, u2 - u0);
            let det = d1.x * d2.y - d2.x * d1.y;
            if det.abs() < 1e-12 {
                continue;
            }
            let r = 1.0 / det;
            let sdir = (e1 * d2.y - e2 * d1.y) * r;
            let tdir = (e2 * d1.x - e1 * d2.x) * r;
            for &i in &[i0, i1, i2] {
                t1[i] += sdir;
                t2[i] += tdir;
            }
        }
        for i in 0..n {
            let nn = v3(self.normals[i]).normalize_or_zero();
            let mut t = t1[i] - nn * nn.dot(t1[i]);
            if t.length_squared() < 1e-12 {
                // any perpendicular
                let a = if nn.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
                t = nn.cross(a);
            }
            let t = t.normalize_or_zero();
            let w = if nn.cross(t).dot(t2[i]) < 0.0 { -1.0 } else { 1.0 };
            self.tangents[i] = [t.x, t.y, t.z, w];
        }
    }

    fn weld(&mut self) {
        let mut map: HashMap<[i32; 12], u32> = HashMap::new();
        let mut out = Mesh::default();
        let mut remap = vec![0u32; self.positions.len()];
        for i in 0..self.positions.len() {
            let p = self.positions[i];
            let n = self.normals[i];
            let key = [
                (p[0] * 1024.0).round() as i32,
                (p[1] * 1024.0).round() as i32,
                (p[2] * 1024.0).round() as i32,
                (n[0] * 512.0).round() as i32,
                (n[1] * 512.0).round() as i32,
                (n[2] * 512.0).round() as i32,
                (self.uvs[i][0] * 512.0).round() as i32,
                (self.uvs[i][1] * 512.0).round() as i32,
                (self.colors[i][0] * 255.0).round() as i32,
                (self.colors[i][1] * 255.0).round() as i32 + (self.colors[i][2] * 255.0).round() as i32 * 1000,
                (self.colors[i][3] * 255.0).round() as i32,
                (self.tangents[i][3]) as i32,
            ];
            remap[i] = *map.entry(key).or_insert_with(|| {
                let id = out.positions.len() as u32;
                out.positions.push(p);
                out.normals.push(n);
                out.tangents.push(self.tangents[i]);
                out.uvs.push(self.uvs[i]);
                out.colors.push(self.colors[i]);
                id
            });
        }
        for t in self.indices.chunks_exact(3) {
            let (a, b, c) = (remap[t[0] as usize], remap[t[1] as usize], remap[t[2] as usize]);
            if a != b && b != c && a != c {
                out.indices.extend_from_slice(&[a, b, c]);
            }
        }
        *self = out;
    }

    fn fill_color(&mut self, rgba: [f32; 4]) {
        for c in self.colors.iter_mut() {
            *c = rgba;
        }
    }

    fn tint(&mut self, rgb: [f32; 3]) {
        for c in self.colors.iter_mut() {
            c[0] *= rgb[0];
            c[1] *= rgb[1];
            c[2] *= rgb[2];
        }
    }

    fn set_alpha(&mut self, a: f32) {
        for c in self.colors.iter_mut() {
            c[3] = a;
        }
    }

    fn color_fn(&mut self, f: &dyn Fn(Vec3, Vec3, [f32; 4]) -> [f32; 4]) {
        for i in 0..self.positions.len() {
            self.colors[i] = f(v3(self.positions[i]), v3(self.normals[i]), self.colors[i]);
        }
    }

    fn gradient_y(&mut self, y0: f32, y1: f32, c0: [f32; 4], c1: [f32; 4]) {
        for i in 0..self.positions.len() {
            let t = ((self.positions[i][1] - y0) / (y1 - y0)).clamp(0.0, 1.0);
            let t = t * t * (3.0 - 2.0 * t);
            for k in 0..4 {
                self.colors[i][k] = c0[k] + (c1[k] - c0[k]) * t;
            }
        }
    }

    fn ao_ground(&mut self, y0: f32, height: f32, strength: f32) {
        for i in 0..self.positions.len() {
            let t = ((self.positions[i][1] - y0) / (height - y0).max(1e-4)).clamp(0.0, 1.0);
            let occl = (1.0 - t) * (1.0 - t) * strength;
            self.colors[i][3] *= 1.0 - occl;
        }
    }

    fn uv_planar(&mut self, axis: usize, scale: f32) {
        for i in 0..self.positions.len() {
            let p = self.positions[i];
            self.uvs[i] = match axis {
                0 => [p[2] * scale, p[1] * scale],
                1 => [p[0] * scale, p[2] * scale],
                _ => [p[0] * scale, p[1] * scale],
            };
        }
        self.recompute_tangents();
    }

    fn uv_box(&mut self, scale: f32) {
        // unweld so each triangle gets its own projection
        let mut out = Mesh::default();
        for t in self.indices.chunks_exact(3) {
            let (a, b, c) = (v3(self.positions[t[0] as usize]), v3(self.positions[t[1] as usize]), v3(self.positions[t[2] as usize]));
            let n = (b - a).cross(c - a).abs();
            let axis = if n.x >= n.y && n.x >= n.z { 0 } else if n.y >= n.z { 1 } else { 2 };
            let base = out.positions.len() as u32;
            for &i in t {
                let p = self.positions[i as usize];
                out.positions.push(p);
                out.normals.push(self.normals[i as usize]);
                out.tangents.push(self.tangents[i as usize]);
                out.colors.push(self.colors[i as usize]);
                out.uvs.push(match axis {
                    0 => [p[2] * scale, p[1] * scale],
                    1 => [p[0] * scale, p[2] * scale],
                    _ => [p[0] * scale, p[1] * scale],
                });
            }
            out.indices.extend_from_slice(&[base, base + 1, base + 2]);
        }
        *self = out;
        self.recompute_tangents();
    }

    fn uv_cylindrical(&mut self, axis: usize, scale: f32) {
        for i in 0..self.positions.len() {
            let p = v3(self.positions[i]);
            let (a, b, h) = match axis {
                0 => (p.y, p.z, p.x),
                1 => (p.x, p.z, p.y),
                _ => (p.x, p.y, p.z),
            };
            let ang = (-b).atan2(a);
            let r = (a * a + b * b).sqrt();
            self.uvs[i] = [ang * r.max(0.05) * scale, h * scale];
        }
        self.recompute_tangents();
    }

    fn bounds(&self) -> Aabb {
        self.aabb()
    }

    fn tri_count(&self) -> usize {
        self.triangle_count()
    }

    fn signed_volume(&self) -> f32 {
        let mut v = 0.0f64;
        for t in self.indices.chunks_exact(3) {
            let (a, b, c) = (v3(self.positions[t[0] as usize]), v3(self.positions[t[1] as usize]), v3(self.positions[t[2] as usize]));
            v += a.dot(b.cross(c)) as f64;
        }
        (v / 6.0) as f32
    }

    fn surface_area(&self) -> f32 {
        let mut s = 0.0;
        for t in self.indices.chunks_exact(3) {
            let (a, b, c) = (v3(self.positions[t[0] as usize]), v3(self.positions[t[1] as usize]), v3(self.positions[t[2] as usize]));
            s += (b - a).cross(c - a).length() * 0.5;
        }
        s
    }

    fn validate(&self) -> Result<(), String> {
        if !self.is_consistent() {
            return Err("inconsistent attribute arrays or index out of range".into());
        }
        if self.indices.is_empty() {
            return Err("empty mesh".into());
        }
        for i in 0..self.positions.len() {
            let p = self.positions[i];
            if !p.iter().all(|v| v.is_finite()) {
                return Err(format!("non-finite position {i}"));
            }
            let n = v3(self.normals[i]);
            if (n.length() - 1.0).abs() > 1e-3 {
                return Err(format!("non-unit normal at {i}: {}", n.length()));
            }
            let t = self.tangents[i];
            let tv = Vec3::new(t[0], t[1], t[2]);
            if (tv.length() - 1.0).abs() > 1e-3 || tv.dot(n).abs() > 2e-2 || (t[3].abs() - 1.0).abs() > 1e-3 {
                return Err(format!("bad tangent at {i}: len {} dot {} w {}", tv.length(), tv.dot(n), t[3]));
            }
            let u = self.uvs[i];
            if !u[0].is_finite() || !u[1].is_finite() {
                return Err(format!("non-finite uv {i}"));
            }
        }
        Ok(())
    }

    fn decimated(&self, cell: f32) -> Mesh {
        let key = |p: [f32; 3]| ((p[0] / cell).floor() as i32, (p[1] / cell).floor() as i32, (p[2] / cell).floor() as i32);
        let mut map: HashMap<(i32, i32, i32), usize> = HashMap::new();
        let mut acc: Vec<(Vec3, Vec3, [f32; 2], [f32; 4], f32)> = vec![];
        let mut remap = vec![0usize; self.positions.len()];
        for i in 0..self.positions.len() {
            let k = key(self.positions[i]);
            let id = *map.entry(k).or_insert_with(|| {
                acc.push((Vec3::ZERO, Vec3::ZERO, self.uvs[i], self.colors[i], 0.0));
                acc.len() - 1
            });
            acc[id].0 += v3(self.positions[i]);
            acc[id].1 += v3(self.normals[i]);
            acc[id].4 += 1.0;
            remap[i] = id;
        }
        let mut out = Mesh::default();
        for (p, n, uv, c, cnt) in &acc {
            out.positions.push((*p / *cnt).to_array());
            let nn = n.normalize_or_zero();
            out.normals.push(if nn == Vec3::ZERO { [0.0, 1.0, 0.0] } else { nn.to_array() });
            out.tangents.push([1.0, 0.0, 0.0, 1.0]);
            out.uvs.push(*uv);
            out.colors.push(*c);
        }
        for t in self.indices.chunks_exact(3) {
            let (a, b, c) = (remap[t[0] as usize], remap[t[1] as usize], remap[t[2] as usize]);
            if a != b && b != c && a != c {
                out.indices.extend_from_slice(&[a as u32, b as u32, c as u32]);
            }
        }
        out.recompute_tangents();
        out
    }

    fn bake_ao(&mut self, rays: usize, max_dist: f32, strength: f32) {
        crate::meshkit::ao::bake(self, rays, max_dist, strength);
    }
}

/// Ear-clip triangulation of a simple polygon. Returns index triples into `poly`, wound CCW in the polygon's plane.
pub fn triangulate(poly: &[Vec2]) -> Vec<[usize; 3]> {
    let n = poly.len();
    if n < 3 {
        return vec![];
    }
    let area: f32 = (0..n).map(|i| poly[i].perp_dot(poly[(i + 1) % n])).sum::<f32>() * 0.5;
    let mut idx: Vec<usize> = if area >= 0.0 { (0..n).collect() } else { (0..n).rev().collect() };
    let mut out = Vec::new();
    let mut guard = 0;
    while idx.len() > 3 && guard < 10000 {
        guard += 1;
        let m = idx.len();
        let mut clipped = false;
        for i in 0..m {
            let (ia, ib, ic) = (idx[(i + m - 1) % m], idx[i], idx[(i + 1) % m]);
            let (a, b, c) = (poly[ia], poly[ib], poly[ic]);
            if (b - a).perp_dot(c - b) <= 1e-9 {
                continue; // reflex or degenerate
            }
            let mut inside = false;
            for &j in &idx {
                if j == ia || j == ib || j == ic {
                    continue;
                }
                let p = poly[j];
                if p == a || p == b || p == c {
                    continue;
                }
                let d1 = (b - a).perp_dot(p - a);
                let d2 = (c - b).perp_dot(p - b);
                let d3 = (a - c).perp_dot(p - c);
                if d1 >= -1e-9 && d2 >= -1e-9 && d3 >= -1e-9 {
                    inside = true;
                    break;
                }
            }
            if inside {
                continue;
            }
            out.push([ia, ib, ic]);
            idx.remove(i);
            clipped = true;
            break;
        }
        if !clipped {
            // degenerate polygon: dump a fan to avoid an infinite loop
            for k in 1..idx.len() - 1 {
                out.push([idx[0], idx[k], idx[k + 1]]);
            }
            return out;
        }
    }
    if idx.len() == 3 {
        out.push([idx[0], idx[1], idx[2]]);
    }
    out
}

/// Rotation helper used by kit code: local -Z (barrel direction) aligned with `dir`.
pub fn face_dir(dir: Vec3) -> Quat {
    Quat::from_rotation_arc(Vec3::NEG_Z, dir.normalize_or_zero())
}

pub fn mat3_of(q: Quat) -> Mat3 {
    Mat3::from_quat(q)
}
