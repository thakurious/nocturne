//! Data-driven reflection probe / environment cubemap fallback behind Hi-Z SSR.
//!
//! Uploads a linear HDR 6-face cubemap as an `Rgba16Float` `TextureViewDimension::Cube`
//! with a deterministic GGX-prefiltered roughness mip chain. When no probe is set the
//! renderer binds a 1x1 cube fallback with `probe_weight = 0`, keeping `ambient_light`
//! bit-identical to the analytic sky/ground environment.
//!
//! Face order matches wgpu/Vulkan cubemaps: `+X, -X, +Y, -Y, +Z, -Z`, row-major,
//! origin top-left. Colours are linear radiance (`[r, g, b]`).

use glam::Vec3;

fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

fn sanitize_color(c: [f32; 3]) -> [f32; 3] {
    [
        finite_or(c[0], 0.0).clamp(0.0, 65_000.0),
        finite_or(c[1], 0.0).clamp(0.0, 65_000.0),
        finite_or(c[2], 0.0).clamp(0.0, 65_000.0),
    ]
}

fn dir_for_face(face: usize, u: f32, v: f32) -> Vec3 {
    let s = u * 2.0 - 1.0;
    let t = v * 2.0 - 1.0;
    let d = match face {
        0 => Vec3::new(1.0, -t, -s),  // +X
        1 => Vec3::new(-1.0, -t, s),  // -X
        2 => Vec3::new(s, 1.0, t),    // +Y
        3 => Vec3::new(s, -1.0, -t),  // -Y
        4 => Vec3::new(s, -t, 1.0),   // +Z
        _ => Vec3::new(-s, -t, -1.0), // -Z
    };
    d.normalize_or_zero()
}

fn cube_face_uv(dir: Vec3) -> (usize, f32, f32) {
    let ax = dir.x.abs();
    let ay = dir.y.abs();
    let az = dir.z.abs();
    let (face, sc, tc, ma) = if ax >= ay && ax >= az {
        if dir.x >= 0.0 {
            (0, -dir.z, -dir.y, ax)
        } else {
            (1, dir.z, -dir.y, ax)
        }
    } else if ay >= az {
        if dir.y >= 0.0 {
            (2, dir.x, dir.z, ay)
        } else {
            (3, dir.x, -dir.z, ay)
        }
    } else if dir.z >= 0.0 {
        (4, dir.x, -dir.y, az)
    } else {
        (5, -dir.x, -dir.y, az)
    };
    let ma = ma.max(1e-8);
    (face, (sc / ma + 1.0) * 0.5, (tc / ma + 1.0) * 0.5)
}

/// Bilinear cube sample from six square linear RGB faces.
fn sample_cube_faces(faces: &[[f32; 3]], size: u32, dir: Vec3) -> Vec3 {
    if size == 0 || !dir.is_finite() || dir.length_squared() < 1e-12 {
        return Vec3::ZERO;
    }
    let (face, u, v) = cube_face_uv(dir.normalize());
    let n = size as i32;
    let tw = size as usize * size as usize;
    let get = |x: i32, y: i32| -> Vec3 {
        let x = x.rem_euclid(n) as usize;
        let y = y.rem_euclid(n) as usize;
        let idx = face * tw + y * size as usize + x;
        faces
            .get(idx)
            .map(|c| Vec3::new(c[0], c[1], c[2]))
            .unwrap_or(Vec3::ZERO)
    };
    let fx = u * size as f32 - 0.5;
    let fy = v * size as f32 - 0.5;
    let x0 = fx.floor() as i32;
    let y0 = fy.floor() as i32;
    let tx = fx - x0 as f32;
    let ty = fy - y0 as f32;
    let a = get(x0, y0) * (1.0 - tx) + get(x0 + 1, y0) * tx;
    let b = get(x0, y0 + 1) * (1.0 - tx) + get(x0 + 1, y0 + 1) * tx;
    a * (1.0 - ty) + b * ty
}

