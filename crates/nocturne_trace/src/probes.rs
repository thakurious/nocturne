//! Light probes: points in space that record, once, what they see in a fixed set of directions.
//!
//! The record (distance, surface colour and normal per direction) is everything a renderer needs to re-light the
//! probe every frame without tracing again: it shades the stored surface points with the current sun, lamps and
//! sky, and sums the result. Only static geometry belongs in the scene traced here.
//!
//! Directions: every probe uses the same 64 well-spread directions, turned by one of [`ROTATIONS`] fixed rotations
//! chosen from the probe's index. Neighbouring probes therefore sample different directions, which turns the
//! banding a single shared set would cause into fine noise that the interpolation between probes smooths away,
//! while the renderer still only needs one small table.

use crate::scene::{Hit, Scene};
use glam::{Quat, UVec3, Vec2, Vec3};

/// Directions per probe.
pub const DIRS: usize = 64;
/// Number of fixed rotations of the direction set.
pub const ROTATIONS: usize = 16;
/// Side of the square octahedral map that stores filtered distances per probe.
pub const DEPTH_RES: usize = 8;

/// A regular grid of probes: probe `(i, j, k)` rests at `origin + spacing * (i, j, k)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProbeGrid {
    pub origin: Vec3,
    pub spacing: Vec3,
    pub dims: UVec3,
}

impl ProbeGrid {
    pub fn count(&self) -> usize {
        self.dims.x as usize * self.dims.y as usize * self.dims.z as usize
    }
    /// Probes are numbered x fastest, then z, then y (one horizontal layer after another).
    pub fn index(&self, i: u32, j: u32, k: u32) -> usize {
        (j as usize * self.dims.z as usize + k as usize) * self.dims.x as usize + i as usize
    }
    pub fn coords(&self, index: usize) -> UVec3 {
        let x = self.dims.x.max(1) as usize;
        let z = self.dims.z.max(1) as usize;
        UVec3::new(
            (index % x) as u32,
            (index / (x * z)) as u32,
            ((index / x) % z) as u32,
        )
    }
    pub fn rest_position(&self, index: usize) -> Vec3 {
        self.origin + self.spacing * self.coords(index).as_vec3()
    }
}

/// The 64 base directions: a spherical Fibonacci spiral, which spreads points almost evenly over the sphere.
pub fn base_directions() -> [Vec3; DIRS] {
    let golden = std::f32::consts::PI * (3.0 - 5f32.sqrt());
    std::array::from_fn(|i| {
        let y = 1.0 - (2.0 * i as f32 + 1.0) / DIRS as f32;
        let r = (1.0 - y * y).max(0.0).sqrt();
        let a = golden * i as f32;
        Vec3::new(r * a.cos(), y, r * a.sin())
    })
}

/// Rotation `r` of the direction set (`r < ROTATIONS`). Rotation 0 is the identity.
pub fn rotation(r: usize) -> Quat {
    if r % ROTATIONS == 0 {
        return Quat::IDENTITY;
    }
    // Fixed, well-mixed axes and angles (a low-discrepancy sequence), so the table never changes between runs.
    let f = |k: f32, m: f32| (k * m).fract();
    let k = (r % ROTATIONS) as f32;
    let (u, v, w) = (f(k, 0.754_877_7), f(k, 0.569_840_3), f(k, 0.362_588_1));
    let z = 2.0 * u - 1.0;
    let s = (1.0 - z * z).max(0.0).sqrt();
    let a = std::f32::consts::TAU * v;
    Quat::from_axis_angle(
        Vec3::new(s * a.cos(), z, s * a.sin()),
        std::f32::consts::TAU * w,
    )
}

/// Which rotation probe `index` uses.
pub fn rotation_of(index: usize) -> usize {
    (nocturne_core::rng::splitmix64(index as u64 ^ 0x9E37_79B9_7F4A_7C15) % ROTATIONS as u64)
        as usize
}

/// All `ROTATIONS * DIRS` directions, rotation-major: the table a renderer uploads.
pub fn direction_table() -> Vec<Vec3> {
    let base = base_directions();
    (0..ROTATIONS)
        .flat_map(|r| {
            let q = rotation(r);
            base.map(move |d| (q * d).normalize())
        })
        .collect()
}

