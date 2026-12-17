//! High-detail instanced street furniture, market props, ruined gothic arches and watchtower kits.
//!
//! Every prop is compiled once into a small group of single-material kit meshes and then
//! GPU-instanced across the city. Geometry is driven by `StreetFurnitureRule` slots and flags.

use super::bevel::push_quad_weighted;
use super::blueprint::{MatSlot, StreetFurnitureRule};
use super::facade::SlotMeshes;
use crate::meshkit::core::MeshExt;
use crate::meshkit::prims;
use glam::{Mat4, Vec3};
use nocturne_core::MeshData;
use std::f32::consts::{PI, TAU};

/// Generic UV-region contract for a graphic signage / poster atlas.
///
/// Games can author a 2048x2048 neon sign or billboard atlas externally and pass
/// its grid layout here; prop meshes map each sign face to one `panel_uvs` rect
/// instead of using hardcoded procedural glyph scribbles. `emissive_tint_per_slot`
/// holds per-panel linear RGB tint/intensity multipliers (default 1,1,1).
#[derive(Clone, Debug, PartialEq)]
pub struct SignageAtlasLayout {
    pub atlas_cols: u32,
    pub atlas_rows: u32,
    /// One `[u0, v0, u1, v1]` rect per sign panel, in engine UV space (v down).
    pub panel_uvs: Vec<[f32; 4]>,
    /// Linear RGB emissive tint multiplier per panel slot.
    pub emissive_tint_per_slot: Vec<[f32; 3]>,
}

impl Default for SignageAtlasLayout {
    fn default() -> Self {
        Self::grid(4, 4, [1.0, 1.0, 1.0])
    }
}

impl SignageAtlasLayout {
    /// Regular `cols x rows` grid with a small cell inset to keep mipmaps from
    /// bleeding neighbouring signs into each panel border.
    pub fn grid(cols: u32, rows: u32, tint: [f32; 3]) -> Self {
        let cols = cols.max(1);
        let rows = rows.max(1);
        let margin = 0.004;
        let mut panel_uvs = Vec::with_capacity((cols * rows) as usize);
        for row in 0..rows {
            for col in 0..cols {
                let u0 = (col as f32 + margin) / cols as f32;
                let u1 = (col as f32 + 1.0 - margin) / cols as f32;
                let v0 = (row as f32 + margin) / rows as f32;
                let v1 = (row as f32 + 1.0 - margin) / rows as f32;
                panel_uvs.push([u0, v0, u1, v1]);
            }
        }
        let count = panel_uvs.len();
        Self {
            atlas_cols: cols,
            atlas_rows: rows,
            panel_uvs,
            emissive_tint_per_slot: vec![tint; count],
        }
    }

    /// Number of panels described by this layout.
    pub fn slot_count(&self) -> usize {
        self.panel_uvs.len().max(self.emissive_tint_per_slot.len())
    }

    /// Sanitised UV rect for a slot. Out-of-range slots wrap deterministically and
    /// malformed rects fall back to the full texture instead of producing NaNs.
    pub fn uv_for_slot(&self, slot: usize) -> [f32; 4] {
        let raw = if self.panel_uvs.is_empty() {
            [0.0, 0.0, 1.0, 1.0]
        } else {
            self.panel_uvs[slot % self.panel_uvs.len()]
        };
        if raw.iter().all(|v| v.is_finite()) && raw[2] > raw[0] && raw[3] > raw[1] {
            [
                raw[0].clamp(0.0, 1.0),
                raw[1].clamp(0.0, 1.0),
                raw[2].clamp(0.0, 1.0),
                raw[3].clamp(0.0, 1.0),
            ]
        } else {
            [0.0, 0.0, 1.0, 1.0]
        }
    }

    /// Linear RGB tint multiplier for a slot; missing entries default to white.
    pub fn tint_for_slot(&self, slot: usize) -> [f32; 3] {
        let raw = self
            .emissive_tint_per_slot
            .get(slot)
            .copied()
            .or_else(|| {
                if self.emissive_tint_per_slot.is_empty() {
                    None
                } else {
                    Some(self.emissive_tint_per_slot[slot % self.emissive_tint_per_slot.len()])
                }
            })
            .unwrap_or([1.0, 1.0, 1.0]);
        [
            if raw[0].is_finite() { raw[0].clamp(0.0, 8.0) } else { 1.0 },
            if raw[1].is_finite() { raw[1].clamp(0.0, 8.0) } else { 1.0 },
            if raw[2].is_finite() { raw[2].clamp(0.0, 8.0) } else { 1.0 },
        ]
    }
}

/// Material slots and physical thickness for one mounted signage panel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SignagePanelSpec {
    pub width_m: f32,
    pub height_m: f32,
    pub depth_m: f32,
    pub frame_width_m: f32,
    pub bevel_m: f32,
    pub housing_mat: MatSlot,
    pub frame_mat: MatSlot,
    pub face_mat: MatSlot,
    pub glass_mat: MatSlot,
}

impl Default for SignagePanelSpec {
    fn default() -> Self {
        Self {
            width_m: 1.6,
            height_m: 3.4,
            depth_m: 0.12,
            frame_width_m: 0.09,
            bevel_m: 0.02,
            housing_mat: MatSlot(0),
            frame_mat: MatSlot(0),
            face_mat: MatSlot(1),
            glass_mat: MatSlot(2),
        }
    }
}

