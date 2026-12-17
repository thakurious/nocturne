//! Chamfered / beveled architectural primitives.
//!
//! Razor-sharp 90-degree boxes miss specular rim highlights. These builders
//! produce watertight chamfered forms with weighted edge normals: bevel strips
//! carry the normal of the adjacent face at each boundary, so a single quad
//! strip interpolates smoothly between the two face normals and catches a
//! realistic highlight without extra segments.

use crate::meshkit::core::{triangulate, MeshExt};
use crate::meshkit::prims;
use glam::{Mat4, Vec2, Vec3};
use nocturne_core::MeshData;

fn planar_uv(p: Vec3, n: Vec3) -> [f32; 2] {
    let a = n.abs();
    if a.x >= a.y && a.x >= a.z {
        [p.z, p.y]
    } else if a.y >= a.z {
        [p.x, p.z]
    } else {
        [p.x, p.y]
    }
}

fn push_vertex(mesh: &mut MeshData, p: Vec3, n: Vec3, uv: [f32; 2]) -> u32 {
    let i = mesh.positions.len() as u32;
    let nn = if n.length_squared() > 1e-12 {
        n.normalize()
    } else {
        Vec3::Y
    };
    mesh.positions.push(p.to_array());
    mesh.normals.push(nn.to_array());
    mesh.tangents.push([1.0, 0.0, 0.0, 1.0]);
    mesh.uvs.push(uv);
    mesh.colors.push([1.0, 1.0, 1.0, 1.0]);
    i
}

fn push_tri_weighted(
    mesh: &mut MeshData,
    mut pts: [Vec3; 3],
    mut normals: [Vec3; 3],
    reference: Vec3,
) {
    let face = (pts[1] - pts[0]).cross(pts[2] - pts[0]);
    if face.length_squared() < 1e-14 {
        return;
    }
    if face.dot(reference) < 0.0 {
        pts.swap(1, 2);
        normals.swap(1, 2);
    }
    let refn = if reference.length_squared() > 1e-12 {
        reference.normalize()
    } else {
        face.normalize()
    };
    let ids = [
        push_vertex(mesh, pts[0], normals[0], planar_uv(pts[0], refn)),
        push_vertex(mesh, pts[1], normals[1], planar_uv(pts[1], refn)),
        push_vertex(mesh, pts[2], normals[2], planar_uv(pts[2], refn)),
    ];
    mesh.indices.extend_from_slice(&ids);
}

pub(crate) fn push_quad_weighted(
    mesh: &mut MeshData,
    mut pts: [Vec3; 4],
    mut normals: [Vec3; 4],
    reference: Vec3,
) {
    let face = (pts[1] - pts[0]).cross(pts[2] - pts[0]);
    if face.length_squared() < 1e-14 && (pts[3] - pts[0]).cross(pts[2] - pts[0]).length_squared() < 1e-14 {
        return;
    }
    if face.dot(reference) < 0.0 {
        pts.swap(1, 3);
        normals.swap(1, 3);
    }
    let refn = if reference.length_squared() > 1e-12 {
        reference.normalize()
    } else {
        Vec3::Y
    };
    let ids = [
        push_vertex(mesh, pts[0], normals[0], planar_uv(pts[0], refn)),
        push_vertex(mesh, pts[1], normals[1], planar_uv(pts[1], refn)),
        push_vertex(mesh, pts[2], normals[2], planar_uv(pts[2], refn)),
        push_vertex(mesh, pts[3], normals[3], planar_uv(pts[3], refn)),
    ];
    mesh.indices
        .extend_from_slice(&[ids[0], ids[1], ids[2], ids[0], ids[2], ids[3]]);
}

fn finalize(mut mesh: MeshData) -> MeshData {
    mesh.fill_missing();
    mesh.recompute_tangents();
    mesh
}