/// Map a unit vector to the unit square (octahedral mapping) and back. Used for packed normals and for the
/// per-probe distance maps.
pub fn oct_encode(n: Vec3) -> Vec2 {
    let n = n / (n.x.abs() + n.y.abs() + n.z.abs()).max(1e-20);
    let mut p = Vec2::new(n.x, n.z);
    if n.y < 0.0 {
        p = Vec2::new(
            (1.0 - p.y.abs()) * p.x.signum_or_one(),
            (1.0 - p.x.abs()) * p.y.signum_or_one(),
        );
    }
    p * 0.5 + 0.5
}
pub fn oct_decode(uv: Vec2) -> Vec3 {
    let p = uv * 2.0 - 1.0;
    let y = 1.0 - p.x.abs() - p.y.abs();
    let t = (-y).max(0.0);
    Vec3::new(
        p.x - t * p.x.signum_or_one(),
        y,
        p.y - t * p.y.signum_or_one(),
    )
    .normalize_or_zero()
}
trait SignumOrOne {
    fn signum_or_one(self) -> f32;
}
impl SignumOrOne for f32 {
    fn signum_or_one(self) -> f32 {
        if self < 0.0 {
            -1.0
        } else {
            1.0
        }
    }
}

/// What one probe sees in one direction. 16 bytes, laid out for direct upload to the GPU.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct ProbeTexel {
    /// Distance to the surface, metres. Negative when the ray reached the sky.
    pub dist: f32,
    /// Surface colour, 8 bits per channel in the low 24 bits (linear, not sRGB). Bit 24: the back of a triangle was hit.
    pub albedo_flags: u32,
    /// Surface normal facing the probe: octahedral mapping, 16 bits per axis.
    pub normal_oct: u32,
    /// The hit instance's `tag`.
    pub tag: u32,
}

impl ProbeTexel {
    pub const BACK_FACE: u32 = 1 << 24;
    pub fn is_sky(&self) -> bool {
        self.dist < 0.0
    }
    pub fn albedo(&self) -> Vec3 {
        Vec3::new(
            (self.albedo_flags & 255) as f32,
            ((self.albedo_flags >> 8) & 255) as f32,
            ((self.albedo_flags >> 16) & 255) as f32,
        ) / 255.0
    }
    pub fn normal(&self) -> Vec3 {
        oct_decode(
            Vec2::new(
                (self.normal_oct & 0xFFFF) as f32,
                (self.normal_oct >> 16) as f32,
            ) / 65535.0,
        )
    }
    fn pack(hit: &Hit, albedo: [f32; 3]) -> Self {
        let q = |x: f32| (x.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
        let o = oct_encode(hit.normal);
        let s = |x: f32| (x.clamp(0.0, 1.0) * 65535.0 + 0.5) as u32;
        Self {
            dist: hit.t,
            albedo_flags: q(albedo[0])
                | q(albedo[1]) << 8
                | q(albedo[2]) << 16
                | if hit.back_face { Self::BACK_FACE } else { 0 },
            normal_oct: s(o.x) | s(o.y) << 16,
            tag: hit.tag,
        }
    }
}

/// Per-probe result.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProbeInfo {
    /// Where the probe actually sits: its rest position, nudged away from surfaces it was too close to.
    pub position: Vec3,
    /// False when the probe is inside solid geometry (it mostly sees the backs of triangles). Such probes must
    /// get no weight when light is interpolated.
    pub valid: bool,
    pub rotation: u8,
}

#[derive(Clone, Copy, Debug)]
pub struct TraceSettings {
    /// Rays stop here, metres. Anything farther counts as sky.
    pub max_distance: f32,
    /// A probe that sees backs of triangles in more than this share of its directions is inside geometry.
    pub back_face_limit: f32,
    /// Probes closer than this fraction of the smallest grid spacing to a surface are nudged away from it.
    pub min_clearance: f32,
    /// Worker threads (at least 1). The result does not depend on it.
    pub threads: usize,
}