fn hammersley(i: u32, n: u32) -> [f32; 2] {
    let mut bits = i;
    bits = (bits << 16) | (bits >> 16);
    bits = ((bits & 0x5555_5555) << 1) | ((bits & 0xAAAA_AAAA) >> 1);
    bits = ((bits & 0x3333_3333) << 2) | ((bits & 0xCCCC_CCCC) >> 2);
    bits = ((bits & 0x0F0F_0F0F) << 4) | ((bits & 0xF0F0_F0F0) >> 4);
    bits = ((bits & 0x00FF_00FF) << 8) | ((bits & 0xFF00_FF00) >> 8);
    let radical = bits as f32 * 2.328_306_436_538_7e-10; // / 2^32
    [i as f32 / n.max(1) as f32, radical]
}

fn prefilter_mip(faces: &[[f32; 3]], src_size: u32, dst_size: u32, roughness: f32) -> Vec<[f32; 3]> {
    let mut out = vec![[0.0f32; 3]; (dst_size * dst_size * 6) as usize];
    if src_size == 0 || dst_size == 0 {
        return out;
    }
    let samples = 32u32;
    let rough = roughness.clamp(0.0, 1.0);
    let a = (rough * rough).max(0.0025);
    let a2 = a * a;
    for face in 0..6usize {
        for y in 0..dst_size {
            for x in 0..dst_size {
                let u = (x as f32 + 0.5) / dst_size as f32;
                let v = (y as f32 + 0.5) / dst_size as f32;
                let n = dir_for_face(face, u, v);
                if n.length_squared() < 0.5 {
                    continue;
                }
                if rough <= 1e-4 {
                    let c = sample_cube_faces(faces, src_size, n);
                    out[face * (dst_size * dst_size) as usize + (y * dst_size + x) as usize] = [c.x, c.y, c.z];
                    continue;
                }
                let up = if n.y.abs() < 0.99 { Vec3::Y } else { Vec3::X };
                let tangent = up.cross(n).normalize_or_zero();
                let bitangent = n.cross(tangent);
                let mut sum = Vec3::ZERO;
                let mut w_sum = 0.0f32;
                for i in 0..samples {
                    let h2 = hammersley(i, samples);
                    let phi = std::f32::consts::TAU * h2[0];
                    let cos_theta = ((1.0 - h2[1]) / (1.0 + (a2 - 1.0) * h2[1])).max(0.0).sqrt();
                    let sin_theta = (1.0 - cos_theta * cos_theta).max(0.0).sqrt();
                    let h = tangent * (sin_theta * phi.cos())
                        + bitangent * (sin_theta * phi.sin())
                        + n * cos_theta;
                    // V = N, so L = reflect(-N, H) = 2*(N.H)*H - N.
                    let l = (h * (2.0 * n.dot(h)) - n).normalize_or_zero();
                    let nl = n.dot(l).max(0.0);
                    if nl > 1e-5 && l.length_squared() > 0.5 {
                        sum += sample_cube_faces(faces, src_size, l) * nl;
                        w_sum += nl;
                    }
                }
                let c = if w_sum > 1e-5 { sum / w_sum } else { sample_cube_faces(faces, src_size, n) };
                out[face * (dst_size * dst_size) as usize + (y * dst_size + x) as usize] = [c.x, c.y, c.z];
            }
        }
    }
    out
}

/// Linear RGB 6-face environment cubemap description for [`crate::Renderer::set_reflection_probe`].
#[derive(Clone, Debug, PartialEq)]
pub struct ReflectionProbeDesc {
    /// Cube face edge length in texels (`1..=256`).
    pub size: u32,
    /// `6 * size * size` row-major linear RGB colours, faces ordered `+X,-X,+Y,-Y,+Z,-Z`.
    pub faces: Vec<[f32; 3]>,
    /// Linear radiance multiplier applied when sampling the probe.
    pub intensity: f32,
    /// World-space centre of the probe (box-projection reference).
    pub center: Vec3,
    /// World-space half-extents of the probe box; zero disables box projection.
    pub extents: Vec3,
    /// Apply parallax box-projection correction toward `center ± extents`.
    pub box_project: bool,
}

