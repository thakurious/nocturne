//! Live 15-second AAA proving-ground showcase for `nocturne_vehicle` (W6-3b).
//!
//! Run under the shared GPU lock:
//! `flock /data/nocturne/target/gpu.lock nice -n 10 cargo run --release -p nocturne_vehicle --example vehicle_showcase`
//!
//! Writes 3 high-quality keyframe PNGs (1280x800) and a 15-second 30 fps H.264 MP4 (960x600,
//! 450 frames = 900 physics ticks @ 60 Hz) to `/data/nocturne-scratch/w6-3b/`.

use glam::{EulerRot, Mat4, Quat, Vec2, Vec3};
use nocturne_core::{Heightfield, MeshData, SurfaceKind, TextureData, TextureKind, SIM_DT};
use nocturne_gameplay::{wrap_pi, StaticProbe};
use nocturne_procgen::meshkit::prims as mk;
use nocturne_procgen::meshkit::MeshExt;
use nocturne_procgen::texgen::{materials, TextureSet};
use nocturne_render::*;
use nocturne_vehicle::{
    GroundTrackStamp, Vehicle, VehicleCameraRig, VehicleDesc, VehicleInput, WHEEL_COUNT,
};
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::process::{Command, Stdio};
use std::time::Instant;

// ---------------------------------------------------------------------------------------------------
// Proving-ground path: launch straight -> curbs & moguls -> sweeping right bend -> ramp jump ->
// landing & ABS stop straight. Start at s=0 facing -Z.

const MOGUL_START_S: f32 = 31.5;
const MOGUL_END_S: f32 = 86.0;
const ARC_START_S: f32 = 88.0;
const ARC_R: f32 = 48.0;
const ARC_THETA: f32 = 1.18;
const ARC_LEN: f32 = ARC_R * ARC_THETA;
const ARC_END_S: f32 = ARC_START_S + ARC_LEN;
const EXIT_LEN: f32 = 112.0;
const RAMP_START_S: f32 = ARC_END_S + 11.0;
const RAMP_LEN: f32 = 5.2;
const RAMP_END_S: f32 = RAMP_START_S + RAMP_LEN;
const RAMP_HEIGHT: f32 = 1.05;
const CURB_S: [f32; 2] = [23.5, 27.5];
const TOTAL_TICKS: u32 = 900;