fn push_quad_uv(
    mesh: &mut MeshData,
    mut pts: [Vec3; 4],
    mut uvs: [[f32; 2]; 4],
    normal: Vec3,
    color: [f32; 4],
) {
    let face = (pts[1] - pts[0]).cross(pts[2] - pts[0]);
    if face.dot(normal) < 0.0 {
        pts.swap(1, 3);
        uvs.swap(1, 3);
    }
    let base = mesh.positions.len() as u32;
    for k in 0..4 {
        mesh.positions.push(pts[k].to_array());
        mesh.normals.push(normal.to_array());
        mesh.tangents.push([1.0, 0.0, 0.0, 1.0]);
        mesh.uvs.push(uvs[k]);
        mesh.colors.push(color);
    }
    mesh.indices
        .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

fn atlas_face_mesh(
    width: f32,
    height: f32,
    z: f32,
    atlas: &SignageAtlasLayout,
    slot: usize,
    emissive_color: [f32; 4],
) -> MeshData {
    let hw = width.abs().max(1e-3) * 0.5;
    let hh = height.abs().max(1e-3) * 0.5;
    let [u0, v0, u1, v1] = atlas.uv_for_slot(slot);
    let pts = [
        Vec3::new(-hw, hh, z),
        Vec3::new(hw, hh, z),
        Vec3::new(hw, -hh, z),
        Vec3::new(-hw, -hh, z),
    ];
    let uvs = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
    let mut mesh = MeshData::default();
    push_quad_uv(&mut mesh, pts, uvs, Vec3::Z, emissive_color);
    mesh
}

/// Build one mounted signage panel in local space: front face at z = 0 facing +Z,
/// dark recessed metal housing extending to z = -depth, a chamfered frame ring,
/// an atlas-mapped emissive face, and a thin glass cover rim (the engine has no
/// transparent glass pass yet, so the cover is a narrow protruding rim rather
/// than an opaque quad that would hide the sign). Returns per-material meshes.
pub fn build_signage_panel(
    spec: &SignagePanelSpec,
    atlas: &SignageAtlasLayout,
    slot: usize,
) -> Vec<(MatSlot, MeshData)> {
    let w = spec.width_m.abs().max(0.04);
    let h = spec.height_m.abs().max(0.04);
    let d = spec.depth_m.abs().clamp(0.01, 4.0);
    let hw = w * 0.5;
    let hh = h * 0.5;
    let fw = spec.frame_width_m.abs().clamp(0.008, hw.min(hh) * 0.45);
    let b = spec.bevel_m.clamp(0.002, fw * 0.35);
    let inner_hw = (hw - fw).max(0.005);
    let inner_hh = (hh - fw).max(0.005);

    let mut rm = SlotMeshes::new();
    // Dark recessed metal housing body behind the frame.
    let housing = prims::box_(Vec3::new(hw, hh, d * 0.5));
    rm.merge_mesh(
        spec.housing_mat,
        &housing,
        &Mat4::from_translation(Vec3::new(0.0, 0.0, -d * 0.5)),
    );
    // Dark backing plate just behind the emissive face.
    rm.add_quad(
        spec.housing_mat,
        [
            Vec3::new(-inner_hw, -inner_hh, 0.008),
            Vec3::new(inner_hw, -inner_hh, 0.008),
            Vec3::new(inner_hw, inner_hh, 0.008),
            Vec3::new(-inner_hw, inner_hh, 0.008),
        ],
        Vec3::Z,
    );
    // Beveled frame ring protruding slightly in front of the housing.
    let frame = prop_sign_frame(w, h, fw, 0.075, b);
    rm.merge_mesh(
        spec.frame_mat,
        &frame,
        &Mat4::from_translation(Vec3::new(0.0, 0.0, 0.03)),
    );
    // Emissive atlas face, recessed inside the frame opening.
    let tint = atlas.tint_for_slot(slot);
    let face = atlas_face_mesh(
        inner_hw * 2.0,
        inner_hh * 2.0,
        0.014,
        atlas,
        slot,
        [tint[0], tint[1], tint[2], 1.0],
    );
    rm.merge_mesh(spec.face_mat, &face, &Mat4::IDENTITY);
    // Thin glass cover rim strips around the opening (visible as a glossy border).
    let gw = (inner_hw.min(inner_hh) * 0.035).clamp(0.006, 0.022);
    let gz = 0.021;
    let glass_rects = [
        (
            Vec3::new(-inner_hw, inner_hh - gw, gz),
            Vec3::new(inner_hw, inner_hh, gz),
        ),
        (
            Vec3::new(-inner_hw, -inner_hh, gz),
            Vec3::new(inner_hw, -inner_hh + gw, gz),
        ),
        (
            Vec3::new(-inner_hw, -inner_hh + gw, gz),
            Vec3::new(-inner_hw + gw, inner_hh - gw, gz),
        ),
        (
            Vec3::new(inner_hw - gw, -inner_hh + gw, gz),
            Vec3::new(inner_hw, inner_hh - gw, gz),
        ),
    ];
    for (a, b2) in glass_rects {
        let pts = [
            Vec3::new(a.x, a.y, gz),
            Vec3::new(b2.x, a.y, gz),
            Vec3::new(b2.x, b2.y, gz),
            Vec3::new(a.x, b2.y, gz),
        ];
        let uvs = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let mut gm = MeshData::default();
        push_quad_uv(&mut gm, pts, uvs, Vec3::Z, [1.0; 4]);
        rm.merge_mesh(spec.glass_mat, &gm, &Mat4::IDENTITY);
    }
    rm.finish().into_iter().collect()
}

/// Lean 32-triangle mounted frame border for prop lightboxes: outer wall,
/// front bevel, front ring and inner reveal (no hidden back ring; the housing is
/// directly behind it). The standalone watertight `chamfered_window_frame`
/// builder is used where a closed frame is needed.
fn prop_sign_frame(width: f32, height: f32, fw: f32, depth: f32, bevel: f32) -> MeshData {
    let w = width.abs().max(0.04);
    let h = height.abs().max(0.04);
    let hw = w * 0.5;
    let hh = h * 0.5;
    let fw = fw.abs().clamp(0.008, hw.min(hh) * 0.45);
    let ihw = (hw - fw).max(0.005);
    let ihh = (hh - fw).max(0.005);
    let d = depth.abs().max(0.01);
    let front = d * 0.5;
    let back = -d * 0.5;
    let b = bevel.clamp(0.001, fw * 0.38).min(d * 0.35);
    let mut m = MeshData::default();
    let sides = [
        (Vec3::NEG_Y, 0usize),
        (Vec3::X, 1),
        (Vec3::Y, 2),
        (Vec3::NEG_X, 3),
    ];
    let outer = |ex: f32, ey: f32, z: f32| -> [Vec3; 4] {
        [
            Vec3::new(-ex, -ey, z),
            Vec3::new(ex, -ey, z),
            Vec3::new(ex, ey, z),
            Vec3::new(-ex, ey, z),
        ]
    };
    let ob = outer(hw, hh, back);
    let om = outer(hw, hh, front - b);
    let of = outer(hw - b, hh - b, front);
    let inf = outer(ihw + b, ihh + b, front);
    let inb = outer(ihw, ihh, back);
    for &(n, k) in &sides {
        let j = (k + 1) % 4;
        let ni = -n;
        // Outer wall.
        push_quad_weighted(
            &mut m,
            [ob[k], ob[j], om[j], om[k]],
            [n; 4],
            n,
        );
        // Front outer bevel: weighted normals from outer face into +Z.
        push_quad_weighted(
            &mut m,
            [om[k], om[j], of[j], of[k]],
            [n, n, Vec3::Z, Vec3::Z],
            n + Vec3::Z,
        );
        // Front ring.
        push_quad_weighted(
            &mut m,
            [of[k], of[j], inf[j], inf[k]],
            [Vec3::Z; 4],
            Vec3::Z,
        );
        // Inner reveal.
        push_quad_weighted(
            &mut m,
            [inf[k], inf[j], inb[j], inb[k]],
            [ni; 4],
            ni,
        );
    }
    m.fill_missing();
    m.recompute_tangents();
    m
}

fn merge_panel(
    rm: &mut SlotMeshes,
    spec: &SignagePanelSpec,
    atlas: &SignageAtlasLayout,
    slot: usize,
    xf: &Mat4,
) {
    for (mat, mesh) in build_signage_panel(spec, atlas, slot) {
        rm.merge_mesh(mat, &mesh, xf);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum PropKind {
    Bollard,
    Grate,
    Bench,
    MarketStall,
    Kiosk,
    StreetLamp,
    NeonPylon,
    Brazier,
    BannerPole,
    Fountain,
    OverheadConduit,
    StoneArch,
    RuinedGothicArch,
    Watchtower,
    NeonSignBlade,
    HoloBillboard,
    VendingMachine,
    CyberVehicle,
    MarketCart,
    BarrelStack,
    MarketStallAlt,
}

pub(crate) struct KitPart {
    pub name: String,
    pub slot: MatSlot,
    pub mesh: MeshData,
    pub emissive: f32,
}

pub(crate) struct PropKit {
    pub kind: PropKind,
    pub parts: Vec<KitPart>,
    /// Local box colliders `(center, half_extents)` in prop space.
    pub colliders: Vec<(Vec3, Vec3)>,
    /// Local banner anchor positions (top of pole) when the prop carries a banner.
    pub banners: Vec<(Vec3, f32, f32)>,
    /// Local light offset and color-style flag: city fills actual color/intensity.
    pub light_anchor: Option<Vec3>,
    pub casts_shadow: bool,
}

fn to_parts(kind_name: &str, rm: SlotMeshes, emissive_slots: &[(MatSlot, f32)]) -> Vec<KitPart> {
    rm.finish()
        .into_iter()
        .map(|(slot, mesh)| {
            let em = emissive_slots
                .iter()
                .find(|(s, _)| *s == slot)
                .map(|(_, e)| *e)
                .unwrap_or(0.0);
            KitPart {
                name: format!("{kind_name}_{}", slot.0),
                slot,
                mesh,
                emissive: em,
            }
        })
        .collect()
}

fn build_bollard(rule: &StreetFurnitureRule, metallic_style: bool) -> PropKit {
    let mut rm = SlotMeshes::new();
    let metal = rule.metal_mat;
    let accent = rule.emissive_mat;
    if metallic_style {
        // Sleek dark-steel cyber bollard with twin glowing LED ring bands.
        rm.add_cyl(metal, Vec3::new(0.0, 0.0, 0.0), 0.21, 0.12, 8);
        rm.add_frustum(metal, Vec3::new(0.0, 0.12, 0.0), 0.165, 0.135, 0.78, 8);
        rm.add_cyl(metal, Vec3::new(0.0, 0.90, 0.0), 0.145, 0.05, 8);
        rm.add_cone(metal, Vec3::new(0.0, 0.95, 0.0), 0.15, 0.09, 8);
        rm.add_cyl(accent, Vec3::new(0.0, 0.58, 0.0), 0.172, 0.045, 8);
        rm.add_cyl(accent, Vec3::new(0.0, 0.72, 0.0), 0.166, 0.040, 8);
    } else {
        rm.add_bevel_box(rule.stone_mat, Vec3::new(0.0, 0.10, 0.0), Vec3::new(0.24, 0.10, 0.24), 0.03, &Mat4::IDENTITY);
        rm.add_frustum(rule.stone_mat, Vec3::new(0.0, 0.20, 0.0), 0.18, 0.15, 0.60, 8);
        rm.add_bevel_box(rule.stone_mat, Vec3::new(0.0, 0.90, 0.0), Vec3::new(0.16, 0.10, 0.16), 0.03, &Mat4::IDENTITY);
        rm.add_cone(rule.stone_mat, Vec3::new(0.0, 1.00, 0.0), 0.14, 0.18, 6);
        rm.add_box(metal, Vec3::new(-0.19, 0.66, -0.19), Vec3::new(0.19, 0.72, 0.19));
    }
    PropKit {
        kind: PropKind::Bollard,
        parts: to_parts("bollard", rm, &[(accent, 0.6)]),
        colliders: vec![(Vec3::new(0.0, 0.50, 0.0), Vec3::new(0.20, 0.50, 0.20))],
        banners: Vec::new(),
        light_anchor: None,
        casts_shadow: true,
    }
}

fn build_grate(rule: &StreetFurnitureRule) -> PropKit {
    let mut rm = SlotMeshes::new();
    let metal = rule.metal_mat;
    rm.add_box(metal, Vec3::new(-0.48, 0.0, -0.26), Vec3::new(0.48, 0.035, -0.20));
    rm.add_box(metal, Vec3::new(-0.48, 0.0, 0.20), Vec3::new(0.48, 0.035, 0.26));
    rm.add_box(metal, Vec3::new(-0.48, 0.0, -0.20), Vec3::new(-0.42, 0.035, 0.20));
    rm.add_box(metal, Vec3::new(0.42, 0.0, -0.20), Vec3::new(0.48, 0.035, 0.20));
    let bars = 8;
    for i in 0..bars {
        let x = -0.37 + i as f32 * 0.74 / (bars - 1) as f32;
        rm.add_box(metal, Vec3::new(x - 0.022, -0.02, -0.20), Vec3::new(x + 0.022, 0.025, 0.20));
    }
    rm.add_box(metal, Vec3::new(-0.42, -0.03, -0.025), Vec3::new(0.42, 0.018, 0.025));
    PropKit {
        kind: PropKind::Grate,
        parts: to_parts("grate", rm, &[]),
        colliders: Vec::new(),
        banners: Vec::new(),
        light_anchor: None,
        casts_shadow: false,
    }
}

fn build_bench(rule: &StreetFurnitureRule, timber: bool) -> PropKit {
    let mut rm = SlotMeshes::new();
    let frame = if timber { rule.wood_mat } else { rule.metal_mat };
    let slat = if timber { rule.wood_mat } else { rule.metal_mat };
    for sx in [-0.72f32, 0.72] {
        rm.add_box(frame, Vec3::new(sx - 0.06, 0.0, -0.26), Vec3::new(sx + 0.06, 0.46, -0.18));
        rm.add_box(frame, Vec3::new(sx - 0.06, 0.0, 0.18), Vec3::new(sx + 0.06, 0.46, 0.26));
        rm.add_box(frame, Vec3::new(sx - 0.06, 0.42, -0.26), Vec3::new(sx + 0.06, 0.50, 0.28));
        // Back rest post.
        rm.add_box(frame, Vec3::new(sx - 0.05, 0.46, -0.30), Vec3::new(sx + 0.05, 0.96, -0.22));
    }
    for i in 0..4 {
        let z = -0.22 + i as f32 * 0.13;
        rm.add_box(slat, Vec3::new(-0.84, 0.50, z - 0.045), Vec3::new(0.84, 0.55, z + 0.045));
    }
    for i in 0..3 {
        let y = 0.62 + i as f32 * 0.12;
        rm.add_box(slat, Vec3::new(-0.84, y, -0.31), Vec3::new(0.84, y + 0.075, -0.25));
    }
    // Armrests.
    for sx in [-0.80f32, 0.80] {
        rm.add_box(frame, Vec3::new(sx - 0.045, 0.68, -0.26), Vec3::new(sx + 0.045, 0.73, 0.30));
        rm.add_box(frame, Vec3::new(sx - 0.035, 0.50, 0.22), Vec3::new(sx + 0.035, 0.68, 0.29));
    }
    PropKit {
        kind: PropKind::Bench,
        parts: to_parts("bench", rm, &[]),
        colliders: vec![(Vec3::new(0.0, 0.48, 0.0), Vec3::new(0.88, 0.48, 0.34))],
        banners: Vec::new(),
        light_anchor: None,
        casts_shadow: true,
    }
}

fn build_street_lamp(rule: &StreetFurnitureRule, stone_based: bool) -> PropKit {
    let mut rm = SlotMeshes::new();
    let metal = rule.metal_mat;
    let base = if stone_based { rule.stone_mat } else { metal };
    rm.add_bevel_box(base, Vec3::new(0.0, 0.16, 0.0), Vec3::new(0.30, 0.16, 0.30), 0.04, &Mat4::IDENTITY);
    rm.add_frustum(base, Vec3::new(0.0, 0.32, 0.0), 0.22, 0.13, 0.55, 8);
    rm.add_cyl(metal, Vec3::new(0.0, 0.87, 0.0), 0.10, 0.12, 8);
    // Fluted shaft.
    rm.add_frustum(metal, Vec3::new(0.0, 0.99, 0.0), 0.085, 0.055, 3.6, 8);
    for k in 0..4 {
        let a = TAU * k as f32 / 4.0;
        rm.add_box(
            metal,
            Vec3::new(a.cos() * 0.065 - 0.015, 1.05, a.sin() * 0.065 - 0.015),
            Vec3::new(a.cos() * 0.065 + 0.015, 4.45, a.sin() * 0.065 + 0.015),
        );
    }
    rm.add_cyl(metal, Vec3::new(0.0, 4.59, 0.0), 0.12, 0.10, 8);
    // Scroll bracket arm.
    let mut path = Vec::new();
    for i in 0..9 {
        let t = i as f32 / 8.0;
        let ang = t * std::f32::consts::PI;
        path.push(Vec3::new(0.0, 4.66 + ang.sin() * 0.42, ang.cos() * 0.0 + 0.10 + t * 0.85));
    }
    let arm = prims::pipe(&path, 0.045, 6, 0.12);
    rm.merge_mesh(metal, &arm, &Mat4::IDENTITY);
    // Hanging lantern cage.
    let lx = 0.0;
    let lz = 0.98;
    let ly = 4.52f32;
    rm.add_cyl(metal, Vec3::new(lx, ly - 0.26, lz), 0.025, 0.28, 5);
    rm.add_frustum(metal, Vec3::new(lx, ly - 0.38, lz), 0.16, 0.24, 0.16, 6);
    rm.add_frustum(rule.emissive_mat, Vec3::new(lx, ly - 0.72, lz), 0.18, 0.20, 0.34, 6);
    for k in 0..6 {
        let a = TAU * k as f32 / 6.0;
        let x = a.cos() * 0.21;
        let z = a.sin() * 0.21;
        rm.add_box(
            metal,
            Vec3::new(lx + x - 0.018, ly - 0.75, lz + z - 0.018),
            Vec3::new(lx + x + 0.018, ly - 0.36, lz + z + 0.018),
        );
    }
    rm.add_cone(metal, Vec3::new(lx, ly - 0.82, lz), 0.24, 0.16, 6);
    // Top finial spear.
    rm.add_cone(metal, Vec3::new(0.0, 4.69, 0.0), 0.09, 0.34, 6);
    rm.add_bevel_box(metal, Vec3::new(0.0, 5.05, 0.0), Vec3::new(0.055, 0.08, 0.055), 0.03, &Mat4::IDENTITY);
    PropKit {
        kind: PropKind::StreetLamp,
        parts: to_parts("street_lamp", rm, &[(rule.emissive_mat, 2.4)]),
        colliders: vec![(Vec3::new(0.0, 0.80, 0.0), Vec3::new(0.24, 0.80, 0.24))],
        banners: Vec::new(),
        light_anchor: Some(Vec3::new(0.0, ly - 0.55, lz)),
        casts_shadow: true,
    }
}

fn build_neon_pylon(rule: &StreetFurnitureRule) -> PropKit {
    // Slender tapered metallic gooseneck cyber streetlamp: thin steel pole, angled cantilever
    // arm, downward-facing glowing LED luminaire head and a slim neon accent strip.
    let mut rm = SlotMeshes::new();
    let metal = rule.metal_mat;
    let glow = rule.emissive_mat;
    // Flared base plate + bolted collar.
    rm.add_cyl(metal, Vec3::new(0.0, 0.0, 0.0), 0.24, 0.10, 8);
    rm.add_frustum(metal, Vec3::new(0.0, 0.10, 0.0), 0.18, 0.11, 0.55, 8);
    // Slim tapered pole (~6.4 m) with a recessed tech seam strip and base LED ring.
    rm.add_frustum(metal, Vec3::new(0.0, 0.65, 0.0), 0.085, 0.048, 5.75, 8);
    rm.add_cyl(metal, Vec3::new(0.0, 0.62, 0.0), 0.105, 0.08, 8);
    rm.add_cyl(glow, Vec3::new(0.0, 0.74, 0.0), 0.088, 0.045, 8);
    rm.add_box(metal, Vec3::new(-0.018, 0.85, 0.062), Vec3::new(0.018, 5.95, 0.088));
    // Angled gooseneck cantilever arm reaching out over the street (+Z).
    let a0 = Vec3::new(0.0, 6.30, 0.0);
    let a1 = Vec3::new(0.0, 6.78, 0.36);
    let a2 = Vec3::new(0.0, 6.92, 1.12);
    let a3 = Vec3::new(0.0, 6.84, 1.86);
    let a4 = Vec3::new(0.0, 6.70, 2.06);
    rm.merge_mesh(metal, &prims::strut_cyl(a0, a1, 0.046, 5), &Mat4::IDENTITY);
    rm.merge_mesh(metal, &prims::strut_cyl(a1, a2, 0.044, 5), &Mat4::IDENTITY);
    rm.merge_mesh(metal, &prims::strut_cyl(a2, a3, 0.040, 5), &Mat4::IDENTITY);
    rm.merge_mesh(metal, &prims::strut_cyl(a3, a4, 0.036, 5), &Mat4::IDENTITY);
    // Neck collar and streamlined luminaire head housing.
    rm.add_bevel_box(metal, Vec3::new(0.0, 6.68, 2.0), Vec3::new(0.085, 0.075, 0.10), 0.02, &Mat4::IDENTITY);
    rm.add_bevel_box(metal, Vec3::new(0.0, 6.62, 2.06), Vec3::new(0.155, 0.050, 0.34), 0.02, &Mat4::IDENTITY);
    // Downward-facing glowing LED luminaire lens + small top status strip.
    rm.add_box(glow, Vec3::new(-0.105, 6.565, 1.80), Vec3::new(0.105, 6.592, 2.30));
    rm.add_box(glow, Vec3::new(-0.018, 6.675, 1.86), Vec3::new(0.018, 6.692, 2.24));
    PropKit {
        kind: PropKind::NeonPylon,
        parts: to_parts("gooseneck_lamp", rm, &[(glow, 2.6)]),
        colliders: vec![(Vec3::new(0.0, 0.6, 0.0), Vec3::new(0.22, 0.6, 0.22))],
        banners: Vec::new(),
        light_anchor: Some(Vec3::new(0.0, 6.30, 2.05)),
        casts_shadow: true,
    }
}

fn build_kiosk(rule: &StreetFurnitureRule) -> PropKit {
    let mut rm = SlotMeshes::new();
    let metal = rule.metal_mat;
    let glow = rule.emissive_mat;
    rm.add_bevel_box(metal, Vec3::new(0.0, 0.90, 0.0), Vec3::new(0.92, 0.90, 0.52), 0.05, &Mat4::IDENTITY);
    // Base plinth and feet.
    rm.add_box(metal, Vec3::new(-1.02, 0.0, -0.58), Vec3::new(1.02, 0.14, 0.58));
    rm.add_bevel_box(metal, Vec3::new(0.0, 1.84, 0.0), Vec3::new(1.02, 0.07, 0.60), 0.03, &Mat4::IDENTITY);
    // Front service window + atlas-mapped glowing screen.
    rm.add_box(metal, Vec3::new(-0.78, 0.35, 0.50), Vec3::new(0.78, 1.64, 0.56));
    let atlas = SignageAtlasLayout::default();
    let tint = atlas.tint_for_slot(4);
    let screen = atlas_face_mesh(1.20, 0.66, 0.575, &atlas, 4, [tint[0], tint[1], tint[2], 1.0]);
    rm.merge_mesh(glow, &screen, &Mat4::from_translation(Vec3::new(-0.04, 1.19, 0.0)));
    rm.add_box(rule.wood_mat, Vec3::new(-0.82, 0.68, 0.52), Vec3::new(0.82, 0.78, 0.86));
    // Side panels, vents and canisters.
    for sx in [-0.93f32, 0.93] {
        for k in 0..3 {
            let y = 0.38 + k as f32 * 0.42;
            rm.add_box(metal, Vec3::new(sx - 0.03, y, -0.34), Vec3::new(sx + 0.03, y + 0.24, 0.30));
        }
        rm.add_cyl(rule.emissive_mat, Vec3::new(sx + sx.signum() * 0.10, 0.20, -0.20), 0.09, 0.48, 6);
    }
    // Canopy with sloped awning and neon trim.
    let p = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
    rm.add_quad(
        metal,
        [p(-1.10, 1.94, -0.66), p(1.10, 1.94, -0.66), p(1.10, 2.10, 0.88), p(-1.10, 2.10, 0.88)],
        Vec3::Y,
    );
    rm.add_box(metal, Vec3::new(-1.12, 1.88, -0.70), Vec3::new(1.12, 2.04, -0.64));
    rm.add_box(metal, Vec3::new(-1.12, 2.02, 0.84), Vec3::new(1.12, 2.16, 0.92));
    rm.add_box(glow, Vec3::new(-1.08, 2.08, 0.86), Vec3::new(1.08, 2.16, 0.95));
    // Roof signs and antenna.
    rm.add_box(metal, Vec3::new(-0.55, 2.10, -0.15), Vec3::new(0.55, 2.42, 0.25));
    rm.add_box(glow, Vec3::new(-0.43, 2.16, 0.25), Vec3::new(0.43, 2.36, 0.29));
    rm.add_cyl(metal, Vec3::new(0.72, 2.14, -0.38), 0.035, 0.9, 5);
    rm.add_bevel_box(glow, Vec3::new(0.72, 3.08, -0.38), Vec3::new(0.07, 0.07, 0.07), 0.02, &Mat4::IDENTITY);
    // Hanging goods strips.
    for k in 0..4 {
        let x = -0.60 + k as f32 * 0.40;
        rm.add_box(rule.fabric_mat, Vec3::new(x - 0.08, 1.52, 0.84), Vec3::new(x + 0.08, 1.80, 0.86));
    }
    PropKit {
        kind: PropKind::Kiosk,
        parts: to_parts("kiosk", rm, &[(glow, 2.8)]),
        colliders: vec![(Vec3::new(0.0, 1.0, 0.0), Vec3::new(1.04, 1.0, 0.62))],
        banners: Vec::new(),
        light_anchor: Some(Vec3::new(0.0, 1.9, 0.75)),
        casts_shadow: true,
    }
}

fn build_market_stall_variant(rule: &StreetFurnitureRule, stone_base: bool, fabric: MatSlot, stripe: MatSlot, kind: PropKind, name: &str) -> PropKit {
    let mut rm = SlotMeshes::new();
    let wood = rule.wood_mat;
    let metal = rule.metal_mat;
    let base = if stone_base { rule.stone_mat } else { wood };
    // Four posts + diagonal braces.
    for sx in [-1.10f32, 1.10] {
        for sz in [-0.72f32, 0.72] {
            rm.add_box(wood, Vec3::new(sx - 0.07, 0.0, sz - 0.07), Vec3::new(sx + 0.07, 2.45, sz + 0.07));
            rm.add_box(base, Vec3::new(sx - 0.12, 0.0, sz - 0.12), Vec3::new(sx + 0.12, 0.18, sz + 0.12));
        }
    }
    // Striped pitched canopy (alternating raised ribs of fabric).
    let ridge = 2.95f32;
    let eave = 2.35f32;
    let z_edge = 0.95f32;
    rm.add_quad(
        fabric,
        [Vec3::new(-1.22, ridge, 0.0), Vec3::new(1.22, ridge, 0.0), Vec3::new(1.22, eave, z_edge), Vec3::new(-1.22, eave, z_edge)],
        Vec3::new(0.0, 0.78, 0.62),
    );
    rm.add_quad(
        fabric,
        [Vec3::new(-1.22, ridge, 0.0), Vec3::new(-1.22, eave, -z_edge), Vec3::new(1.22, eave, -z_edge), Vec3::new(1.22, ridge, 0.0)],
        Vec3::new(0.0, 0.78, -0.62),
    );
    let stripes = 8;
    for i in 0..stripes {
        let x0 = -1.24 + 2.48 * i as f32 / stripes as f32;
        let x1 = x0 + 2.48 / stripes as f32;
        let sc = if i % 2 == 0 { fabric } else { stripe };
        // Raised ribs on the roof and hanging cloth valance on the front eave.
        rm.add_box(sc, Vec3::new(x0, ridge + 0.02, -0.035), Vec3::new(x1, ridge + 0.09, 0.035));
        rm.add_quad(
            sc,
            [Vec3::new(x0, ridge + 0.02, 0.0), Vec3::new(x1, ridge + 0.02, 0.0), Vec3::new(x1, eave + 0.02, z_edge), Vec3::new(x0, eave + 0.02, z_edge)],
            Vec3::new(0.0, 0.78, 0.62),
        );
        rm.add_quad(
            sc,
            [Vec3::new(x0, eave + 0.01, z_edge), Vec3::new(x1, eave + 0.01, z_edge), Vec3::new(x1, eave - 0.34, z_edge + 0.03), Vec3::new(x0, eave - 0.34, z_edge + 0.03)],
            Vec3::new(0.0, 0.25, 0.96),
        );
        rm.add_quad(
            sc,
            [Vec3::new(x0, eave - 0.34, z_edge + 0.03), Vec3::new(x1, eave - 0.34, z_edge + 0.03), Vec3::new(x1, eave + 0.01, z_edge), Vec3::new(x0, eave + 0.01, z_edge)],
            Vec3::new(0.0, -0.25, -0.96),
        );
    }
    // Counter front + top.
    rm.add_box(wood, Vec3::new(-1.05, 0.0, 0.50), Vec3::new(1.05, 0.92, 0.78));
    rm.add_box(wood, Vec3::new(-1.15, 0.92, 0.36), Vec3::new(1.15, 1.02, 0.92));
    // Back shelves with produce boxes/barrels.
    rm.add_box(wood, Vec3::new(-1.12, 0.0, -0.82), Vec3::new(1.12, 0.85, -0.62));
    rm.add_box(wood, Vec3::new(-1.12, 1.35, -0.86), Vec3::new(1.12, 1.44, -0.58));
    rm.add_box(wood, Vec3::new(-1.12, 2.05, -0.86), Vec3::new(1.12, 2.14, -0.58));
    for k in 0..5 {
        let x = -0.86 + k as f32 * 0.43;
        let s = 0.16 + (k % 2) as f32 * 0.06;
        rm.add_bevel_box(
            base,
            Vec3::new(x, 1.52 + s * 0.5, -0.70),
            Vec3::new(s, s * 0.6, s * 0.8),
            0.03,
            &Mat4::IDENTITY,
        );
        rm.add_cyl(
            fabric,
            Vec3::new(x, 1.02, 0.68),
            0.10,
            0.14 + (k % 3) as f32 * 0.04,
            7,
        );
    }
    // Cast-iron hanging lamp under ridge.
    rm.add_cyl(metal, Vec3::new(-0.55, 2.62, 0.0), 0.018, 0.45, 5);
    rm.add_frustum(metal, Vec3::new(-0.55, 2.40, 0.0), 0.14, 0.20, 0.12, 6);
    rm.add_cyl(rule.emissive_mat, Vec3::new(-0.55, 2.24, 0.0), 0.11, 0.18, 6);
    // Rear barrels.
    for x in [-0.8f32, 0.75] {
        rm.add_frustum(rule.wood_mat, Vec3::new(x, 0.0, -0.52), 0.22, 0.24, 0.68, 9);
        rm.add_cyl(metal, Vec3::new(x, 0.20, -0.52), 0.245, 0.06, 9);
        rm.add_cyl(metal, Vec3::new(x, 0.50, -0.52), 0.245, 0.06, 9);
    }
    // Banner poll on the front corner.
    rm.add_cyl(wood, Vec3::new(1.10, 2.45, 0.72), 0.035, 1.6, 5);
    rm.add_box(wood, Vec3::new(1.10, 3.78, 0.70), Vec3::new(1.10 + 0.9, 3.86, 0.74));
    PropKit {
        kind,
        parts: to_parts(name, rm, &[(rule.emissive_mat, 1.8)]),
        colliders: vec![(Vec3::new(0.0, 0.9, 0.0), Vec3::new(1.18, 0.95, 0.92))],
        banners: vec![(Vec3::new(1.10, 3.80, 0.74), 1.15, 0.9)],
        light_anchor: Some(Vec3::new(-0.55, 2.02, 0.0)),
        casts_shadow: true,
    }
}

fn build_market_stall(rule: &StreetFurnitureRule, stone_base: bool) -> PropKit {
    build_market_stall_variant(rule, stone_base, rule.fabric_mat, rule.fabric_accent_mat, PropKind::MarketStall, "market_stall")
}

fn build_neon_sign_blade(rule: &StreetFurnitureRule) -> PropKit {
    let mut rm = SlotMeshes::new();
    let metal = rule.metal_mat;
    let glow = rule.emissive_mat;
    // Wall mounting plate and twin steel bracket arms projecting ~2.2 m over the sidewalk.
    rm.add_bevel_box(metal, Vec3::new(0.0, 4.70, 0.06), Vec3::new(0.34, 1.45, 0.07), 0.02, &Mat4::IDENTITY);
    for y in [4.55f32, 5.95] {
        rm.add_box(metal, Vec3::new(-0.05, y - 0.05, 0.08), Vec3::new(0.05, y + 0.05, 2.55));
        // Diagonal brace from wall plate up to arm tip.
        let p0 = Vec3::new(0.0, y + 0.85, 0.10);
        let p1 = Vec3::new(0.0, y, 1.85);
        let mid = (p0 + p1) * 0.5;
        let len = (p1 - p0).length();
        let ang = (p1.y - p0.y).atan2(p1.z - p0.z);
        rm.merge_mesh(
            metal,
            &prims::box_(Vec3::new(0.035, 0.035, len * 0.5)),
            &(Mat4::from_translation(mid) * Mat4::from_rotation_x(-ang)),
        );
    }
    // Vertical neon blade oriented perpendicular to the facade. The two opposing
    // atlas panels' recessed housings form the lightbox body itself.
    let zc = 1.86f32;
    let yc = 4.05f32;
    let hw = 0.13f32;
    let wd = 0.84f32;
    let hh = 1.88f32;
    let atlas = SignageAtlasLayout::default();
    let panel_spec = SignagePanelSpec {
        width_m: 2.0 * wd,
        height_m: 2.0 * hh,
        depth_m: 0.24,
        frame_width_m: 0.10,
        bevel_m: 0.022,
        housing_mat: metal,
        frame_mat: metal,
        face_mat: glow,
        glass_mat: rule.glass_mat,
    };
    let rot_x_pos = Mat4::from_cols(
        Vec3::new(0.0, 0.0, -1.0).extend(0.0),
        Vec3::Y.extend(0.0),
        Vec3::X.extend(0.0),
        glam::Vec4::W,
    );
    let rot_x_neg = Mat4::from_cols(
        Vec3::new(0.0, 0.0, 1.0).extend(0.0),
        Vec3::Y.extend(0.0),
        Vec3::NEG_X.extend(0.0),
        glam::Vec4::W,
    );
    let xf_pos = Mat4::from_translation(Vec3::new(hw * 1.5, yc, zc)) * rot_x_pos;
    let xf_neg = Mat4::from_translation(Vec3::new(-hw * 1.5, yc, zc)) * rot_x_neg;
    merge_panel(&mut rm, &panel_spec, &atlas, 0, &xf_pos);
    merge_panel(&mut rm, &panel_spec, &atlas, 1, &xf_neg);
    // Top/bottom finial caps and conduit loop.
    rm.add_bevel_box(metal, Vec3::new(0.0, yc + hh + 0.10, zc), Vec3::new(0.18, 0.07, wd + 0.05), 0.02, &Mat4::IDENTITY);
    rm.add_cyl(metal, Vec3::new(0.0, yc + hh + 0.16, zc - 0.38), 0.028, 0.7, 5);
    PropKit {
        kind: PropKind::NeonSignBlade,
        parts: to_parts("neon_sign_blade", rm, &[(glow, 1.6)]),
        colliders: Vec::new(),
        banners: Vec::new(),
        light_anchor: None,
        casts_shadow: false,
    }
}

fn build_holo_billboard(rule: &StreetFurnitureRule) -> PropKit {
    let mut rm = SlotMeshes::new();
    let metal = rule.metal_mat;
    let glow = rule.emissive_mat;
    let hw = 3.75f32;
    let panel_y0 = 1.45f32;
    let panel_y1 = 4.95f32;
    let zc = 0.0f32;
    // Steel truss A-frame legs planted on the roof deck (y = 0) up to the panel frame.
    for sx in [-hw + 0.55f32, hw - 0.55] {
        for sz in [-0.68f32, 0.68] {
            let top = Vec3::new(sx, panel_y0 + 0.2, sz * 0.35);
            let bot = Vec3::new(sx, 0.0, sz);
            let mid = (top + bot) * 0.5;
            let len = (top - bot).length();
            let ang = (top.z - bot.z).atan2(top.y - bot.y);
            rm.merge_mesh(
                metal,
                &prims::box_(Vec3::new(0.07, len * 0.5, 0.07)),
                &(Mat4::from_translation(mid) * Mat4::from_rotation_x(ang)),
            );
        }
        rm.add_box(metal, Vec3::new(sx - 0.07, 0.02, -0.86), Vec3::new(sx + 0.07, 0.14, 0.86));
        rm.add_box(metal, Vec3::new(sx - 0.06, panel_y0 - 0.1, -0.42), Vec3::new(sx + 0.06, panel_y1 + 0.1, 0.42));
    }
    // Horizontal truss chords + diagonal web members behind the panel.
    for y in [panel_y0 - 0.08f32, (panel_y0 + panel_y1) * 0.5, panel_y1 + 0.08] {
        rm.add_box(metal, Vec3::new(-hw, y - 0.06, -0.08), Vec3::new(hw, y + 0.06, 0.08));
    }
    for k in 0..7 {
        let x0 = -hw + 0.45 + (2.0 * (hw - 0.45)) * k as f32 / 7.0;
        let x1 = -hw + 0.45 + (2.0 * (hw - 0.45)) * (k as f32 + 0.5) / 7.0;
        rm.add_box(metal, Vec3::new(x0, panel_y0, -0.06), Vec3::new(x1.max(x0 + 0.06), panel_y0 + 0.08, 0.06));
    }
    // Big atlas-mapped holographic billboard, double-sided with recessed metal
    // housing, chamfered border frames and glass cover rims.
    let atlas = SignageAtlasLayout::default();
    let panel_spec = SignagePanelSpec {
        width_m: 2.0 * hw,
        height_m: panel_y1 - panel_y0,
        depth_m: 0.14,
        frame_width_m: 0.16,
        bevel_m: 0.04,
        housing_mat: metal,
        frame_mat: metal,
        face_mat: glow,
        glass_mat: rule.glass_mat,
    };
    let y_mid = (panel_y0 + panel_y1) * 0.5;
    let xf_pos = Mat4::from_translation(Vec3::new(0.0, y_mid, 0.12));
    let xf_neg = Mat4::from_translation(Vec3::new(0.0, y_mid, -0.12)) * Mat4::from_rotation_y(PI);
    merge_panel(&mut rm, &panel_spec, &atlas, 2, &xf_pos);
    merge_panel(&mut rm, &panel_spec, &atlas, 3, &xf_neg);
    let _ = (zc, PI);
    PropKit {
        kind: PropKind::HoloBillboard,
        parts: to_parts("holo_billboard", rm, &[(glow, 1.5)]),
        colliders: vec![(Vec3::new(0.0, 0.8, 0.0), Vec3::new(hw - 0.5, 0.8, 0.75))],
        banners: Vec::new(),
        light_anchor: None,
        casts_shadow: true,
    }
}

fn build_vending_machine(rule: &StreetFurnitureRule) -> PropKit {
    let mut rm = SlotMeshes::new();
    let metal = rule.metal_mat;
    let glass = rule.glass_mat;
    let glow = rule.emissive_mat;
    // Cabinet body + base plinth + top lightbox.
    rm.add_bevel_box(metal, Vec3::new(0.0, 0.10, 0.0), Vec3::new(0.56, 0.10, 0.42), 0.03, &Mat4::IDENTITY);
    rm.add_bevel_box(metal, Vec3::new(0.0, 1.12, 0.0), Vec3::new(0.52, 0.96, 0.38), 0.03, &Mat4::IDENTITY);
    rm.add_bevel_box(metal, Vec3::new(0.0, 2.20, 0.0), Vec3::new(0.56, 0.16, 0.42), 0.03, &Mat4::IDENTITY);
    // Glowing front display and side ad panel (atlas-mapped faces).
    rm.add_box(glass, Vec3::new(-0.36, 1.05, 0.38), Vec3::new(0.22, 1.88, 0.41));
    let atlas = SignageAtlasLayout::default();
    let tint = atlas.tint_for_slot(5);
    let screen = atlas_face_mesh(0.48, 0.72, 0.416, &atlas, 5, [tint[0], tint[1], tint[2], 1.0]);
    rm.merge_mesh(glow, &screen, &Mat4::from_translation(Vec3::new(-0.07, 1.46, 0.0)));
    let top_tint = atlas.tint_for_slot(6);
    let top_sign = atlas_face_mesh(0.58, 0.12, 0.416, &atlas, 6, [top_tint[0], top_tint[1], top_tint[2], 1.0]);
    rm.merge_mesh(glow, &top_sign, &Mat4::from_translation(Vec3::new(0.11, 2.03, 0.0)));
    rm.add_box(glow, Vec3::new(-0.47, 1.28, 0.06), Vec3::new(-0.44, 1.78, 0.28));
    // Front dispensing slot, buttons and side vents.
    rm.add_box(metal, Vec3::new(-0.34, 0.46, 0.40), Vec3::new(0.28, 0.66, 0.44));
    for k in 0..4 {
        let x = 0.28 + 0.02;
        let y = 1.10 + k as f32 * 0.16;
        rm.add_box(glow, Vec3::new(x - 0.03, y, 0.39), Vec3::new(x + 0.03, y + 0.07, 0.42));
    }
    PropKit {
        kind: PropKind::VendingMachine,
        parts: to_parts("vending_machine", rm, &[(glow, 1.4)]),
        colliders: vec![(Vec3::new(0.0, 1.05, 0.0), Vec3::new(0.58, 1.05, 0.44))],
        banners: Vec::new(),
        light_anchor: None,
        casts_shadow: true,
    }
}

fn build_cyber_vehicle(rule: &StreetFurnitureRule) -> PropKit {
    let mut rm = SlotMeshes::new();
    let body = rule.metal_mat;
    let glass = rule.glass_mat;
    let glow = rule.emissive_mat;
    // Low angular wedge chassis (length along Z = 4.3 m, width = 1.86 m).
    rm.add_bevel_box(body, Vec3::new(0.0, 0.56, 0.0), Vec3::new(0.90, 0.32, 2.12), 0.10, &Mat4::IDENTITY);
    rm.add_bevel_box(body, Vec3::new(0.0, 0.94, -0.35), Vec3::new(0.82, 0.16, 1.32), 0.07, &Mat4::IDENTITY);
    // Wedge nose & fastback tail (quads both sides).
    let p = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
    for sx in [-0.88f32, 0.88] {
        let n = Vec3::new(sx.signum(), 0.0, 0.0);
        if sx > 0.0 {
            rm.add_quad(body, [p(sx, 0.34, 2.15), p(sx, 0.86, 2.15), p(sx, 0.98, 1.05), p(sx, 0.86, -1.9)], n);
            rm.add_quad(body, [p(sx, 0.30, 2.15), p(sx, 0.34, 2.15), p(sx, 0.86, -1.9), p(sx, 0.70, -2.15)], n);
        } else {
            rm.add_quad(body, [p(sx, 0.34, -1.9), p(sx, 0.86, 1.05), p(sx, 0.98, 2.15), p(sx, 0.86, 2.15)], n);
            rm.add_quad(body, [p(sx, 0.70, -2.15), p(sx, 0.86, -1.9), p(sx, 0.34, 2.15), p(sx, 0.30, 2.15)], n);
        }
    }
    // Angular tinted glass canopy (windshield, roof, side glass).
    rm.add_box(glass, Vec3::new(-0.72, 1.05, -0.15), Vec3::new(0.72, 1.26, 0.58));
    rm.add_quad(glass, [p(-0.68, 1.02, 0.62), p(0.68, 1.02, 0.62), p(0.58, 1.26, 0.18), p(-0.58, 1.26, 0.18)], Vec3::new(0.0, 0.6, 1.0).normalize());
    // Four chunky wheels as horizontal cylinders.
    for sx in [-0.90f32, 0.90] {
        for sz in [-1.36f32, 1.38] {
            rm.merge_mesh(
                body,
                &prims::cylinder(0.36, 0.26, 10, 0.04),
                &(Mat4::from_translation(Vec3::new(sx, 0.38, sz)) * Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2)),
            );
            rm.merge_mesh(
                rule.emissive_mat,
                &prims::cylinder(0.15, 0.28, 8, 0.02),
                &(Mat4::from_translation(Vec3::new(sx, 0.38, sz)) * Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2)),
            );
        }
    }
    // Thin headlight / tail-light lightbars.
    rm.add_box(glow, Vec3::new(-0.76, 0.66, 2.13), Vec3::new(-0.30, 0.76, 2.20));
    rm.add_box(glow, Vec3::new(0.30, 0.66, 2.13), Vec3::new(0.76, 0.76, 2.20));
    rm.add_box(glow, Vec3::new(-0.80, 0.72, -2.18), Vec3::new(0.80, 0.80, -2.12));
    // Roof lightbar + glowing side skirts (angular cyberpunk hover-saloon cues).
    rm.add_box(glow, Vec3::new(-0.42, 1.26, -0.14), Vec3::new(0.42, 1.32, 0.06));
    for sx in [-0.92f32, 0.92] {
        rm.add_box(glow, Vec3::new(sx - 0.025, 0.26, -1.55), Vec3::new(sx + 0.025, 0.32, 1.55));
    }
    PropKit {
        kind: PropKind::CyberVehicle,
        parts: to_parts("cyber_vehicle", rm, &[(glow, 1.2)]),
        colliders: vec![(Vec3::new(0.0, 0.62, 0.0), Vec3::new(0.98, 0.62, 2.20))],
        banners: Vec::new(),
        light_anchor: None,
        casts_shadow: true,
    }
}

fn build_market_cart(rule: &StreetFurnitureRule) -> PropKit {
    let mut rm = SlotMeshes::new();
    let wood = rule.wood_mat;
    let metal = rule.metal_mat;
    let fabric = rule.fabric_mat;
    let stripe = rule.fabric_accent_mat;
    // Bed + side rails.
    rm.add_bevel_box(wood, Vec3::new(0.0, 0.72, 0.0), Vec3::new(0.68, 0.10, 1.18), 0.03, &Mat4::IDENTITY);
    for sx in [-0.66f32, 0.66] {
        rm.add_box(wood, Vec3::new(sx - 0.04, 0.78, -1.16), Vec3::new(sx + 0.04, 1.08, 1.16));
    }
    for sz in [-1.16f32, 1.16] {
        rm.add_box(wood, Vec3::new(-0.66, 0.78, sz - 0.04), Vec3::new(0.66, 1.02, sz + 0.04));
    }
    // Two large spoked wheels.
    for sx in [-0.78f32, 0.78] {
        rm.merge_mesh(
            metal,
            &prims::torus(0.48, 0.055, 10, 5),
            &(Mat4::from_translation(Vec3::new(sx, 0.48, -0.1)) * Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2)),
        );
        for k in 0..4 {
            let a = k as f32 * std::f32::consts::FRAC_PI_2;
            rm.merge_mesh(
                wood,
                &prims::box_(Vec3::new(0.035, 0.02, 0.44)),
                &(Mat4::from_translation(Vec3::new(sx, 0.48, -0.1)) * Mat4::from_rotation_x(a)),
            );
        }
        rm.merge_mesh(
            metal,
            &prims::cylinder(0.08, 0.20, 6, 0.02),
            &(Mat4::from_translation(Vec3::new(sx, 0.48, -0.1)) * Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2)),
        );
    }
    // Front prop stand.
    rm.add_box(wood, Vec3::new(-0.55, 0.0, 1.55), Vec3::new(0.55, 0.72, 1.68));
    // Cargo: barrels and crates in the bed.
    for (x, z, r) in [(-0.28f32, -0.55f32, 0.24f32), (0.28, -0.52, 0.23), (-0.22, 0.05, 0.21)] {
        rm.add_frustum(wood, Vec3::new(x, 0.82, z), r, r * 0.92, 0.62, 9);
        rm.add_cyl(metal, Vec3::new(x, 0.98, z), r + 0.01, 0.05, 9);
        rm.add_cyl(metal, Vec3::new(x, 1.28, z), r + 0.01, 0.05, 9);
    }
    for (x, z, s) in [(0.22f32, 0.42f32, 0.23f32), (-0.18, 0.66, 0.19)] {
        rm.add_bevel_box(wood, Vec3::new(x, 0.82 + s, z), Vec3::new(s, s, s), 0.03, &Mat4::from_rotation_y(0.25));
    }
    // Light cloth canopy on four poles.
    for sx in [-0.58f32, 0.58] {
        for sz in [-0.92f32, 0.92] {
            rm.add_cyl(wood, Vec3::new(sx, 1.0, sz), 0.035, 1.38, 5);
        }
    }
    let top = 2.38f32;
    for i in 0..4 {
        let x0 = -0.66 + 1.32 * i as f32 / 4.0;
        let x1 = x0 + 1.32 / 4.0;
        let sc = if i % 2 == 0 { fabric } else { stripe };
        rm.add_quad(
            sc,
            [Vec3::new(x0, top - 0.06, 0.98), Vec3::new(x1, top - 0.06, 0.98), Vec3::new(x1, top + 0.16, 0.0), Vec3::new(x0, top + 0.16, 0.0)],
            Vec3::new(0.0, 0.9, -0.4).normalize(),
        );
        rm.add_quad(
            sc,
            [Vec3::new(x0, top + 0.16, 0.0), Vec3::new(x1, top + 0.16, 0.0), Vec3::new(x1, top - 0.06, -0.98), Vec3::new(x0, top - 0.06, -0.98)],
            Vec3::new(0.0, 0.9, 0.4).normalize(),
        );
    }
    PropKit {
        kind: PropKind::MarketCart,
        parts: to_parts("market_cart", rm, &[]),
        colliders: vec![(Vec3::new(0.0, 0.9, 0.0), Vec3::new(0.82, 0.9, 1.28))],
        banners: Vec::new(),
        light_anchor: None,
        casts_shadow: true,
    }
}