impl Default for TraceSettings {
    fn default() -> Self {
        Self {
            max_distance: 200.0,
            back_face_limit: 0.25,
            min_clearance: 0.2,
            threads: 3,
        }
    }
}

pub struct ProbeData {
    pub grid: ProbeGrid,
    pub probes: Vec<ProbeInfo>,
    /// `DIRS` texels per probe, probe-major. Texel `d` of probe `p` looks along `direction_table()[rotation * DIRS + d]`.
    pub texels: Vec<ProbeTexel>,
    /// `DEPTH_RES * DEPTH_RES` entries per probe: filtered distance and squared distance for each cell of an
    /// octahedral map, clamped to `depth_clamp`. A renderer compares these with the distance to a shaded point to
    /// decide whether the probe can see it (this is what stops light leaking through walls).
    pub depth_moments: Vec<[f32; 2]>,
    pub depth_clamp: f32,
}

fn trace_one(
    scene: &Scene,
    pos: Vec3,
    dirs: &[Vec3],
    max: f32,
    albedo: &(dyn Fn(&Hit) -> [f32; 3] + Sync),
    out: &mut [ProbeTexel],
) {
    for (d, o) in dirs.iter().zip(out.iter_mut()) {
        *o = match scene.intersect(pos, *d, 1e-4, max) {
            Some(h) => ProbeTexel::pack(&h, albedo(&h)),
            None => ProbeTexel {
                dist: -1.0,
                ..Default::default()
            },
        };
    }
}

/// Trace every probe of `grid` against `scene`. `albedo` returns the linear surface colour at a hit.
pub fn trace_probes(
    scene: &Scene,
    grid: ProbeGrid,
    settings: &TraceSettings,
    albedo: &(dyn Fn(&Hit) -> [f32; 3] + Sync),
) -> ProbeData {
    let n = grid.count();
    let table = direction_table();
    let clearance = settings.min_clearance.clamp(0.0, 0.45) * grid.spacing.min_element();
    let depth_clamp = grid.spacing.length() * 1.5;
    let mut probes = vec![
        ProbeInfo {
            position: Vec3::ZERO,
            valid: true,
            rotation: 0
        };
        n
    ];
    let mut texels = vec![ProbeTexel::default(); n * DIRS];
    let mut moments = vec![[0f32; 2]; n * DEPTH_RES * DEPTH_RES];
    let threads = settings.threads.max(1).min(n.max(1));
    let chunk = n.div_ceil(threads).max(1);
    let work = |first: usize,
                probes: &mut [ProbeInfo],
                texels: &mut [ProbeTexel],
                moments: &mut [[f32; 2]]| {
        for (k, info) in probes.iter_mut().enumerate() {
            let index = first + k;
            let rot = rotation_of(index);
            let dirs = &table[rot * DIRS..(rot + 1) * DIRS];
            let out = &mut texels[k * DIRS..(k + 1) * DIRS];
            let mut pos = grid.rest_position(index);
            trace_one(scene, pos, dirs, settings.max_distance, albedo, out);
            // Too close to a surface: the probe would light that surface from almost inside it. Step back from
            // the nearest front face, once, and look again.
            let nearest = out
                .iter()
                .zip(dirs)
                .filter(|(t, _)| !t.is_sky() && t.albedo_flags & ProbeTexel::BACK_FACE == 0)
                .min_by(|a, b| a.0.dist.total_cmp(&b.0.dist));
            if let Some((t, d)) = nearest {
                if t.dist < clearance {
                    let moved = pos - *d * (clearance - t.dist);
                    // Never step through another wall to get clearance from this one.
                    if !scene.occluded(pos, moved - pos, 0.0, 1.0) {
                        pos = moved;
                        trace_one(scene, pos, dirs, settings.max_distance, albedo, out);
                    }
                }
            }
            let back = out
                .iter()
                .filter(|t| t.albedo_flags & ProbeTexel::BACK_FACE != 0)
                .count();
            *info = ProbeInfo {
                position: pos,
                valid: (back as f32) <= settings.back_face_limit * DIRS as f32,
                rotation: rot as u8,
            };
            // Filtered distance map: each cell averages the rays near its direction, weighted by a narrow lobe.
            let m = &mut moments[k * DEPTH_RES * DEPTH_RES..(k + 1) * DEPTH_RES * DEPTH_RES];
            for (cell, o) in m.iter_mut().enumerate() {
                let uv = Vec2::new(
                    (cell % DEPTH_RES) as f32 + 0.5,
                    (cell / DEPTH_RES) as f32 + 0.5,
                ) / DEPTH_RES as f32;
                let c = oct_decode(uv);
                let (mut sw, mut s1, mut s2) = (0f32, 0f32, 0f32);
                for (t, d) in out.iter().zip(dirs) {
                    let w = c.dot(*d).max(0.0).powi(12);
                    let dist = if t.is_sky() {
                        depth_clamp
                    } else {
                        t.dist.min(depth_clamp)
                    };
                    sw += w;
                    s1 += w * dist;
                    s2 += w * dist * dist;
                }
                *o = if sw > 1e-6 {
                    [s1 / sw, s2 / sw]
                } else {
                    [depth_clamp, depth_clamp * depth_clamp]
                };
            }
        }
    };
    std::thread::scope(|s| {
        let mut rest = (&mut probes[..], &mut texels[..], &mut moments[..]);
        let mut first = 0;
        let work = &work;
        while !rest.0.is_empty() {
            let take = chunk.min(rest.0.len());
            let (p, pr) = rest.0.split_at_mut(take);
            let (t, tr) = rest.1.split_at_mut(take * DIRS);
            let (m, mr) = rest.2.split_at_mut(take * DEPTH_RES * DEPTH_RES);
            rest = (pr, tr, mr);
            let f = first;
            s.spawn(move || work(f, p, t, m));
            first += take;
        }
    });
    ProbeData {
        grid,
        probes,
        texels,
        depth_moments: moments,
        depth_clamp,
    }
}