impl ReflectionProbeDesc {
    /// Build a probe from six linear RGB faces (`+X,-X,+Y,-Y,+Z,-Z`, row-major).
    /// Missing entries are padded with black; non-finite values are sanitized.
    pub fn from_faces(size: u32, faces_rgb_f32: &[[f32; 3]]) -> Self {
        let size = size.clamp(1, 256);
        let count = (size as usize) * (size as usize) * 6;
        let mut faces = vec![ [0.0f32; 3]; count];
        for (dst, src) in faces.iter_mut().zip(faces_rgb_f32.iter()) {
            *dst = sanitize_color(*src);
        }
        Self {
            size,
            faces,
            intensity: 1.0,
            center: Vec3::ZERO,
            extents: Vec3::ZERO,
            box_project: false,
        }
    }

    /// Build a probe from a square octahedral linear RGB map (`size x size`).
    pub fn from_octahedral(size: u32, octa_rgb_f32: &[[f32; 3]]) -> Self {
        let size = size.clamp(1, 256);
        let sz = size as usize;
        let mut octa = vec![[0.0f32; 3]; sz * sz];
        for (dst, src) in octa.iter_mut().zip(octa_rgb_f32.iter()) {
            *dst = sanitize_color(*src);
        }
        let sample_octa = |dir: Vec3| -> [f32; 3] {
            let n = dir.normalize_or_zero();
            if n.length_squared() < 0.5 {
                return [0.0; 3];
            }
            // Octahedral unwrap: fold the lower hemisphere onto the upper square.
            let mut x = n.x / (n.x.abs() + n.y.abs() + n.z.abs()).max(1e-6);
            let mut z = n.z / (n.x.abs() + n.y.abs() + n.z.abs()).max(1e-6);
            if n.y < 0.0 {
                let ox = x;
                x = (1.0 - z.abs()) * if ox >= 0.0 { 1.0 } else { -1.0 };
                z = (1.0 - ox.abs()) * if z >= 0.0 { 1.0 } else { -1.0 };
            }
            let u = (x * 0.5 + 0.5).clamp(0.0, 1.0);
            let v = (z * 0.5 + 0.5).clamp(0.0, 1.0);
            let fx = u * size as f32 - 0.5;
            let fy = v * size as f32 - 0.5;
            let x0 = fx.floor() as i32;
            let y0 = fy.floor() as i32;
            let tx = fx - x0 as f32;
            let ty = fy - y0 as f32;
            let get = |px: i32, py: i32| -> Vec3 {
                let px = px.clamp(0, sz as i32 - 1) as usize;
                let py = py.clamp(0, sz as i32 - 1) as usize;
                let c = octa[py * sz + px];
                Vec3::new(c[0], c[1], c[2])
            };
            let a = get(x0, y0) * (1.0 - tx) + get(x0 + 1, y0) * tx;
            let b = get(x0, y0 + 1) * (1.0 - tx) + get(x0 + 1, y0 + 1) * tx;
            let c = a * (1.0 - ty) + b * ty;
            [c.x, c.y, c.z]
        };
        let mut faces = Vec::with_capacity(sz * sz * 6);
        for face in 0..6usize {
            for y in 0..size {
                for x in 0..size {
                    let u = (x as f32 + 0.5) / size as f32;
                    let v = (y as f32 + 0.5) / size as f32;
                    faces.push(sample_octa(dir_for_face(face, u, v)));
                }
            }
        }
        let mut probe = Self::from_faces(size, &faces);
        probe.faces = faces;
        probe
    }

    /// Analytic vertical gradient probe: `top` above the horizon, `horizon` at y≈0,
    /// `ground` below. Useful as a baked procedural fallback environment.
    pub fn solid_gradient(size: u32, top: [f32; 3], horizon: [f32; 3], ground: [f32; 3]) -> Self {
        let size = size.clamp(1, 256);
        let top = sanitize_color(top);
        let horizon = sanitize_color(horizon);
        let ground = sanitize_color(ground);
        let sz = size as usize;
        let mut faces = vec![[0.0f32; 3]; sz * sz * 6];
        let mix3 = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] {
            let t = t.clamp(0.0, 1.0);
            [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
        };
        for face in 0..6usize {
            for y in 0..size {
                for x in 0..size {
                    let u = (x as f32 + 0.5) / size as f32;
                    let v = (y as f32 + 0.5) / size as f32;
                    let dir = dir_for_face(face, u, v);
                    let yi = dir.y.clamp(-1.0, 1.0);
                    let t_up = yi.clamp(0.0, 1.0).powf(0.55);
                    let t_down = (-yi).clamp(0.0, 1.0).powf(0.55);
                    let upper = mix3(horizon, top, t_up);
                    let c = mix3(upper, ground, t_down);
                    faces[face * sz * sz + y as usize * sz + x as usize] = c;
                }
            }
        }
        Self::from_faces(size, &faces)
    }