fn build_barrel_stack(rule: &StreetFurnitureRule) -> PropKit {
    let mut rm = SlotMeshes::new();
    let wood = rule.wood_mat;
    let metal = rule.metal_mat;
    let positions = [
        (0.0f32, 0.0f32, 0.0f32, 0.34f32, 1.02f32),
        (0.72, 0.0, 0.08, 0.31, 0.94),
        (0.30, 0.0, 0.68, 0.29, 0.88),
        (-0.58, 0.0, 0.42, 0.27, 0.82),
    ];
    for (x, _, z, r, h) in positions {
        rm.add_frustum(wood, Vec3::new(x, 0.0, z), r * 0.82, r, h * 0.34, 10);
        rm.add_frustum(wood, Vec3::new(x, h * 0.34, z), r, r * 0.86, h * 0.34, 10);
        rm.add_frustum(wood, Vec3::new(x, h * 0.68, z), r * 0.86, r * 0.82, h * 0.32, 10);
        for yy in [h * 0.22, h * 0.72] {
            rm.add_cyl(metal, Vec3::new(x, yy, z), r + 0.012, 0.05, 10);
        }
        rm.add_cyl(wood, Vec3::new(x, h - 0.02, z), r * 0.78, 0.03, 10);
    }
    // Stacked crates beside the barrels.
    for (x, y, z, s) in [(0.62f32, 0.0f32, 0.86f32, 0.28f32), (0.66, 0.56, 0.84, 0.22), (-0.26, 0.0, 1.0, 0.24)] {
        rm.add_bevel_box(wood, Vec3::new(x, y + s, z), Vec3::new(s, s, s), 0.03, &Mat4::from_rotation_y(x * 1.3));
        rm.add_box(metal, Vec3::new(x - s, y + s - 0.03, z - s - 0.01), Vec3::new(x + s, y + s + 0.03, z + s + 0.01));
    }
    PropKit {
        kind: PropKind::BarrelStack,
        parts: to_parts("barrel_stack", rm, &[]),
        colliders: vec![(Vec3::new(0.05, 0.55, 0.35), Vec3::new(0.85, 0.55, 0.85))],
        banners: Vec::new(),
        light_anchor: None,
        casts_shadow: true,
    }
}

