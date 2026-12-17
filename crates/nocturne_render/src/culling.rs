//! Frustum culling + sort-key batching. One reusable routine serves the main camera and (later) every shadow cascade.
//!
//! Guides:
//! - `draw-call-sort-keys--bkaradzic-bgfx`: pack the sort fields into one u64 (class | mesh | quantised depth),
//!   radix-sort (key, index) pairs, never move payloads while sorting.
//! - `multi-draw-batching--mrdoob-three-js`: sphere test first, per-geometry cached bounds, a draw list that maps each
//!   surviving draw to its per-instance data. We map by `first_instance` into ONE storage buffer.
//! - `culling--bevyengine-bevy` / `culling--zeux-niagara`: both are GPU occlusion-culling designs (compute + Hi-Z
//!   pyramid); we only borrowed the "transformed box support radius" formula for the AABB test. Occlusion is deferred.
//!
//! LOD selection (wave 2): per instance, from a screen-space ERROR target. Every mesh level carries a measured
//! object-space surface error (`lod.rs`); level k is allowed when `error_k * scale / distance * px_per_unit <= tau`
//! with `tau = LOD_TAU_PX / lod_bias` pixels of OUTPUT height (so render-scale changes never change LODs). A per-view
//! state table gives hysteresis (coarser only below 0.85 tau, finer again above 1.1 tau). Tiny instances are culled by
//! projected size (`CullContext::min_instance_px`). Shadow views use the same cheap path with a smaller `lod_bias`.
//!
//! Key insight used here: the material is fetched per instance from a storage buffer, so a draw call is only
//! split by MESH (not material). Batches = runs of equal (class, mesh). Within a batch instances are ordered
//! front-to-back (depth bits in the key), which helps the prepass early-Z.

use crate::resources::{MaterialStyle, MeshPool};
use crate::types::{InstanceFlags, MeshId, MeshInstance};
use glam::{Mat4, Vec3, Vec4};
use nocturne_core::Aabb;

/// Six (or fewer) inward-facing, normalised planes: a point p is inside when `dot(n, p) + d >= 0` for all planes.
/// Planes whose normal degenerates (the "near" plane of an infinite reverse-Z projection) are dropped.
#[derive(Clone, Copy, Debug)]
pub struct Frustum {
    planes: [Vec4; 6],
    n: usize,
}

impl Frustum {
    /// Gribb-Hartmann extraction for a clip space with z in [0, 1] (wgpu). Works for perspective, the
    /// reverse-Z infinite projection and orthographic (shadow cascade) matrices alike.
    pub fn from_view_proj(m: &Mat4) -> Self {
        let (r0, r1, r2, r3) = (m.row(0), m.row(1), m.row(2), m.row(3));
        let raw = [r3 + r0, r3 - r0, r3 + r1, r3 - r1, r2, r3 - r2];
        let mut planes = [Vec4::ZERO; 6];
        let mut n = 0;
        for p in raw {
            let len = p.truncate().length();
            if len > 1e-6 {
                planes[n] = p / len;
                n += 1;
            }
        }
        Self { planes, n }
    }

    pub fn plane_count(&self) -> usize {
        self.n
    }

    /// Conservative: true when the sphere may intersect the frustum. A sphere exactly tangent to a plane is kept.
    #[inline]
    pub fn sphere_visible(&self, c: Vec3, r: f32) -> bool {
        for p in &self.planes[..self.n] {
            if p.truncate().dot(c) + p.w < -r {
                return false;
            }
        }
        true
    }

    /// Conservative AABB test using the support radius `dot(|n|, half)`.
    #[inline]
    pub fn aabb_visible(&self, b: &Aabb) -> bool {
        let c = b.center();
        let h = b.half_extents();
        for p in &self.planes[..self.n] {
            let n = p.truncate();
            if n.dot(c) + p.w + n.abs().dot(h) < 0.0 {
                return false;
            }
        }
        true
    }
}

/// Per-instance data as the shaders read it (`InstanceData` in common.wgsl). 128 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct InstanceGpu {
    pub rows: [[f32; 4]; 3],
    pub prev_rows: [[f32; 4]; 3],
    pub tint: [f32; 4],
    pub material: u32,
    pub flags: u32,
    pub emissive: f32,
    pub batch_id: u32,
}

fn rows3(m: &Mat4) -> [[f32; 4]; 3] {
    [m.row(0).to_array(), m.row(1).to_array(), m.row(2).to_array()]
}