/// Full-edge chamfered box centred on the origin. The original faces stay quads
/// (2 tris each), 12 edge strips carry weighted normals (2 tris each) and 8 corner
/// facets close the solid (1 tri each): 44 tris total, watertight.
pub fn beveled_box(half: Vec3, bevel: f32) -> MeshData {
    let h = half.abs().max(Vec3::splat(1e-3));
    let b = bevel.clamp(0.0, h.min_element() * 0.45);
    if b < 1e-5 {
        return prims::box_(h);
    }
    let (x, y, z) = (h.x, h.y, h.z);
    let (xi, yi, zi) = (x - b, y - b, z - b);
    let mut m = MeshData::default();

    // Six inset faces.
    let faces = [
        (Vec3::X, [Vec3::new(x, -yi, -zi), Vec3::new(x, yi, -zi), Vec3::new(x, yi, zi), Vec3::new(x, -yi, zi)]),
        (Vec3::NEG_X, [Vec3::new(-x, -yi, -zi), Vec3::new(-x, yi, -zi), Vec3::new(-x, yi, zi), Vec3::new(-x, -yi, zi)]),
        (Vec3::Y, [Vec3::new(-xi, y, -zi), Vec3::new(xi, y, -zi), Vec3::new(xi, y, zi), Vec3::new(-xi, y, zi)]),
        (Vec3::NEG_Y, [Vec3::new(-xi, -y, -zi), Vec3::new(xi, -y, -zi), Vec3::new(xi, -y, zi), Vec3::new(-xi, -y, zi)]),
        (Vec3::Z, [Vec3::new(-xi, -yi, z), Vec3::new(xi, -yi, z), Vec3::new(xi, yi, z), Vec3::new(-xi, yi, z)]),
        (Vec3::NEG_Z, [Vec3::new(-xi, -yi, -z), Vec3::new(xi, -yi, -z), Vec3::new(xi, yi, -z), Vec3::new(-xi, yi, -z)]),
    ];
    for (n, pts) in faces {
        push_quad_weighted(&mut m, pts, [n; 4], n);
    }

    // Twelve edge bevel strips. Normals switch from the first adjacent face at one
    // boundary to the second adjacent face at the other, giving smooth roll-off.
    for &sy in &[-1.0f32, 1.0] {
        for &sz in &[-1.0f32, 1.0] {
            let n1 = Vec3::new(0.0, sy, 0.0);
            let n2 = Vec3::new(0.0, 0.0, sz);
            let pts = [
                Vec3::new(-xi, sy * y, sz * zi),
                Vec3::new(xi, sy * y, sz * zi),
                Vec3::new(xi, sy * yi, sz * z),
                Vec3::new(-xi, sy * yi, sz * z),
            ];
            push_quad_weighted(&mut m, pts, [n1, n1, n2, n2], n1 + n2);
        }
    }
    for &sx in &[-1.0f32, 1.0] {
        for &sz in &[-1.0f32, 1.0] {
            let n1 = Vec3::new(sx, 0.0, 0.0);
            let n2 = Vec3::new(0.0, 0.0, sz);
            let pts = [
                Vec3::new(sx * x, -yi, sz * zi),
                Vec3::new(sx * x, yi, sz * zi),
                Vec3::new(sx * xi, yi, sz * z),
                Vec3::new(sx * xi, -yi, sz * z),
            ];
            push_quad_weighted(&mut m, pts, [n1, n1, n2, n2], n1 + n2);
        }
    }
    for &sx in &[-1.0f32, 1.0] {
        for &sy in &[-1.0f32, 1.0] {
            let n1 = Vec3::new(sx, 0.0, 0.0);
            let n2 = Vec3::new(0.0, sy, 0.0);
            let pts = [
                Vec3::new(sx * x, sy * yi, -zi),
                Vec3::new(sx * x, sy * yi, zi),
                Vec3::new(sx * xi, sy * y, zi),
                Vec3::new(sx * xi, sy * y, -zi),
            ];
            push_quad_weighted(&mut m, pts, [n1, n1, n2, n2], n1 + n2);
        }
    }

    // Eight corner facets.
    for &sx in &[-1.0f32, 1.0] {
        for &sy in &[-1.0f32, 1.0] {
            for &sz in &[-1.0f32, 1.0] {
                let nx = Vec3::new(sx, 0.0, 0.0);
                let ny = Vec3::new(0.0, sy, 0.0);
                let nz = Vec3::new(0.0, 0.0, sz);
                let pts = [
                    Vec3::new(sx * x, sy * yi, sz * zi),
                    Vec3::new(sx * xi, sy * y, sz * zi),
                    Vec3::new(sx * xi, sy * yi, sz * z),
                ];
                push_tri_weighted(&mut m, pts, [nx, ny, nz], nx + ny + nz);
            }
        }
    }
    finalize(m)
}