pub(crate) fn build_brazier(rule: &StreetFurnitureRule, stone_style: bool) -> PropKit {
    let mut rm = SlotMeshes::new();
    let metal = rule.metal_mat;
    let stone = rule.stone_mat;
    let glow = rule.emissive_mat;
    if stone_style {
        rm.add_bevel_box(stone, Vec3::new(0.0, 0.12, 0.0), Vec3::new(0.42, 0.12, 0.42), 0.04, &Mat4::IDENTITY);
        rm.add_frustum(stone, Vec3::new(0.0, 0.24, 0.0), 0.28, 0.20, 0.72, 8);
        rm.add_bevel_box(stone, Vec3::new(0.0, 0.98, 0.0), Vec3::new(0.30, 0.06, 0.30), 0.03, &Mat4::IDENTITY);
    } else {
        rm.add_bevel_box(metal, Vec3::new(0.0, 0.08, 0.0), Vec3::new(0.36, 0.08, 0.36), 0.04, &Mat4::IDENTITY);
        for k in 0..4 {
            let a = TAU * k as f32 / 4.0 + 0.4;
            rm.add_box(
                metal,
                Vec3::new(a.cos() * 0.26 - 0.04, 0.16, a.sin() * 0.26 - 0.04),
                Vec3::new(a.cos() * 0.26 + 0.04, 0.78, a.sin() * 0.26 + 0.04),
            );
        }
    }
    let bowl_y = 0.82f32;
    rm.add_frustum(metal, Vec3::new(0.0, bowl_y, 0.0), 0.28, 0.46, 0.34, 10);
    let rim = prims::torus(0.45, 0.055, 10, 5);
    rm.merge_mesh(metal, &rim, &Mat4::from_translation(Vec3::new(0.0, bowl_y + 0.34, 0.0)));
    // Coals + flame tongues.
    rm.add_cyl(glow, Vec3::new(0.0, bowl_y + 0.30, 0.0), 0.36, 0.08, 8);
    for k in 0..5 {
        let a = TAU * k as f32 / 5.0 + 0.2;
        let r = 0.16 + (k % 2) as f32 * 0.10;
        rm.add_cone(
            glow,
            Vec3::new(a.cos() * r, bowl_y + 0.36, a.sin() * r),
            0.12 + (k % 3) as f32 * 0.03,
            0.36 + (k % 2) as f32 * 0.16,
            5,
        );
    }
    PropKit {
        kind: PropKind::Brazier,
        parts: to_parts("brazier", rm, &[(glow, 3.2)]),
        colliders: vec![(Vec3::new(0.0, 0.55, 0.0), Vec3::new(0.36, 0.55, 0.36))],
        banners: Vec::new(),
        light_anchor: Some(Vec3::new(0.0, bowl_y + 0.85, 0.0)),
        casts_shadow: true,
    }
}