// ---------------------------------------------------------------------------------------------- re-lighting

/// A steady lamp, for the light it throws on what probes see. Intensity in kilocandela (RGB): irradiance at
/// distance `d` on a surface facing it is `intensity / d^2`, fading to zero at `radius`.
#[derive(Clone, Copy, Debug)]
pub struct ProbeLamp {
    pub pos: Vec3,
    pub intensity: Vec3,
    pub radius: f32,
    /// Spot: direction, cosine of the inner and outer cone half-angles. `None` = shines everywhere.
    pub spot: Option<(Vec3, f32, f32)>,
}

/// The directional light and sky that probes are lit by at one moment.
pub struct ProbeSun<'a> {
    /// Unit vector toward the sun or moon.
    pub dir: Vec3,
    /// Illuminance on a surface facing it, kilolux RGB.
    pub illuminance: Vec3,
    /// Sky radiance (kilonits RGB) arriving from a direction; called for every probe direction that saw the sky.
    pub sky: &'a (dyn Fn(Vec3) -> Vec3 + Sync),
}

/// Per-probe face clearances for DDGI thin-wall visibility: six distances in metres for the +X, -X, +Y, -Y,
/// +Z, -Z axis directions. Invalid probes (inside solid geometry) return 0.0 everywhere so the renderer gives
/// them zero weight. Valid probes report a cosine-weighted minimum/harmonic clearance of rays facing each axis,
/// clamped to `[0.15, 64.0]` m with sky rays treated as 64 m. A probe pressed against a thin wall records a tight
/// clearance toward that wall while an open-air probe records a large one.
pub fn probe_face_clearances(data: &ProbeData) -> Vec<[f32; 6]> {
    let axes = [
        Vec3::X,
        Vec3::NEG_X,
        Vec3::Y,
        Vec3::NEG_Y,
        Vec3::Z,
        Vec3::NEG_Z,
    ];
    let table = direction_table();
    let n = data.probes.len();
    let mut out = vec![[64.0f32; 6]; n];
    for (pi, clearance) in out.iter_mut().enumerate() {
        if !data.probes[pi].valid {
            *clearance = [0.0; 6];
            continue;
        }
        let rot = data.probes[pi].rotation as usize;
        let dirs = &table[rot * DIRS..(rot + 1) * DIRS];
        let texels = &data.texels[pi * DIRS..(pi + 1) * DIRS];
        for (face, axis) in axes.iter().enumerate() {
            let mut sw = 0.0f32;
            let mut sh = 0.0f32;
            let mut near_min = 64.0f32;
            for (t, d) in texels.iter().zip(dirs) {
                let c = d.dot(*axis);
                if c <= 0.25 {
                    continue;
                }
                // Project the hit distance onto the face axis: a wall perpendicular to this axis records its
                // true clearance even when the ray approaches at an angle. Sky and far hits clamp to 64 m.
                let dist = if t.is_sky() {
                    64.0
                } else {
                    (t.dist.max(0.0) * c).clamp(0.15, 64.0)
                };
                let w = c * c;
                sw += w;
                sh += w / dist;
                if c > 0.7 {
                    near_min = near_min.min(dist);
                }
            }
            let harmonic = if sw > 1e-6 && sh > 0.0 { sw / sh } else { 64.0 };
            // Keep the near-axis minimum so a close perpendicular wall reads its actual clearance while the
            // harmonic mean supplies a smooth fallback for grazing directions.
            clearance[face] = harmonic.min(near_min).clamp(0.15, 64.0);
        }
    }
    out
}