fn extrude_profile_x(profile: &[(f32, f32)], half_x: f32, smooth_edges: &[usize]) -> MeshData {
    let n = profile.len();
    let hx = half_x.abs().max(1e-3);
    if n < 3 {
        return prims::box_(Vec3::splat(1e-3));
    }
    // Outward edge normals for a CCW (z, y) polygon.
    let mut edge_normals = Vec::with_capacity(n);
    for i in 0..n {
        let (z0, y0) = profile[i];
        let (z1, y1) = profile[(i + 1) % n];
        let d = Vec2::new(z1 - z0, y1 - y0);
        let n2 = Vec2::new(d.y, -d.x);
        let len = n2.length();
        let n2 = if len > 1e-9 { n2 / len } else { Vec2::Y };
        edge_normals.push(Vec3::new(0.0, n2.y, n2.x));
    }
    let mut m = MeshData::default();
    for i in 0..n {
        let j = (i + 1) % n;
        let (z0, y0) = profile[i];
        let (z1, y1) = profile[j];
        let prev = edge_normals[(i + n - 1) % n];
        let next = edge_normals[j];
        let flat = edge_normals[i];
        let (n0, n1) = if smooth_edges.contains(&i) {
            (prev, next)
        } else {
            (flat, flat)
        };
        let pts = [
            Vec3::new(-hx, y0, z0),
            Vec3::new(hx, y0, z0),
            Vec3::new(hx, y1, z1),
            Vec3::new(-hx, y1, z1),
        ];
        push_quad_weighted(&mut m, pts, [n0, n0, n1, n1], flat);
    }
    let poly2: Vec<Vec2> = profile.iter().map(|&(z, y)| Vec2::new(z, y)).collect();
    let tris = triangulate(&poly2);
    for sx in [-1.0f32, 1.0] {
        let capn = Vec3::new(sx, 0.0, 0.0);
        for tri in &tris {
            let mut pts = [Vec3::ZERO; 3];
            for k in 0..3 {
                let (z, y) = profile[tri[k]];
                pts[k] = Vec3::new(sx * hx, y, z);
            }
            push_tri_weighted(&mut m, pts, [capn; 3], capn);
        }
    }
    finalize(m)
}