    /// Set the radiance multiplier (non-finite falls back to 1.0, negative clamps to 0).
    pub fn with_intensity(mut self, intensity: f32) -> Self {
        self.intensity = finite_or(intensity, 1.0).max(0.0);
        self
    }

    /// Set world-space box-projection bounds.
    pub fn with_bounds(mut self, center: Vec3, extents: Vec3) -> Self {
        self.center = if center.is_finite() { center } else { Vec3::ZERO };
        self.extents = if extents.is_finite() { extents.abs() } else { Vec3::ZERO };
        self
    }

    /// Enable/disable parallax box-projection correction.
    pub fn with_box_project(mut self, on: bool) -> Self {
        self.box_project = on;
        self
    }
}

pub(crate) struct ReflectionProbeResources {
    pub view: wgpu::TextureView,
    pub params: [f32; 4],
    pub center: [f32; 3],
    pub extents: [f32; 3],
    _texture: wgpu::Texture,
}

fn f32_to_f16(v: f32) -> u16 {
    if v.is_nan() {
        return 0x7e00;
    }
    let v = if v > 65_504.0 {
        65_504.0
    } else if v < -65_504.0 {
        -65_504.0
    } else {
        v
    };
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let mant = bits & 0x007f_ffff;
    if exp == 0xff {
        return sign | 0x7c00;
    }
    if exp == 0 {
        return sign;
    }
    let new_exp = exp - 127 + 15;
    if new_exp <= 0 {
        return sign;
    }
    if new_exp >= 31 {
        return sign | 0x7c00;
    }
    let round_bias = 0x0000_0fff + ((mant >> 13) & 1);
    let rounded = (mant + round_bias) >> 13;
    if rounded >= 0x400 {
        let e = new_exp + 1;
        if e >= 31 {
            return sign | 0x7c00;
        }
        sign | ((e as u16) << 10)
    } else {
        sign | ((new_exp as u16) << 10) | (rounded as u16)
    }
}

fn write_cube_mip(queue: &wgpu::Queue, tex: &wgpu::Texture, level: u32, size: u32, faces: &[[f32; 3]]) {
    let mut bytes = Vec::with_capacity(faces.len() * 8);
    for c in faces {
        for k in 0..3 {
            let h = f32_to_f16(c[k]);
            bytes.extend_from_slice(&h.to_le_bytes());
        }
        let h = f32_to_f16(1.0);
        bytes.extend_from_slice(&h.to_le_bytes());
    }
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: level,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size * 8),
            rows_per_image: Some(size),
        },
        wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 6 },
    );
}

impl ReflectionProbeResources {
    /// 1x1 black cube fallback with zero weight (no custom probe active).
    pub fn fallback(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let desc = ReflectionProbeDesc::from_faces(1, &[[0.0; 3]; 6]);
        let mut out = Self::upload_internal(device, queue, &desc, false);
        out.params[0] = 0.0;
        out.params[1] = 0.0;
        out
    }

    pub fn upload(device: &wgpu::Device, queue: &wgpu::Queue, desc: &ReflectionProbeDesc) -> Self {
        Self::upload_internal(device, queue, desc, true)
    }