fn ss(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() < 1e-6 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// World XZ point and unit XZ tangent at path arclength `s`.
fn path_point(s: f32) -> (Vec2, Vec2) {
    if s < ARC_START_S {
        (Vec2::new(0.0, -s), Vec2::new(0.0, -1.0))
    } else if s < ARC_END_S {
        let phi = ((s - ARC_START_S) / ARC_R).clamp(0.0, ARC_THETA);
        let (sp, cp) = phi.sin_cos();
        (Vec2::new(ARC_R - ARC_R * cp, -ARC_START_S - ARC_R * sp), Vec2::new(sp, -cp))
    } else {
        let phi = ARC_THETA;
        let (sp, cp) = phi.sin_cos();
        let p2 = Vec2::new(ARC_R - ARC_R * cp, -ARC_START_S - ARC_R * sp);
        let d = Vec2::new(sp, -cp);
        let t = (s - ARC_END_S).clamp(0.0, EXIT_LEN + 20.0);
        (p2 + d * t, d)
    }
}

fn path_right(tangent: Vec2) -> Vec2 {
    Vec2::new(-tangent.y, tangent.x)
}

/// Project a world XZ point onto the 3-part path -> `(s, lateral, distance_sq)`.
fn project_path(x: f32, z: f32) -> (f32, f32, f32) {
    let sa = (-z).clamp(0.0, ARC_START_S);
    let pa = Vec2::new(0.0, -sa);
    let ta = Vec2::new(0.0, -1.0);
    let ra = path_right(ta);
    let la = (x - pa.x) * ra.x + (z - pa.y) * ra.y;
    let da = (x - pa.x).powi(2) + (z - pa.y).powi(2);
    let mut best = (sa, la, da);

    let phi = (-(z + ARC_START_S)).atan2(ARC_R - x).clamp(0.0, ARC_THETA);
    let (sp, cp) = phi.sin_cos();
    let pb = Vec2::new(ARC_R - ARC_R * cp, -ARC_START_S - ARC_R * sp);
    let tb = Vec2::new(sp, -cp);
    let rb = path_right(tb);
    let lb = (x - pb.x) * rb.x + (z - pb.y) * rb.y;
    let db = (x - pb.x).powi(2) + (z - pb.y).powi(2);
    if db < best.2 {
        best = (ARC_START_S + ARC_R * phi, lb, db);
    }

    let (p2, d) = path_point(ARC_END_S + 0.001);
    let t = ((x - p2.x) * d.x + (z - p2.y) * d.y).clamp(0.0, EXIT_LEN);
    let pc = p2 + d * t;
    let rc = path_right(d);
    let lc = (x - pc.x) * rc.x + (z - pc.y) * rc.y;
    let dc = (x - pc.x).powi(2) + (z - pc.y).powi(2);
    if dc < best.2 {
        best = (ARC_END_S + t, lc, dc);
    }
    best
}

fn track_profile(s: f32, lat: f32) -> f32 {
    let mut h = 0.0f32;
    if s >= MOGUL_START_S && s <= MOGUL_END_S {
        let env = ss(MOGUL_START_S, MOGUL_START_S + 1.6, s) * ss(MOGUL_END_S, MOGUL_END_S - 1.6, s);
        let w1 = ((s - MOGUL_START_S) * TAU / 3.0).sin();
        let w2 = ((s - MOGUL_START_S) * TAU / 5.8 + 0.5).sin();
        let side = (lat / 1.05).clamp(-1.0, 1.0);
        h += env * (0.062 * w1 + 0.058 * w2 * side + 0.022 * w2);
    }
    if s >= RAMP_START_S && s <= RAMP_END_S {
        let t = (s - RAMP_START_S) / (RAMP_END_S - RAMP_START_S);
        h += RAMP_HEIGHT * t;
    }
    if s > RAMP_END_S + 1.0 && s < RAMP_END_S + 15.0 {
        let env = ss(RAMP_END_S + 1.0, RAMP_END_S + 3.2, s) * ss(RAMP_END_S + 15.0, RAMP_END_S + 11.5, s);
        let ripple = 0.040 * ((s - RAMP_END_S) * TAU / 3.4).sin() * (lat * 0.35).cos();
        h += ripple * env;
    }
    if s >= ARC_START_S && s <= ARC_END_S {
        let env = ss(ARC_START_S, ARC_START_S + 4.0, s) * ss(ARC_END_S, ARC_END_S - 4.0, s);
        h += env * (-lat * 0.022);
    }
    h
}

fn desert_height(x: f32, z: f32, abs_lat: f32) -> f32 {
    let dune = 0.24 * ((x * 0.16 + z * 0.07).sin()) * ((z * 0.13 - x * 0.04).cos())
        + 0.11 * ((x * 0.31 + z * 0.23 + 1.2).sin())
        + 0.05 * ((x * 0.55 - z * 0.47).cos());
    let envelope = ss(5.0, 14.0, abs_lat);
    let bank = ss(11.0, 30.0, abs_lat) * (1.35 + 0.45 * ((x * 0.09 - z * 0.07).sin()))
        + ss(26.0, 44.0, abs_lat) * 3.8;
    (dune + 0.05) * envelope + bank
}

fn terrain_height(x: f32, z: f32) -> f32 {
    let (s, lat, _) = project_path(x, z);
    let abs_lat = lat.abs();
    let road_mask = 1.0 - ss(4.6, 8.5, abs_lat);
    let track = track_profile(s, lat) * road_mask;
    let desert = desert_height(x, z, abs_lat);
    track + desert
}

struct Ground {
    hf: Heightfield,
}

impl Ground {
    fn build() -> Self {
        let cell = 0.6f32;
        let x0 = -26.0f32;
        let z0 = -188.0f32;
        let nx = 320usize;
        let nz = 342usize;
        let mut hf = Heightfield::new_flat(nx, nz, cell, Vec3::new(x0, 0.0, z0));
        for iz in 0..nz {
            for ix in 0..nx {
                let x = x0 + ix as f32 * cell;
                let z = z0 + iz as f32 * cell;
                hf.heights[iz * nx + ix] = terrain_height(x, z);
            }
        }
        Self { hf }
    }
    fn height(&self, x: f32, z: f32) -> f32 {
        self.hf.height_at(x, z)
    }
}

// ---------------------------------------------------------------------------------------------------
// Mesh helpers (terrain / track ribbons / boulders).

fn new_mesh() -> MeshData {
    MeshData::default()
}

fn quad_normal(a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    (b - a).cross(c - a).normalize_or_zero()
}

fn finish_mesh(mut m: MeshData) -> MeshData {
    let n = m.positions.len();
    m.fill_missing();
    let mut tan = vec![Vec3::ZERO; n];
    for tri in m.indices.chunks_exact(3) {
        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if i0 >= n || i1 >= n || i2 >= n {
            continue;
        }
        let p0 = Vec3::from_array(m.positions[i0]);
        let p1 = Vec3::from_array(m.positions[i1]);
        let p2 = Vec3::from_array(m.positions[i2]);
        let uv0 = m.uvs[i0];
        let uv1 = m.uvs[i1];
        let uv2 = m.uvs[i2];
        let e1 = p1 - p0;
        let e2 = p2 - p0;
        let du1 = uv1[0] - uv0[0];
        let dv1 = uv1[1] - uv0[1];
        let du2 = uv2[0] - uv0[0];
        let dv2 = uv2[1] - uv0[1];
        let det = du1 * dv2 - du2 * dv1;
        if det.abs() < 1e-8 {
            continue;
        }
        let r = 1.0 / det;
        let t = (e1 * dv2 - e2 * dv1) * r;
        for &idx in &[i0, i1, i2] {
            tan[idx] += t;
        }
    }
    let mut out_t = Vec::with_capacity(n);
    for (i, &t) in tan.iter().enumerate() {
        let normal = Vec3::from_array(m.normals[i]).normalize_or_zero();
        let mut ortho = t - normal * normal.dot(t);
        if ortho.length_squared() < 1e-8 {
            ortho = if normal.x.abs() < 0.9 { Vec3::X } else { Vec3::Z };
        }
        let t = ortho.normalize_or_zero();
        let fallback = if normal.x.abs() < 0.9 { normal.cross(Vec3::X) } else { normal.cross(Vec3::Z) };
        let t = if t == Vec3::ZERO { fallback.normalize_or_zero() } else { t };
        out_t.push([t.x, t.y, t.z, 1.0]);
    }
    m.tangents = out_t;
    m
}

fn smooth_mesh(mut m: MeshData, crease_deg: f32) -> MeshData {
    m.fill_missing();
    m.shade_crease(crease_deg);
    if m.signed_volume() < 0.0 {
        m.flip_winding();
        m.shade_crease(crease_deg);
    }
    m
}

fn build_terrain_mesh(hf: &Heightfield) -> MeshData {
    let mut m = new_mesh();
    let nx = hf.nx;
    let nz = hf.nz;
    for iz in 0..nz {
        for ix in 0..nx {
            let x = hf.origin.x + ix as f32 * hf.cell;
            let z = hf.origin.z + iz as f32 * hf.cell;
            let y = hf.origin.y + hf.sample(ix, iz);
            let n = hf.normal_at(x, z);
            m.positions.push([x, y, z]);
            m.normals.push(n.to_array());
            m.uvs.push([x / 4.2, z / 4.2]);
            m.colors.push([1.0, 1.0, 1.0, 1.0]);
        }
    }
    for iz in 0..nz - 1 {
        for ix in 0..nx - 1 {
            let a = (iz * nx + ix) as u32;
            let b = (iz * nx + ix + 1) as u32;
            let c = ((iz + 1) * nx + ix + 1) as u32;
            let d = ((iz + 1) * nx + ix) as u32;
            m.indices.extend_from_slice(&[a, d, c, a, c, b]);
        }
    }
    finish_mesh(m)
}

/// Track ribbon mesh: a terrain-conforming road surface with a rounded shoulder blending down
/// to the surrounding ground. Dense rows keep it above the terrain everywhere (no z-fighting or
/// sawtooth poke-through) while avoiding hard rectangular slab edges.
#[allow(clippy::too_many_arguments)]
fn build_blended_ribbon(
    hf: &Heightfield,
    s0: f32,
    s1: f32,
    half_width: f32,
    lat_segs: usize,
    s_step: f32,
    offset_y: f32,
    uv_tile_m: f32,
    fade_m: f32,
) -> MeshData {
    let rows = (((s1 - s0) / s_step.max(0.08)).ceil() as usize).max(2);
    let shoulder = 0.42f32.min(half_width * 0.30);
    let core = (half_width - shoulder).max(0.5);
    let mut lats: Vec<f32> = Vec::new();
    let mut weights: Vec<f32> = Vec::new();
    lats.push(-half_width);
    weights.push(0.0);
    lats.push(-half_width + shoulder * 0.5);
    weights.push(0.48);
    lats.push(-core);
    weights.push(1.0);
    for k in 1..lat_segs {
        let u = k as f32 / lat_segs as f32;
        lats.push(-core + 2.0 * core * u);
        weights.push(1.0);
    }
    lats.push(core);
    weights.push(1.0);
    lats.push(half_width - shoulder * 0.5);
    weights.push(0.48);
    lats.push(half_width);
    weights.push(0.0);
    let cols = lats.len();
    let outer_eps = 0.0045f32;
    let mut m = new_mesh();
    let fade_s = (fade_m / (s1 - s0).max(0.1)).clamp(0.005, 0.18);
    for r in 0..=rows {
        let rf = r as f32 / rows as f32;
        let s = s0 + (s1 - s0) * rf;
        let (p, t) = path_point(s);
        let right = path_right(t);
        let end_fade = ss(0.0, fade_s, rf) * ss(1.0, 1.0 - fade_s, rf);
        for c in 0..cols {
            let lat = lats[c];
            let x = p.x + right.x * lat;
            let z = p.y + right.y * lat;
            let base = if hf.contains_xz(x, z) { hf.height_at(x, z) } else { 0.0 };
            let n = if hf.contains_xz(x, z) { hf.normal_at(x, z) } else { Vec3::Y };
            let lift = outer_eps + (offset_y - outer_eps) * weights[c] * end_fade;
            m.positions.push([x, base + lift, z]);
            m.normals.push(n.to_array());
            m.uvs.push([lat / uv_tile_m.max(0.1), s / uv_tile_m.max(0.1)]);
            m.colors.push([1.0, 1.0, 1.0, 1.0]);
        }
    }
    for r in 0..rows {
        for c in 0..cols - 1 {
            let a = (r * cols + c) as u32;
            let b = a + 1;
            let d = ((r + 1) * cols + c) as u32;
            let e = d + 1;
            m.indices.extend_from_slice(&[a, b, d, b, e, d]);
        }
    }
    finish_mesh(m)
}

fn build_boulder_mesh(seed: u32) -> MeshData {
    let mut m = mk::icosphere(1.0, 3);
    let s = seed as f32;
    m.displaced(&|p, _n| {
        let p = p.normalize_or_zero();
        let broad = 0.22 * (p.x * 2.1 + s * 0.71).sin() * (p.z * 1.7 + s * 0.33).cos();
        let mid = 0.11 * (p.y * 2.5 + s * 0.57).sin() * p.x;
        let fine = 0.055 * (p.x * 4.1 - p.z * 3.8 + s * 0.19).sin() * (p.y * 3.6 + 0.7).cos();
        broad + mid + fine
    });
    m.shade_smooth();
    m
}

// ---------------------------------------------------------------------------------------------------
// Vehicle procedural meshes: sculpted beveled rally coupe from meshkit parts.

struct VehicleMeshes {
    body: MeshData,
    dark: MeshData,
    glass: MeshData,
    accent: MeshData,
    lamp: MeshData,
    brake: MeshData,
    tire: MeshData,
    rim: MeshData,
    strut: MeshData,
    spring: MeshData,
    arm: MeshData,
}

fn bevel_box_part(half: Vec3, r: f32, segs: usize, center: Vec3, rot: Quat) -> MeshData {
    let m = mk::bevel_box(half, r, segs);
    m.transformed(&Mat4::from_rotation_translation(rot, center))
}

fn push_bevel_box(target: &mut MeshData, half: Vec3, r: f32, segs: usize, center: Vec3, rot: Quat) {
    let part = bevel_box_part(half, r, segs, center, rot);
    target.merge(&part);
}

fn interp_station(stations: &[(f32, f32, f32, f32)], z: f32) -> (f32, f32, f32) {
    if z <= stations[0].0 {
        return (stations[0].1, stations[0].2, stations[0].3);
    }
    for w in stations.windows(2) {
        let (z0, a, b, c) = w[0];
        let (z1, d, e, f) = w[1];
        if z <= z1 {
            let t = ((z - z0) / (z1 - z0).max(1e-5)).clamp(0.0, 1.0);
            return (a + (d - a) * t, b + (e - b) * t, c + (f - c) * t);
        }
    }
    let l = stations[stations.len() - 1];
    (l.1, l.2, l.3)
}

const BODY_STATIONS: [(f32, f32, f32, f32); 11] = [
    (-2.04, 0.62, -0.12, 0.02),
    (-1.88, 0.70, -0.20, 0.11),
    (-1.52, 0.735, -0.25, 0.18),
    (-1.10, 0.745, -0.27, 0.22),
    (-0.55, 0.725, -0.28, 0.235),
    (0.10, 0.722, -0.28, 0.235),
    (0.75, 0.735, -0.27, 0.225),
    (1.30, 0.745, -0.25, 0.20),
    (1.72, 0.725, -0.22, 0.15),
    (1.94, 0.66, -0.16, 0.08),
    (2.04, 0.56, -0.10, 0.03),
];

const CABIN_STATIONS: [(f32, f32, f32, f32); 10] = [
    (-0.86, 0.655, 0.15, 0.22),
    (-0.68, 0.638, 0.15, 0.36),
    (-0.46, 0.612, 0.15, 0.52),
    (-0.24, 0.588, 0.15, 0.635),
    (0.02, 0.576, 0.15, 0.700),
    (0.38, 0.576, 0.15, 0.715),
    (0.70, 0.592, 0.15, 0.660),
    (0.96, 0.620, 0.15, 0.485),
    (1.22, 0.648, 0.15, 0.300),
    (1.34, 0.660, 0.15, 0.205),
];

fn superellipse_ring(z: f32, profile: &[(f32, f32, f32, f32)], theta: f32, e: f32) -> Vec3 {
    let (hw, yb, yt) = interp_station(profile, z);
    let cy = (yb + yt) * 0.5;
    let hy = (yt - yb).max(0.01) * 0.5;
    let (sa, ca) = theta.sin_cos();
    let x = hw * ca.signum() * ca.abs().powf(e);
    let y = cy + hy * sa.signum() * sa.abs().powf(e);
    Vec3::new(x, y, z)
}

fn loft_closed(
    z0: f32,
    z1: f32,
    rows: usize,
    cols: usize,
    profile: &[(f32, f32, f32, f32)],
    e: f32,
    crease_deg: f32,
    uv_scale: f32,
) -> MeshData {
    let mut positions = Vec::new();
    let mut uvs = Vec::new();
    let mut indices = Vec::new();
    for r in 0..=rows {
        let z = z0 + (z1 - z0) * r as f32 / rows as f32;
        for c in 0..cols {
            let theta = c as f32 / cols as f32 * TAU;
            let p = superellipse_ring(z, profile, theta, e);
            positions.push(p.to_array());
            uvs.push([(p.x * 0.8 + p.z * 0.25) * uv_scale, (p.y * 1.1 + p.z * 0.3) * uv_scale]);
        }
    }
    for r in 0..rows {
        for c in 0..cols {
            let c1 = (c + 1) % cols;
            let a = (r * cols + c) as u32;
            let b = (r * cols + c1) as u32;
            let d = ((r + 1) * cols + c) as u32;
            let e2 = ((r + 1) * cols + c1) as u32;
            indices.extend_from_slice(&[a, b, e2, a, e2, d]);
        }
    }
    // End caps.
    for (row, flip) in [(0usize, true), (rows, false)] {
        let z = z0 + (z1 - z0) * row as f32 / rows as f32;
        let (hw, yb, yt) = interp_station(profile, z);
        let center = positions.len() as u32;
        positions.push([0.0, (yb + yt) * 0.5, z]);
        uvs.push([0.5, 0.5]);
        let base = (row * cols) as u32;
        for c in 0..cols {
            let c1 = (c + 1) % cols;
            if flip {
                indices.extend_from_slice(&[center, base + c1 as u32, base + c as u32]);
            } else {
                indices.extend_from_slice(&[center, base + c as u32, base + c1 as u32]);
            }
        }
        let _ = hw;
    }
    let mut m = MeshData {
        positions,
        normals: Vec::new(),
        tangents: Vec::new(),
        uvs,
        colors: vec![[1.0; 4]; 0],
        indices,
    };
    m.colors.resize(m.positions.len(), [1.0; 4]);
    smooth_mesh(m, crease_deg)
}

fn cabin_surface_sample(z: f32, theta: f32) -> (Vec3, Vec3) {
    let zc = z.clamp(CABIN_STATIONS[0].0, CABIN_STATIONS[CABIN_STATIONS.len() - 1].0);
    let p = superellipse_ring(zc, &CABIN_STATIONS, theta, 0.60);
    let eps = 0.004f32;
    let zpa = (zc + eps).min(CABIN_STATIONS[CABIN_STATIONS.len() - 1].0);
    let zma = (zc - eps).max(CABIN_STATIONS[0].0);
    let da = superellipse_ring(zc, &CABIN_STATIONS, theta + eps, 0.60)
        - superellipse_ring(zc, &CABIN_STATIONS, theta - eps, 0.60);
    let dz = superellipse_ring(zpa, &CABIN_STATIONS, theta, 0.60)
        - superellipse_ring(zma, &CABIN_STATIONS, theta, 0.60);
    let mut n = da.cross(dz).normalize_or_zero();
    let (_, yb, yt) = interp_station(&CABIN_STATIONS, zc);
    let center = Vec3::new(0.0, (yb + yt) * 0.5, zc);
    if n.dot(p - center) < 0.0 {
        n = -n;
    }
    if n == Vec3::ZERO {
        n = Vec3::Y;
    }
    (p, n)
}

#[allow(clippy::too_many_arguments)]
fn push_glass_patch(m: &mut MeshData, z0: f32, z1: f32, a0: f32, a1: f32, rows: usize, cols: usize, offset: f32) {
    let mut grid = Vec::with_capacity((rows + 1) * (cols + 1));
    for r in 0..=rows {
        let z = z0 + (z1 - z0) * r as f32 / rows as f32;
        for c in 0..=cols {
            let a = a0 + (a1 - a0) * c as f32 / cols as f32;
            let (p, n) = cabin_surface_sample(z, a);
            grid.push((p + n * offset, n, z, a));
        }
    }
    let cols1 = cols + 1;
    for r in 0..rows {
        for c in 0..cols {
            let idx = [
                r * cols1 + c,
                r * cols1 + c + 1,
                (r + 1) * cols1 + c + 1,
                (r + 1) * cols1 + c,
            ];
            let ps: [Vec3; 4] = std::array::from_fn(|k| grid[idx[k]].0);
            let ns: [Vec3; 4] = std::array::from_fn(|k| grid[idx[k]].1);
            let avg_n = (ns[0] + ns[1] + ns[2] + ns[3]).normalize_or_zero();
            let geom_n = quad_normal(ps[0], ps[1], ps[2]);
            let order = if geom_n.dot(avg_n) >= 0.0 { [0usize, 1, 2, 3] } else { [0usize, 3, 2, 1] };
            let base = m.positions.len() as u32;
            for k in order {
                let (p, n, z, a) = grid[idx[k]];
                m.positions.push(p.to_array());
                m.normals.push(n.to_array());
                m.uvs.push([(a - a0) * 0.42, (z - z0) * 0.7]);
                m.colors.push([1.0; 4]);
            }
            m.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }
}

fn arch_path(center: Vec3, radius: f32, x: f32, steps: usize) -> Vec<Vec3> {
    (0..=steps)
        .map(|i| {
            let a = -0.32 + (PI + 0.64) * i as f32 / steps as f32;
            Vec3::new(x, center.y + radius * a.sin(), center.z + radius * a.cos())
        })
        .collect()
}

fn build_wheel_meshes(radius: f32, width: f32) -> (MeshData, MeshData) {
    let hw = width * 0.5;
    // Grooved rubber tire profile (radius, axial y) swept around Y then rotated onto the X axle.
    let profile: &[(f32, f32)] = &[
        (0.200 * radius / 0.34, -hw * 0.94),
        (0.238 * radius / 0.34, -hw),
        (0.292 * radius / 0.34, -hw * 0.90),
        (0.324 * radius / 0.34, -hw * 0.72),
        (radius, -hw * 0.50),
        (radius * 0.958, -hw * 0.37),
        (radius, -hw * 0.24),
        (radius * 0.958, -hw * 0.12),
        (radius, 0.0),
        (radius * 0.958, hw * 0.12),
        (radius, hw * 0.24),
        (radius * 0.958, hw * 0.37),
        (radius, hw * 0.50),
        (0.324 * radius / 0.34, hw * 0.72),
        (0.292 * radius / 0.34, hw * 0.90),
        (0.238 * radius / 0.34, hw),
        (0.200 * radius / 0.34, hw * 0.94),
    ];
    let mut tire = mk::lathe(profile, 48, true, 34.0);
    let rot_x = Mat4::from_rotation_z(FRAC_PI_2);
    tire = tire.transformed(&rot_x);
    if tire.signed_volume() < 0.0 {
        tire.flip_winding();
    }
    tire = finish_mesh(tire);

    // 5-spoke brushed-aluminum rim with barrel, hub, spokes and lip rings on both faces.
    let mut rim = MeshData::default();
    let barrel = mk::tube(radius * 0.61, radius * 0.535, width * 0.76, 32, 0.012).transformed(&rot_x);
    rim.merge(&barrel);
    let hub = mk::cylinder(radius * 0.175, width * 0.80, 20, 0.012).transformed(&rot_x);
    rim.merge(&hub);
    for face in [-1.0f32, 1.0] {
        let lip = mk::torus(radius * 0.60, radius * 0.032, 32, 8).transformed(
            &(Mat4::from_translation(Vec3::new(face * width * 0.36, 0.0, 0.0)) * rot_x),
        );
        rim.merge(&lip);
        for k in 0..5 {
            let ang = k as f32 / 5.0 * TAU;
            let center_r = radius * 0.395;
            let center = Vec3::new(face * width * 0.32, center_r * ang.cos(), center_r * ang.sin());
            let rot = Quat::from_rotation_x(ang);
            let spoke = bevel_box_part(
                Vec3::new(width * 0.055, radius * 0.235, radius * 0.085),
                0.010,
                2,
                center,
                rot,
            );
            rim.merge(&spoke);
        }
        let cap = bevel_box_part(
            Vec3::new(width * 0.035, radius * 0.075, radius * 0.075),
            0.012,
            2,
            Vec3::new(face * width * 0.43, 0.0, 0.0),
            Quat::IDENTITY,
        );
        rim.merge(&cap);
    }
    rim = finish_mesh(rim);
    (tire, rim)
}

fn unit_strut_mesh(radius: f32, bevel: f32) -> MeshData {
    let m = mk::cylinder(radius, 1.0, 10, bevel).transformed(&Mat4::from_translation(Vec3::new(0.0, 0.5, 0.0)));
    finish_mesh(m)
}

fn unit_spring_mesh() -> MeshData {
    let mut m = MeshData::default();
    for k in 0..7 {
        let y = 0.10 + 0.80 * k as f32 / 6.0;
        let ring = mk::torus(0.055, 0.012, 14, 6).transformed(&Mat4::from_translation(Vec3::new(0.0, y, 0.0)));
        m.merge(&ring);
    }
    finish_mesh(m)
}

fn build_vehicle_meshes(desc: &VehicleDesc) -> VehicleMeshes {
    let w = [1.0f32; 4];
    let mut body = new_mesh();
    let mut dark = new_mesh();
    let mut glass = new_mesh();
    let mut accent = new_mesh();
    let mut lamp = new_mesh();
    let mut brake = new_mesh();

    // Sleek rounded lower body shell.
    let mut shell = loft_closed(-2.04, 2.04, 26, 28, &BODY_STATIONS, 0.58, 52.0, 0.85);
    shell.fill_color(w);
    body.merge(&shell);

    // Rounded cabin canopy and clean tinted glass (windshield, rear, side windows, roof strip).
    let mut cabin = loft_closed(-0.86, 1.34, 26, 28, &CABIN_STATIONS, 0.60, 48.0, 0.85);
    cabin.fill_color(w);
    body.merge(&cabin);
    push_glass_patch(&mut glass, -0.705, -0.285, 0.62, PI - 0.62, 8, 10, 0.011);
    push_glass_patch(&mut glass, 0.775, 1.185, 0.62, PI - 0.62, 8, 10, 0.011);
    push_glass_patch(&mut glass, -0.43, 0.70, -0.50, 0.46, 8, 6, 0.011);
    push_glass_patch(&mut glass, -0.43, 0.70, PI - 0.46, PI + 0.50, 8, 6, 0.011);
    // Slim painted B-pillar over the side glass.
    for side in [-1.0f32, 1.0] {
        let x = side * 0.592;
        push_bevel_box(
            &mut body,
            Vec3::new(0.014, 0.185, 0.035),
            0.010,
            2,
            Vec3::new(x, 0.435, 0.135),
            Quat::from_rotation_z(side * 0.13),
        );
    }

    // Roof scoop, hood vents and rally spoiler wing.
    push_bevel_box(&mut dark, Vec3::new(0.135, 0.045, 0.22), 0.032, 2, Vec3::new(0.0, 0.742, 0.19), Quat::IDENTITY);
    for side in [-1.0f32, 1.0] {
        push_bevel_box(
            &mut dark,
            Vec3::new(0.16, 0.012, 0.055),
            0.010,
            2,
            Vec3::new(side * 0.29, 0.226, -1.30),
            Quat::from_rotation_x(-0.04),
        );
        push_bevel_box(
            &mut dark,
            Vec3::new(0.035, 0.16, 0.035),
            0.012,
            2,
            Vec3::new(side * 0.46, 0.50, 1.08),
            Quat::from_rotation_x(0.22),
        );
        push_bevel_box(
            &mut dark,
            Vec3::new(0.022, 0.075, 0.20),
            0.012,
            2,
            Vec3::new(side * 0.735, 0.705, 1.12),
            Quat::IDENTITY,
        );
    }
    push_bevel_box(&mut body, Vec3::new(0.70, 0.030, 0.19), 0.022, 2, Vec3::new(0.0, 0.705, 1.12), Quat::from_rotation_x(-0.10));

    // Bumpers, splitter, diffuser, side skirts and mud flaps.
    push_bevel_box(&mut dark, Vec3::new(0.66, 0.026, 0.16), 0.018, 2, Vec3::new(0.0, -0.235, -1.94), Quat::IDENTITY);
    push_bevel_box(&mut dark, Vec3::new(0.59, 0.036, 0.14), 0.018, 2, Vec3::new(0.0, -0.205, 1.96), Quat::IDENTITY);
    for side in [-1.0f32, 1.0] {
        push_bevel_box(&mut dark, Vec3::new(0.032, 0.045, 0.96), 0.016, 2, Vec3::new(side * 0.735, -0.215, 0.02), Quat::IDENTITY);
        for k in -1..=1 {
            push_bevel_box(
                &mut dark,
                Vec3::new(0.016, 0.07, 0.10),
                0.010,
                2,
                Vec3::new(side * 0.33 + k as f32 * 0.28, -0.245, 1.985),
                Quat::from_rotation_x(-0.25),
            );
        }
        for wheel in desc.wheels.iter() {
            if (wheel.attach.x > 0.0) != (side > 0.0) {
                continue;
            }
            let z = wheel.attach.z + 0.46;
            push_bevel_box(
                &mut dark,
                Vec3::new(0.13, 0.105, 0.022),
                0.012,
                2,
                Vec3::new(side * 0.80, -0.385, z),
                Quat::from_rotation_x(-0.12),
            );
        }
    }
    // Front grille intake + rear exhaust tips.
    push_bevel_box(&mut dark, Vec3::new(0.36, 0.065, 0.030), 0.020, 2, Vec3::new(0.0, 0.015, -2.035), Quat::IDENTITY);
    for side in [-1.0f32, 1.0] {
        let exhaust = mk::cylinder(0.045, 0.16, 14, 0.010)
            .transformed(&Mat4::from_translation(Vec3::new(side * 0.36, -0.225, 2.03)));
        dark.merge(&exhaust);
    }

    // Rounded wheel arches: raised painted widebody rally flares + dark inner liner sized for full bump travel.
    let wheel_center_y = -0.270f32;
    for wheel in desc.wheels.iter() {
        let side = if wheel.attach.x < 0.0 { -1.0f32 } else { 1.0f32 };
        let center = Vec3::new(side * 0.785, wheel_center_y, wheel.attach.z);
        let path = arch_path(center, 0.420, side * 0.790, 18);
        let flare = mk::pipe(&path, 0.058, 8, 0.25);
        body.merge(&flare);
        let liner_path = arch_path(center, 0.388, side * 0.755, 16);
        let liner = mk::pipe(&liner_path, 0.036, 8, 0.22);
        dark.merge(&liner);
    }

    // Two-tone rally livery: hood/roof accent stripes and side sill stripe.
    push_bevel_box(&mut accent, Vec3::new(0.135, 0.008, 0.50), 0.006, 1, Vec3::new(0.0, 0.232, -1.26), Quat::from_rotation_x(-0.035));
    for side in [-1.0f32, 1.0] {
        push_bevel_box(
            &mut accent,
            Vec3::new(0.045, 0.008, 0.49),
            0.006,
            1,
            Vec3::new(side * 0.36, 0.225, -1.27),
            Quat::from_rotation_x(-0.035),
        );
        push_bevel_box(
            &mut accent,
            Vec3::new(0.008, 0.032, 0.82),
            0.006,
            1,
            Vec3::new(side * 0.728, 0.055, -0.05),
            Quat::IDENTITY,
        );
    }
    push_bevel_box(&mut accent, Vec3::new(0.13, 0.007, 0.32), 0.005, 1, Vec3::new(0.0, 0.716, 0.28), Quat::IDENTITY);

    // Front headlights with wraparound corner DRL strips + roof rally lamp pod.
    for side in [-1.0f32, 1.0] {
        push_bevel_box(
            &mut lamp,
            Vec3::new(0.16, 0.060, 0.030),
            0.016,
            2,
            Vec3::new(side * 0.49, 0.085, -1.995),
            Quat::from_rotation_y(side * -0.16),
        );
        push_bevel_box(
            &mut lamp,
            Vec3::new(0.016, 0.045, 0.20),
            0.010,
            2,
            Vec3::new(side * 0.715, 0.090, -1.66),
            Quat::from_rotation_y(side * -0.22),
        );
    }
    push_bevel_box(&mut dark, Vec3::new(0.50, 0.035, 0.055), 0.014, 2, Vec3::new(0.0, 0.735, -0.24), Quat::from_rotation_x(0.16));
    for x in [-0.36f32, -0.12, 0.12, 0.36] {
        let pod = mk::cylinder(0.062, 0.075, 14, 0.012)
            .transformed(&(Mat4::from_translation(Vec3::new(x, 0.775, -0.245)) * Mat4::from_rotation_x(FRAC_PI_2)));
        lamp.merge(&pod);
        push_bevel_box(
            &mut lamp,
            Vec3::new(0.045, 0.045, 0.018),
            0.012,
            2,
            Vec3::new(x, 0.775, -0.286),
            Quat::IDENTITY,
        );
    }

    // Rear brake/tail lamps: flush full-width light bar + contoured corner wrap + spoiler high-mount strip.
    push_bevel_box(&mut brake, Vec3::new(0.42, 0.030, 0.022), 0.010, 2, Vec3::new(0.0, 0.105, 1.985), Quat::IDENTITY);
    for side in [-1.0f32, 1.0] {
        push_bevel_box(
            &mut brake,
            Vec3::new(0.115, 0.050, 0.026),
            0.012,
            2,
            Vec3::new(side * 0.470, 0.105, 1.965),
            Quat::from_rotation_y(side * 0.12),
        );
        push_bevel_box(
            &mut brake,
            Vec3::new(0.018, 0.038, 0.12),
            0.008,
            2,
            Vec3::new(side * 0.605, 0.105, 1.865),
            Quat::from_rotation_y(side * 0.24),
        );
    }
    push_bevel_box(&mut brake, Vec3::new(0.34, 0.018, 0.018), 0.008, 2, Vec3::new(0.0, 0.675, 1.24), Quat::IDENTITY);

    let radius = desc.wheels[0].radius;
    let width = desc.wheels[0].width;
    let (tire, rim) = build_wheel_meshes(radius, width);
    let strut = unit_strut_mesh(0.034, 0.008);
    let spring = unit_spring_mesh();
    let arm = unit_strut_mesh(0.018, 0.004);

    VehicleMeshes {
        body: finish_mesh(body),
        dark: finish_mesh(dark),
        glass: finish_mesh(glass),
        accent: finish_mesh(accent),
        lamp: finish_mesh(lamp),
        brake: finish_mesh(brake),
        tire,
        rim,
        strut,
        spring,
        arm,
    }
}

// ---------------------------------------------------------------------------------------------------
// Dust particles.

#[derive(Clone, Copy)]
struct Dust {
    pos: Vec3,
    vel: Vec3,
    age: f32,
    life: f32,
    size: f32,
    seed: u32,
}

fn hash01(a: u32, b: u32) -> f32 {
    let mut x = a.wrapping_mul(747796405).wrapping_add(b.wrapping_mul(2891336453));
    x ^= x >> 15;
    x = x.wrapping_mul(2246822519);
    x ^= x >> 13;
    (x & 0xffff) as f32 / 65535.0
}

fn step_dust(dust: &mut Vec<Dust>, vehicle: &Vehicle, tick: u32, dt: f32) {
    for d in dust.iter_mut() {
        d.age += dt;
        d.pos += d.vel * dt;
        d.vel *= (-dt * 1.55).exp();
        d.vel.y += 0.22 * dt;
    }
    dust.retain(|d| d.age < d.life);

    let events = vehicle.skid_events();
    let mut spawned = 0usize;
    for (i, ev) in events.iter().enumerate() {
        if ev.intensity < 0.24 || spawned >= 3 {
            continue;
        }
        if dust.len() >= 170 {
            continue;
        }
        let r1 = hash01(tick * 31 + i as u32, 11);
        let r2 = hash01(tick * 17 + i as u32, 23);
        let r3 = hash01(tick * 13 + i as u32, 37);
        let count = if ev.intensity > 0.78 { 2 } else { 1 };
        for k in 0..count {
            if dust.len() >= 170 {
                break;
            }
            let q = k as f32 * 0.5 + 0.25;
            dust.push(Dust {
                pos: ev.pos
                    + Vec3::new(
                        (r1 - 0.5) * 0.5 + (q - 0.5) * 0.4,
                        0.07 + r3 * 0.12,
                        (r2 - 0.5) * 0.5,
                    ),
                vel: Vec3::new((r1 - 0.5) * 2.0, 0.80 + r3 * 1.05 + ev.intensity * 0.45, (r2 - 0.5) * 2.0)
                    - vehicle.velocity * (0.10 + 0.04 * ev.intensity),
                age: 0.0,
                life: 0.58 + r3 * 0.68,
                size: 0.40 + ev.intensity * 0.62,
                seed: tick * 97 + i as u32 * 7 + k,
            });
            spawned += 1;
        }
    }
    if vehicle.landing_impact > 1.2 {
        let burst = ((vehicle.landing_impact * 1.4) as usize).clamp(6, 18);
        for k in 0..burst {
            if dust.len() >= 220 {
                break;
            }
            let r1 = hash01(tick * 7 + k as u32, 3);
            let r2 = hash01(tick * 5 + k as u32, 19);
            let ang = k as f32 / burst as f32 * TAU + r1;
            let center = vehicle.pose_pos - Vec3::Y * 0.38;
            dust.push(Dust {
                pos: center + Vec3::new(ang.cos() * 0.85, 0.04, ang.sin() * 0.85),
                vel: Vec3::new(ang.cos() * (1.4 + r1 * 1.4), 0.75 + r2 * 1.5, ang.sin() * (1.4 + r2 * 1.4))
                    - vehicle.velocity * 0.12,
                age: 0.0,
                life: 0.70 + r2 * 0.72,
                size: 0.54 + r1 * 0.55 + vehicle.landing_impact * 0.025,
                seed: tick * 53 + k as u32,
            });
        }
    }
}

fn dust_sprites(dust: &[Dust]) -> Vec<ParticleSprite> {
    let mut out = Vec::with_capacity(dust.len());
    for d in dust {
        let f = (d.age / d.life.max(0.01)).clamp(0.0, 1.0);
        let fade = (1.0 - f).powf(1.35);
        let mut p = ParticleSprite::new(
            d.pos,
            d.size * (0.72 + 0.95 * f),
            [0.64, 0.53, 0.39, 0.46 * fade],
            ParticleKind::Smoke,
        );
        p.shape = 0;
        p.rotation = (d.seed as f32) * 0.37;
        p.softness = 2.6;
        p.lit = true;
        p.age = f;
        p.seed = d.seed;
        p.density = 0.40;
        out.push(p);
    }
    out
}

// ---------------------------------------------------------------------------------------------------
// Snapshots & rendering.

#[derive(Clone)]
struct Snap {
    tick: u32,
    time: f32,
    chassis_pos: Vec3,
    chassis_rot: Quat,
    velocity: Vec3,
    wheel_poses: [(Vec3, Quat); WHEEL_COUNT],
    grounded: [bool; WHEEL_COUNT],
    speed_kmh: f32,
    s: f32,
    body_slip_deg: f32,
    max_compression: f32,
    max_bump: f32,
    camera: Camera,
    particles: Vec<ParticleSprite>,
    brake_level: f32,
    stamps: [GroundTrackStamp; WHEEL_COUNT],
}

struct Materials {
    ground: MaterialId,
    asphalt: MaterialId,
    cobble: MaterialId,
    dirt: MaterialId,
    sand: MaterialId,
    concrete: MaterialId,
    stone: MaterialId,
    iron: MaterialId,
    white: MaterialId,
    body: MaterialId,
    body_dark: MaterialId,
    glass: MaterialId,
    accent: MaterialId,
    lamp: MaterialId,
    brake: MaterialId,
    tire: MaterialId,
    rim: MaterialId,
    beacon: MaterialId,
}

fn make_mat(
    renderer: &mut Renderer,
    set: &nocturne_procgen::texgen::TextureSet,
    base_color: [f32; 4],
    uv_scale: f32,
    triplanar: bool,
    roughness: f32,
    metallic: f32,
    detail: f32,
    emissive: [f32; 3],
) -> MaterialId {
    let mut d = MaterialDesc::standard(&set.albedo, &set.normal, &set.orm);
    d.base_color = base_color;
    d.uv_scale = uv_scale;
    d.triplanar = triplanar;
    d.roughness = roughness;
    d.metallic = metallic;
    d.detail_scale = 6.0;
    d.detail_strength = detail;
    d.emissive = emissive;
    renderer.create_material(&d)
}

fn solid_tex_set(albedo: [u8; 4], rough: u8, metal: u8, ao: u8) -> TextureSet {
    TextureSet {
        albedo: TextureData::solid(32, 32, TextureKind::Srgb, albedo),
        normal: TextureData::solid(32, 32, TextureKind::Linear, [128, 128, 255, 255]),
        orm: TextureData::solid(32, 32, TextureKind::Linear, [ao, rough, metal, 255]),
    }
}

fn create_materials(renderer: &mut Renderer) -> Materials {
    let sz = 512usize;
    let asphalt_set = materials::asphalt(sz, 101);
    let cobble_set = materials::cobblestones(sz, 102);
    let sand_set = materials::sand_ripples(sz, 103);
    let mud_set = materials::cracked_mud(sz, 104);
    let stone_set = materials::dry_stone_wall(sz, 105);
    let iron_set = materials::forged_iron(sz, 106);
    let alu_set = materials::brushed_aluminum(sz, 107);
    let concrete_set = materials::board_concrete(sz, 108);

    let ground = make_mat(renderer, &sand_set, [0.96, 0.83, 0.65, 1.0], 0.22, true, 1.0, 1.0, 0.32, [0.0; 3]);
    let asphalt = make_mat(renderer, &asphalt_set, [0.72, 0.73, 0.76, 1.0], 1.0, false, 0.92, 0.0, 0.06, [0.0; 3]);
    let cobble = make_mat(renderer, &cobble_set, [0.98, 0.96, 0.92, 1.0], 1.0, false, 1.0, 1.0, 0.35, [0.0; 3]);
    let dirt = make_mat(renderer, &mud_set, [0.96, 0.82, 0.66, 1.0], 1.0, false, 1.0, 1.0, 0.35, [0.0; 3]);
    let sand = make_mat(renderer, &sand_set, [1.06, 0.92, 0.72, 1.0], 1.0, false, 1.0, 1.0, 0.30, [0.0; 3]);
    let concrete = make_mat(renderer, &concrete_set, [0.95, 0.92, 0.87, 1.0], 1.0, false, 0.92, 0.0, 0.12, [0.0; 3]);
    let stone = make_mat(renderer, &stone_set, [0.84, 0.74, 0.61, 1.0], 0.55, true, 1.0, 1.0, 0.30, [0.0; 3]);
    let iron = make_mat(renderer, &iron_set, [0.56, 0.58, 0.62, 1.0], 1.0, true, 1.0, 1.0, 0.35, [0.0; 3]);
    let white = make_mat(renderer, &concrete_set, [1.30, 1.27, 1.20, 1.0], 1.0, false, 0.9, 0.0, 0.15, [0.0; 3]);
    let paint_set = solid_tex_set([255, 255, 255, 255], 118, 200, 255);
    let paint_dark_set = solid_tex_set([255, 255, 255, 255], 205, 55, 255);
    let paint_glass_set = solid_tex_set([255, 255, 255, 255], 34, 225, 255);
    let paint_accent_set = solid_tex_set([255, 255, 255, 255], 140, 65, 255);
    let body = make_mat(renderer, &paint_set, [0.055, 0.24, 0.72, 1.0], 1.0, false, 0.96, 0.95, 0.0, [0.0; 3]);
    let body_dark = make_mat(renderer, &paint_dark_set, [0.035, 0.038, 0.045, 1.0], 1.0, false, 0.9, 0.8, 0.0, [0.0; 3]);
    let glass = make_mat(renderer, &paint_glass_set, [0.03, 0.05, 0.085, 1.0], 1.0, false, 0.85, 0.96, 0.0, [0.0; 3]);
    let accent = make_mat(renderer, &paint_accent_set, [0.98, 0.36, 0.055, 1.0], 1.0, false, 0.95, 0.85, 0.0, [0.0; 3]);
    let lamp = make_mat(renderer, &paint_set, [1.0, 0.95, 0.82, 1.0], 1.0, false, 0.7, 0.3, 0.0, [9.0, 7.4, 4.8]);
    let brake = make_mat(renderer, &paint_set, [0.52, 0.005, 0.003, 1.0], 1.0, false, 0.5, 0.15, 0.0, [4.2, 0.028, 0.012]);
    let rubber_set = solid_tex_set([255, 255, 255, 255], 235, 0, 255);
    let tire = make_mat(renderer, &rubber_set, [0.032, 0.033, 0.038, 1.0], 1.0, false, 1.0, 0.0, 0.0, [0.0; 3]);
    let rim = make_mat(renderer, &alu_set, [0.93, 0.94, 0.96, 1.0], 1.0, false, 0.62, 0.92, 0.15, [0.0; 3]);
    let beacon = make_mat(renderer, &iron_set, [1.0, 0.6, 0.25, 1.0], 1.0, false, 0.5, 0.2, 0.0, [6.0, 2.2, 0.55]);

    Materials { ground, asphalt, cobble, dirt, sand, concrete, stone, iron, white, body, body_dark, glass, accent, lamp, brake, tire, rim, beacon }
}

struct SceneIds {
    veh_ids: VehiclePartIds,
    vehicle_materials: [MaterialId; 8],
    arm_material: MaterialId,
    spring_material: MaterialId,
    wheel_attach: [Vec3; WHEEL_COUNT],
    static_instances: Vec<MeshInstance>,
    static_lights: Vec<Light>,
}

struct VehiclePartIds {
    body: MeshId,
    dark: MeshId,
    glass: MeshId,
    accent: MeshId,
    lamp: MeshId,
    brake: MeshId,
    tire: MeshId,
    rim: MeshId,
    strut: MeshId,
    spring: MeshId,
    arm: MeshId,
}

fn unit_cube_mesh() -> MeshData {
    let mut m = new_mesh();
    let cube = mk::bevel_box(Vec3::splat(0.5), 0.0, 1);
    m.merge(&cube);
    finish_mesh(m)
}

fn build_track_meshes(ground: &Ground) -> Vec<(MeshData, usize)> {
    // Material slot indices resolved by caller.
    let hf = &ground.hf;
    let terrain = build_terrain_mesh(hf);
    let cobble = build_blended_ribbon(hf, -2.2, 4.6, 4.75, 10, 0.4, 0.024, 2.0, 1.2);
    let asphalt_launch = build_blended_ribbon(hf, 4.6, MOGUL_START_S + 0.3, 4.65, 10, 0.4, 0.022, 3.0, 1.2);
    let dirt = build_blended_ribbon(hf, MOGUL_START_S + 0.3, MOGUL_END_S + 0.3, 4.75, 12, 0.3, 0.026, 2.6, 1.2);
    let asphalt_bend = build_blended_ribbon(hf, MOGUL_END_S + 0.3, ARC_START_S + 4.2, 4.70, 10, 0.4, 0.022, 3.0, 1.2);
    let sand_bend = build_blended_ribbon(hf, ARC_START_S + 4.2, RAMP_START_S - 3.5, 5.35, 16, 0.35, 0.026, 3.2, 2.2);
    let asphalt_runup = build_blended_ribbon(hf, RAMP_START_S - 3.5, RAMP_START_S, 4.70, 10, 0.35, 0.022, 3.0, 0.8);
    let ramp = build_blended_ribbon(hf, RAMP_START_S, RAMP_END_S - 0.02, 4.55, 10, 0.26, 0.026, 2.6, 0.25);
    let landing = build_blended_ribbon(hf, RAMP_END_S, ARC_END_S + 108.0, 5.55, 18, 0.32, 0.026, 3.2, 1.4);
    vec![
        (terrain, 0),       // ground
        (cobble, 1),        // cobble
        (asphalt_launch, 2),// asphalt
        (dirt, 3),          // dirt
        (asphalt_bend, 2),  // asphalt
        (sand_bend, 4),     // sand
        (asphalt_runup, 2), // asphalt
        (ramp, 5),          // concrete
        (landing, 4),       // sand
    ]
}

fn build_grid_mesh(ground: &Ground) -> MeshData {
    let mut m = new_mesh();
    let y = ground.height(0.0, 0.0) + 0.034;
    for k in 0..8 {
        let x = -3.75 + k as f32 * 1.07;
        let z = if k % 2 == 0 { -3.85 } else { -4.15 };
        push_bevel_box(&mut m, Vec3::new(0.42, 0.012, 0.13), 0.006, 1, Vec3::new(x, y, z), Quat::IDENTITY);
        push_bevel_box(&mut m, Vec3::new(0.42, 0.012, 0.09), 0.006, 1, Vec3::new(x, y, 3.05), Quat::IDENTITY);
    }
    for x in [-3.8f32, 0.0, 3.8] {
        push_bevel_box(&mut m, Vec3::new(0.055, 0.012, 3.2), 0.006, 1, Vec3::new(x, y, -0.5), Quat::IDENTITY);
    }
    for z in [-1.9f32, 0.9] {
        push_bevel_box(&mut m, Vec3::new(3.8, 0.012, 0.055), 0.006, 1, Vec3::new(0.0, y, z), Quat::IDENTITY);
    }
    finish_mesh(m)
}

fn build_gantry_mesh(ground: &Ground) -> MeshData {
    let mut m = new_mesh();
    let base_y = ground.height(0.0, 4.2);
    let post_h = 4.3f32;
    for x in [-5.3f32, 5.3] {
        push_bevel_box(&mut m, Vec3::new(0.15, post_h * 0.5, 0.15), 0.05, 2, Vec3::new(x, base_y + post_h * 0.5, 4.2), Quat::IDENTITY);
        push_bevel_box(&mut m, Vec3::new(0.34, 0.15, 0.34), 0.05, 2, Vec3::new(x, base_y + 0.15, 4.2), Quat::IDENTITY);
    }
    push_bevel_box(&mut m, Vec3::new(5.45, 0.15, 0.15), 0.05, 2, Vec3::new(0.0, base_y + post_h, 4.2), Quat::IDENTITY);
    push_bevel_box(&mut m, Vec3::new(4.7, 0.37, 0.055), 0.025, 2, Vec3::new(0.0, base_y + post_h - 0.56, 4.2), Quat::IDENTITY);
    finish_mesh(m)
}

fn build_ramp_curbs(ground: &Ground) -> MeshData {
    let mut m = new_mesh();
    let steps = 12usize;
    for side in [-1.0f32, 1.0] {
        for k in 0..steps {
            let s = RAMP_START_S + (RAMP_END_S - RAMP_START_S) * k as f32 / steps as f32;
            let (p, t) = path_point(s + 0.2);
            let right = path_right(t);
            let lat = side * 4.68;
            let x = p.x + right.x * lat;
            let z = p.y + right.y * lat;
            let y = ground.height(x, z);
            let yaw = t.x.atan2(-t.y);
            push_bevel_box(
                &mut m,
                Vec3::new(0.16, 0.17, 0.42),
                0.03,
                2,
                Vec3::new(x, y + 0.13, z),
                Quat::from_rotation_y(yaw),
            );
        }
    }
    finish_mesh(m)
}

// ---------------------------------------------------------------------------------------------------
// Rendering a snapshot.

fn strut_transform(a: Vec3, b: Vec3, thickness: f32) -> Mat4 {
    let d = b - a;
    let len = d.length().max(1e-3);
    let axis = if d.length_squared() > 1e-8 { d / len } else { Vec3::Y };
    let rot = Quat::from_rotation_arc(Vec3::Y, axis);
    Mat4::from_scale_rotation_translation(Vec3::new(thickness, len, thickness), rot, a)
}

#[allow(clippy::too_many_arguments)]
fn render_frame(
    renderer: &mut Renderer,
    scene: &SceneIds,
    snap: &Snap,
    camera_override: Option<Camera>,
    env: &Environment,
    ui: &UiDrawList,
) -> Vec<u8> {
    let camera = camera_override.unwrap_or(snap.camera);
    let mut instances = scene.static_instances.clone();
    let chassis = Mat4::from_rotation_translation(snap.chassis_rot, snap.chassis_pos);
    for (mesh, material, emissive) in [
        (scene.veh_ids.body, scene.vehicle_materials[0], 1.0),
        (scene.veh_ids.dark, scene.vehicle_materials[1], 1.0),
        (scene.veh_ids.glass, scene.vehicle_materials[2], 1.0),
        (scene.veh_ids.accent, scene.vehicle_materials[3], 1.0),
        (scene.veh_ids.lamp, scene.vehicle_materials[4], 1.0),
        (scene.veh_ids.brake, scene.vehicle_materials[5], 1.0),
    ] {
        let mut inst = MeshInstance::new(mesh, material, chassis);
        inst.emissive = if mesh == scene.veh_ids.brake {
            // Dynamic glowing red brake lights: bright under braking/handbrake, dim tail glow otherwise.
            0.055 + 0.945 * snap.brake_level.clamp(0.0, 1.0)
        } else {
            emissive
        };
        instances.push(inst);
    }
    for i in 0..WHEEL_COUNT {
        let (pos, rot) = snap.wheel_poses[i];
        let xf = Mat4::from_rotation_translation(rot, pos);
        instances.push(MeshInstance::new(scene.veh_ids.tire, scene.vehicle_materials[6], xf));
        instances.push(MeshInstance::new(scene.veh_ids.rim, scene.vehicle_materials[7], xf));
    }

    // Visible coilover struts, orange springs and lower control arms / half-shafts.
    let chassis_right = snap.chassis_rot * Vec3::X;
    for i in 0..WHEEL_COUNT {
        let w = scene.wheel_attach[i];
        let hp = snap.chassis_pos + snap.chassis_rot * w;
        let hub = snap.wheel_poses[i].0;
        let strut_xf = strut_transform(hp, hub, 1.0);
        instances.push(MeshInstance::new(scene.veh_ids.strut, scene.arm_material, strut_xf));
        let spring_a = hp.lerp(hub, 0.22);
        let spring_b = hp.lerp(hub, 0.98);
        let spring_len = (spring_b - spring_a).length();
        if spring_len > 0.03 {
            let dir = (spring_b - spring_a) / spring_len;
            let rot = Quat::from_rotation_arc(Vec3::Y, dir);
            let spring_xf = Mat4::from_scale_rotation_translation(Vec3::new(1.0, 1.0, 1.0), rot, spring_a);
            // Stretch the coil stack along local Y to the strut length.
            let stretch = Mat4::from_scale(Vec3::new(1.0, spring_len.max(0.08), 1.0));
            instances.push(MeshInstance::new(scene.veh_ids.spring, scene.spring_material, spring_xf * stretch));
        }
        let side = if w.x < 0.0 { -1.0f32 } else { 1.0f32 };
        let hub_inner = hub - chassis_right * (side * 0.09);
        for dz in [-0.30f32, 0.30] {
            let mount = snap.chassis_pos + snap.chassis_rot * Vec3::new(side * 0.34, -0.19, w.z + dz);
            instances.push(MeshInstance::new(scene.veh_ids.arm, scene.arm_material, strut_transform(mount, hub_inner, 0.85)));
        }
        let axle_mount = snap.chassis_pos + snap.chassis_rot * Vec3::new(side * 0.08, -0.24, w.z);
        instances.push(MeshInstance::new(scene.veh_ids.arm, scene.arm_material, strut_transform(axle_mount, hub_inner, 1.05)));
    }

    // Dynamic lights: warm headlight spots, roof light bar spill and red brake glow.
    let mut lights = scene.static_lights.clone();
    let fwd = snap.chassis_rot * Vec3::NEG_Z;
    let up = snap.chassis_rot * Vec3::Y;
    let head_pos = snap.chassis_pos + fwd * 2.05 + up * 0.12;
    let head_dir = (fwd + Vec3::new(0.0, -0.11, 0.0)).normalize_or_zero();
    lights.push(Light::spot(head_pos, head_dir, 0.24, 0.68, [1.0, 0.88, 0.67], 28.0, 26.0));
    let roof_pos = snap.chassis_pos + fwd * 0.32 + up * 0.78;
    let roof_dir = (fwd + Vec3::new(0.0, -0.16, 0.0)).normalize_or_zero();
    lights.push(Light::spot(roof_pos, roof_dir, 0.30, 0.80, [1.0, 0.90, 0.72], 22.0, 24.0));
    let brake = snap.brake_level.clamp(0.0, 1.0);
    if brake > 0.03 {
        let brake_pos = snap.chassis_pos - fwd * 2.28 + up * 0.12;
        lights.push(Light::point(brake_pos, [1.0, 0.055, 0.025], 9.5 * brake, 7.5));
    }

    let mut frame = RenderFrame::new(camera, *env);
    frame.time = snap.time;
    frame.dt = 1.0 / 30.0;
    frame.instances = &instances;
    frame.lights = &lights;
    frame.particles = &snap.particles;
    frame.ui = ui;
    renderer.render_to_rgba8(&frame)
}

// ---------------------------------------------------------------------------------------------------
// Output helpers.

fn save_png(path: &str, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    if rgba.len() < (width * height * 4) as usize {
        return Err(format!("pixel buffer too short for {width}x{height}: {}", rgba.len()));
    }
    let file = File::create(path).map_err(|e| format!("create {path}: {e}"))?;
    let w = BufWriter::new(file);
    let mut enc = png::Encoder::new(w, width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    writer
        .write_image_data(&rgba[..(width * height * 4) as usize])
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("[vehicle_showcase] error: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let out_dir = "/data/nocturne-scratch/w6-3b";
    fs::create_dir_all(out_dir).map_err(|e| format!("create out dir: {e}"))?;

    // ---- Build proving-ground heightfield + physics world ----
    let ground = Ground::build();
    let hf = ground.hf.clone();
    let mut world = nocturne_physics::PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    world.set_heightfield(hf.clone(), SurfaceKind::Concrete);
    // Static curb boxes for the stage-2 curb strike.
    for &s in &CURB_S {
        let curb = nocturne_core::Obb::axis_aligned(Vec3::new(0.0, 0.07, -s), Vec3::new(4.55, 0.07, 0.19));
        world.add_static(curb, SurfaceKind::Concrete, 0);
    }
    let desc = VehicleDesc::rally_coupe();
    let spawn_pos = Vec3::new(0.0, desc.ride_height() + ground.height(0.0, 0.0), 0.0);
    let mut vehicle = Vehicle::spawn(&mut world, desc, spawn_pos, Quat::IDENTITY);
    let probe = StaticProbe::from_geometry(Vec::new(), Some(hf.clone()));
    let mut rig = VehicleCameraRig::new(0x5633_0001);

    // ---- Scripted 15-second, 5-stage driving run (900 ticks @ 60 Hz) ----
    let mut snaps: Vec<Snap> = Vec::with_capacity(TOTAL_TICKS as usize);
    let mut dust: Vec<Dust> = Vec::new();
    let mut physics_time = 0.0f64;
    let mut max_physics_ms = 0.0f64;
    let mut top_speed = 0.0f32;
    let mut max_slip = 0.0f32;
    let mut air_time_ramp = 0.0f32;
    let mut was_air_ramp = false;
    let mut landed_brake_done = false;
    let mut max_landing_impact = 0.0f32;
    let mut max_bump_stop = 0.0f32;
    let debug = std::env::var_os("VEHICLE_SHOWCASE_DEBUG").is_some();

    rig.update(&vehicle, Some(&probe), 0.0);

    let mut hb_timer = 0.0f32;
    let mut hb_triggered = false;
    let mut hb_count = 0u32;
    let mut next_hb_s = ARC_START_S + 0.4;
    let mut landing_brake_timer = 0.0f32;
    let mut current_surface = SurfaceKind::Concrete;
    let mut stop_tick: Option<u32> = None;
    let mut reverse_tick: Option<u32> = None;

    for tick in 0..TOTAL_TICKS {
        let pos = vehicle.pose_pos;
        let (s, lateral, _) = project_path(pos.x, pos.z);
        let fwd_pre = vehicle.pose_rot * Vec3::NEG_Z;
        let rgt_pre = vehicle.pose_rot * Vec3::X;
        let v_long_pre = vehicle.velocity.dot(fwd_pre);
        let v_lat_pre = vehicle.velocity.dot(rgt_pre);
        let body_slip_pre = if v_long_pre > 0.5 { v_lat_pre.atan2(v_long_pre).to_degrees() } else { 0.0 };
        let heading = fwd_pre.x.atan2(-fwd_pre.z);
        let speed = vehicle.velocity.length();
        let all_air_pre = (0..WHEEL_COUNT).all(|i| !vehicle.wheel_state(i).grounded);

        // Toggle physical surface: tarmac launch/moguls -> sand bend drift -> tarmac ramp/ABS stop.
        let want_surface = if (s > ARC_START_S + 1.0 && s < ARC_END_S + 1.5) || s > RAMP_END_S - 0.2 {
            SurfaceKind::Sand
        } else {
            SurfaceKind::Concrete
        };
        if want_surface != current_surface {
            world.set_heightfield(hf.clone(), want_surface);
            current_surface = want_surface;
        }

        let in_arc = s > ARC_START_S + 0.4 && s < ARC_END_S - 0.5;
        let tangent_look = 1.8 + speed * 0.12;
        let (_, t_look) = path_point(s + tangent_look);
        let desired_heading = t_look.x.atan2(-t_look.y);
        let mut heading_err = wrap_pi(desired_heading - heading);
        heading_err -= lateral * if in_arc { 0.10 } else { 0.075 };
        let yaw_rate = vehicle.angular_velocity.dot(vehicle.pose_rot * Vec3::Y);
        let steer_track = (heading_err * 2.35 + yaw_rate * 0.34).clamp(-1.0, 1.0);

        // Landing brake pulse (all four wheels grounded; brake lights + weight-forward settle).
        let grounded_pre = (0..WHEEL_COUNT).filter(|&i| vehicle.wheel_state(i).grounded).count();
        if was_air_ramp && grounded_pre == WHEEL_COUNT && !landed_brake_done {
            landed_brake_done = true;
            landing_brake_timer = 0.12;
        }
        if all_air_pre && s > RAMP_END_S - 1.0 {
            was_air_ramp = true;
            air_time_ramp += SIM_DT;
        }

        let mut throttle: f32;
        let mut brake = 0.0f32;
        let mut handbrake = false;
        let mut steer_cmd = steer_track;

        if tick < 150 {
            // Stage 1 (0.0-2.5 s): launch squat & full-throttle tarmac pull through the gears.
            throttle = 1.0;
        } else if tick < 330 {
            // Stage 2 (2.5-5.5 s): curbs & alternating washboard moguls.
            if tick > 270 {
                // Shed speed before the sand bend so the handbrake flick can rotate the car.
                if speed > 18.2 {
                    throttle = 0.0;
                    brake = if speed > 21.0 { 0.85 } else { 0.55 };
                } else {
                    throttle = 0.45;
                }
            } else {
                throttle = if speed > 22.5 { 0.32 } else { 1.0 };
            }
        } else if tick < 540 {
            // Stage 3 (5.5-9.0 s): tarmac-to-sand handbrake drift with arcade_sim assist.
            if !hb_triggered && s > next_hb_s && s < ARC_END_S - 6.0 && hb_count < 3 {
                hb_triggered = true;
                hb_count += 1;
                hb_timer = 0.28;
                next_hb_s = s + 17.5;
            }
            if hb_timer <= 0.0 && hb_triggered && s > next_hb_s && s < ARC_END_S - 6.0 && hb_count < 3 {
                hb_count += 1;
                hb_timer = 0.28;
                next_hb_s = s + 17.5;
            }
            if hb_timer > 0.0 {
                hb_timer = (hb_timer - SIM_DT).max(0.0);
                handbrake = true;
                throttle = 0.50;
                steer_cmd = (steer_track + 0.95).clamp(-1.0, 1.0);
            } else {
                let slip_abs = body_slip_pre.abs();
                if speed > 18.4 {
                    throttle = 0.0;
                    brake = 0.28;
                } else if speed > 17.5 || slip_abs > 30.0 {
                    throttle = 0.12;
                } else if slip_abs > 23.0 {
                    throttle = 0.32;
                } else {
                    throttle = 0.52;
                }
                if in_arc {
                    steer_cmd = (steer_track + 0.08).clamp(-1.0, 1.0);
                }
            }
            if s >= ARC_END_S - 1.2 {
                throttle = 0.75;
                brake = 0.0;
                handbrake = false;
                steer_cmd = steer_track;
            }
        } else if tick < 720 {
            // Stage 4 (9.0-12.0 s): run-up, ramp launch, airborne arc, bump-stop landing.
            if landing_brake_timer > 0.0 {
                landing_brake_timer = (landing_brake_timer - SIM_DT).max(0.0);
                throttle = 0.0;
                brake = 0.50;
                steer_cmd = 0.0;
            } else if landed_brake_done {
                throttle = 0.0;
                if grounded_pre < WHEEL_COUNT {
                    steer_cmd = 0.0;
                }
            } else {
                throttle = 0.12;
            }
            if all_air_pre {
                steer_cmd = 0.0;
            }
        } else {
            // Stage 5 (12.0-15.0 s): hard ABS stop to < 0.1 m/s, then reverse gear demo.
            if vehicle.gear() == -1 {
                if reverse_tick.is_none() {
                    reverse_tick = Some(tick);
                }
                throttle = 1.0;
                brake = 0.0;
                steer_cmd = 0.0;
            } else {
                throttle = 0.0;
                brake = 1.0;
                steer_cmd = 0.0;
                handbrake = false;
                if speed.abs() < 0.1 && stop_tick.is_none() {
                    stop_tick = Some(tick);
                }
            }
        }

        let input = VehicleInput { throttle, brake, steer: steer_cmd, handbrake };
        let t0 = Instant::now();
        vehicle.step(&mut world, input, SIM_DT);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        physics_time += ms;
        max_physics_ms = max_physics_ms.max(ms);
        if tick >= 720 && stop_tick.is_none() && vehicle.speed_kmh() / 3.6 < 0.1 {
            stop_tick = Some(tick);
        }

        max_bump_stop = max_bump_stop.max(
            (0..WHEEL_COUNT)
                .map(|i| vehicle.wheel_state(i).bump_stop_force)
                .fold(0.0, f32::max),
        );
        max_landing_impact = max_landing_impact.max(vehicle.landing_impact);

        step_dust(&mut dust, &vehicle, tick, SIM_DT);
        rig.update(&vehicle, Some(&probe), SIM_DT);

        let pose = vehicle.chassis_pose();
        let mut wheel_poses = [(Vec3::ZERO, Quat::IDENTITY); WHEEL_COUNT];
        let mut compressions = [0.0f32; WHEEL_COUNT];
        let mut grounded = [false; WHEEL_COUNT];
        let mut max_comp_snap = 0.0f32;
        let mut max_bump_snap = 0.0f32;
        for i in 0..WHEEL_COUNT {
            wheel_poses[i] = vehicle.wheel_world_pose(i);
            let ws = vehicle.wheel_state(i);
            compressions[i] = ws.compression;
            grounded[i] = ws.grounded;
            max_comp_snap = max_comp_snap.max(ws.compression);
            max_bump_snap = max_bump_snap.max(ws.bump_stop_force);
        }
        let fwd = vehicle.pose_rot * Vec3::NEG_Z;
        let right = vehicle.pose_rot * Vec3::X;
        let v_long = vehicle.velocity.dot(fwd);
        let v_lat = vehicle.velocity.dot(right);
        let body_slip_deg = if v_long > 0.5 { v_lat.atan2(v_long).to_degrees() } else { 0.0 };
        let (s2, _, _) = project_path(pose.0.x, pose.0.z);
        let brake_level = (brake.max(if handbrake { 0.6 } else { 0.0 })).clamp(0.0, 1.0);
        let snap = Snap {
            tick,
            time: tick as f32 * SIM_DT,
            chassis_pos: pose.0,
            chassis_rot: pose.1,
            velocity: vehicle.velocity,
            wheel_poses,
            grounded,
            speed_kmh: vehicle.speed_kmh(),
            s: s2,
            body_slip_deg,
            max_compression: max_comp_snap,
            max_bump: max_bump_snap,
            camera: rig.camera(),
            particles: dust_sprites(&dust),
            brake_level,
            stamps: vehicle.ground_track_stamps(),
        };
        if debug && (tick % 30 == 0 || (tick >= 320 && tick <= 350 && tick % 5 == 0) || (tick >= 690 && tick <= 765)) {
            eprintln!(
                "[showcase tick {tick:03}] t={:.2}s s={s2:5.1} lat={lateral:5.2} speed={:5.1} km/h gear={} rpm={:4.0} thr={throttle:.2} brk={brake:.2} hb={handbrake} steer={steer_cmd:+.2} slip={body_slip_deg:+.1} comps=[{:.2},{:.2},{:.2},{:.2}] gnd=[{}, {}, {}, {}] air={air_time_ramp:.2} bump={max_bump_snap:.0} impact={:.1} up_y={:.2} y={:.2} surf={current_surface:?}",
                snap.time, vehicle.speed_kmh(), vehicle.gear(), vehicle.rpm(),
                compressions[0], compressions[1], compressions[2], compressions[3],
                grounded[0] as u8, grounded[1] as u8, grounded[2] as u8, grounded[3] as u8,
                vehicle.landing_impact, (pose.1 * Vec3::Y).y, pose.0.y,
            );
        }
        top_speed = top_speed.max(snap.speed_kmh);
        if tick >= 330 && tick < 540 {
            max_slip = max_slip.max(body_slip_deg.abs());
        }
        snaps.push(snap);
    }
    let phys_ms_avg = physics_time / TOTAL_TICKS as f64;
    eprintln!(
        "[vehicle_showcase] physics ms/tick avg {:.4}, max {:.4} (target < 0.08); top speed {:.1} km/h; drift slip {:.1} deg; ramp air {:.2} s; landing impact {:.1} m/s; max bump {:.0} N; stop tick {:?}; reverse tick {:?}",
        phys_ms_avg, max_physics_ms, top_speed, max_slip, air_time_ramp, max_landing_impact, max_bump_stop, stop_tick, reverse_tick
    );

    // ---- Pick meaningful keyframe snapshots ----
    let hero_idx = snaps
        .iter()
        .position(|s| s.tick >= 730 && s.brake_level > 0.8 && s.speed_kmh > 18.0)
        .unwrap_or_else(|| snaps.iter().position(|s| s.tick >= 760).unwrap_or(snaps.len() - 1));
    let drift_idx = snaps
        .iter()
        .enumerate()
        .filter(|(_, s)| s.tick >= 350 && s.tick <= 535 && s.s > ARC_START_S + 14.0 && s.s < ARC_END_S + 1.0)
        .filter(|(_, s)| (s.chassis_rot * Vec3::Y).y > 0.86)
        .max_by(|(_, a), (_, b)| {
            let score = |s: &Snap| {
                s.body_slip_deg.abs() * 0.65
                    + (s.s - ARC_START_S) * 0.035
                    + s.brake_level * 1.5
            };
            score(a).partial_cmp(&score(b)).unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(i, _)| i)
        .unwrap_or_else(|| snaps.iter().position(|s| s.tick >= 400).unwrap_or(0));
    let jump_idx = {
        let mut first_land: Option<usize> = None;
        for (i, s) in snaps.iter().enumerate() {
            if s.tick >= 540 && s.tick < 720 && landed_brake_done {
                let before_air = snaps[..=i].iter().any(|p| p.tick < s.tick && p.grounded.iter().all(|&g| !g));
                if before_air && s.grounded.iter().any(|&g| g) {
                    first_land = Some(i);
                    break;
                }
            }
        }
        if let Some(first) = first_land {
            let end = (first + 14).min(snaps.len() - 1);
            let mut best = first;
            let mut best_score = f32::NEG_INFINITY;
            for s in &snaps[first..=end] {
                if !s.grounded.iter().any(|&g| g) {
                    continue;
                }
                let score = s.max_compression * 5.0 + s.max_bump * 0.00002 + s.brake_level * 0.2;
                if score > best_score {
                    best_score = score;
                    best = s.tick as usize;
                }
            }
            best
        } else {
            snaps.iter().enumerate().filter(|(_, s)| s.tick < 720).max_by(|(_, a), (_, b)| a.max_bump.partial_cmp(&b.max_bump).unwrap_or(std::cmp::Ordering::Equal)).map(|(i, _)| i).unwrap_or(snaps.len() - 1)
        }
    };
    eprintln!(
        "[vehicle_showcase] keyframes: hero tick {} (t={:.2}s, s={:.1}, speed {:.1}, brake {:.2}), drift tick {} (t={:.2}s, s={:.1}, slip {:.1} deg), jump tick {} (t={:.2}s, s={:.1}, comp {:.2}, bump {:.0} N, brake {:.2})",
        snaps[hero_idx].tick, snaps[hero_idx].time, snaps[hero_idx].s, snaps[hero_idx].speed_kmh, snaps[hero_idx].brake_level,
        snaps[drift_idx].tick, snaps[drift_idx].time, snaps[drift_idx].s, snaps[drift_idx].body_slip_deg,
        snaps[jump_idx].tick, snaps[jump_idx].time, snaps[jump_idx].s, snaps[jump_idx].max_compression, snaps[jump_idx].max_bump, snaps[jump_idx].brake_level,
    );
    if std::env::var_os("VEHICLE_SHOWCASE_DRY").is_some() {
        return Ok(());
    }

    // ---- Renderer + materials + meshes ----
    let gpu = nocturne_render::create_device(None)?;
    let mut renderer = Renderer::new(
        &gpu,
        nocturne_render::wgpu::TextureFormat::Rgba8UnormSrgb,
        1280,
        800,
        RenderSettings::preset(QualityPreset::High),
    );
    let mats = create_materials(&mut renderer);
    let track_parts = build_track_meshes(&ground);
    let grid_m = build_grid_mesh(&ground);
    let gantry_m = build_gantry_mesh(&ground);
    let ramp_curbs_m = build_ramp_curbs(&ground);
    let post_cube = unit_cube_mesh();
    let curb_m = mk::bevel_box(Vec3::new(4.55, 0.070, 0.19), 0.032, 2);
    let curb_m = finish_mesh(curb_m);
    let boulders: Vec<MeshData> = (0..4).map(|i| build_boulder_mesh(77 + i * 13)).collect();
    let veh_meshes = build_vehicle_meshes(&desc);

    let mat_by_slot = [
        mats.ground,
        mats.cobble,
        mats.asphalt,
        mats.dirt,
        mats.sand,
        mats.concrete,
    ];
    let mut static_instances = Vec::new();
    for (mesh, slot) in &track_parts {
        let id = renderer.upload_mesh(mesh);
        static_instances.push(MeshInstance::new(id, mat_by_slot[*slot], Mat4::IDENTITY));
    }
    let grid_mesh = renderer.upload_mesh(&grid_m);
    static_instances.push(MeshInstance::new(grid_mesh, mats.white, Mat4::IDENTITY));
    let gantry_mesh = renderer.upload_mesh(&gantry_m);
    static_instances.push(MeshInstance::new(gantry_mesh, mats.iron, Mat4::IDENTITY));
    let ramp_curbs_mesh = renderer.upload_mesh(&ramp_curbs_m);
    static_instances.push(MeshInstance::new(ramp_curbs_mesh, mats.stone, Mat4::IDENTITY));
    let post_mesh = renderer.upload_mesh(&post_cube);
    let curb_mesh = renderer.upload_mesh(&curb_m);
    for &s in &CURB_S {
        static_instances.push(MeshInstance::new(
            curb_mesh,
            mats.concrete,
            Mat4::from_translation(Vec3::new(0.0, 0.07, -s)),
        ));
    }
    let boulder_meshes: Vec<MeshId> = boulders.iter().map(|b| renderer.upload_mesh(b)).collect();

    let veh_ids = VehiclePartIds {
        body: renderer.upload_mesh(&veh_meshes.body),
        dark: renderer.upload_mesh(&veh_meshes.dark),
        glass: renderer.upload_mesh(&veh_meshes.glass),
        accent: renderer.upload_mesh(&veh_meshes.accent),
        lamp: renderer.upload_mesh(&veh_meshes.lamp),
        brake: renderer.upload_mesh(&veh_meshes.brake),
        tire: renderer.upload_mesh(&veh_meshes.tire),
        rim: renderer.upload_mesh(&veh_meshes.rim),
        strut: renderer.upload_mesh(&veh_meshes.strut),
        spring: renderer.upload_mesh(&veh_meshes.spring),
        arm: renderer.upload_mesh(&veh_meshes.arm),
    };
    let vehicle_materials = [
        mats.body,
        mats.body_dark,
        mats.glass,
        mats.accent,
        mats.lamp,
        mats.brake,
        mats.tire,
        mats.rim,
    ];
    let wheel_attach = [
        desc.wheels[0].attach,
        desc.wheels[1].attach,
        desc.wheels[2].attach,
        desc.wheels[3].attach,
    ];

    // Marker posts + emissive beacons along track edges.
    let mut static_lights = Vec::new();
    let marker_s = [
        -1.5f32,
        5.4,
        MOGUL_START_S - 0.2,
        MOGUL_END_S + 0.2,
        ARC_START_S + 6.0,
        ARC_START_S + 15.0,
        ARC_END_S - 2.0,
        RAMP_START_S - 1.2,
        RAMP_END_S + 1.0,
        RAMP_END_S + 12.0,
        RAMP_END_S + 26.0,
        RAMP_END_S + 42.0,
    ];
    for &s in &marker_s {
        let (p, t) = path_point(s);
        let r = path_right(t);
        for side in [-1.0f32, 1.0] {
            let x = p.x + r.x * side * 5.35;
            let z = p.y + r.y * side * 5.35;
            if !hf.contains_xz(x, z) {
                continue;
            }
            let y = ground.height(x, z);
            let on_ramp = s >= RAMP_START_S && s <= RAMP_END_S;
            let height = if on_ramp { 2.3 } else { 1.35 };
            let base_rot = Quat::from_rotation_y(side * 0.15);
            let xf = Mat4::from_scale_rotation_translation(
                Vec3::new(0.36, height, 0.36),
                base_rot,
                Vec3::new(x, y + height * 0.5, z),
            );
            static_instances.push(MeshInstance::new(post_mesh, mats.stone, xf));
            let beacon_xf = Mat4::from_scale_rotation_translation(
                Vec3::new(0.24, 0.24, 0.24),
                base_rot,
                Vec3::new(x, y + height + 0.10, z),
            );
            let mut b_inst = MeshInstance::new(post_mesh, mats.beacon, beacon_xf);
            b_inst.emissive = 1.0;
            static_instances.push(b_inst);
            if (s == RAMP_START_S - 1.2 || s == RAMP_END_S + 1.0) && side > 0.0 {
                static_lights.push(Light::point(
                    Vec3::new(x, y + height + 0.25, z),
                    [1.0, 0.55, 0.22],
                    2.4,
                    14.0,
                ));
            }
        }
    }

    // Organic boulders scattered outside the track corridor (smooth displaced icospheres, no holes/spikes).
    let mut rng = 0x1234_5678u32;
    let mut next = || -> f32 {
        rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
        (rng >> 8) as f32 / 16777216.0
    };
    let mut placed = 0usize;
    for _attempt in 0..260u32 {
        if placed >= 26 {
            break;
        }
        let x = -22.0 + next() * 178.0;
        let z = -142.0 + next() * 148.0;
        let (s, lat, _) = project_path(x, z);
        let abs_lat = lat.abs();
        if abs_lat < 12.5 || s < -2.0 || s > ARC_END_S + 106.0 || !hf.contains_xz(x, z) {
            continue;
        }
        let y = ground.height(x, z);
        let scale = 0.9 + next() * 2.6;
        let rot = Quat::from_euler(EulerRot::YXZ, next() * TAU, next() * 0.45, next() * TAU);
        let sx = scale * (0.85 + next() * 0.45);
        let sy = scale * (0.55 + next() * 0.35);
        let sz = scale * (0.85 + next() * 0.45);
        let xf = Mat4::from_scale_rotation_translation(
            Vec3::new(sx, sy, sz),
            rot,
            Vec3::new(x, y + sy * 0.28, z),
        );
        static_instances.push(MeshInstance::new(
            boulder_meshes[(placed + _attempt as usize) % boulder_meshes.len()],
            mats.stone,
            xf,
        ));
        placed += 1;
    }

    let scene = SceneIds {
        veh_ids,
        vehicle_materials,
        arm_material: mats.rim,
        spring_material: mats.accent,
        wheel_attach,
        static_instances,
        static_lights,
    };

    let env = Environment::at_time(17.1);
    let ui = UiDrawList::default();

    // Helper: clear tracks and queue the stamped history relevant to one keyframe camera.
    let render_keyframe = |renderer: &mut Renderer,
                           snap_idx: usize,
                           name: &str,
                           camera: Camera|
     -> Result<(), String> {
        renderer.clear_ground_tracks();
        let target_pos = snaps[snap_idx].chassis_pos;
        let max_tick = snaps[snap_idx].tick;
        for snap in snaps.iter().take(max_tick as usize + 1) {
            for st in &snap.stamps {
                if st.depth <= 1e-5 && st.rim_height <= 1e-5 {
                    continue;
                }
                let dx = st.pos_xz.x - target_pos.x;
                let dz = st.pos_xz.y - target_pos.z;
                if dx * dx + dz * dz <= 30.0 * 30.0 {
                    renderer.stamp_ground_track(*st);
                }
            }
        }
        let pixels = render_frame(renderer, &scene, &snaps[snap_idx], Some(camera), &env, &ui);
        let path = format!("{out_dir}/{name}");
        save_png(&path, 1280, 800, &pixels)?;
        eprintln!("[vehicle_showcase] wrote {path}");
        Ok(())
    };

    // ---- Render 3 hero/keyframe PNGs at 1280x800 High ----
    renderer.resize(1280, 800);
    // 1. Hero three-quarter close-up: low rear-side angle during hard braking on sand/asphalt,
    // showing brake lights, roof lamps, suspension arms, clean glass and carved ruts.
    let hero_snap = &snaps[hero_idx];
    let v_fwd = hero_snap.chassis_rot * Vec3::NEG_Z;
    let v_right = hero_snap.chassis_rot * Vec3::X;
    let hero_cam_pos = hero_snap.chassis_pos
        - v_fwd * 3.9
        + v_right * 3.2
        + Vec3::Y * 1.56;
    let hero_target = hero_snap.chassis_pos + Vec3::Y * 0.26 + v_fwd * 0.05;
    let hero_cam = Camera::look_at(hero_cam_pos, hero_target, 39f32.to_radians());
    render_keyframe(&mut renderer, hero_idx, "hero_three_quarter.png", hero_cam)?;

    // 2. Sweeping counter-steered sand drift with dust plumes and carved twin tire ruts.
    let drift_snap = &snaps[drift_idx];
    let d_vel = Vec3::new(drift_snap.velocity.x, 0.0, drift_snap.velocity.z).normalize_or_zero();
    let d_right = Vec3::new(-d_vel.z, 0.0, d_vel.x);
    let drift_cam_pos = drift_snap.chassis_pos
        + d_vel * 2.45
        - d_right * 5.05
        + Vec3::Y * 2.0;
    let drift_target = drift_snap.chassis_pos + Vec3::Y * 0.28 - d_vel * 0.55;
    let drift_cam = Camera::look_at(drift_cam_pos, drift_target, 46f32.to_radians());
    render_keyframe(&mut renderer, drift_idx, "drift_with_ruts.png", drift_cam)?;

    // 3. Jump touchdown: bump-stop compression, suspension travel, dust burst and brake lights.
    let jump_snap = &snaps[jump_idx];
    let j_fwd = jump_snap.chassis_rot * Vec3::NEG_Z;
    let j_right = jump_snap.chassis_rot * Vec3::X;
    let jump_cam_pos = jump_snap.chassis_pos - j_fwd * 3.5 + j_right * 2.5 + Vec3::Y * 1.15;
    let jump_target = jump_snap.chassis_pos + Vec3::Y * 0.26;
    let jump_cam = Camera::look_at(jump_cam_pos, jump_target, 43f32.to_radians());
    render_keyframe(&mut renderer, jump_idx, "jump_crest_landing.png", jump_cam)?;

    // ---- Render 450-frame (15 s @ 30 fps) 960x600 H.264 video ----
    renderer.set_settings(RenderSettings::preset(QualityPreset::Medium));
    renderer.resize(960, 600);
    renderer.clear_ground_tracks();
    let mp4_path = format!("{out_dir}/vehicle_aaa_demo.mp4");
    let mut ffmpeg = Command::new("nice")
        .args([
            "-n",
            "10",
            "ffmpeg",
            "-y",
            "-loglevel",
            "error",
            "-f",
            "rawvideo",
            "-pixel_format",
            "rgba",
            "-video_size",
            "960x600",
            "-framerate",
            "30",
            "-i",
            "-",
            "-c:v",
            "libx264",
            "-preset",
            "medium",
            "-crf",
            "19",
            "-pix_fmt",
            "yuv420p",
            "-r",
            "30",
            "-movflags",
            "+faststart",
            &mp4_path,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("spawn ffmpeg: {e}"))?;
    let mut stdin = ffmpeg.stdin.take().ok_or_else(|| "ffmpeg stdin unavailable".to_string())?;
    let mut stamped_tick: Option<u32> = None;
    for frame_i in 0..450usize {
        let snap_idx = (frame_i * 2).min(snaps.len() - 1);
        let target_tick = snaps[snap_idx].tick;
        let start = stamped_tick.map_or(0, |t| t + 1);
        for tick in start..=target_tick {
            if let Some(snap) = snaps.get(tick as usize) {
                for st in &snap.stamps {
                    if st.depth > 1e-5 || st.rim_height > 1e-5 {
                        renderer.stamp_ground_track(*st);
                    }
                }
            }
        }
        stamped_tick = Some(target_tick);
        let pixels = render_frame(&mut renderer, &scene, &snaps[snap_idx], None, &env, &ui);
        stdin
            .write_all(&pixels[..(960 * 600 * 4) as usize])
            .map_err(|e| format!("write ffmpeg frame {frame_i}: {e}"))?;
    }
    drop(stdin);
    let output = ffmpeg.wait_with_output().map_err(|e| format!("wait ffmpeg: {e}"))?;
    if !output.status.success() {
        return Err(format!("ffmpeg failed: {}", String::from_utf8_lossy(&output.stderr)));
    }
    eprintln!("[vehicle_showcase] wrote {mp4_path} (450 frames, 960x600, 30 fps, 15.0 s)");

    let wgpu_errors = gpu.errors();
    eprintln!("[vehicle_showcase] wgpu validation errors: {wgpu_errors}");
    if wgpu_errors != 0 {
        return Err(format!("{wgpu_errors} wgpu validation errors"));
    }
    Ok(())
}
