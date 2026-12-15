//! CPU-side mesh and texture data. Produced by nocturne_procgen, consumed by nocturne_render.

use crate::geom::Aabb;
use glam::{Mat4, Vec3};

/// Indexed triangle list, counter-clockwise front faces.
/// All per-vertex arrays have the same length. `tangents.w` is the bitangent sign
/// (`bitangent = cross(normal, tangent.xyz) * tangent.w`).
/// `colors` is a general-purpose per-vertex RGBA (linear); convention: rgb = albedo tint, a = baked AO / wind weight.
#[derive(Clone, Debug, Default)]
pub struct MeshData {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub tangents: Vec<[f32; 4]>,
    pub uvs: Vec<[f32; 2]>,
    pub colors: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
}

impl MeshData {
    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }
    pub fn aabb(&self) -> Aabb {
        let mut b = Aabb::EMPTY;
        for p in &self.positions {
            b.grow(Vec3::from_array(*p));
        }
        b
    }
    /// True when every attribute array matches `positions` and all indices are in range.
    pub fn is_consistent(&self) -> bool {
        let n = self.positions.len();
        self.normals.len() == n
            && self.tangents.len() == n
            && self.uvs.len() == n
            && self.colors.len() == n
            && self.indices.len() % 3 == 0
            && self.indices.iter().all(|&i| (i as usize) < n)
    }
    /// Fill any missing attribute arrays with defaults so the mesh is consistent.
    pub fn fill_missing(&mut self) {
        let n = self.positions.len();
        self.normals.resize(n, [0.0, 1.0, 0.0]);
        self.tangents.resize(n, [1.0, 0.0, 0.0, 1.0]);
        self.uvs.resize(n, [0.0, 0.0]);
        self.colors.resize(n, [1.0, 1.0, 1.0, 1.0]);
    }
    /// Append `other` transformed by `m` (normals/tangents by the rotation part; assumes no shear).
    pub fn append(&mut self, other: &MeshData, m: &Mat4) {
        let base = self.positions.len() as u32;
        let nm = glam::Mat3::from_mat4(*m).inverse().transpose();
        for p in &other.positions {
            self.positions.push(m.transform_point3(Vec3::from_array(*p)).to_array());
        }
        for n in &other.normals {
            self.normals.push((nm * Vec3::from_array(*n)).normalize_or_zero().to_array());
        }
        for t in &other.tangents {
            let v = (glam::Mat3::from_mat4(*m) * Vec3::new(t[0], t[1], t[2])).normalize_or_zero();
            self.tangents.push([v.x, v.y, v.z, t[3]]);
        }
        self.uvs.extend_from_slice(&other.uvs);
        self.colors.extend_from_slice(&other.colors);
        self.indices.extend(other.indices.iter().map(|i| i + base));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextureKind {
    /// sRGB-encoded colour (albedo).
    Srgb,
    /// Linear data (normal maps, ORM).
    Linear,
}

/// RGBA8 image, row-major, top-left origin. `pixels.len() == width * height * 4`.
///
/// Material texture conventions (all generated procedurally, all square power-of-two):
/// - albedo: `Srgb`, rgb = base colour, a = unused (1).
/// - normal: `Linear`, tangent-space, rgb = n * 0.5 + 0.5, +Y up (OpenGL convention).
/// - orm:    `Linear`, r = ambient occlusion, g = roughness, b = metallic, a = height (0..1, optional).
#[derive(Clone, Debug)]
pub struct TextureData {
    pub width: u32,
    pub height: u32,
    pub kind: TextureKind,
    pub pixels: Vec<u8>,
}

impl TextureData {
    pub fn new(width: u32, height: u32, kind: TextureKind) -> Self {
        Self { width, height, kind, pixels: vec![0; (width * height * 4) as usize] }
    }
    pub fn solid(width: u32, height: u32, kind: TextureKind, rgba: [u8; 4]) -> Self {
        let mut t = Self::new(width, height, kind);
        for px in t.pixels.chunks_exact_mut(4) {
            px.copy_from_slice(&rgba);
        }
        t
    }
    #[inline]
    pub fn put(&mut self, x: u32, y: u32, rgba: [u8; 4]) {
        let i = ((y * self.width + x) * 4) as usize;
        self.pixels[i..i + 4].copy_from_slice(&rgba);
    }
    #[inline]
    pub fn get(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        [self.pixels[i], self.pixels[i + 1], self.pixels[i + 2], self.pixels[i + 3]]
    }
}