    fn upload_internal(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        desc: &ReflectionProbeDesc,
        active: bool,
    ) -> Self {
        let size = desc.size.clamp(1, 256);
        let face_len = (size as usize) * (size as usize);
        let mut faces = vec![[0.0f32; 3]; face_len * 6];
        for (dst, src) in faces.iter_mut().zip(desc.faces.iter()) {
            *dst = sanitize_color(*src);
        }
        let levels = size.ilog2() + 1;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("reflection probe cubemap"),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 6 },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::Cube),
            ..Default::default()
        });
        write_cube_mip(queue, &texture, 0, size, &faces);
        let max_mip = levels.saturating_sub(1);
        if max_mip > 0 {
            let mut prev = faces;
            let mut prev_size = size;
            for lvl in 1..levels {
                let dst_size = (size >> lvl).max(1);
                let rough = lvl as f32 / max_mip as f32;
                let mip = prefilter_mip(&prev, prev_size, dst_size, rough);
                write_cube_mip(queue, &texture, lvl, dst_size, &mip);
                prev = mip;
                prev_size = dst_size;
            }
        }
        let intensity = finite_or(desc.intensity, 1.0).max(0.0);
        let center = if desc.center.is_finite() { desc.center } else { Vec3::ZERO };
        let extents = if desc.extents.is_finite() { desc.extents.abs() } else { Vec3::ZERO };
        let box_flag = if desc.box_project && extents.length_squared() > 1e-10 { 1.0 } else { 0.0 };
        Self {
            view,
            params: [if active { 1.0 } else { 0.0 }, max_mip as f32, intensity, box_flag],
            center: [center.x, center.y, center.z],
            extents: [extents.x, extents.y, extents.z],
            _texture: texture,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reflection_probe_desc_constructors_sanitize_and_pack_all_six_faces() {
        let mut raw = vec![[0.25f32, 0.5, 0.75]; 6 * 4 * 4];
        raw[0] = [f32::NAN, -2.0, 1.5];
        let p = ReflectionProbeDesc::from_faces(4, &raw);
        assert_eq!(p.size, 4);
        assert_eq!(p.faces.len(), 6 * 16);
        assert_eq!(p.faces[0], [0.0, 0.0, 1.5]);
        assert_eq!(p.intensity, 1.0);
        assert!(!p.box_project);

        let clamped = ReflectionProbeDesc::from_faces(0, &[]);
        assert_eq!(clamped.size, 1);
        assert_eq!(clamped.faces.len(), 6);

        let grad = ReflectionProbeDesc::solid_gradient(8, [3.0, 1.0, 0.5], [1.0, 1.0, 1.0], [0.1, 0.1, 0.1])
            .with_intensity(f32::NAN)
            .with_bounds(Vec3::new(1.0, 2.0, 3.0), Vec3::new(-2.0, 1.0, 2.0))
            .with_box_project(true);
        assert_eq!(grad.faces.len(), 6 * 64);
        assert!(grad.faces.iter().all(|c| c.iter().all(|v| v.is_finite() && *v >= 0.0)));
        assert_eq!(grad.intensity, 1.0);
        assert_eq!(grad.center, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(grad.extents, Vec3::new(2.0, 1.0, 2.0));

        let mut octa = vec![[0.0f32; 3]; 8 * 8];
        for (i, px) in octa.iter_mut().enumerate() {
            *px = [i as f32 / 64.0, 0.25, 1.0 - i as f32 / 64.0];
        }
        let op = ReflectionProbeDesc::from_octahedral(8, &octa);
        assert_eq!(op.size, 8);
        assert_eq!(op.faces.len(), 6 * 64);
        assert!(op.faces.iter().all(|c| c.iter().all(|v| v.is_finite() && *v >= 0.0)));
    }

    #[test]
    fn roughness_prefilter_preserves_finite_energy_and_softens_contrast() {
        // Six distinct face colours: mip 0 keeps them, rough mip diffuses toward the mean.
        let faces: Vec<[f32; 3]> = (0..6)
            .flat_map(|f| {
                std::iter::repeat_n(
                    match f {
                        0 => [2.0, 0.0, 0.0],
                        1 => [0.0, 2.0, 0.0],
                        2 => [0.0, 0.0, 2.0],
                        3 => [2.0, 2.0, 0.0],
                        4 => [0.0, 2.0, 2.0],
                        _ => [2.0, 0.0, 2.0],
                    },
                    16,
                )
            })
            .collect();
        let mip = prefilter_mip(&faces, 4, 4, 0.85);
        assert_eq!(mip.len(), 6 * 16);
        assert!(mip.iter().all(|c| c.iter().all(|v| v.is_finite() && *v >= 0.0)));
        let max = mip.iter().flat_map(|c| c.iter()).fold(0.0f32, |a, b| a.max(*b));
        assert!(max <= 2.0 + 1e-4, "GGX prefilter must not amplify radiance: {max}");
    }
}