/// Octagonal vertical prism (4 vertical edges chamfered) centred on the origin.
/// 28 triangles: eight side quads plus two hexagon-triangulated octagonal caps.
pub(crate) fn chamfered_column_shaft(half: Vec3, bevel: f32) -> MeshData {
    let h = half.abs().max(Vec3::splat(1e-3));
    let b = bevel.clamp(0.0, h.x.min(h.z) * 0.45);
    if b < 1e-5 {
        return prims::box_(h);
    }
    let (x, y, z) = (h.x, h.y, h.z);
    let pts_xz = [
        (x, z - b),
        (x - b, z),
        (-x + b, z),
        (-x, z - b),
        (-x, -z + b),
        (-x + b, -z),
        (x - b, -z),
        (x, -z + b),
    ];
    let n = pts_xz.len();
    let mut edge_normals = Vec::new();
    for i in 0..n {
        let (x0, z0) = pts_xz[i];
        let (x1, z1) = pts_xz[(i + 1) % n];
        let dx = x1 - x0;
        let dz = z1 - z0;
        let nn = Vec3::new(dz, 0.0, -dx).normalize_or_zero();
        edge_normals.push(nn);
    }
    let mut m = MeshData::default();
    for i in 0..n {
        let j = (i + 1) % n;
        let (x0, z0) = pts_xz[i];
        let (x1, z1) = pts_xz[j];
        let flat = edge_normals[i];
        let (n0, n1) = if i % 2 == 0 {
            // Chamfer face: smooth from the previous main face into the next main face.
            (edge_normals[(i + n - 1) % n], edge_normals[j])
        } else {
            (flat, flat)
        };
        let pts = [
            Vec3::new(x0, -y, z0),
            Vec3::new(x1, -y, z1),
            Vec3::new(x1, y, z1),
            Vec3::new(x0, y, z0),
        ];
        push_quad_weighted(&mut m, pts, [n0, n0, n1, n1], flat);
    }
    let poly2: Vec<Vec2> = pts_xz.iter().map(|&(px, pz)| Vec2::new(px, pz)).collect();
    let tris = triangulate(&poly2);
    for sy in [-1.0f32, 1.0] {
        let capn = Vec3::new(0.0, sy, 0.0);
        for tri in &tris {
            let mut pts = [Vec3::ZERO; 3];
            for k in 0..3 {
                let (px, pz) = pts_xz[tri[k]];
                pts[k] = Vec3::new(px, sy * y, pz);
            }
            push_tri_weighted(&mut m, pts, [capn; 3], capn);
        }
    }
    finalize(m)
}

/// Architectural pillar with a chamfered octagonal shaft plus plinth and capital.
/// Total triangles: 12 (plinth box) + 28 (shaft) + 12 (capital) = 52, against 36
/// for an un-beveled three-box pillar (1.44x, inside the 1.6x structural budget).
pub fn beveled_pillar(half: Vec3, bevel: f32) -> MeshData {
    let h = half.abs().max(Vec3::splat(1e-3));
    let out = (bevel.abs() * 1.2).clamp(0.02, h.x.min(h.z) * 0.30);
    let base_h = (h.y * 0.12).clamp(0.03, 0.30).min(h.y * 0.35);
    let cap_h = (h.y * 0.10).clamp(0.025, 0.22).min(h.y * 0.30);
    let shaft_h = (2.0 * h.y - base_h - cap_h).max(2.0 * h.y * 0.35);
    let mut m = MeshData::default();
    let plinth = prims::box_(Vec3::new(h.x + out, base_h * 0.5, h.z + out));
    m.merge_xf(
        &plinth,
        &Mat4::from_translation(Vec3::new(0.0, -h.y + base_h * 0.5, 0.0)),
    );
    let shaft = chamfered_column_shaft(Vec3::new(h.x, shaft_h * 0.5, h.z), bevel);
    m.merge_xf(
        &shaft,
        &Mat4::from_translation(Vec3::new(0.0, -h.y + base_h + shaft_h * 0.5, 0.0)),
    );
    let capital = prims::box_(Vec3::new(h.x + out * 1.3, cap_h * 0.5, h.z + out * 1.3));
    m.merge_xf(
        &capital,
        &Mat4::from_translation(Vec3::new(0.0, h.y - cap_h * 0.5, 0.0)),
    );
    finalize(m)
}

/// Horizontal cornice molding with the exposed front-top edge chamfered.
/// Extruded along X: 5 side quads + two pentagon caps = 16 tris (1.33x a box).
pub fn beveled_cornice(half: Vec3, bevel: f32) -> MeshData {
    let h = half.abs().max(Vec3::splat(1e-3));
    let b = bevel.clamp(0.0, h.y.min(h.z) * 0.45);
    if b < 1e-5 {
        return prims::box_(h);
    }
    let profile = [
        (-h.z, -h.y),
        (h.z, -h.y),
        (h.z, h.y - b),
        (h.z - b, h.y),
        (-h.z, h.y),
    ];
    extrude_profile_x(&profile, h.x, &[2])
}