/// Pipeline variant a batch needs: cut-out needs alpha testing, two-sided needs no back-face culling and a
/// back-face normal flip. Variants sort in this order so batches of each variant are contiguous in a list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum MaterialVariant {
    #[default]
    Opaque = 0,
    Cutout = 1,
    TwoSided = 2,
    CutoutTwoSided = 3,
}

impl MaterialVariant {
    pub const ALL: [Self; 4] = [Self::Opaque, Self::Cutout, Self::TwoSided, Self::CutoutTwoSided];
    pub fn from_style(s: MaterialStyle) -> Self {
        match (s.alpha_cutoff.is_some(), s.double_sided) {
            (false, false) => Self::Opaque,
            (true, false) => Self::Cutout,
            (false, true) => Self::TwoSided,
            (true, true) => Self::CutoutTwoSided,
        }
    }
    pub fn is_cutout(self) -> bool {
        matches!(self, Self::Cutout | Self::CutoutTwoSided)
    }
    pub fn is_two_sided(self) -> bool {
        matches!(self, Self::TwoSided | Self::CutoutTwoSided)
    }
}

/// A contiguous run of instances in the shared instance buffer sharing one mesh and pipeline variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrawBatch {
    pub mesh: MeshId,
    pub lod: u8,
    pub variant: MaterialVariant,
    pub first_instance: u32,
    pub instance_count: u32,
}