pub(crate) fn build_banner_pole(rule: &StreetFurnitureRule) -> PropKit {
    let mut rm = SlotMeshes::new();
    let metal = rule.metal_mat;
    let wood = rule.wood_mat;
    rm.add_bevel_box(rule.stone_mat, Vec3::new(0.0, 0.12, 0.0), Vec3::new(0.30, 0.12, 0.30), 0.03, &Mat4::IDENTITY);
    rm.add_frustum(rule.stone_mat, Vec3::new(0.0, 0.24, 0.0), 0.20, 0.13, 0.34, 8);
    rm.add_cyl(wood, Vec3::new(0.0, 0.58, 0.0), 0.065, 4.6, 7);
    rm.add_cyl(metal, Vec3::new(0.0, 0.58, 0.0), 0.085, 0.14, 8);
    rm.add_cyl(metal, Vec3::new(0.0, 5.10, 0.0), 0.10, 0.12, 8);
    rm.add_cone(metal, Vec3::new(0.0, 5.22, 0.0), 0.10, 0.46, 6);
    // Crossbar with ring brackets and tassel finials.
    rm.add_box(metal, Vec3::new(-0.55, 5.02, -0.035), Vec3::new(0.55, 5.09, 0.035));
    for sx in [-0.52f32, 0.52] {
        rm.add_bevel_box(metal, Vec3::new(sx, 5.15, 0.0), Vec3::new(0.07, 0.09, 0.07), 0.025, &Mat4::IDENTITY);
        rm.add_cyl(metal, Vec3::new(sx, 5.02, 0.0), 0.045, 0.045, 6);
    }
    rm.add_box(metal, Vec3::new(-0.03, 4.70, -0.03), Vec3::new(0.03, 5.02, 0.03));
    PropKit {
        kind: PropKind::BannerPole,
        parts: to_parts("banner_pole", rm, &[]),
        colliders: vec![(Vec3::new(0.0, 0.8, 0.0), Vec3::new(0.26, 0.8, 0.26))],
        banners: vec![(Vec3::new(0.0, 5.04, 0.06), 1.45, 1.0)],
        light_anchor: None,
        casts_shadow: true,
    }
}

