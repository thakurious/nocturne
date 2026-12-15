//! Engine hemisphere octahedral impostors: CPU math, descriptors and runtime instance types (wave 5 W5-9a).
//!
//! Follows the Blueprint Bin guide `tree-impostor-capture--samg-coder-procthreetree`: a `grid x grid` atlas of
//! hemisphere views (default 5 x 5, 128 px tiles = 640 x 640) baked from any uploaded mesh/material parts, with a
//! second lighting-independent normal+AO atlas. The runtime draws each species as one instanced billboard quad and
//! shades it dynamically with the scene sun, shadows, sky ambient, fog and TAA velocity. Generic and game-agnostic:
//! no species names, biomes or game-crate dependencies belong here.
//!
//! The exact mapping is the guide's folded hemisphere grid: for view `(i, j)` of a `g`-view grid,
//! `x = (i + j) / (g - 1) - 1`, `z = (i - j) / (g - 1)`, `y = max(0, 1 - |x| - |z|)`, normalised and yawed around `+Y`.
//! Its inverse first removes the yaw, clamps `y >= 0`, folds onto the L1 octahedron and maps back to grid coordinates.

use crate::types::{MaterialId, MeshId};
use glam::{Mat4, Quat, Vec2, Vec3};

/// Handle to a baked impostor atlas (`Renderer::bake_impostor`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ImpostorId(pub u32);

/// Bake parameters. `grid` is clamped to `3..=13`, `tile_size` to `32..=512` by the baker.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImpostorDesc {
    /// Views per axis (default 5 -> 25 hemisphere views).
    pub grid: u32,
    /// Pixels per atlas tile (default 128 -> 640 x 640 atlas for grid 5).
    pub tile_size: u32,
    /// Base yaw rotation around `+Y` applied to every capture direction (radians).
    pub yaw_rad: f32,
    /// Alpha test threshold used by bake and runtime (default 0.45).
    pub alpha_cutoff: f32,
}

impl Default for ImpostorDesc {
    fn default() -> Self {
        Self { grid: 5, tile_size: 128, yaw_rad: 0.0, alpha_cutoff: 0.45 }
    }
}

impl ImpostorDesc {
    /// The descriptor with the same clamps the baker applies to `grid` and `tile_size`.
    pub fn clamped(&self) -> Self {
        Self {
            grid: self.grid.clamp(3, 13),
            tile_size: self.tile_size.clamp(32, 512),
            yaw_rad: self.yaw_rad,
            alpha_cutoff: self.alpha_cutoff,
        }
    }
}

/// One mesh + material contribution to an impostor bake, positioned in the impostor's object space.
#[derive(Clone, Copy, Debug)]
pub struct ImpostorBakePart {
    pub mesh: MeshId,
    pub material: MaterialId,
    /// Object-space transform applied to the mesh before capture (e.g. trunk/canopy placement).
    pub local: Mat4,
}

/// Metadata of a baked impostor atlas (in object space, before instance placement).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImpostorMeta {
    /// Object-space bounding sphere centre of the baked parts.
    pub center: Vec3,
    /// Padded bounding sphere radius used for both capture and quad sizing.
    pub radius: f32,
    /// Clamped views per axis.
    pub grid: u32,
    /// Clamped pixels per tile.
    pub tile_size: u32,
    /// Base capture yaw in radians.
    pub yaw_rad: f32,
    /// Runtime alpha test threshold.
    pub alpha_cutoff: f32,
    /// Persistent atlas VRAM: `2 * (grid * tile_size)^2 * 4` bytes (albedo+alpha and normal+AO).
    pub vram_bytes: u64,
}

/// One runtime impostor billboard instance.
#[derive(Clone, Copy, Debug)]
pub struct ImpostorInstance {
    /// Atlas to draw.
    pub impostor: ImpostorId,
    /// Render-space base origin, identical to the 3D mesh's translation.
    pub position: Vec3,
    /// Previous frame render-space base origin (for TAA velocity).
    pub prev_position: Vec3,
    /// Uniform scale.
    pub scale: f32,
    /// Rotation around `+Y` in radians.
    pub yaw: f32,
    /// Linear RGB multiplier.
    pub tint: [f32; 3],
    /// `1.0` opaque; `(0, 1)` standard screen-door fade-out; `(-1, 0)` complementary fade-in with opacity `-fade`;
    /// `0.0` culled/invisible.
    pub fade: f32,
}

impl ImpostorInstance {
    /// Opaque instance; `prev_position` starts equal to `position`, tint white, fade 1.
    pub fn new(impostor: ImpostorId, position: Vec3, scale: f32, yaw: f32) -> Self {
        Self { impostor, position, prev_position: position, scale, yaw, tint: [1.0; 3], fade: 1.0 }
    }

