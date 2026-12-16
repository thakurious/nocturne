//! Shard geometry, exact signed-tetrahedron mass properties and creased normal mesh generation.

use crate::config::FractureOptions;
use crate::relief::emit_relief_face;
use crate::voronoi::{flip_polyhedron, signed_volume_centroid, ConvexPolyhedron, FaceVertex};
use glam::{Mat4, Vec3};
use nocturne_core::MeshData;

/// One shared bisector face between two Voronoi shards (area in m^2, centroid source-local).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShardContact {
    /// Index of the adjacent shard (seed-site id while a cell is being built; remapped to shard index).
    pub neighbor: usize,
    /// Shared bisector face area in m^2.
    pub area: f32,
    /// Area-weighted face centroid in source-local coordinates.
    pub centroid: Vec3,
    /// Outward normal of this shard's face.
    pub normal: Vec3,
}

/// One convex shard of a fractured source mesh.
///
/// `exterior_mesh` and `interior_mesh` are both recentered around `local_centroid` and use
/// sharp face-split normals (no smoothing across fracture creases). `local_centroid` itself is
/// expressed in the source mesh's local space, so physics bodies spawn at
/// `parent_transform.transform_point(shard.local_centroid)`.
#[derive(Clone, Debug)]
pub struct FractureShard {
    /// Original exterior faces, preserving source UVs (in metres) and normals.
    pub exterior_mesh: MeshData,
    /// Newly cut interior fracture faces with planar metre-scale UVs.
    pub interior_mesh: MeshData,
    /// True signed-tetrahedron center of mass in source-local coordinates.
    pub local_centroid: Vec3,
    /// Exact shard volume in m^3.
    pub volume: f32,
    /// `volume * density` in kg.
    pub mass: f32,
    /// Deduplicated recentered hull points in shard-local coordinates.
    pub hull_points: Vec<Vec3>,
    /// Shared bisector faces with adjacent shards, used to build the structural support graph.
    pub contacts: Vec<ShardContact>,
}

impl FractureShard {
    /// Exterior + interior geometry merged into one recentered mesh.
    pub fn combined_mesh(&self) -> MeshData {
        let mut mesh = self.exterior_mesh.clone();
        mesh.append(&self.interior_mesh, &Mat4::IDENTITY);
        mesh
    }
}

/// Output of a volumetric fracture operation.
#[derive(Clone, Debug)]
pub struct FractureResult {
    pub shards: Vec<FractureShard>,
    pub total_volume: f32,
    pub source_volume: f32,
}

impl FractureResult {
    /// Relative volume conservation error (`0.0` for degenerate/empty sources).
    pub fn volume_error(&self) -> f32 {
        if self.source_volume > 1e-12 {
            (self.total_volume - self.source_volume).abs() / self.source_volume
        } else {
            0.0
        }
    }
}

fn polygon_normal(verts: &[FaceVertex]) -> Vec3 {
    let n = verts.len();
    if n < 3 {
        return Vec3::ZERO;
    }
    let mut area = Vec3::ZERO;
    for i in 0..n {
        area += verts[i].pos.cross(verts[(i + 1) % n].pos);
    }
    area * 0.5
}

fn fallback_tangent(normal: Vec3) -> Vec3 {
    let helper = if normal.x.abs() < 0.9 { Vec3::X } else { Vec3::Z };
    let t = normal.cross(helper);
    if t.length_squared() > 1e-12 {
        t.normalize()
    } else {
        Vec3::Y
    }
}

