//! Clustered forward lighting: bins local lights into a view-space froxel grid on the CPU every frame so the forward
//! shader only evaluates the few lights that can reach each pixel. OWNER: lighting.
//!
//! Grid: `CL_NX x CL_NY` screen tiles (resolution independent, in NDC) by `CL_NZ` exponential depth slices between
//! `CL_Z_NEAR` and `CL_Z_FAR` (view depth along the camera forward axis; nearer than near = slice 0, farther = last).
//! Buffer layout (`ClusterBuffer` in lighting_bindings.wgsl): `dims = (nx, ny, nz, 0)`, then for every cluster two u32
//! `(absolute offset into data, light count)`, then the packed light index lists.
//!
//! Sources: docs/references/lighting-shadows-pbr.md section 3.4 (Olsson et al. clustered shading; Filament froxels),
//! Blueprint Bin guide `clustered-forward-shading--google-filament` (CPU froxel binning, exponential slices).

use super::*;
use crate::types::{Light, LightKind};
use glam::{Mat4, Vec3};

pub const CL_NX: usize = 32;
pub const CL_NY: usize = 20;
pub const CL_NZ: usize = 24;
pub const CL_Z_NEAR: f32 = 0.25;
pub const CL_Z_FAR: f32 = 320.0;
/// Hard cap on lights uploaded per frame (nearest first).
pub const LIGHT_BUFFER_CAPACITY: usize = 256;
/// Capacity of the packed index lists, in light references.
const INDEX_CAPACITY: usize = 96 * 1024;
const CLUSTER_COUNT: usize = CL_NX * CL_NY * CL_NZ;
const MIN_Z: f32 = 0.02;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GpuLight {
    pub pos_radius: [f32; 4],
    pub color_kind: [f32; 4],
    pub dir_cos: [f32; 4],
    pub spot_params: [f32; 4],
}

pub fn pack_light(l: &Light) -> GpuLight {
    let c = [l.color[0] * l.intensity, l.color[1] * l.intensity, l.color[2] * l.intensity];
    match l.kind {
        LightKind::Point => GpuLight { pos_radius: [l.pos.x, l.pos.y, l.pos.z, l.radius], color_kind: [c[0], c[1], c[2], 0.0], dir_cos: [0.0, -1.0, 0.0, -1.0], spot_params: [0.0, -1.0, 0.0, 0.0] },
        LightKind::Spot { dir, inner, outer } => {
            let (ci, co) = (inner.cos(), outer.cos());
            let d = dir.normalize_or_zero();
            GpuLight {
                pos_radius: [l.pos.x, l.pos.y, l.pos.z, l.radius],
                color_kind: [c[0], c[1], c[2], 1.0],
                dir_cos: [d.x, d.y, d.z, co],
                spot_params: [1.0 / (ci - co).max(1e-4), -1.0, 0.0, 0.0],
            }
        }
    }
}

/// World-space sphere that bounds everything a light can reach. Spot cones get a tighter sphere than their range.
pub fn light_bounds(l: &Light) -> (Vec3, f32) {
    match l.kind {
        LightKind::Point => (l.pos, l.radius),
        LightKind::Spot { dir, outer, .. } => {
            let d = dir.normalize_or_zero();
            let (s, c) = outer.clamp(0.01, 1.55).sin_cos();
            if outer < std::f32::consts::FRAC_PI_4 {
                // Narrow cone: the sphere through the apex and the far rim.
                let r = l.radius / (2.0 * c);
                (l.pos + d * r, r)
            } else {
                // Wide cone: the sphere centred on the far cap.
                (l.pos + d * (l.radius * c), l.radius * s)
            }
        }
    }
}

fn slice_scale() -> f32 {
    CL_NZ as f32 / (CL_Z_FAR / CL_Z_NEAR).log2()
}
/// Depth slice containing view depth `z`.
pub fn slice_of(z: f32) -> usize {
    let s = ((z.max(CL_Z_NEAR) / CL_Z_NEAR).log2() * slice_scale()).floor();
    (s.max(0.0) as usize).min(CL_NZ - 1)
}
/// Near boundary of slice `k`.
pub fn slice_near(k: usize) -> f32 {
    CL_Z_NEAR * 2f32.powf(k as f32 / slice_scale())
}

/// The clusters one light touches within one depth slice.
#[derive(Clone, Copy)]
struct Span {
    light: u16,
    k: u16,
    x0: u16,
    x1: u16,
    y0: u16,
    y1: u16,
}