    /// Complementary fade-in: opacity `alpha` (1 = fully opaque, 0 = invisible), cross-fading without gaps/overlap
    /// against a 3D mesh using `with_fade_out(1.0 - alpha)` at the same screen position.
    pub fn with_fade_in(mut self, alpha: f32) -> Self {
        self.fade = -alpha.clamp(0.0, 1.0);
        self
    }

    /// Standard fade-out: opacity `alpha` (1 = fully opaque, 0 = invisible).
    pub fn with_fade_out(mut self, alpha: f32) -> Self {
        self.fade = alpha.clamp(0.0, 1.0);
        self
    }
}

/// Capture direction for view `(i, j)` of a `grid`-view hemisphere atlas, yawed around `+Y`.
/// The vector points from the object centre toward the capture eye.
pub fn hemisphere_capture_dir(i: u32, j: u32, grid: u32, yaw_rad: f32) -> Vec3 {
    let gm1 = (grid.max(2) - 1) as f32;
    let x = (i + j) as f32 / gm1 - 1.0;
    let z = (i as f32 - j as f32) / gm1;
    let y = (1.0 - x.abs() - z.abs()).max(0.0);
    let d = Vec3::new(x, y, z);
    let d = if d.length_squared() > 1e-16 { d.normalize() } else { Vec3::Y };
    let (s, c) = yaw_rad.sin_cos();
    Vec3::new(d.x * c + d.z * s, d.y, -d.x * s + d.z * c)
}

/// Continuous atlas coordinate `(i, j)` for an object-space direction (inverse of `hemisphere_capture_dir`).
/// Out-of-hemisphere directions from below the object fold onto the horizon.
pub fn dir_to_hemisphere_grid(dir_obj: Vec3, grid: u32, yaw_rad: f32) -> Vec2 {
    let g = grid.max(2);
    let gm1 = (g - 1) as f32;
    let center = Vec2::splat(gm1 * 0.5);
    let d = Quat::from_rotation_y(-yaw_rad) * dir_obj;
    let mut d = Vec3::new(d.x, d.y.max(0.0), d.z);
    let len = d.length();
    if !len.is_finite() || len <= 1e-8 {
        return center;
    }
    d /= len;
    let l1 = d.x.abs() + d.y.abs() + d.z.abs();
    if !l1.is_finite() || l1 <= 1e-8 {
        return center;
    }
    let ox = d.x / l1;
    let oz = d.z / l1;
    let fi = (0.5 * (ox + oz + 1.0) * gm1).clamp(0.0, gm1);
    let fj = (0.5 * (ox - oz + 1.0) * gm1).clamp(0.0, gm1);
    Vec2::new(fi, fj)
}