/// Viaduct / bridge deck slab with both top outer edges chamfered.
/// Hexagonal profile along X: 6 side quads + two hexagon caps = 20 tris.
pub fn beveled_viaduct_deck(half: Vec3, bevel: f32) -> MeshData {
    let h = half.abs().max(Vec3::splat(1e-3));
    let b = bevel.clamp(0.0, h.y.min(h.z) * 0.45);
    if b < 1e-5 {
        return prims::box_(h);
    }
    let profile = [
        (-h.z, -h.y),
        (h.z, -h.y),
        (h.z, h.y - b),
        (h.z - b, h.y),
        (-h.z + b, h.y),
        (-h.z, h.y - b),
    ];
    extrude_profile_x(&profile, h.x, &[2, 4])
}

/// Rectangular window / sign frame in the XY plane facing +Z, with both front
/// outer and inner rim chamfers and a closed back ring so it is watertight.
/// `bevel == 0` yields the un-beveled 32-tri ring; a positive bevel yields 48.
pub fn chamfered_window_frame(
    width: f32,
    height: f32,
    frame_w: f32,
    depth: f32,
    bevel: f32,
) -> MeshData {
    let w = width.abs().max(0.02);
    let h = height.abs().max(0.02);
    let d = (depth.abs() * 0.5).max(0.0005);
    let hw = w * 0.5;
    let hh = h * 0.5;
    let fw = frame_w.abs().clamp(0.002, hw.min(hh) * 0.85);
    let ihw = (hw - fw).max(0.001);
    let ihh = (hh - fw).max(0.001);
    let b = bevel.clamp(0.0, fw * 0.40).min(d * 0.45);

    let sides = [
        (Vec3::NEG_Y, 0usize),
        (Vec3::X, 1),
        (Vec3::Y, 2),
        (Vec3::NEG_X, 3),
    ];
    let corners = |ex: f32, ey: f32, z: f32| -> [Vec3; 4] {
        [
            Vec3::new(-ex, -ey, z),
            Vec3::new(ex, -ey, z),
            Vec3::new(ex, ey, z),
            Vec3::new(-ex, ey, z),
        ]
    };
    let mut m = MeshData::default();

    if b < 1e-5 {
        let ob = corners(hw, hh, -d);
        let of = corners(hw, hh, d);
        let inf = corners(ihw, ihh, d);
        let inb = corners(ihw, ihh, -d);
        for &(n, _) in &sides {
            // Outer side.
            let a = ob;
            let bb = of;
            let k = match n {
                Vec3::NEG_Y => 0,
                Vec3::X => 1,
                Vec3::Y => 2,
                _ => 3,
            };
            let j = (k + 1) % 4;
            push_quad_weighted(
                &mut m,
                [a[k], a[j], bb[j], bb[k]],
                [n; 4],
                n,
            );
        }
        // Front and back ring faces.
        for &(sign, z_outer, z_inner, normal) in &[
            (1.0f32, of, inf, Vec3::Z),
            (-1.0f32, ob, inb, Vec3::NEG_Z),
        ] {
            let _ = (z_outer, z_inner, sign, normal);
            for &(_, k) in &sides {
                let j = (k + 1) % 4;
                // Outer and inner corners at the same z.
                let a = if normal.z > 0.0 { of } else { ob };
                let bb = if normal.z > 0.0 { inf } else { inb };
                push_quad_weighted(&mut m, [a[k], a[j], bb[j], bb[k]], [normal; 4], normal);
            }
        }
        // Inner reveal.
        for &(n, k) in &sides {
            let j = (k + 1) % 4;
            let ni = -n;
            push_quad_weighted(
                &mut m,
                [inf[k], inf[j], inb[j], inb[k]],
                [ni; 4],
                ni,
            );
        }
    } else {
        let ob = corners(hw, hh, -d);
        let om = corners(hw, hh, d - b);
        let of = corners(hw - b, hh - b, d);
        let inf = corners(ihw + b, ihh + b, d);
        let inm = corners(ihw, ihh, d - b);
        let inb = corners(ihw, ihh, -d);
        for &(n, k) in &sides {
            let j = (k + 1) % 4;
            let ni = -n;
            // Outer side wall.
            push_quad_weighted(&mut m, [ob[k], ob[j], om[j], om[k]], [n; 4], n);
            // Outer front bevel: n on the outer-side boundary, +Z on the front face.
            push_quad_weighted(
                &mut m,
                [om[k], om[j], of[j], of[k]],
                [n, n, Vec3::Z, Vec3::Z],
                n + Vec3::Z,
            );
            // Front ring face.
            push_quad_weighted(
                &mut m,
                [of[k], of[j], inf[j], inf[k]],
                [Vec3::Z; 4],
                Vec3::Z,
            );
            // Inner bevel: +Z on the front boundary, inward normal on the reveal boundary.
            push_quad_weighted(
                &mut m,
                [inf[k], inf[j], inm[j], inm[k]],
                [Vec3::Z, Vec3::Z, ni, ni],
                Vec3::Z + ni,
            );
            // Inner reveal wall.
            push_quad_weighted(&mut m, [inm[k], inm[j], inb[j], inb[k]], [ni; 4], ni);
            // Back ring face.
            push_quad_weighted(
                &mut m,
                [ob[k], ob[j], inb[j], inb[k]],
                [Vec3::NEG_Z; 4],
                Vec3::NEG_Z,
            );
        }
    }
    let _ = sides;
    finalize(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meshkit::core::MeshExt;
    use std::collections::HashMap;

    fn key(p: Vec3) -> (i64, i64, i64) {
        (
            (p.x * 10_000.0).round() as i64,
            (p.y * 10_000.0).round() as i64,
            (p.z * 10_000.0).round() as i64,
        )
    }

    fn assert_closed_manifold(mesh: &MeshData, label: &str) {
        assert!(mesh.validate().is_ok(), "{label}: invalid mesh {:?}", mesh.validate().err());
        let mut directed: HashMap<((i64, i64, i64), (i64, i64, i64)), i32> = HashMap::new();
        for tri in mesh.indices.chunks_exact(3) {
            let p: Vec<Vec3> = tri
                .iter()
                .map(|&i| Vec3::from_array(mesh.positions[i as usize]))
                .collect();
            let area = (p[1] - p[0]).cross(p[2] - p[0]).length() * 0.5;
            assert!(area > 1e-10, "{label}: degenerate triangle");
            for e in 0..3 {
                let a = key(p[e]);
                let b = key(p[(e + 1) % 3]);
                *directed.entry((a, b)).or_insert(0) += 1;
            }
        }
        for (&(a, b), &count) in &directed {
            assert!(count > 0);
            let rev = directed.get(&(b, a)).copied().unwrap_or(0);
            assert_eq!(count, rev, "{label}: open or non-manifold edge {a:?}->{b:?} ({count} vs {rev})");
            assert_eq!(count, 1, "{label}: duplicate directed edge {a:?}->{b:?}");
        }
        assert!(mesh.signed_volume() > 0.0, "{label}: inward winding, volume {}", mesh.signed_volume());
        for (n, p) in mesh.normals.iter().zip(mesh.positions.iter()) {
            let nv = Vec3::from_array(*n);
            assert!(nv.length() > 0.999 && nv.length() < 1.001, "{label}: non-unit normal");
            assert!(p.iter().all(|v| v.is_finite()), "{label}: non-finite position");
        }
        for t in &mesh.tangents {
            let tv = Vec3::new(t[0], t[1], t[2]);
            assert!((tv.length() - 1.0).abs() < 1e-3, "{label}: bad tangent length");
            assert!((t[3].abs() - 1.0).abs() < 1e-3, "{label}: bad tangent sign");
        }
    }

    #[test]
    fn beveled_box_is_watertight_and_has_weighted_bevel_normals() {
        let m = beveled_box(Vec3::new(1.0, 2.0, 0.7), 0.08);
        assert_eq!(m.triangle_count(), 44);
        assert_closed_manifold(&m, "beveled_box");
        // Bevel strips have vertex normals interpolating between the adjacent face
        // normals, so some triangles carry two distinct axis normals.
        let mut weighted_strips = 0usize;
        for tri in m.indices.chunks_exact(3) {
            let n0 = Vec3::from_array(m.normals[tri[0] as usize]);
            let n1 = Vec3::from_array(m.normals[tri[1] as usize]);
            let n2 = Vec3::from_array(m.normals[tri[2] as usize]);
            if (n0 - n1).length() > 0.5 || (n1 - n2).length() > 0.5 || (n0 - n2).length() > 0.5 {
                weighted_strips += 1;
            }
        }
        assert!(weighted_strips >= 24, "expected weighted bevel strips, got {weighted_strips}");
        let b = m.aabb();
        assert!((b.min.x + 1.0).abs() < 1e-3 && (b.max.x - 1.0).abs() < 1e-3);
        // Zero bevel stays a plain 12-tri box.
        assert_eq!(beveled_box(Vec3::splat(1.0), 0.0).triangle_count(), 12);
    }

    #[test]
    fn beveled_builders_are_watertight_and_within_structural_budget() {
        let box_tris = 12usize;
        let cornice = beveled_cornice(Vec3::new(4.0, 0.2, 0.4), 0.04);
        assert_closed_manifold(&cornice, "beveled_cornice");
        assert_eq!(cornice.triangle_count(), 16);
        assert!((cornice.triangle_count() as f32) <= 1.6 * box_tris as f32);

        let deck = beveled_viaduct_deck(Vec3::new(6.0, 0.4, 3.0), 0.07);
        assert_closed_manifold(&deck, "beveled_viaduct_deck");
        assert_eq!(deck.triangle_count(), 20);
        assert!((deck.triangle_count() as f32) <= 2.0 * box_tris as f32);

        let pillar = beveled_pillar(Vec3::new(0.5, 3.0, 0.5), 0.06);
        assert_closed_manifold(&pillar, "beveled_pillar");
        assert_eq!(pillar.triangle_count(), 52);
        let unbeveled_pillar_tris = 3 * box_tris;
        assert!(
            (pillar.triangle_count() as f32) <= 1.6 * unbeveled_pillar_tris as f32,
            "pillar tris {} exceed 1.6x {}",
            pillar.triangle_count(),
            unbeveled_pillar_tris
        );

        let frame = chamfered_window_frame(1.6, 2.2, 0.14, 0.16, 0.025);
        let plain = chamfered_window_frame(1.6, 2.2, 0.14, 0.16, 0.0);
        assert_closed_manifold(&frame, "chamfered_window_frame");
        assert_closed_manifold(&plain, "plain_window_frame");
        assert_eq!(plain.triangle_count(), 32);
        assert_eq!(frame.triangle_count(), 48);
        assert!(
            (frame.triangle_count() as f32) <= 1.6 * plain.triangle_count() as f32,
            "frame tris {} exceed 1.6x {}",
            frame.triangle_count(),
            plain.triangle_count()
        );
        // Regardless of face size, frame geometry stays finite and valid.
        for &(w, h, fw, d, b) in &[
            (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32),
            (0.1, 0.1, 0.2, 0.01, 0.5),
            (3.0, 0.05, 0.2, 0.2, 0.1),
        ] {
            let m = chamfered_window_frame(w, h, fw, d, b);
            assert!(m.is_consistent());
            assert!(m.validate().is_ok());
            assert!(m.positions.iter().all(|p| p.iter().all(|v| v.is_finite())));
        }
    }
}