/// CPU froxel binner. Reusable; no allocation in the steady state.
#[derive(Default)]
pub struct Binner {
    spans: Vec<Span>,
    counts: Vec<u32>,
    cursor: Vec<u32>,
    /// `(offset, count)` per cluster then the index lists; ready to upload after `bin`.
    pub data: Vec<u32>,
    pub stats: ClusterStats,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ClusterStats {
    pub lights: u32,
    pub references: u32,
    pub max_per_cluster: u32,
    pub occupied_clusters: u32,
}

impl Binner {
    /// Bin spheres `(world centre, radius)` for a camera. `tan_half` = (tan(fov_x/2), tan(fov_y/2)).
    pub fn bin(&mut self, view: &Mat4, tan_half: (f32, f32), spheres: &[(Vec3, f32)]) {
        self.spans.clear();
        self.counts.clear();
        self.counts.resize(CLUSTER_COUNT, 0);
        let (tx, ty) = tan_half;
        for (li, &(wc, r)) in spheres.iter().enumerate() {
            let c = view.transform_point3(wc);
            let (cx, cy, cz) = (c.x, c.y, -c.z); // view space looks down -Z; cz = depth
            let (z_min, z_max) = (cz - r, cz + r);
            if z_max <= MIN_Z || r <= 0.0 {
                continue;
            }
            let (k0, k1) = (slice_of(z_min.max(MIN_Z)), slice_of(z_max));
            for k in k0..=k1 {
                let zs0 = if k == 0 { MIN_Z } else { slice_near(k) };
                let zs1 = if k == CL_NZ - 1 { f32::INFINITY } else { slice_near(k + 1) };
                let (zl, zh) = (zs0.max(z_min).max(MIN_Z), zs1.min(z_max));
                if zl > zh {
                    continue;
                }
                // Radius of the sphere's cross-section nearest the centre within this slab.
                let dz = if cz < zl { zl - cz } else if cz > zh { cz - zh } else { 0.0 };
                let rs2 = r * r - dz * dz;
                if rs2 <= 0.0 {
                    continue;
                }
                let rs = rs2.sqrt();
                // Conservative NDC extents: evaluate at both ends of the slab's depth range.
                let ndc = |lo: f32, hi: f32, t: f32| -> (f32, f32) {
                    let a = (lo / (zl * t)).min(lo / (zh * t));
                    let b = (hi / (zl * t)).max(hi / (zh * t));
                    (a, b)
                };
                let (nx0, nx1) = ndc(cx - rs, cx + rs, tx);
                let (ny0, ny1) = ndc(cy - rs, cy + rs, ty);
                if nx1 < -1.0 || nx0 > 1.0 || ny1 < -1.0 || ny0 > 1.0 {
                    continue;
                }
                let tile = |v: f32, n: usize| -> u16 { ((v * 0.5 + 0.5) * n as f32).floor().clamp(0.0, (n - 1) as f32) as u16 };
                let (x0, x1) = (tile(nx0, CL_NX), tile(nx1, CL_NX));
                // Screen y runs down: the larger NDC y is the smaller tile row.
                let (y0, y1) = (tile(-ny1, CL_NY), tile(-ny0, CL_NY));
                self.spans.push(Span { light: li as u16, k: k as u16, x0, x1, y0, y1 });
                for y in y0..=y1 {
                    let row = (k * CL_NY + y as usize) * CL_NX;
                    for x in x0..=x1 {
                        self.counts[row + x as usize] += 1;
                    }
                }
            }
        }
        // Offsets (absolute into `data`), clamped to the index capacity.
        let header = CLUSTER_COUNT * 2;
        self.data.clear();
        self.data.resize(header, 0);
        self.cursor.clear();
        self.cursor.resize(CLUSTER_COUNT, 0);
        let mut total = 0usize;
        let mut stats = ClusterStats { lights: spheres.len() as u32, ..Default::default() };
        for c in 0..CLUSTER_COUNT {
            let n = (self.counts[c] as usize).min(INDEX_CAPACITY - total);
            self.data[c * 2] = (header + total) as u32;
            self.data[c * 2 + 1] = n as u32;
            self.counts[c] = n as u32;
            total += n;
            stats.max_per_cluster = stats.max_per_cluster.max(n as u32);
            stats.occupied_clusters += (n > 0) as u32;
        }
        stats.references = total as u32;
        self.data.resize(header + total, 0);
        for s in &self.spans {
            for y in s.y0..=s.y1 {
                let row = (s.k as usize * CL_NY + y as usize) * CL_NX;
                for x in s.x0..=s.x1 {
                    let c = row + x as usize;
                    let i = self.cursor[c];
                    if i < self.counts[c] {
                        let at = self.data[c * 2] as usize + i as usize;
                        self.data[at] = s.light as u32;
                        self.cursor[c] = i + 1;
                    }
                }
            }
        }
        self.stats = stats;
    }

