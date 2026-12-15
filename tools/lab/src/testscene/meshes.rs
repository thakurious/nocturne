//! Small local mesh generators for the test scene (cube, uv-sphere, plane, bumpy grid).
//! Conventions follow nocturne_core::MeshData: CCW front faces, tangent.w = bitangent sign where the bitangent
//! (= cross(normal, tangent) * w) points toward IMAGE-UP, i.e. toward decreasing uv.y (glTF-style, green-up normal maps).

use glam::Vec3;
use nocturne_core::MeshData;

fn push_vertex(m: &mut MeshData, p: Vec3, n: Vec3, t: Vec3, w: f32, uv: [f32; 2], col: [f32; 4]) {
    m.positions.push(p.to_array());
    m.normals.push(n.to_array());
    m.tangents.push([t.x, t.y, t.z, w]);
    m.uvs.push(uv);
    m.colors.push(col);
}

/// Axis-aligned box with per-face UV 0..1, flat normals.
pub fn cube(half: Vec3) -> MeshData {
    let mut m = MeshData::default();
    // (normal, u axis, v axis) with u x v = normal.
    let faces = [
        (Vec3::X, Vec3::NEG_Z, Vec3::Y),
        (Vec3::NEG_X, Vec3::Z, Vec3::Y),
        (Vec3::Y, Vec3::X, Vec3::NEG_Z),
        (Vec3::NEG_Y, Vec3::X, Vec3::Z),
        (Vec3::Z, Vec3::X, Vec3::Y),
        (Vec3::NEG_Z, Vec3::NEG_X, Vec3::Y),
    ];
    for (n, u, v) in faces {
        let base = m.positions.len() as u32;
        for (su, sv) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let p = (n + u * su + v * sv) * half;
            // uv.y decreases along +v so that the bitangent (= +v here) points image-up.
            let uv = [(su + 1.0) * 0.5, 1.0 - (sv + 1.0) * 0.5];
            push_vertex(&mut m, p, n, u, 1.0, uv, [1.0; 4]);
        }
        m.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    m
}

pub fn uv_sphere(radius: f32, segments: u32, rings: u32) -> MeshData {
    let mut m = MeshData::default();
    for r in 0..=rings {
        let theta = r as f32 / rings as f32 * std::f32::consts::PI;
        for s in 0..=segments {
            let phi = s as f32 / segments as f32 * std::f32::consts::TAU;
            let n = Vec3::new(theta.sin() * phi.cos(), theta.cos(), theta.sin() * phi.sin());
            let t = Vec3::new(-phi.sin(), 0.0, phi.cos());
            // cross(n, t) points toward increasing theta (= increasing uv.y = image-down), so w = -1.
            push_vertex(&mut m, n * radius, n, t, -1.0, [s as f32 / segments as f32 * 2.0, r as f32 / rings as f32], [1.0; 4]);
        }
    }
    let stride = segments + 1;
    for r in 0..rings {
        for s in 0..segments {
            let a = r * stride + s;
            let b = a + stride;
            // CCW seen from outside.
            m.indices.extend_from_slice(&[a, a + 1, b, a + 1, b + 1, b]);
        }
    }
    m
}

/// Flat plane in XZ centred on the origin, normal +Y, uv = world metres * `uv_per_m`.
pub fn plane(size: f32, subdiv: u32, uv_per_m: f32) -> MeshData {
    grid(subdiv, size, uv_per_m, |_, _| 0.0, |_, _| [1.0; 4])
}

/// Heightfield grid (n x n quads) centred on the origin in XZ. Normals from central differences.
pub fn grid(n: u32, size: f32, uv_per_m: f32, height: impl Fn(f32, f32) -> f32, color: impl Fn(f32, f32) -> [f32; 4]) -> MeshData {
    let mut m = MeshData::default();
    let step = size / n as f32;
    let e = step * 0.5;
    for iz in 0..=n {
        for ix in 0..=n {
            let x = -size * 0.5 + ix as f32 * step;
            let z = -size * 0.5 + iz as f32 * step;
            let h = height(x, z);
            let nrm = Vec3::new(height(x - e, z) - height(x + e, z), 2.0 * e, height(x, z - e) - height(x, z + e)).normalize();
            let t = Vec3::X.reject_from_normalized(nrm).normalize();
            // bitangent = cross(n, t) = -Z-ish = image-up => uv.y increases along +Z. w = +1.
            push_vertex(&mut m, Vec3::new(x, h, z), nrm, t, 1.0, [x * uv_per_m, z * uv_per_m], color(x, z));
        }
    }
    let stride = n + 1;
    for iz in 0..n {
        for ix in 0..n {
            let a = iz * stride + ix;
            let b = a + stride;
            // (a, b(+z), a+1(+x)) is CCW from above.
            m.indices.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    fn winding_ok(m: &MeshData) {
        assert!(m.is_consistent());
        for tri in m.indices.chunks_exact(3) {
            let p = |i: u32| Vec3::from_array(m.positions[i as usize]);
            let n = (p(tri[1]) - p(tri[0])).cross(p(tri[2]) - p(tri[0]));
            let vn = tri.iter().map(|&i| Vec3::from_array(m.normals[i as usize])).sum::<Vec3>();
            // Degenerate (pole) triangles have ~zero area; any sign is fine there.
            assert!(n.length() < 1e-5 || n.dot(vn) > 0.0, "triangle winding disagrees with vertex normal");
        }
    }

    #[test]
    fn all_meshes_are_ccw_outward() {
        winding_ok(&cube(Vec3::new(1.0, 2.0, 3.0)));
        winding_ok(&uv_sphere(1.0, 24, 12));
        winding_ok(&plane(10.0, 4, 1.0));
        winding_ok(&grid(8, 10.0, 1.0, |x, z| (x * 0.5).sin() * (z * 0.4).cos(), |_, _| [1.0; 4]));
    }

    #[test]
    fn tangent_frames_are_orthonormal() {
        for m in [cube(Vec3::ONE), uv_sphere(1.0, 16, 8), plane(4.0, 2, 1.0)] {
            for (n, t) in m.normals.iter().zip(&m.tangents) {
                let (n, tv) = (Vec3::from_array(*n), Vec3::new(t[0], t[1], t[2]));
                assert!(n.dot(tv).abs() < 1e-3 && (tv.length() - 1.0).abs() < 1e-3);
            }
        }
    }
}