fn clean_boundary(verts: &mut Vec<FaceVertex>) {
    if verts.is_empty() {
        return;
    }
    let mut out: Vec<FaceVertex> = Vec::with_capacity(verts.len());
    for v in verts.drain(..) {
        if out.last().map_or(true, |p: &FaceVertex| (p.pos - v.pos).length_squared() > 1e-10) {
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

fn face_tangent(verts: &[FaceVertex], n_geom: Vec3) -> (Vec3, f32) {
    // Returns (tangent, bitangent sign w) consistent with the face UV gradient.
    let m = verts.len();
    for i in 1..m.saturating_sub(1) {
        let p0 = verts[0].pos;
        let p1 = verts[i].pos;
        let p2 = verts[i + 1].pos;
        let e1 = p1 - p0;
        let e2 = p2 - p0;
        if e1.cross(e2).length_squared() <= 1e-18 {
            continue;
        }
        let uv0 = verts[0].uv;
        let du1 = verts[i].uv[0] - uv0[0];
        let dv1 = verts[i].uv[1] - uv0[1];
        let du2 = verts[i + 1].uv[0] - uv0[0];
        let dv2 = verts[i + 1].uv[1] - uv0[1];
        let det = du1 * dv2 - du2 * dv1;
        if det.abs() <= 1e-12 {
            continue;
        }
        let inv = 1.0 / det;
        let t_raw = (e1 * dv2 - e2 * dv1) * inv;
        let b_raw = (e2 * du1 - e1 * du2) * inv;
        let t_ortho = t_raw - n_geom * n_geom.dot(t_raw);
        if t_ortho.length_squared() <= 1e-12 {
            continue;
        }
        let tangent = t_ortho.normalize();
        let w = if n_geom.cross(tangent).dot(b_raw) >= 0.0 { 1.0 } else { -1.0 };
        return (tangent, w);
    }
    (fallback_tangent(n_geom), 1.0)
}

/// Build a shard from a clipped convex cell. Returns `None` for degenerate/empty cells.
pub(crate) fn build_shard(
    mut cell: ConvexPolyhedron,
    density: f32,
    options: &FractureOptions,
    noise_seed: u64,
) -> Option<FractureShard> {
    let (mut vol_signed, mut centroid) = signed_volume_centroid(&cell);
    if !vol_signed.is_finite() || !centroid.is_finite() {
        return None;
    }
    if vol_signed < 0.0 {
        flip_polyhedron(&mut cell);
        let (v, c) = signed_volume_centroid(&cell);
        vol_signed = v;
        centroid = c;
    }
    let volume_f64 = vol_signed.abs();
    if !volume_f64.is_finite() || volume_f64 <= 1e-10 || !centroid.is_finite() {
        return None;
    }
    let volume = volume_f64 as f32;
    let density = if density.is_finite() { density.max(0.0) } else { 1000.0 };
    let mass = volume * density;

    let mut exterior = MeshData::default();
    let mut interior = MeshData::default();
    let mut hull_points: Vec<Vec3> = Vec::new();
    let mut contacts: Vec<ShardContact> = Vec::new();

    for face in &cell.faces {
        let mut verts = face.verts.clone();
        clean_boundary(&mut verts);
        if verts.len() < 3 {
            continue;
        }
        let area_vec = polygon_normal(&verts);
        if area_vec.length_squared() <= 1e-18 {
            continue;
        }
        let n_geom = area_vec.normalize();
        if n_geom.dot(face.normal) < 0.0 {
            verts.reverse();
        }
        let area_vec = polygon_normal(&verts);
        let n_geom = if area_vec.length_squared() > 1e-18 { area_vec.normalize() } else { n_geom };

        let (tangent, w) = face_tangent(&verts, n_geom);
        let m = verts.len();
        let mut center_pos = Vec3::ZERO;
        let mut center_uv = [0.0f32; 2];
        let mut center_n = Vec3::ZERO;
        for v in &verts {
            center_pos += v.pos;
            center_uv[0] += v.uv[0];
            center_uv[1] += v.uv[1];
            center_n += if face.interior { n_geom } else { v.normal };
            let p = v.pos - centroid;
            if p.is_finite() && !hull_points.iter().any(|q| (*q - p).length_squared() <= 1e-8) {
                hull_points.push(p);
            }
        }
        center_pos /= m as f32;
        center_uv[0] /= m as f32;
        center_uv[1] /= m as f32;
        center_n = if center_n.length_squared() > 1e-10 { center_n.normalize() } else { n_geom };

        if face.interior {
            let face_area = area_vec.length();
            if let Some(site) = face.neighbor {
                if face_area > 1e-8 && face_area.is_finite() {
                    if let Some(existing) = contacts.iter_mut().find(|c| c.neighbor == site) {
                        let old_area = existing.area;
                        let total = old_area + face_area;
                        existing.centroid = (existing.centroid * old_area + center_pos * face_area) / total;
                        existing.area = total;
                        existing.normal = (existing.normal * old_area + n_geom * face_area) / total;
                    } else {
                        contacts.push(ShardContact {
                            neighbor: site,
                            area: face_area,
                            centroid: center_pos,
                            normal: n_geom,
                        });
                    }
                }
            }
        }
        for c in &mut contacts {
            if c.normal.length_squared() > 1e-10 {
                c.normal = c.normal.normalize();
            } else {
                c.normal = n_geom;
            }
        }

        // Interior fracture relief: displaced inner rings with untouched boundary ring (watertight).
        if face.interior && options.fracture_roughness.is_finite() && options.fracture_roughness > 1e-5 {
            let face_seed = noise_seed
                ^ (face.neighbor.unwrap_or(0) as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            if emit_relief_face(
                &mut interior,
                &verts,
                centroid,
                center_pos,
                center_uv,
                n_geom,
                tangent,
                w,
                options,
                face_seed,
            ) {
                continue;
            }
        }

        let target = if face.interior { &mut interior } else { &mut exterior };
        let base = target.positions.len() as u32;
        for v in &verts {
            let nrm = if face.interior {
                n_geom
            } else if v.normal.is_finite() && v.normal.length_squared() > 1e-10 && v.normal.dot(n_geom) >= 0.0 {
                v.normal.normalize()
            } else {
                n_geom
            };
            let mut tv = tangent - nrm * nrm.dot(tangent);
            if tv.length_squared() <= 1e-10 {
                tv = fallback_tangent(nrm);
            } else {
                tv = tv.normalize();
            }
            target.positions.push((v.pos - centroid).to_array());
            target.normals.push(nrm.to_array());
            target.tangents.push([tv.x, tv.y, tv.z, w]);
            target.uvs.push(v.uv);
            target.colors.push([1.0, 1.0, 1.0, 1.0]);
        }
        // Centroid vertex keeps convex polygons with collinear boundary points free of degenerate
        // fan triangles and guarantees an edge-to-edge match with adjacent clipped faces.
        {
            let mut ct = tangent - center_n * center_n.dot(tangent);
            if ct.length_squared() <= 1e-10 {
                ct = fallback_tangent(center_n);
            } else {
                ct = ct.normalize();
            }
            target.positions.push((center_pos - centroid).to_array());
            target.normals.push(center_n.to_array());
            target.tangents.push([ct.x, ct.y, ct.z, w]);
            target.uvs.push(center_uv);
            target.colors.push([1.0, 1.0, 1.0, 1.0]);
        }
        let center_idx = base + m as u32;
        for i in 0..m {
            let a = base + i as u32;
            let b = base + ((i + 1) % m) as u32;
            let pa = target.positions[a as usize];
            let pb = target.positions[b as usize];
            let pc = target.positions[center_idx as usize];
            let pa = Vec3::from_array(pa);
            let pb = Vec3::from_array(pb);
            let pc = Vec3::from_array(pc);
            let tri_area = (pb - pc).cross(pa - pc);
            if tri_area.length_squared() <= 1e-20 {
                continue;
            }
            target.indices.extend_from_slice(&[center_idx, a, b]);
        }
    }

    if exterior.triangle_count() == 0 && interior.triangle_count() == 0 {
        return None;
    }
    if hull_points.len() < 4 {
        return None;
    }

    Some(FractureShard {
        exterior_mesh: exterior,
        interior_mesh: interior,
        local_centroid: centroid,
        volume,
        mass,
        hull_points,
        contacts,
    })
}