/// Light arriving at each probe, as six RGB irradiances (kilolux) for surfaces facing +X, -X, +Y, -Y, +Z, -Z
/// (an "ambient cube"). The irradiance on a surface with unit normal `n` blends the three faces the normal
/// points toward, weighted by the squared components of `n`. Unlike low-order spherical harmonics this can never
/// go negative, however one-sided the light is (a lamp close to a ceiling). Invalid probes hold the average of
/// their valid neighbours, so interpolation never mixes in a probe that sits inside a wall.
#[derive(Clone, Debug, PartialEq)]
pub struct ProbeIrradiance {
    pub grid: ProbeGrid,
    pub e: Vec<[Vec3; 6]>,
}

/// Blend of an ambient cube for normal `n`.
pub fn cube_irradiance(e: &[Vec3; 6], n: Vec3) -> Vec3 {
    let n2 = n * n;
    n2.x * e[if n.x >= 0.0 { 0 } else { 1 }]
        + n2.y * e[if n.y >= 0.0 { 2 } else { 3 }]
        + n2.z * e[if n.z >= 0.0 { 4 } else { 5 }]
}

impl ProbeIrradiance {
    /// Irradiance (klx) at a world position on a surface facing `n`: trilinear blend of the eight probes around it.
    /// Outside the grid the nearest edge value is used.
    pub fn sample(&self, pos: Vec3, n: Vec3) -> Vec3 {
        let g = &self.grid;
        let dims = g.dims.max(UVec3::ONE);
        let f = ((pos - g.origin) / g.spacing).clamp(Vec3::ZERO, (dims - UVec3::ONE).as_vec3());
        let i0 = f.floor().as_uvec3().min(dims - UVec3::ONE);
        let i1 = (i0 + UVec3::ONE).min(dims - UVec3::ONE);
        let t = f - i0.as_vec3();
        let mut out = Vec3::ZERO;
        for c in 0..8u32 {
            let (ix, wx) = if c & 1 == 0 {
                (i0.x, 1.0 - t.x)
            } else {
                (i1.x, t.x)
            };
            let (iy, wy) = if c & 2 == 0 {
                (i0.y, 1.0 - t.y)
            } else {
                (i1.y, t.y)
            };
            let (iz, wz) = if c & 4 == 0 {
                (i0.z, 1.0 - t.z)
            } else {
                (i1.z, t.z)
            };
            out += cube_irradiance(&self.e[g.index(ix, iy, iz)], n) * (wx * wy * wz);
        }
        out
    }
}