    /// Cluster index for a normalised screen position (0..1, y down) and a view depth: mirrors the shader.
    pub fn cluster_at(u: f32, v: f32, depth: f32) -> usize {
        let x = ((u * CL_NX as f32) as usize).min(CL_NX - 1);
        let y = ((v * CL_NY as f32) as usize).min(CL_NY - 1);
        (slice_of(depth) * CL_NY + y) * CL_NX + x
    }

    pub fn lights_in(&self, cluster: usize) -> &[u32] {
        let (o, n) = (self.data[cluster * 2] as usize, self.data[cluster * 2 + 1] as usize);
        &self.data[o..o + n]
    }
}

pub struct ClusterPass {
    pub light_buffer: wgpu::Buffer,
    pub cluster_buffer: wgpu::Buffer,
    scratch: Vec<(f32, usize)>,
    spheres: Vec<(Vec3, f32)>,
    bytes: Vec<u8>,
    binner: Binner,
    pub stats: ClusterStats,
}

impl ClusterPass {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let light_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lights"),
            size: 16 + (LIGHT_BUFFER_CAPACITY * std::mem::size_of::<GpuLight>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let cluster_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("light clusters"),
            size: (16 + (CLUSTER_COUNT * 2 + INDEX_CAPACITY) * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Valid empty state until the first `prepare`: one cluster, no lights.
        queue.write_buffer(&cluster_buffer, 0, bytemuck::cast_slice(&[1u32, 1, 1, 0, 2, 0]));
        queue.write_buffer(&light_buffer, 0, bytemuck::cast_slice(&[0u32, 0, 0, 0]));
        Self { light_buffer, cluster_buffer, scratch: Vec::new(), spheres: Vec::new(), bytes: Vec::new(), binner: Binner::default(), stats: ClusterStats::default() }
    }

    /// Frame step 5 (CPU part, run early because the light count feeds the globals). Keeps the nearest
    /// `settings.max_lights` lights, uploads them, bins them into the froxel grid and uploads that.
    /// `spot_shadows`: (index into `frame.lights`, lamp shadow slot) pairs from `ShadowPass::select_spots`.
    pub fn prepare(&mut self, queue: &wgpu::Queue, frame: &crate::types::RenderFrame, settings: &crate::settings::RenderSettings, render_size: (u32, u32), spot_shadows: &[(usize, u32)]) -> u32 {
        let cap = (settings.max_lights as usize).min(LIGHT_BUFFER_CAPACITY);
        let cam = frame.camera.pos;
        self.scratch.clear();
        for (i, l) in frame.lights.iter().enumerate() {
            if !(l.radius > 0.0 && l.radius.is_finite() && l.pos.is_finite() && l.intensity > 0.0) {
                continue;
            }
            // Distance to the light's influence sphere (negative when the camera is inside it).
            self.scratch.push(((l.pos - cam).length() - l.radius, i));
        }
        if self.scratch.len() > cap {
            self.scratch.sort_by(|a, b| a.0.total_cmp(&b.0));
            self.scratch.truncate(cap);
        }
        let n = self.scratch.len();
        self.bytes.clear();
        self.bytes.extend_from_slice(bytemuck::cast_slice(&[n as u32, 0, 0, 0]));
        self.spheres.clear();
        for &(_, i) in &self.scratch {
            let l = &frame.lights[i];
            let mut g = pack_light(l);
            if let Some(&(_, slot)) = spot_shadows.iter().find(|(li, _)| *li == i) {
                g.spot_params[1] = slot as f32;
            }
            self.bytes.extend_from_slice(bytemuck::bytes_of(&g));
            self.spheres.push(light_bounds(l));
        }
        queue.write_buffer(&self.light_buffer, 0, &self.bytes);

        let aspect = render_size.0.max(1) as f32 / render_size.1.max(1) as f32;
        let ty = (frame.camera.fov_y * 0.5).tan();
        // The viewmodel is drawn with a narrower FOV but shares these tiles through its fragment coordinates; the
        // grid itself is built for the world camera, which is what the tiles' world-space extents assume. Viewmodel
        // pixels sit in the nearest slices, where lights that reach the camera cover every tile anyway.
        self.binner.bin(&frame.camera.view_matrix(), (ty * aspect, ty), &self.spheres);
        self.stats = self.binner.stats;
        queue.write_buffer(&self.cluster_buffer, 0, bytemuck::cast_slice(&[CL_NX as u32, CL_NY as u32, CL_NZ as u32, 0]));
        queue.write_buffer(&self.cluster_buffer, 16, bytemuck::cast_slice(&self.binner.data));
        n as u32
    }

    /// Frame step 5 (GPU part). Binning is on the CPU, so nothing to record.
    pub fn record(&mut self, _ctx: &mut PassCtx, _enc: &mut wgpu::CommandEncoder) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use nocturne_core::Rng;

    fn view() -> Mat4 {
        crate::math::look_at_rh(Vec3::new(3.0, 2.0, 5.0), Vec3::new(0.0, 1.0, -20.0), Vec3::Y)
    }

    #[test]
    fn slices_are_monotonic_and_cover_the_range() {
        assert_eq!(slice_of(0.0), 0);
        assert_eq!(slice_of(CL_Z_NEAR), 0);
        assert_eq!(slice_of(1.0e6), CL_NZ - 1);
        let mut prev = 0;
        for i in 0..4000 {
            let z = 0.05 + i as f32 * 0.1;
            let k = slice_of(z);
            assert!(k >= prev);
            prev = k;
        }
        for k in 1..CL_NZ {
            assert_eq!(slice_of(slice_near(k) * 1.0001), k);
            assert_eq!(slice_of(slice_near(k) * 0.9999), k - 1);
        }
    }

    /// The property that matters: any visible point inside a light's sphere finds that light in its cluster.
    #[test]
    fn binning_is_conservative() {
        let v = view();
        let inv = v.inverse();
        let (tx, ty) = (0.9f32, 0.6f32);
        let mut rng = Rng::new(7);
        let mut spheres = Vec::new();
        for _ in 0..120 {
            let c = inv.transform_point3(Vec3::new(rng.range(-60.0, 60.0), rng.range(-30.0, 30.0), -rng.range(-10.0, 250.0)));
            spheres.push((c, rng.range(0.3, 28.0)));
        }
        let mut b = Binner::default();
        b.bin(&v, (tx, ty), &spheres);
        let mut checked = 0;
        for _ in 0..200_000 {
            // Random point in the view frustum.
            let z = rng.range(0.03, 300.0);
            let (nx, ny) = (rng.range(-1.0, 1.0), rng.range(-1.0, 1.0));
            let pv = Vec3::new(nx * z * tx, ny * z * ty, -z);
            let pw = inv.transform_point3(pv);
            let cluster = Binner::cluster_at(nx * 0.5 + 0.5, 0.5 - ny * 0.5, z);
            let list = b.lights_in(cluster);
            for (i, (c, r)) in spheres.iter().enumerate() {
                if (pw - *c).length() < *r * 0.999 {
                    checked += 1;
                    assert!(list.contains(&(i as u32)), "light {i} missing from cluster {cluster} for a point inside it (z {z})");
                }
            }
        }
        assert!(checked > 10_000, "the test must actually exercise inside-points ({checked})");
    }

    #[test]
    fn binning_is_reasonably_tight() {
        // One small light far away must not flood the grid.
        let v = view();
        let inv = v.inverse();
        let c = inv.transform_point3(Vec3::new(4.0, 1.0, -60.0));
        let mut b = Binner::default();
        b.bin(&v, (0.9, 0.6), &[(c, 3.0)]);
        assert!(b.stats.occupied_clusters > 0);
        assert!(b.stats.occupied_clusters < 40, "a 3 m light at 60 m touched {} clusters", b.stats.occupied_clusters);
        // A light fully behind the camera touches nothing.
        let behind = inv.transform_point3(Vec3::new(0.0, 0.0, 30.0));
        b.bin(&v, (0.9, 0.6), &[(behind, 5.0)]);
        assert_eq!(b.stats.references, 0);
    }

    #[test]
    fn spot_bounds_contain_the_cone() {
        let mut rng = Rng::new(3);
        for &outer in &[0.2f32, 0.6, 0.9, 1.3] {
            let l = Light { pos: Vec3::new(1.0, 5.0, -2.0), radius: 20.0, color: [1.0; 3], intensity: 1.0, kind: LightKind::Spot { dir: Vec3::new(0.3, -1.0, 0.2), inner: outer * 0.5, outer }, casts_shadow: false };
            let d = Vec3::new(0.3, -1.0, 0.2).normalize();
            let (c, r) = light_bounds(&l);
            for _ in 0..4000 {
                // Random point inside the cone and range.
                let dir = (d + rng.in_sphere() * 2.0).normalize();
                if dir.dot(d) < outer.cos() {
                    continue;
                }
                let p = l.pos + dir * rng.range(0.0, 20.0);
                assert!((p - c).length() <= r * 1.001, "cone point outside bounds (outer {outer})");
            }
            assert!(r <= 20.0 * 1.001 || outer >= std::f32::consts::FRAC_PI_4);
        }
    }
}