fn build_fountain(rule: &StreetFurnitureRule) -> PropKit {
    let mut rm = SlotMeshes::new();
    let stone = rule.stone_mat;
    let trim = rule.metal_mat;
    let water = rule.water_mat;
    // Octagonal stepped basin.
    let segs = 8;
    rm.add_cyl(stone, Vec3::new(0.0, 0.0, 0.0), 2.55, 0.26, segs);
    rm.add_cyl(stone, Vec3::new(0.0, 0.26, 0.0), 2.30, 0.56, segs);
    // Hollow rim ring built as fat torus-like octagon ring: use tube? simple ring of blocks.
    rm.add_cyl(trim, Vec3::new(0.0, 0.82, 0.0), 2.34, 0.14, segs);
    rm.add_cyl(stone, Vec3::new(0.0, 0.96, 0.0), 2.14, 0.12, segs);
    rm.add_cyl(water, Vec3::new(0.0, 0.80, 0.0), 2.02, 0.05, 16);
    // Central tiered pedestal.
    rm.add_cyl(stone, Vec3::new(0.0, 0.86, 0.0), 0.46, 1.0, 10);
    rm.add_frustum(stone, Vec3::new(0.0, 1.86, 0.0), 0.34, 0.92, 0.32, 12);
    rm.add_cyl(trim, Vec3::new(0.0, 2.18, 0.0), 0.98, 0.08, 12);
    rm.add_cyl(water, Vec3::new(0.0, 2.22, 0.0), 0.86, 0.04, 12);
    rm.add_cyl(stone, Vec3::new(0.0, 2.26, 0.0), 0.18, 0.72, 8);
    rm.add_frustum(stone, Vec3::new(0.0, 2.98, 0.0), 0.24, 0.48, 0.20, 10);
    rm.add_cyl(trim, Vec3::new(0.0, 3.20, 0.0), 0.52, 0.06, 10);
    rm.add_frustum(trim, Vec3::new(0.0, 3.26, 0.0), 0.16, 0.05, 0.52, 8);
    // Sculpted spouts around the basin rim.
    for k in 0..8 {
        let a = TAU * k as f32 / 8.0;
        let x = a.cos() * 1.52;
        let z = a.sin() * 1.52;
        rm.add_bevel_box(
            trim,
            Vec3::new(x, 1.68, z),
            Vec3::new(0.10, 0.10, 0.14),
            0.03,
            &Mat4::from_rotation_y(-a),
        );
        // Water arc (thin cone/box) into the basin.
        rm.add_box(
            water,
            Vec3::new(a.cos() * 1.86 - 0.03, 0.95, a.sin() * 1.86 - 0.03),
            Vec3::new(a.cos() * 1.86 + 0.03, 1.55, a.sin() * 1.86 + 0.03),
        );
    }
    PropKit {
        kind: PropKind::Fountain,
        parts: to_parts("fountain", rm, &[]),
        colliders: vec![(Vec3::new(0.0, 0.6, 0.0), Vec3::new(2.35, 0.6, 2.35))],
        banners: Vec::new(),
        light_anchor: None,
        casts_shadow: true,
    }
}