/// Slice of batches belonging to one pipeline variant (batch lists are produced in `MaterialVariant` order).
pub fn batches_for_variant(batches: &[DrawBatch], variant: MaterialVariant) -> &[DrawBatch] {
    let start = batches.partition_point(|b| b.variant < variant);
    let end = batches.partition_point(|b| b.variant <= variant);
    &batches[start..end]
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CullStats {
    pub considered: u32,
    pub culled: u32,
    pub drawn: u32,
    pub batches: u32,
    /// Instances whose LOD level differs from the previous frame's choice for the same slot (hysteresis table).
    pub lod_switches: u32,
}

/// What to cull against and which instances participate.
pub struct CullView {
    /// None = no frustum test (e.g. the viewmodel list).
    pub frustum: Option<Frustum>,
    /// Reference point and axis for the depth part of the sort key (camera position/forward; for a shadow
    /// cascade use a point on the near side of the light and the light direction).
    pub eye: Vec3,
    pub forward: Vec3,
    /// Instance must have ALL of these flags.
    pub require: InstanceFlags,
    /// Instance must have NONE of these flags.
    pub exclude: InstanceFlags,
    /// LOD scale (`RenderSettings::lod_bias` for the camera; shadow cascades pass a smaller value for coarser LODs).
    /// The error tolerance is `LOD_TAU_PX / lod_bias` pixels. 0 disables LOD selection (always LOD 0).
    /// Views are told apart by this value for the hysteresis table, so views that differ should use different biases.
    pub lod_bias: f32,
    /// tan(fov_y / 2) of the view; for orthographic views set 0 (LOD selection then uses LOD 0).
    pub tan_half_fov: f32,
}

/// Screen-space error tolerance (pixels of output height) at `lod_bias` 1.0. High = 1.0, Low (0.6) = 1.7 px, Ultra (1.4) = 0.7 px.
pub const LOD_TAU_PX: f32 = 1.0;
/// Hysteresis: switch to a coarser level only when its error is below `LOD_COARSER * tau`...
pub const LOD_COARSER: f32 = 0.85;
/// ...and back to a finer one when the current level's error exceeds `LOD_FINER * tau`.
pub const LOD_FINER: f32 = 1.1;

/// Pick a LOD level for a mesh with per-level object-space errors `err` (`err[0] == 0`, non-decreasing) seen from
/// `dist` metres, with `px_scale = scale * output_height / (2 * tan(fov_y / 2))` (pixels per object-space unit at
/// 1 m) and error tolerance `tau` pixels. `prev` is the level chosen last frame (hysteresis); pass 0 when unknown.
#[inline]
pub fn pick_lod(err: &[f32], lod_count: u32, dist: f32, px_scale: f32, tau: f32, prev: u32) -> u32 {
    let n = (lod_count as usize).min(err.len());
    if n <= 1 || tau <= 0.0 {
        return 0;
    }
    let k = px_scale / dist.max(1e-3); // pixels per unit of object-space error at this distance
    let mut lod = (prev as usize).min(n - 1);
    while lod + 1 < n && err[lod + 1] * k <= tau * LOD_COARSER {
        lod += 1;
    }
    while lod > 0 && err[lod] * k > tau * LOD_FINER {
        lod -= 1;
    }
    lod as u32
}

#[inline]
fn pack_key(class: u64, mesh: u32, lod: u32, depth: f32) -> u64 {
    // Positive IEEE floats order like their bit patterns; keep sign+exponent+7 mantissa bits (15 bits).
    // Layout: class(2) | mesh(20) | lod(2) | depth(16) | unused(24).  Batches = equal top 24 bits.
    let d = (depth.max(0.0).to_bits() >> 16) as u64 & 0xffff;
    (class << 62) | ((mesh as u64 & 0xf_ffff) << 42) | ((lod as u64 & 3) << 40) | (d << 24)
}
const GROUP_SHIFT: u32 = 40;

/// Reusable scratch + the per-frame instance arena. `begin_frame` clears the arena; every `cull_sort_batch`
/// call appends its sorted instances and returns batches indexing into the arena, so one buffer upload covers all views.
pub struct CullContext {
    pub arena: Vec<InstanceGpu>,
    keys: Vec<(u64, u32)>,
    tmp: Vec<(u64, u32)>,
    /// Output height in pixels: the unit of the LOD error tolerance and of the small-instance cull. Set by the renderer.
    pub view_px_height: f32,
    /// Instances whose bounding sphere projects to a radius below this many pixels are not drawn (0 = off).
    /// Shadow-only views (`require` contains CAST_SHADOW) use 1.5x this. Never applies to NO_CULL_FRUSTUM or VIEWMODEL.
    pub min_instance_px: f32,
    /// The camera view's `lod_bias` (set by the renderer): shadow views never use a smaller one.
    pub main_lod_bias: f32,
    /// Last LOD per instance index, one table per view (keyed by the view's `lod_bias` bits): hysteresis state.
    lod_state: std::collections::HashMap<u32, Vec<u8>>,
}

impl Default for CullContext {
    fn default() -> Self {
        Self { arena: Vec::new(), keys: Vec::new(), tmp: Vec::new(), view_px_height: 1200.0, min_instance_px: 0.0, main_lod_bias: 1.0, lod_state: Default::default() }
    }
}

/// Stable LSD radix sort of (key, index) pairs on bits 24..64 in 8-bit digits, skipping digits that are
/// identical for every key (cheap with the typical key population).
pub fn radix_sort_pairs(keys: &mut Vec<(u64, u32)>, tmp: &mut Vec<(u64, u32)>) {
    let n = keys.len();
    if n < 2 {
        return;
    }
    tmp.clear();
    tmp.resize(n, (0, 0));
    let mut src_is_keys = true;
    let mut shift = 24;
    while shift < 64 {
        let (src, dst): (&Vec<(u64, u32)>, &mut Vec<(u64, u32)>) = if src_is_keys { (&*keys, &mut *tmp) } else { (&*tmp, &mut *keys) };
        // SAFETY-free double borrow dance: above split is fine because src/dst are distinct vectors.
        let mut hist = [0u32; 256];
        for &(k, _) in src.iter() {
            hist[((k >> shift) & 0xff) as usize] += 1;
        }
        if hist.iter().any(|&c| c as usize == n) {
            shift += 8;
            continue; // all keys share this digit
        }
        let mut sum = 0u32;
        for h in hist.iter_mut() {
            let c = *h;
            *h = sum;
            sum += c;
        }
        for &p in src.iter() {
            let d = ((p.0 >> shift) & 0xff) as usize;
            dst[hist[d] as usize] = p;
            hist[d] += 1;
        }
        src_is_keys = !src_is_keys;
        shift += 8;
    }
    if !src_is_keys {
        std::mem::swap(keys, tmp);
    }
}

/// Triangles in a batch list (each instance counted once), as drawn at the batch's LOD.
pub fn batch_triangles(pool: &MeshPool, batches: &[DrawBatch]) -> u64 {
    batches
        .iter()
        .filter_map(|b| {
            let rec = pool.get(b.mesh)?;
            let l = &rec.lods[(b.lod as usize).min(rec.lod_count.saturating_sub(1) as usize)];
            Some((l.index_count / 3) as u64 * b.instance_count as u64)
        })
        .sum()
}

fn scale_of(m: &Mat4) -> f32 {
    m.x_axis.truncate().length().max(m.y_axis.truncate().length()).max(m.z_axis.truncate().length())
}

impl CullContext {
    pub fn begin_frame(&mut self) {
        self.arena.clear();
    }

    /// Cull `instances` against `view`, sort by key, append the survivors to the arena and push draw batches.
    pub fn cull_sort_batch(&mut self, instances: &[MeshInstance], pool: &MeshPool, view: &CullView, out: &mut Vec<DrawBatch>) -> CullStats {
        let mut stats = CullStats::default();
        self.keys.clear();
        let px_h = self.view_px_height.max(1.0);
        let shadow_view = view.require.contains(InstanceFlags::CAST_SHADOW);
        // Shadow casters use the camera's tolerance, never a coarser one: a caster simplified differently from the surface
        // it shades self-shadows by the LOD error (seen as dark patches on LOD'd concrete barriers with bias 0.7 / 0.35).
        // Shadow views therefore ignore a `lod_bias` below the camera's; they still get the cheap path (same table, no sqrt chain).
        let eff_bias = if shadow_view && view.lod_bias > 0.0 { view.lod_bias.max(self.main_lod_bias) } else { view.lod_bias };
        let tau = if eff_bias > 0.0 { LOD_TAU_PX / eff_bias } else { 0.0 };
        // Shadow views cull small props (bolts, blades, street clutter) more aggressively: their depth
        // delta is far below a shadow texel, so drawing them only wastes depth-only triangles.
        let min_px = self.min_instance_px * if view.require.contains(InstanceFlags::CAST_SHADOW) { 2.5 } else { 1.0 };
        let state_key = view.lod_bias.to_bits();
        let mut state = std::mem::take(self.lod_state.entry(state_key).or_default());
        state.resize(instances.len(), 0);
        for (i, inst) in instances.iter().enumerate() {
            let f = inst.flags;
            if !f.contains(view.require) || (f.0 & view.exclude.0) != 0 {
                continue;
            }
            let Some(mesh) = pool.get(inst.mesh) else { continue };
            if mesh.lods[0].index_count == 0 {
                continue;
            }
            stats.considered += 1;
            // Screen-door fade fully out: skip before any frustum/LOD work (zero GPU cost).
            if inst.tint[3] <= 0.001 {
                stats.culled += 1;
                continue;
            }
            let m = &inst.transform;
            let c = m.transform_point3(mesh.center);
            let sc = scale_of(m);
            let to_c = c - view.eye;
            let dist = to_c.length();
            let class = f.contains(InstanceFlags::VIEWMODEL) as u64;
            if let Some(fr) = &view.frustum {
                if !f.contains(InstanceFlags::NO_CULL_FRUSTUM) {
                    if !fr.sphere_visible(c, mesh.radius * sc) || !fr.aabb_visible(&mesh.bounds.transformed(m)) {
                        stats.culled += 1;
                        continue;
                    }
                }
            }
            // Pixels per object-space unit at 1 m. Orthographic views (tan_half_fov 0) keep LOD 0 and skip size culling.
            let px_per_m = if view.tan_half_fov > 0.0 { px_h / (2.0 * view.tan_half_fov) } else { 0.0 };
            if min_px > 0.0 && px_per_m > 0.0 && class == 0 && !f.contains(InstanceFlags::NO_CULL_FRUSTUM) && mesh.radius * sc * px_per_m < min_px * dist.max(1e-3) {
                stats.culled += 1;
                continue;
            }
            let depth = to_c.dot(view.forward);
            let lod = if class == 1 || px_per_m <= 0.0 || view.lod_bias <= 0.0 || mesh.lod_count <= 1 {
                0
            } else {
                let prev = state[i] as u32;
                let l = pick_lod(&mesh.lod_error, mesh.lod_count, dist, sc * px_per_m, tau, prev);
                stats.lod_switches += (l != prev) as u32;
                state[i] = l as u8;
                l
            };
            self.keys.push((pack_key(class, inst.mesh.0, lod, depth), i as u32));
        }
        self.lod_state.insert(state_key, state);
        radix_sort_pairs(&mut self.keys, &mut self.tmp);

        let base = out.len();
        let styles = pool.styles.lock().unwrap_or_else(|e| e.into_inner());
        // Stable partition by pipeline variant after the existing sort: opaque batches keep exactly their old
        // order (and come first), and each other variant's batches are contiguous so a pass binds its pipeline once.
        for variant in MaterialVariant::ALL {
            let mut last: Option<u64> = None; // class|mesh|lod bits
            for &(key, idx) in &self.keys {
                let inst = &instances[idx as usize];
                let style = styles.get(inst.material.0 as usize).copied().unwrap_or_default();
                if MaterialVariant::from_style(style) != variant {
                    continue;
                }
                let group = key >> GROUP_SHIFT;
                let first = self.arena.len() as u32;
                if last != Some(group) {
                    out.push(DrawBatch { mesh: inst.mesh, lod: ((key >> 40) & 3) as u8, variant, first_instance: first, instance_count: 0 });
                    last = Some(group);
                }
                let batch_id = (out.len() - 1 - base) as u32;
                out.last_mut().unwrap().instance_count += 1;
                self.arena.push(InstanceGpu {
                    rows: rows3(&inst.transform),
                    prev_rows: rows3(&inst.prev_transform),
                    tint: inst.tint,
                    material: inst.material.0,
                    flags: inst.flags.0,
                    emissive: inst.emissive,
                    batch_id,
                });
            }
        }
        stats.drawn = self.keys.len() as u32;
        stats.batches = (out.len() - base) as u32;
        stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Quat;

    fn proj_view(eye: Vec3, target: Vec3) -> Mat4 {
        let v = crate::math::look_at_rh(eye, target, Vec3::Y);
        let p = crate::math::perspective_infinite_reverse_rh(std::f32::consts::FRAC_PI_2, 1.0, 0.1);
        p * v
    }

    #[test]
    fn perspective_infinite_reverse_z_planes() {
        let f = Frustum::from_view_proj(&proj_view(Vec3::ZERO, Vec3::NEG_Z));
        assert_eq!(f.plane_count(), 5, "degenerate near-z plane must be dropped");
        assert!(f.sphere_visible(Vec3::new(0.0, 0.0, -10.0), 0.5));
        assert!(f.sphere_visible(Vec3::new(0.0, 0.0, -1.0e6), 0.5), "infinite far plane");
        assert!(!f.sphere_visible(Vec3::new(0.0, 0.0, 10.0), 0.5), "behind camera");
        assert!(!f.sphere_visible(Vec3::new(50.0, 0.0, -10.0), 1.0), "far right");
        assert!(f.sphere_visible(Vec3::new(10.5, 0.0, -10.0), 1.0), "straddles the right plane (45 deg half fov)");
        // Tangent sphere is kept: distance from the right plane (x + z = 0 at 45 deg) of centre (11,0,-10) is 1/sqrt2.
        let d = 1.0 / 2.0f32.sqrt();
        assert!(f.sphere_visible(Vec3::new(11.0, 0.0, -10.0), d * 1.0001));
        assert!(!f.sphere_visible(Vec3::new(11.0, 0.0, -10.0), d * 0.99));
    }

    #[test]
    fn aabb_vs_sphere_consistency() {
        let f = Frustum::from_view_proj(&proj_view(Vec3::ZERO, Vec3::NEG_Z));
        let inside = Aabb::from_center_half(Vec3::new(0.0, 0.0, -5.0), Vec3::splat(1.0));
        let outside = Aabb::from_center_half(Vec3::new(0.0, 0.0, 5.0), Vec3::splat(1.0));
        assert!(f.aabb_visible(&inside));
        assert!(!f.aabb_visible(&outside));
        // Behind but huge box reaching in front: must be visible.
        assert!(f.aabb_visible(&Aabb::from_center_half(Vec3::new(0.0, 0.0, 5.0), Vec3::new(1.0, 1.0, 20.0))));
    }

    #[test]
    fn orthographic_cascade_frustum() {
        // Light looking down -Y, 10 m wide ortho box.
        let v = crate::math::look_at_rh(Vec3::new(0.0, 50.0, 0.0), Vec3::ZERO, Vec3::NEG_Z);
        let p = crate::math::orthographic_rh(-5.0, 5.0, -5.0, 5.0, 0.0, 100.0);
        let f = Frustum::from_view_proj(&(p * v));
        assert_eq!(f.plane_count(), 6);
        assert!(f.sphere_visible(Vec3::new(0.0, 0.0, 0.0), 0.1));
        assert!(!f.sphere_visible(Vec3::new(9.0, 0.0, 0.0), 0.1));
        assert!(!f.sphere_visible(Vec3::new(0.0, 80.0, 0.0), 0.1), "above the near plane");
        assert!(!f.sphere_visible(Vec3::new(0.0, -100.0, 0.0), 0.1), "beyond the far plane");
    }

    #[test]
    fn radix_matches_std_sort_and_is_stable() {
        let mut s = 12345u64;
        let mut next = || {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            s >> 20
        };
        for n in [0usize, 1, 2, 17, 1000, 20000] {
            let mut v: Vec<(u64, u32)> = (0..n).map(|i| ((next() % 50) << 42 | (next() % 300) << 24, i as u32)).collect();
            let mut expect = v.clone();
            expect.sort_by_key(|p| p.0); // stable
            let mut tmp = Vec::new();
            radix_sort_pairs(&mut v, &mut tmp);
            assert_eq!(v, expect, "n={n}");
        }
    }

    #[test]
    fn key_orders_by_mesh_then_depth() {
        assert!(pack_key(0, 1, 0, 100.0) < pack_key(0, 2, 0, 1.0));
        assert!(pack_key(0, 1, 0, 1.0) < pack_key(0, 1, 0, 2.0));
        assert!(pack_key(0, 999, 3, 1.0) < pack_key(1, 0, 0, 1.0), "viewmodel class sorts last");
    }

    #[test]
    fn lod_selection_by_screen_space_error() {
        // Level errors in metres: 0, 2 cm, 10 cm, 40 cm. 1200 px output, tan(fov/2) = 0.7: 857 px per metre at 1 m.
        let err = [0.0, 0.02, 0.10, 0.40];
        let px = 1200.0 / (2.0 * 0.7);
        let at = |d: f32, prev: u32| pick_lod(&err, 4, d, px, 1.0, prev);
        assert_eq!(at(2.0, 0), 0, "close: 2 cm error is 8.6 px");
        assert_eq!(at(15.0, 0), 0, "15 m: 2 cm = 1.14 px, over tolerance");
        assert_eq!(at(25.0, 0), 1, "25 m: 2 cm = 0.69 px <= 0.85 tau");
        // 10 cm error: 0.85 px at 100 m => LOD2 from ~101 m; 40 cm: from ~403 m.
        assert_eq!(at(95.0, 0), 1);
        assert_eq!(at(110.0, 0), 2);
        assert_eq!(at(420.0, 0), 3);
        // Monotone with distance, clamped to the available levels, disabled with tau 0.
        let mut last = 0;
        for d in (1..800).step_by(7) {
            let l = at(d as f32, 0);
            assert!(l >= last, "distance {d}");
            last = l;
        }
        assert_eq!(pick_lod(&err, 2, 900.0, px, 1.0, 0), 1, "clamped to lod_count");
        assert_eq!(pick_lod(&err, 1, 900.0, px, 1.0, 0), 0);
        assert_eq!(pick_lod(&err, 4, 900.0, px, 0.0, 0), 0);
        // Larger tolerance (lower bias) or more error tolerance coarsens; bias > 1 refines.
        assert!(pick_lod(&err, 4, 60.0, px, 2.0, 0) >= pick_lod(&err, 4, 60.0, px, 0.7, 0));
    }

    #[test]
    fn lod_hysteresis_band_prevents_flicker() {
        let err = [0.0, 0.10];
        let px = 857.0;
        // Level 1 error in pixels = 0.10 * 857 / d: 1.0 px at 85.7 m. Going coarser needs <= 0.85 (d >= 100.8 m);
        // going finer again needs > 1.1 (d < 77.9 m). Between 78 and 100 m the previous level is kept.
        for d in [80.0f32, 85.7, 90.0, 99.0] {
            assert_eq!(pick_lod(&err, 2, d, px, 1.0, 0), 0, "stays fine at {d} m");
            assert_eq!(pick_lod(&err, 2, d, px, 1.0, 1), 1, "stays coarse at {d} m");
        }
        assert_eq!(pick_lod(&err, 2, 101.0, px, 1.0, 0), 1);
        assert_eq!(pick_lod(&err, 2, 77.0, px, 1.0, 1), 0);
    }

    #[test]
    fn instance_gpu_is_128_bytes() {
        assert_eq!(std::mem::size_of::<InstanceGpu>(), 128);
        let _ = Quat::IDENTITY;
    }
}
