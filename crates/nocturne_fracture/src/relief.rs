//! Deterministic multi-octave interior fracture relief (chipped stone / ridged wood).
//!
//! Only interior vertices are displaced; the outer boundary ring stays bit-exact so the shard remains
//! geometrically watertight against its original clipped faces. Every relief triangle carries its own
//! crisp geometric normal so broken rock catches jagged specular/shadow relief instead of reading flat.

use crate::config::FractureOptions;
use crate::voronoi::FaceVertex;
use glam::Vec3;
use nocturne_core::MeshData;

#[inline]
fn hash_lattice(x: i32, y: i32, z: i32, seed: u64) -> f32 {
    let mut h = seed ^ 0x9E37_79B9_7F4A_7C15;
    for c in [x as i64 as u64, y as i64 as u64, z as i64 as u64] {
        h ^= c.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h = h.rotate_left(27).wrapping_mul(0x94D0_49BB_1331_11EB);
        h ^= h >> 31;
    }
    let u = ((h >> 40) & 0x00FF_FFFF) as f32 / 16_777_215.0;
    u * 2.0 - 1.0
}

#[inline]
fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

fn value_noise(p: Vec3, seed: u64) -> f32 {
    let xi = p.x.floor();
    let yi = p.y.floor();
    let zi = p.z.floor();
    let fx = p.x - xi;
    let fy = p.y - yi;
    let fz = p.z - zi;
    let ux = smooth(fx);
    let uy = smooth(fy);
    let uz = smooth(fz);
    let x0 = xi as i32;
    let y0 = yi as i32;
    let z0 = zi as i32;
    let c000 = hash_lattice(x0, y0, z0, seed);
    let c100 = hash_lattice(x0 + 1, y0, z0, seed);
    let c010 = hash_lattice(x0, y0 + 1, z0, seed);
    let c110 = hash_lattice(x0 + 1, y0 + 1, z0, seed);
    let c001 = hash_lattice(x0, y0, z0 + 1, seed);
    let c101 = hash_lattice(x0 + 1, y0, z0 + 1, seed);
    let c011 = hash_lattice(x0, y0 + 1, z0 + 1, seed);
    let c111 = hash_lattice(x0 + 1, y0 + 1, z0 + 1, seed);
    let x00 = c000 + (c100 - c000) * ux;
    let x10 = c010 + (c110 - c010) * ux;
    let x01 = c001 + (c101 - c001) * ux;
    let x11 = c011 + (c111 - c011) * ux;
    let y0v = x00 + (x10 - x00) * uy;
    let y1v = x01 + (x11 - x01) * uy;
    y0v + (y1v - y0v) * uz
}