/// Light that never changes, worked out once per trace: what the steady lamps add to the radiance each probe
/// direction sees (kilonits RGB, already multiplied by the surface colour). `DIRS` entries per probe.
pub fn lamp_radiance(
    scene: &Scene,
    data: &ProbeData,
    lamps: &[ProbeLamp],
    threads: usize,
) -> Vec<Vec3> {
    let table = direction_table();
    let mut out = vec![Vec3::ZERO; data.texels.len()];
    if lamps.is_empty() || data.probes.is_empty() {
        return out;
    }
    let chunk = data.probes.len().div_ceil(threads.max(1)).max(1);
    std::thread::scope(|s| {
        for (ci, slab) in out.chunks_mut(chunk * DIRS).enumerate() {
            let table = &table;
            s.spawn(move || {
                for (k, o) in slab.iter_mut().enumerate() {
                    let pi = ci * chunk + k / DIRS;
                    let (probe, texel) = (&data.probes[pi], &data.texels[ci * chunk * DIRS + k]);
                    if !probe.valid || texel.is_sky() {
                        continue;
                    }
                    let dir = table[probe.rotation as usize * DIRS + k % DIRS];
                    let n = texel.normal();
                    let x = probe.position + dir * texel.dist + n * 0.03;
                    let mut e = Vec3::ZERO;
                    for l in lamps {
                        let to = l.pos - x;
                        let d2 = to.length_squared();
                        if d2 >= l.radius * l.radius || d2 < 1e-6 {
                            continue;
                        }
                        let d = d2.sqrt();
                        let ld = to / d;
                        let cos = n.dot(ld);
                        if cos <= 0.0 {
                            continue;
                        }
                        let mut w = (1.0 - (d / l.radius).powi(4)).clamp(0.0, 1.0);
                        w *= w;
                        if let Some((sd, inner, outer)) = l.spot {
                            let c = (-ld).dot(sd);
                            w *= ((c - outer) / (inner - outer).max(1e-4)).clamp(0.0, 1.0);
                        }
                        if w <= 0.0 || scene.occluded(x, to, 0.0, 0.98) {
                            continue;
                        }
                        e += l.intensity * (cos * w / d2.max(0.01));
                    }
                    *o = texel.albedo() * e / std::f32::consts::PI;
                }
            });
        }
    });
    out
}