fn build_overhead_conduit(rule: &StreetFurnitureRule) -> PropKit {
    let mut rm = SlotMeshes::new();
    let metal = rule.metal_mat;
    let glow = rule.emissive_mat;
    let half_span = 7.6f32;
    for sx in [-half_span, half_span] {
        rm.add_bevel_box(metal, Vec3::new(sx, 0.25, 0.0), Vec3::new(0.34, 0.25, 0.34), 0.05, &Mat4::IDENTITY);
        rm.add_frustum(metal, Vec3::new(sx, 0.50, 0.0), 0.20, 0.12, 5.6, 8);
        rm.add_box(metal, Vec3::new(sx - 0.62, 6.02, -0.09), Vec3::new(sx + 0.62, 6.18, 0.09));
        rm.add_bevel_box(rule.emissive_mat, Vec3::new(sx, 6.24, 0.0), Vec3::new(0.12, 0.10, 0.12), 0.03, &Mat4::IDENTITY);
    }
    // Sagging catenary cables as lightweight 3-segment angular strands.
    for k in 0..3 {
        let z0 = (k as f32 - 1.0) * 0.26;
        let sag = 0.72 + k as f32 * 0.16;
        let seam_x = [-half_span, 0.0, half_span];
        let seam_y = [6.10, 6.10 - sag, 6.10];
        for seg in 0..2 {
            let p0 = Vec3::new(seam_x[seg], seam_y[seg], z0);
            let p1 = Vec3::new(seam_x[seg + 1], seam_y[seg + 1], z0);
            let mid = (p0 + p1) * 0.5;
            let d = p1 - p0;
            let len = d.length();
            let ang = d.y.atan2(d.x);
            rm.merge_mesh(
                metal,
                &prims::box_(Vec3::new(len * 0.5, 0.045, 0.045)),
                &(Mat4::from_translation(mid) * Mat4::from_rotation_z(ang)),
            );
        }
    }
    // Hanging signs + lamps from the cable line.
    for k in 0..3 {
        let x = -3.4 + k as f32 * 3.4;
        let len = 1.1 + (k % 2) as f32 * 0.4;
        rm.add_cyl(metal, Vec3::new(x, 5.2 - len * 0.4, 0.0), 0.025, len, 5);
        rm.add_bevel_box(metal, Vec3::new(x, 5.25 - len * 0.4 - len * 0.4, 0.0), Vec3::new(0.36, 0.16, 0.08), 0.03, &Mat4::IDENTITY);
        rm.add_box(
            glow,
            Vec3::new(x - 0.28, 5.25 - len * 0.4 - len * 0.4 - 0.10, 0.085),
            Vec3::new(x + 0.28, 5.25 - len * 0.4 - len * 0.4 + 0.10, 0.105),
        );
    }
    PropKit {
        kind: PropKind::OverheadConduit,
        parts: to_parts("overhead_conduit", rm, &[(glow, 2.4)]),
        colliders: vec![
            (Vec3::new(-half_span, 0.9, 0.0), Vec3::new(0.34, 0.9, 0.34)),
            (Vec3::new(half_span, 0.9, 0.0), Vec3::new(0.34, 0.9, 0.34)),
        ],
        banners: Vec::new(),
        light_anchor: Some(Vec3::new(0.0, 4.4, 0.0)),
        casts_shadow: true,
    }
}