/// Multi-octave rock/wood fracture displacement in `[-1, 1]` (dimensionless; multiply by roughness).
pub(crate) fn fracture_noise(pos: Vec3, options: &FractureOptions, seed: u64) -> f32 {
    let grain = options.grain_axis;
    let base_freq = if options.relief_frequency.is_finite() {
        options.relief_frequency.clamp(1.0, 128.0)
    } else {
        15.0
    };
    let mut sum = 0.0f32;
    let mut norm = 0.0f32;
    let mut amp = 1.0f32;
    let mut freq = base_freq;
    for octave in 0..3u64 {
        let mut q = pos * freq;
        if let Some(g) = grain {
            // Ridges run along the grain: slow variation along g, sharp across it.
            let along = g.dot(pos) * freq * 0.18;
            q = pos * freq + g * (along - g.dot(pos) * freq);
        }
        q += Vec3::new(octave as f32 * 13.7, octave as f32 * 7.3, octave as f32 * 19.1);
        let n = value_noise(q, seed ^ octave.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        // Mix smooth noise with sharp ridged creases for chipped stone facets.
        let ridge = 1.0 - 2.0 * n.abs();
        sum += (n * 0.62 + ridge * 0.38) * amp;
        norm += amp;
        amp *= 0.5;
        freq *= 2.0;
    }
    if norm > 0.0 && sum.is_finite() {
        sum / norm
    } else {
        0.0
    }
}

#[inline]
fn ring_idx(ring: usize, k: usize, m: usize) -> usize {
    ring * m + k
}

/// Emit a watertight, creased interior relief patch into `target`.
///
/// The boundary ring uses the original vertex positions untouched; two concentric interior rings and
/// a centre vertex are displaced along `n_geom` by the deterministic fracture noise. Returns `false`
/// when the boundary cannot form a valid polygon.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_relief_face(
    target: &mut MeshData,
    boundary: &[FaceVertex],
    recenter: Vec3,
    center_pos: Vec3,
    center_uv: [f32; 2],
    n_geom: Vec3,
    tangent: Vec3,
    w: f32,
    options: &FractureOptions,
    seed: u64,
) -> bool {
    let m = boundary.len();
    if m < 3 {
        return false;
    }
    let mut face_radius = 0.0f32;
    for v in boundary {
        face_radius = face_radius.max((v.pos - center_pos).length());
    }
    let amp = if options.fracture_roughness.is_finite() && options.fracture_roughness > 0.0 {
        options.fracture_roughness.min(face_radius * 0.55).max(0.0)
    } else {
        0.0
    };
    let t_ortho = {
        let t = tangent - n_geom * n_geom.dot(tangent);
        if t.length_squared() > 1e-10 {
            t.normalize()
        } else {
            let helper = if n_geom.x.abs() < 0.9 { Vec3::X } else { Vec3::Z };
            let fallback = n_geom.cross(helper);
            if fallback.length_squared() > 1e-12 {
                fallback.normalize()
            } else {
                Vec3::Y
            }
        }
    };
    let bitangent = n_geom.cross(t_ortho) * w;

    // Two concentric interior rings plus the centre. The outer ring is the untouched face boundary.
    let rings = [0.66f32, 0.29f32];
    let mut pts: Vec<Vec3> = Vec::with_capacity(m * (1 + rings.len()) + 1);
    for v in boundary {
        pts.push(v.pos);
    }
    for &r in &rings {
        for v in boundary {
            let base = center_pos + (v.pos - center_pos) * r;
            let d = fracture_noise(base, options, seed) * amp;
            pts.push(base + n_geom * d);
        }
    }
    let center = center_pos + n_geom * (fracture_noise(center_pos, options, seed) * amp);
    let center_idx = pts.len();
    pts.push(center);

    let mut tris: Vec<[usize; 3]> = Vec::with_capacity(m * (2 * rings.len() + 1));
    let mut outer_ring = 0usize;
    for _inner_ring in 0..rings.len() {
        let a_ring = outer_ring;
        let b_ring = outer_ring + 1;
        for k in 0..m {
            let k1 = (k + 1) % m;
            let o0 = ring_idx(a_ring, k, m);
            let o1 = ring_idx(a_ring, k1, m);
            let i0 = ring_idx(b_ring, k, m);
            let i1 = ring_idx(b_ring, k1, m);
            tris.push([o0, o1, i1]);
            tris.push([o0, i1, i0]);
        }
        outer_ring += 1;
    }
    let last_ring = rings.len();
    for k in 0..m {
        let k1 = (k + 1) % m;
        let i0 = ring_idx(last_ring, k, m);
        let i1 = ring_idx(last_ring, k1, m);
        tris.push([i0, i1, center_idx]);
    }

    let base_vertex = target.positions.len() as u32;
    for tri in tris {
        let p0 = pts[tri[0]];
        let p1 = pts[tri[1]];
        let p2 = pts[tri[2]];
        let cr = (p1 - p0).cross(p2 - p0);
        let cr_len2 = cr.length_squared();
        if cr_len2 <= 1e-22 {
            continue;
        }
        let gn = cr / cr_len2.sqrt();
        for p in [p0, p1, p2] {
            let mut tv = t_ortho - gn * gn.dot(t_ortho);
            if tv.length_squared() <= 1e-10 {
                tv = if gn.x.abs() < 0.9 { gn.cross(Vec3::X) } else { gn.cross(Vec3::Z) };
                if tv.length_squared() <= 1e-12 {
                    tv = Vec3::Y;
                }
            }
            tv = tv.normalize();
            let uv = [
                center_uv[0] + (p - center_pos).dot(t_ortho),
                center_uv[1] + (p - center_pos).dot(bitangent),
            ];
            target.positions.push((p - recenter).to_array());
            target.normals.push(gn.to_array());
            target.tangents.push([tv.x, tv.y, tv.z, w]);
            target.uvs.push(if uv[0].is_finite() && uv[1].is_finite() { uv } else { center_uv });
            target.colors.push([1.0, 1.0, 1.0, 1.0]);
        }
    }
    // Compact only the triangles that were emitted: the loop above may have skipped degenerate ones,
    // so indices are simply sequential 0,1,2,... relative to base_vertex.
    let emitted_verts = (target.positions.len() as u32).saturating_sub(base_vertex);
    let mut idx = base_vertex;
    while idx + 2 < base_vertex + emitted_verts {
        target.indices.extend_from_slice(&[idx, idx + 1, idx + 2]);
        idx += 3;
    }
    emitted_verts >= 3
}