/// Re-light every probe for the current sun and sky. `lamps` is the result of [`lamp_radiance`] for the same
/// `data`. `previous` (the last result for this grid, if any) supplies the light that has already bounced once, so
/// calling this repeatedly converges on several bounces.
pub fn relight(
    scene: &Scene,
    data: &ProbeData,
    sun: &ProbeSun,
    lamps: &[Vec3],
    previous: Option<&ProbeIrradiance>,
    threads: usize,
) -> ProbeIrradiance {
    let table = direction_table();
    let n = data.probes.len();
    let mut e = vec![[Vec3::ZERO; 6]; n];
    let sun_on = sun.illuminance.max_element() > 1e-7 && sun.dir.y > -0.05;
    let chunk = n.div_ceil(threads.max(1)).max(1);
    // Each of the DIRS samples stands for 4 pi / DIRS of the sphere.
    let w = 4.0 * std::f32::consts::PI / DIRS as f32;
    std::thread::scope(|s| {
        for (ci, slab) in e.chunks_mut(chunk).enumerate() {
            let table = &table;
            s.spawn(move || {
                for (k, out) in slab.iter_mut().enumerate() {
                    let pi = ci * chunk + k;
                    let probe = &data.probes[pi];
                    if !probe.valid {
                        continue;
                    }
                    let dirs = &table[probe.rotation as usize * DIRS..][..DIRS];
                    let mut acc = [Vec3::ZERO; 6];
                    for (d, dir) in dirs.iter().enumerate() {
                        let texel = &data.texels[pi * DIRS + d];
                        let radiance = if texel.is_sky() {
                            (sun.sky)(*dir)
                        } else {
                            let nrm = texel.normal();
                            let x = probe.position + *dir * texel.dist + nrm * 0.03;
                            let mut irr = Vec3::ZERO;
                            let cos = nrm.dot(sun.dir);
                            if sun_on && cos > 0.0 && !scene.occluded(x, sun.dir, 0.0, 2000.0) {
                                irr += sun.illuminance * cos;
                            }
                            if let Some(p) = previous {
                                irr += p.sample(x, nrm);
                            }
                            texel.albedo() * irr / std::f32::consts::PI
                                + lamps.get(pi * DIRS + d).copied().unwrap_or(Vec3::ZERO)
                        };
                        // Each face collects the light arriving from its own side, weighted by the cosine.
                        acc[if dir.x >= 0.0 { 0 } else { 1 }] += radiance * (dir.x.abs() * w);
                        acc[if dir.y >= 0.0 { 2 } else { 3 }] += radiance * (dir.y.abs() * w);
                        acc[if dir.z >= 0.0 { 4 } else { 5 }] += radiance * (dir.z.abs() * w);
                    }
                    *out = acc;
                }
            });
        }
    });
    // Invalid probes take the mean of their valid neighbours (two passes reach probes two cells deep in a wall).
    let g = data.grid;
    let mut done = vec![false; n];
    for _ in 0..2 {
        let snapshot = e.clone();
        let filled: Vec<bool> = (0..n).map(|i| data.probes[i].valid || done[i]).collect();
        for i in 0..n {
            if filled[i] {
                continue;
            }
            let c = g.coords(i).as_ivec3();
            let (mut sum, mut cnt) = ([Vec3::ZERO; 6], 0.0);
            for (dx, dy, dz) in [
                (1, 0, 0),
                (-1, 0, 0),
                (0, 1, 0),
                (0, -1, 0),
                (0, 0, 1),
                (0, 0, -1),
            ] {
                let q = c + glam::IVec3::new(dx, dy, dz);
                if q.cmplt(glam::IVec3::ZERO).any() || q.cmpge(g.dims.as_ivec3()).any() {
                    continue;
                }
                let j = g.index(q.x as u32, q.y as u32, q.z as u32);
                if filled[j] {
                    for b in 0..6 {
                        sum[b] += snapshot[j][b];
                    }
                    cnt += 1.0;
                }
            }
            if cnt > 0.0 {
                e[i] = sum.map(|v| v / cnt);
                done[i] = true;
            }
        }
    }
    ProbeIrradiance { grid: g, e }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Mat4;
    use nocturne_procgen::meshkit::{prims::box_, MeshExt};

    fn scene_from(mesh: &nocturne_core::MeshData, tag: u32) -> Scene {
        let bvh = crate::MeshBvh::build(&mesh.positions, &mesh.indices);
        Scene::build(
            vec![bvh],
            &[crate::Instance {
                mesh: 0,
                world_from_local: Mat4::IDENTITY,
                tag,
            }],
        )
    }

    #[test]
    fn clearances_zero_inside_solid_and_bounded_in_closed_room() {
        // Probe inside a solid box: every ray sees a back face, so the probe is invalid and gets zero clearance.
        let solid = box_(Vec3::splat(1.0));
        let solid_scene = scene_from(&solid, 0);
        let grid = ProbeGrid {
            origin: Vec3::ZERO,
            spacing: Vec3::splat(4.17),
            dims: UVec3::new(1, 1, 1),
        };
        let data = trace_probes(
            &solid_scene,
            grid,
            &TraceSettings {
                threads: 1,
                ..Default::default()
            },
            &|_| [0.5, 0.5, 0.5],
        );
        assert!(
            !data.probes[0].valid,
            "probe inside solid box must be invalid"
        );
        let c = probe_face_clearances(&data);
        assert_eq!(c[0], [0.0; 6], "invalid probes must get zero clearance");

        // Probe inside a closed hollow box whose inward-facing shell is visible: valid, clearance <= half extent.
        let half = 2.0f32;
        let mut room = box_(Vec3::splat(half));
        room.flip_winding();
        let room_scene = scene_from(&room, 0);
        let data = trace_probes(
            &room_scene,
            grid,
            &TraceSettings {
                threads: 1,
                ..Default::default()
            },
            &|_| [0.5, 0.5, 0.5],
        );
        assert!(
            data.probes[0].valid,
            "probe inside hollow room should be valid"
        );
        let c = probe_face_clearances(&data);
        for (face, v) in c[0].iter().enumerate() {
            assert!(
                *v > 0.5 && *v <= half + 1e-3,
                "face {face} clearance {v} outside (0.5, {half}]"
            );
        }
    }
}