fn build_stone_arch(rule: &StreetFurnitureRule) -> PropKit {
    let mut rm = SlotMeshes::new();
    let stone = rule.stone_mat;
    let trim = rule.metal_mat;
    let half_span = 3.6f32;
    // Two clustered stone piers + carved capitals + segmented arch ring.
    for sx in [-half_span, half_span] {
        rm.add_bevel_box(stone, Vec3::new(sx, 0.30, 0.0), Vec3::new(0.52, 0.30, 0.62), 0.04, &Mat4::IDENTITY);
        rm.add_cyl(stone, Vec3::new(sx, 0.60, -0.22), 0.18, 3.1, 8);
        rm.add_cyl(stone, Vec3::new(sx, 0.60, 0.22), 0.18, 3.1, 8);
        rm.add_cyl(stone, Vec3::new(sx, 0.60, 0.0), 0.24, 3.1, 8);
        rm.add_bevel_box(stone, Vec3::new(sx, 3.86, 0.0), Vec3::new(0.50, 0.18, 0.56), 0.04, &Mat4::IDENTITY);
    }
    let arch_y = 4.04f32;
    let radius = half_span;
    let ring_segs = 12;
    let depth = 0.42f32;
    for i in 0..ring_segs {
        let a0 = std::f32::consts::PI * i as f32 / ring_segs as f32;
        let a1 = std::f32::consts::PI * (i + 1) as f32 / ring_segs as f32;
        let x0 = a0.cos() * radius;
        let y0 = arch_y + a0.sin() * radius;
        let x1 = a1.cos() * radius;
        let y1 = arch_y + a1.sin() * radius;
        let mid = glam::Vec2::new((x0 + x1) * 0.5, (y0 + y1) * 0.5 - arch_y);
        let ang = mid.y.atan2(mid.x) + std::f32::consts::FRAC_PI_2;
        let len = ((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt() + 0.04;
        rm.add_bevel_box(
            stone,
            Vec3::new((x0 + x1) * 0.5, (y0 + y1) * 0.5, 0.0),
            Vec3::new(len * 0.5, 0.24, depth),
            0.03,
            &Mat4::from_rotation_z(ang),
        );
    }
    rm.add_bevel_box(trim, Vec3::new(0.0, arch_y + radius + 0.30, 0.0), Vec3::new(0.32, 0.20, depth + 0.08), 0.04, &Mat4::IDENTITY);
    // Hanging lantern in the arch keystone.
    rm.add_cyl(trim, Vec3::new(0.0, arch_y + radius - 0.85, 0.0), 0.02, 0.65, 5);
    rm.add_cyl(rule.emissive_mat, Vec3::new(0.0, arch_y + radius - 1.18, 0.0), 0.14, 0.30, 6);
    PropKit {
        kind: PropKind::StoneArch,
        parts: to_parts("stone_arch", rm, &[(rule.emissive_mat, 1.8)]),
        colliders: vec![
            (Vec3::new(-half_span, 1.6, 0.0), Vec3::new(0.55, 1.6, 0.65)),
            (Vec3::new(half_span, 1.6, 0.0), Vec3::new(0.55, 1.6, 0.65)),
        ],
        banners: Vec::new(),
        light_anchor: Some(Vec3::new(0.0, arch_y + radius - 1.15, 0.0)),
        casts_shadow: true,
    }
}

/// Broken gothic pointed-arch colonnade bay for the 100 m sanctuary arena.
pub(crate) fn build_ruined_gothic_arch(rule: &StreetFurnitureRule) -> PropKit {
    let mut rm = SlotMeshes::new();
    let stone = rule.stone_mat;
    let trim = rule.metal_mat;
    let half_span = 2.15f32;
    // Stepped plinth and two clustered pier bases.
    rm.add_bevel_box(stone, Vec3::new(0.0, 0.14, 0.0), Vec3::new(2.75, 0.14, 0.78), 0.04, &Mat4::IDENTITY);
    for sx in [-half_span, half_span] {
        rm.add_bevel_box(stone, Vec3::new(sx, 0.42, 0.0), Vec3::new(0.44, 0.22, 0.52), 0.04, &Mat4::IDENTITY);
        // Broken column shaft with jagged top via stacked drum cylinders.
        let h = if sx < 0.0 { 2.85 } else { 1.7 };
        rm.add_cyl(stone, Vec3::new(sx, 0.64, 0.0), 0.30, h, 8);
        rm.add_cyl(stone, Vec3::new(sx - 0.12, 0.64, 0.13), 0.14, h * 0.72, 6);
        rm.add_cyl(stone, Vec3::new(sx + 0.13, 0.64, -0.12), 0.14, h * 0.58, 6);
        rm.add_bevel_box(stone, Vec3::new(sx, 0.64 + h + 0.08, 0.0), Vec3::new(0.42, 0.10, 0.46), 0.03, &Mat4::IDENTITY);
    }
    // Pointed arch rib segment spanning the left (taller) pier and breaking off on the right.
    let left_x = -half_span;
    let right_x = half_span;
    let spring_y = 3.85f32;
    let apex_y = 5.45f32;
    let segs = 7;
    for i in 0..segs {
        let t0 = i as f32 / segs as f32;
        let t1 = (i + 1) as f32 / segs as f32;
        let x0 = left_x + (0.0 - left_x) * t0;
        let x1 = left_x + (0.0 - left_x) * t1;
        let y0 = spring_y + (apex_y - spring_y) * t0.powf(0.75);
        let y1 = spring_y + (apex_y - spring_y) * t1.powf(0.75);
        let dx = x1 - x0;
        let dy = y1 - y0;
        let len = (dx * dx + dy * dy).sqrt() + 0.05;
        let ang = dy.atan2(dx);
        rm.add_bevel_box(
            stone,
            Vec3::new((x0 + x1) * 0.5, (y0 + y1) * 0.5, 0.0),
            Vec3::new(len * 0.5, 0.22, 0.42),
            0.03,
            &Mat4::from_rotation_z(ang),
        );
        // Right side only survives the first 2 segments.
        if i < 2 {
            let rx0 = right_x - (right_x) * t0;
            let rx1 = right_x - (right_x) * t1;
            rm.add_bevel_box(
                stone,
                Vec3::new((rx0 + rx1) * 0.5, (y0 + y1) * 0.5, 0.0),
                Vec3::new(len * 0.5, 0.22, 0.42),
                0.03,
                &Mat4::from_rotation_z(-ang),
            );
        }
    }
    // Tracery stub + rubble blocks at the broken base.
    rm.add_box(stone, Vec3::new(-0.22, 2.4, -0.16), Vec3::new(0.22, 4.6, 0.16));
    rm.add_bevel_box(trim, Vec3::new(-0.55, 0.42, 0.52), Vec3::new(0.36, 0.22, 0.30), 0.05, &Mat4::from_rotation_y(0.4));
    rm.add_bevel_box(stone, Vec3::new(0.95, 0.28, 0.48), Vec3::new(0.46, 0.18, 0.32), 0.05, &Mat4::from_rotation_y(-0.25));
    rm.add_bevel_box(stone, Vec3::new(1.95, 0.34, -0.32), Vec3::new(0.30, 0.24, 0.34), 0.05, &Mat4::from_rotation_y(0.8));
    // Hanging broken iron lamp bracket.
    rm.add_box(trim, Vec3::new(left_x + 0.15, 4.4, 0.0), Vec3::new(left_x + 1.2, 4.5, 0.08));
    rm.add_cyl(trim, Vec3::new(left_x + 1.05, 3.85, 0.0), 0.03, 0.55, 5);
    PropKit {
        kind: PropKind::RuinedGothicArch,
        parts: to_parts("ruined_gothic_arch", rm, &[]),
        colliders: vec![
            (Vec3::new(-half_span, 1.9, 0.0), Vec3::new(0.50, 1.9, 0.55)),
            (Vec3::new(half_span, 1.3, 0.0), Vec3::new(0.46, 1.3, 0.55)),
        ],
        banners: Vec::new(),
        light_anchor: Some(Vec3::new(left_x + 1.05, 3.9, 0.2)),
        casts_shadow: true,
    }
}

/// Crumbling circular watchtower silhouette for the arena rim.
pub(crate) fn build_ruined_watchtower(rule: &StreetFurnitureRule, height_m: f32) -> PropKit {
    let mut rm = SlotMeshes::new();
    let stone = rule.stone_mat;
    let trim = rule.metal_mat;
    let h = height_m.clamp(8.0, 30.0);
    rm.add_cyl(stone, Vec3::new(0.0, 0.0, 0.0), 3.3, 1.1, 12);
    let sections = 9;
    for i in 0..sections {
        let t = i as f32 / sections as f32;
        let r = 2.85 * (1.0 - t * 0.18);
        let y0 = 1.1 + t * (h - 1.1);
        let seg_h = (h - 1.1) / sections as f32 * 1.02;
        rm.add_cyl(stone, Vec3::new(0.0, y0, 0.0), r, seg_h, 12);
        // Stone course band every other section.
        if i % 2 == 0 {
            rm.add_cyl(trim, Vec3::new(0.0, y0 + seg_h - 0.12, 0.0), r + 0.12, 0.18, 12);
        }
    }
    // Jagged broken crown pieces and buttress fins.
    for k in 0..5 {
        let a = TAU * k as f32 / 5.0;
        let x = a.cos() * 2.35;
        let z = a.sin() * 2.35;
        let bh = 1.1 + (k % 3) as f32 * 0.8;
        rm.add_bevel_box(
            stone,
            Vec3::new(x, h + bh * 0.5 - 0.1, z),
            Vec3::new(0.62, bh * 0.5, 0.52),
            0.08,
            &Mat4::from_rotation_y(a),
        );
        // Buttress ribs lower down.
        rm.add_bevel_box(
            stone,
            Vec3::new(a.cos() * 2.95, h * 0.32, a.sin() * 2.95),
            Vec3::new(0.32, h * 0.26, 0.52),
            0.05,
            &Mat4::from_rotation_y(a),
        );
    }
    // Gothic arrow-slit windows (dark recess boxes) with stone lintels.
    for k in 0..4 {
        let a = TAU * k as f32 / 4.0 + 0.35;
        let y = h * (0.42 + (k % 2) as f32 * 0.28);
        let x = a.cos() * 2.72;
        let z = a.sin() * 2.72;
        rm.add_bevel_box(
            trim,
            Vec3::new(x, y, z),
            Vec3::new(0.34, 0.85, 0.22),
            0.05,
            &Mat4::from_rotation_y(a),
        );
        rm.add_box(
            stone,
            Vec3::new(x - 0.18, y + 0.88, z - 0.18),
            Vec3::new(x + 0.18, y + 1.04, z + 0.18),
        );
    }
    PropKit {
        kind: PropKind::Watchtower,
        parts: to_parts("ruined_watchtower", rm, &[]),
        colliders: vec![(Vec3::new(0.0, h * 0.5, 0.0), Vec3::new(3.0, h * 0.5, 3.0))],
        banners: Vec::new(),
        light_anchor: None,
        casts_shadow: true,
    }
}

/// Build every prop kit enabled by a site's furniture rule.
pub(crate) fn build_prop_kits(rule: &StreetFurnitureRule, stone_medieval: bool) -> Vec<PropKit> {
    let mut kits = Vec::new();
    if rule.bollards {
        kits.push(build_bollard(rule, !stone_medieval));
    }
    if rule.grates {
        kits.push(build_grate(rule));
    }
    if rule.benches {
        kits.push(build_bench(rule, stone_medieval));
    }
    if rule.market_stalls {
        kits.push(build_market_stall(rule, stone_medieval));
    }
    if rule.kiosks {
        kits.push(build_kiosk(rule));
    }
    if rule.lanterns {
        kits.push(build_street_lamp(rule, stone_medieval));
    }
    if rule.neon_pylons {
        kits.push(build_neon_pylon(rule));
    }
    if rule.braziers {
        kits.push(build_brazier(rule, stone_medieval));
    }
    if rule.banners {
        kits.push(build_banner_pole(rule));
    }
    if rule.fountains {
        kits.push(build_fountain(rule));
    }
    if rule.overhead_cables {
        kits.push(build_overhead_conduit(rule));
    }
    if rule.stone_arches {
        kits.push(build_stone_arch(rule));
    }
    if rule.neon_signs {
        kits.push(build_neon_sign_blade(rule));
    }
    if rule.holo_billboards {
        kits.push(build_holo_billboard(rule));
    }
    if rule.vending_machines {
        kits.push(build_vending_machine(rule));
    }
    if rule.cyber_vehicles {
        kits.push(build_cyber_vehicle(rule));
    }
    if rule.market_carts {
        kits.push(build_market_cart(rule));
        kits.push(build_barrel_stack(rule));
    }
    if stone_medieval && rule.market_stalls {
        kits.push(build_market_stall_variant(
            rule,
            true,
            rule.fabric_alt_mat,
            rule.fabric_accent_mat,
            PropKind::MarketStallAlt,
            "market_stall_alt",
        ));
    }
    kits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signage_atlas_layout_grid_and_sanitisation() {
        let layout = SignageAtlasLayout::default();
        assert_eq!((layout.atlas_cols, layout.atlas_rows), (4, 4));
        assert_eq!(layout.panel_uvs.len(), 16);
        assert_eq!(layout.slot_count(), 16);
        for (i, uv) in layout.panel_uvs.iter().enumerate() {
            assert!(uv[0] >= 0.0 && uv[0] < uv[2] && uv[2] <= 1.0);
            assert!(uv[1] >= 0.0 && uv[1] < uv[3] && uv[3] <= 1.0);
            // Small inset prevents mip bleeding.
            assert!(uv[0] > 0.0 && uv[1] > 0.0);
            let _ = i;
        }
        // Slot 0 top-left, slot 5 row 1 col 1.
        let uv5 = layout.uv_for_slot(5);
        assert!(uv5[0] >= 0.25 && uv5[0] < 0.5);
        assert!(uv5[1] >= 0.25 && uv5[1] < 0.5);
        // Out-of-range slots wrap deterministically.
        assert_eq!(layout.uv_for_slot(17), layout.uv_for_slot(1));
        // Malformed rect and non-finite tint fall back safely.
        let broken = SignageAtlasLayout {
            atlas_cols: 1,
            atlas_rows: 1,
            panel_uvs: vec![[f32::NAN, 0.0, 0.2, 0.2], [0.8, 0.1, 0.2, 0.4]],
            emissive_tint_per_slot: vec![[1.0, f32::INFINITY, 0.5]],
        };
        assert_eq!(broken.uv_for_slot(0), [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(broken.uv_for_slot(1), [0.0, 0.0, 1.0, 1.0]);
        let t = broken.tint_for_slot(0);
        assert!(t.iter().all(|v| v.is_finite()));
        assert_eq!(t, [1.0, 1.0, 0.5]);
    }

    #[test]
    fn signage_panel_has_housing_beveled_frame_atlas_face_and_glass() {
        let atlas = SignageAtlasLayout::grid(4, 4, [1.0, 0.8, 0.5]);
        let spec = SignagePanelSpec {
            width_m: 2.4,
            height_m: 1.2,
            depth_m: 0.12,
            frame_width_m: 0.10,
            bevel_m: 0.02,
            housing_mat: MatSlot(0),
            frame_mat: MatSlot(1),
            face_mat: MatSlot(2),
            glass_mat: MatSlot(3),
        };
        let parts = build_signage_panel(&spec, &atlas, 5);
        assert_eq!(parts.len(), 4, "housing, frame, emissive face and glass rim");
        let face_uv = atlas.uv_for_slot(5);
        let mut saw_face = false;
        let mut saw_weighted_frame = false;
        for (slot, mesh) in &parts {
            assert!(mesh.is_consistent());
            assert!(mesh.validate().is_ok(), "slot {} invalid: {:?}", slot.0, mesh.validate());
            assert!(mesh.positions.iter().all(|p| p.iter().all(|v| v.is_finite())));
            if *slot == MatSlot(2) {
                saw_face = true;
                assert_eq!(mesh.uvs.len(), 4);
                for uv in &mesh.uvs {
                    assert!(uv[0] >= face_uv[0] - 1e-6 && uv[0] <= face_uv[2] + 1e-6);
                    assert!(uv[1] >= face_uv[1] - 1e-6 && uv[1] <= face_uv[3] + 1e-6);
                }
                // Per-slot emissive tint is carried in vertex colour RGB.
                for c in &mesh.colors {
                    assert!((c[0] - 1.0).abs() < 1e-4);
                    assert!((c[1] - 0.8).abs() < 1e-4);
                    assert!((c[2] - 0.5).abs() < 1e-4);
                }
                assert!(mesh.normals.iter().all(|n| n[2] > 0.99));
            }
            if *slot == MatSlot(1) {
                for tri in mesh.indices.chunks_exact(3) {
                    let n0 = Vec3::from_array(mesh.normals[tri[0] as usize]);
                    let n1 = Vec3::from_array(mesh.normals[tri[1] as usize]);
                    if (n0 - n1).length() > 0.5 {
                        saw_weighted_frame = true;
                    }
                }
            }
        }
        assert!(saw_face);
        assert!(saw_weighted_frame, "frame should have weighted bevel normals");
    }
}