/// Right-handed orthographic camera basis for a capture/render view direction `dir` (centre -> eye).
/// Returns `(right, up)` with camera forward = `-dir`; near-vertical views use signed `+Z` as the up reference
/// so the basis never degenerates.
pub fn capture_basis(dir: Vec3) -> (Vec3, Vec3) {
    let dir = if dir.length_squared() > 1e-12 { dir.normalize() } else { Vec3::Y };
    let up_ref = if dir.y.abs() > 0.995 {
        Vec3::Z * if dir.y < 0.0 { -1.0 } else { 1.0 }
    } else {
        Vec3::Y
    };
    let right_raw = up_ref.cross(dir);
    let right = if right_raw.length_squared() > 1e-12 { right_raw.normalize() } else { Vec3::X };
    let up_raw = dir.cross(right);
    let up = if up_raw.length_squared() > 1e-12 { up_raw.normalize() } else { Vec3::Y };
    (right, up)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32, eps: f32) -> bool {
        (a - b).abs() <= eps
    }

    #[test]
    fn a1_octahedral_worked_blueprint_case() {
        // grid 3, yaw 0: middle tile (1,1) straight up, four corners on the horizon, all unit length.
        let center = hemisphere_capture_dir(1, 1, 3, 0.0);
        assert!(close(center.x, 0.0, 1e-5) && close(center.y, 1.0, 1e-5) && close(center.z, 0.0, 1e-5), "{center:?}");
        for (i, j) in [(0, 0), (2, 0), (0, 2), (2, 2)] {
            let d = hemisphere_capture_dir(i, j, 3, 0.0);
            assert!(d.y.abs() < 1e-5, "corner ({i},{j}) not on horizon: {}", d.y);
            assert!(close(d.length(), 1.0, 1e-5), "corner ({i},{j}) not unit: {}", d.length());
            assert!(d.x.is_finite() && d.y.is_finite() && d.z.is_finite());
        }
    }

    #[test]
    fn a1_degree_round_trip_across_grids_and_yaws() {
        for &g in &[3u32, 5, 7] {
            for &yaw in &[0.0f32, 0.73, -1.9] {
                for j in 0..g {
                    for i in 0..g {
                        let d = hemisphere_capture_dir(i, j, g, yaw);
                        let f = dir_to_hemisphere_grid(d, g, yaw);
                        assert!(
                            close(f.x, i as f32, 1e-4) && close(f.y, j as f32, 1e-4),
                            "g={g} yaw={yaw} ({i},{j}) -> ({}, {})",
                            f.x,
                            f.y
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a1_capture_basis_is_finite_orthonormal() {
        for dir in [Vec3::Y, Vec3::NEG_Y, Vec3::X, Vec3::Z, Vec3::new(0.3, 0.9, -0.4), Vec3::new(0.0, 0.1, 1.0)] {
            let (right, up) = capture_basis(dir);
            for v in [right, up] {
                assert!(v.is_finite() && !v.x.is_nan() && !v.y.is_nan() && !v.z.is_nan(), "NaN basis for {dir:?}");
                assert!(close(v.length(), 1.0, 1e-4), "non-unit basis for {dir:?}: {v:?}");
            }
            assert!(right.dot(up).abs() < 1e-4, "non-orthogonal basis for {dir:?}: {}", right.dot(up));
            let d = dir.normalize();
            // Right-handed camera looking along -dir: right x up = dir.
            assert!((right.cross(up) - d).length() < 1e-4, "handedness broken for {dir:?}");
        }
    }

    /// CPU mirror of the WGSL Interleaved Gradient Noise (IGN) threshold in `shaders/common.wgsl`.
    fn ign_dither(x: u32, y: u32) -> f32 {
        let inner = (x as f32 * 0.06711056 + y as f32 * 0.00583715).fract();
        (52.9829189 * inner).fract()
    }

    fn dither_discard(alpha: f32, x: u32, y: u32) -> bool {
        if alpha >= 0.999 {
            return false;
        }
        if alpha <= 0.001 {
            return true;
        }
        alpha <= ign_dither(x, y)
    }

    fn dither_discard_complementary(alpha: f32, x: u32, y: u32) -> bool {
        if alpha >= 0.999 {
            return false;
        }
        if alpha <= 0.001 {
            return true;
        }
        (1.0 - alpha) > ign_dither(x, y)
    }

    #[test]
    fn a2_ign_dither_uniform_coverage_and_complementary_partition() {
        // Interleaved Gradient Noise over a 64x64 block must cover the unit interval uniformly
        // (±3%) with no blocky 4x4 repeat, and stay in (0, 1).
        const N: u32 = 64;
        let total = (N * N) as f32;
        for &t in &[0.1f32, 0.25, 0.5, 0.75, 0.9] {
            let mut below = 0u32;
            for y in 0..N {
                for x in 0..N {
                    let v = ign_dither(x, y);
                    assert!(v >= 0.0 && v < 1.0, "IGN value {v} at ({x},{y}) out of [0,1)");
                    if v < t {
                        below += 1;
                    }
                }
            }
            let share = below as f32 / total;
            assert!(
                (share - t).abs() <= 0.03,
                "IGN share below {t} = {share:.4} outside ±3%"
            );
        }
        // Exact complementary partition across all pixels and alphas.
        for y in 0..16u32 {
            for x in 0..16u32 {
                for &t in &[0.1f32, 0.25, 0.5, 0.75, 0.9] {
                    let out_discard = dither_discard(1.0 - t, x, y);
                    let in_discard = dither_discard_complementary(t, x, y);
                    assert_ne!(out_discard, in_discard, "not exact complements at ({x},{y}) t={t}");
                }
            }
        }
        // Fast paths: opaque never discards, fully faded always discards.
        for y in 0..4u32 {
            for x in 0..4u32 {
                assert!(!dither_discard(1.0, x, y));
                assert!(dither_discard(0.0, x, y));
                assert!(!dither_discard_complementary(1.0, x, y));
                assert!(dither_discard_complementary(0.0, x, y));
            }
        }
    }

    #[test]
    fn instance_constructors_and_fade_conventions() {
        let id = ImpostorId(7);
        let p = Vec3::new(1.0, 2.0, 3.0);
        let i = ImpostorInstance::new(id, p, 2.5, 0.4);
        assert_eq!(i.impostor, id);
        assert_eq!(i.position, p);
        assert_eq!(i.prev_position, p);
        assert_eq!(i.scale, 2.5);
        assert_eq!(i.yaw, 0.4);
        assert_eq!(i.tint, [1.0; 3]);
        assert_eq!(i.fade, 1.0);
        assert_eq!(i.with_fade_out(0.3).fade, 0.3);
        assert_eq!(i.with_fade_out(4.0).fade, 1.0);
        assert_eq!(i.with_fade_in(0.3).fade, -0.3);
        assert_eq!(i.with_fade_in(2.0).fade, -1.0);
        assert_eq!(i.with_fade_in(0.0).fade, 0.0);
    }
}
