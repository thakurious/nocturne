//! Data-driven facade, massing, roof and landmark geometry builders.
//!
//! Everything here reads `FacadeRule`, `MassingTier`, `RoofRule` and `MatSlot` data. There is no
//! theme switch: a pointed arch, a curtain-wall glass bay or a recessed window are all produced by
//! the same aperture evaluator, and roofs follow the `RoofRule` variant.

use super::bevel::{
    beveled_cornice, beveled_viaduct_deck, chamfered_window_frame, push_quad_weighted,
};
use super::blueprint::{
    ApertureKind, ArchitectureBlueprint, FacadeRule, FootprintShape, MassingTier, MatSlot, RoofRule,
};
use crate::meshkit::core::{triangulate, MeshExt};
use crate::meshkit::prims;
use glam::{Mat4, Vec2, Vec3};
use nocturne_core::MeshData;
use std::collections::BTreeMap;
use std::f32::consts::TAU;

/// Collects geometry per material slot in deterministic order.
#[derive(Default)]
pub(crate) struct SlotMeshes {
    pub map: BTreeMap<MatSlot, MeshData>,
}

impl SlotMeshes {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn role(&mut self, slot: MatSlot) -> &mut MeshData {
        self.map.entry(slot).or_default()
    }

    pub fn merge_mesh(&mut self, slot: MatSlot, mesh: &MeshData, xf: &Mat4) {
        if mesh.indices.is_empty() {
            return;
        }
        self.role(slot).merge_xf(mesh, xf);
    }

    pub fn add_box(&mut self, slot: MatSlot, min: Vec3, max: Vec3) {
        if max.x - min.x <= 1e-5 || max.y - min.y <= 1e-5 || max.z - min.z <= 1e-5 {
            return;
        }
        add_box(self.role(slot), min, max);
    }

    pub fn add_bevel_box(&mut self, slot: MatSlot, center: Vec3, half: Vec3, _r: f32, rot: &Mat4) {
        let half = half.max(Vec3::splat(1e-4));
        let m = prims::box_(half);
        self.merge_mesh(slot, &m, &(Mat4::from_translation(center) * *rot));
    }

    pub fn add_cyl(&mut self, slot: MatSlot, base: Vec3, radius: f32, height: f32, segs: usize) {
        let m = prims::cylinder(radius, height, segs.max(3), 0.0);
        self.merge_mesh(slot, &m, &Mat4::from_translation(base + Vec3::Y * height * 0.5));
    }

    pub fn add_cone(&mut self, slot: MatSlot, base: Vec3, radius: f32, height: f32, segs: usize) {
        let m = prims::cone(radius, height, segs.max(3));
        self.merge_mesh(slot, &m, &Mat4::from_translation(base + Vec3::Y * height * 0.5));
    }

    pub fn add_frustum(
        &mut self,
        slot: MatSlot,
        base: Vec3,
        r0: f32,
        r1: f32,
        height: f32,
        segs: usize,
    ) {
        let m = prims::frustum(r0, r1, height, segs.max(3), 0.0);
        self.merge_mesh(slot, &m, &Mat4::from_translation(base + Vec3::Y * height * 0.5));
    }

    pub fn add_quad(&mut self, slot: MatSlot, pts: [Vec3; 4], normal: Vec3) {
        push_quad(self.role(slot), pts, normal);
    }

    pub fn add_quad_weighted(
        &mut self,
        slot: MatSlot,
        pts: [Vec3; 4],
        normals: [Vec3; 4],
        reference: Vec3,
    ) {
        push_quad_weighted(self.role(slot), pts, normals, reference);
    }

    pub fn add_tri(&mut self, slot: MatSlot, pts: [Vec3; 3], normal: Vec3) {
        push_tri(self.role(slot), pts, normal);
    }

    pub fn add_poly(&mut self, slot: MatSlot, pts: &[Vec3], normal: Vec3) {
        push_poly(self.role(slot), pts, normal);
    }

    pub fn finish(self) -> BTreeMap<MatSlot, MeshData> {
        self.map
            .into_iter()
            .filter(|(_, m)| !m.indices.is_empty())
            .map(|(s, m)| (s, finalize_mesh_checked(m)))
            .collect()
    }
}

fn planar_uv(p: Vec3, n: Vec3) -> [f32; 2] {
    let a = n.abs();
    if a.x >= a.y && a.x >= a.z {
        [p.z, p.y]
    } else if a.y >= a.z {
        [p.x, p.z]
    } else {
        [p.x, p.y]
    }
}

/// Finalize attributes, recompute tangents and guarantee strict orthonormality
/// (`tangent.dot(normal) ~= 0`, unit length, w = +/-1) for physics/render validation.
pub(crate) fn finalize_mesh_checked(mut mesh: MeshData) -> MeshData {
    mesh.fill_missing();
    mesh.recompute_tangents();
    let n = mesh.positions.len();
    for i in 0..n {
        let normal = Vec3::from_array(mesh.normals[i]);
        let nn = if normal.length_squared() > 1e-12 {
            normal.normalize()
        } else {
            Vec3::Y
        };
        mesh.normals[i] = nn.to_array();
        let raw = Vec3::new(mesh.tangents[i][0], mesh.tangents[i][1], mesh.tangents[i][2]);
        let mut t = raw - nn * nn.dot(raw);
        if t.length_squared() < 1e-12 {
            let a = if nn.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
            t = nn.cross(a);
        }
        let t = t.normalize_or_zero();
        let t = if t.length_squared() < 0.5 { Vec3::X } else { t };
        let w = if mesh.tangents[i][3] < 0.0 { -1.0 } else { 1.0 };
        mesh.tangents[i] = [t.x, t.y, t.z, w];
    }
    mesh
}

pub(crate) fn push_vertex(mesh: &mut MeshData, p: Vec3, n: Vec3) -> u32 {
    let i = mesh.positions.len() as u32;
    let nn = if n.length_squared() > 1e-8 {
        n.normalize()
    } else {
        Vec3::Y
    };
    mesh.positions.push(p.to_array());
    mesh.normals.push(nn.to_array());
    mesh.tangents.push([1.0, 0.0, 0.0, 1.0]);
    mesh.uvs.push(planar_uv(p, nn));
    mesh.colors.push([1.0, 1.0, 1.0, 1.0]);
    i
}

pub(crate) fn push_tri(mesh: &mut MeshData, pts: [Vec3; 3], normal: Vec3) {
    let mut p = pts;
    let mut n = normal.normalize_or_zero();
    if n == Vec3::ZERO {
        n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
    }
    if n == Vec3::ZERO {
        return;
    }
    let face = (p[1] - p[0]).cross(p[2] - p[0]);
    if face.dot(n) < 0.0 {
        p.swap(1, 2);
    }
    let a = push_vertex(mesh, p[0], n);
    let b = push_vertex(mesh, p[1], n);
    let c = push_vertex(mesh, p[2], n);
    mesh.indices.extend_from_slice(&[a, b, c]);
}

pub(crate) fn push_quad(mesh: &mut MeshData, pts: [Vec3; 4], normal: Vec3) {
    let n = normal.normalize_or_zero();
    if n == Vec3::ZERO {
        return;
    }
    let mut p = pts;
    let face = (p[1] - p[0]).cross(p[2] - p[0]);
    if face.dot(n) < 0.0 {
        p.swap(1, 3);
    }
    let face2 = (p[1] - p[0]).cross(p[2] - p[0]);
    if face2.length_squared() < 1e-12 {
        // Degenerate quad: try the other diagonal.
        let a = push_vertex(mesh, p[0], n);
        let b = push_vertex(mesh, p[1], n);
        let c = push_vertex(mesh, p[2], n);
        let d = push_vertex(mesh, p[3], n);
        if (p[1] - p[0]).cross(p[3] - p[0]).dot(n) >= 0.0 {
            mesh.indices.extend_from_slice(&[a, b, d, b, c, d]);
        } else {
            mesh.indices.extend_from_slice(&[a, d, b, b, d, c]);
        }
        return;
    }
    let a = push_vertex(mesh, p[0], n);
    let b = push_vertex(mesh, p[1], n);
    let c = push_vertex(mesh, p[2], n);
    let d = push_vertex(mesh, p[3], n);
    mesh.indices.extend_from_slice(&[a, b, c, a, c, d]);
}

pub(crate) fn push_poly(mesh: &mut MeshData, pts: &[Vec3], normal: Vec3) {
    if pts.len() < 3 {
        return;
    }
    let mut n = normal.normalize_or_zero();
    if n == Vec3::ZERO {
        n = (pts[1] - pts[0]).cross(pts[2] - pts[0]).normalize_or_zero();
    }
    if n == Vec3::ZERO {
        return;
    }
    // Triangulate in the dominant plane, then enforce outward winding.
    let mut poly2: Vec<Vec2> = Vec::with_capacity(pts.len());
    let a = n.abs();
    for p in pts {
        poly2.push(if a.x >= a.y && a.x >= a.z {
            Vec2::new(p.z, p.y)
        } else if a.y >= a.z {
            Vec2::new(p.x, p.z)
        } else {
            Vec2::new(p.x, p.y)
        });
    }
    let tris = crate::meshkit::core::triangulate(&poly2);
    if tris.is_empty() {
        return;
    }
    let base = mesh.positions.len() as u32;
    for p in pts {
        push_vertex(mesh, *p, n);
    }
    for t in tris {
        let p0 = pts[t[0]];
        let p1 = pts[t[1]];
        let p2 = pts[t[2]];
        let face = (p1 - p0).cross(p2 - p0);
        let (i0, i1, i2) = if face.dot(n) >= 0.0 {
            (t[0], t[1], t[2])
        } else {
            (t[0], t[2], t[1])
        };
        mesh.indices
            .extend_from_slice(&[base + i0 as u32, base + i1 as u32, base + i2 as u32]);
    }
}

fn add_box(mesh: &mut MeshData, min: Vec3, max: Vec3) {
    let (x0, y0, z0) = (min.x, min.y, min.z);
    let (x1, y1, z1) = (max.x, max.y, max.z);
    push_quad(
        mesh,
        [
            Vec3::new(x1, y0, z0),
            Vec3::new(x1, y1, z0),
            Vec3::new(x1, y1, z1),
            Vec3::new(x1, y0, z1),
        ],
        Vec3::X,
    );
    push_quad(
        mesh,
        [
            Vec3::new(x0, y0, z0),
            Vec3::new(x0, y0, z1),
            Vec3::new(x0, y1, z1),
            Vec3::new(x0, y1, z0),
        ],
        Vec3::NEG_X,
    );
    push_quad(
        mesh,
        [
            Vec3::new(x0, y1, z0),
            Vec3::new(x0, y1, z1),
            Vec3::new(x1, y1, z1),
            Vec3::new(x1, y1, z0),
        ],
        Vec3::Y,
    );
    push_quad(
        mesh,
        [
            Vec3::new(x0, y0, z0),
            Vec3::new(x1, y0, z0),
            Vec3::new(x1, y0, z1),
            Vec3::new(x0, y0, z1),
        ],
        Vec3::NEG_Y,
    );
    push_quad(
        mesh,
        [
            Vec3::new(x0, y0, z1),
            Vec3::new(x1, y0, z1),
            Vec3::new(x1, y1, z1),
            Vec3::new(x0, y1, z1),
        ],
        Vec3::Z,
    );
    push_quad(
        mesh,
        [
            Vec3::new(x0, y0, z0),
            Vec3::new(x0, y1, z0),
            Vec3::new(x1, y1, z0),
            Vec3::new(x1, y0, z0),
        ],
        Vec3::NEG_Z,
    );
}

/// Footprint polygon in XZ (CCW seen from above so the right-hand normal points outward).
pub(crate) fn footprint_polygon(shape: FootprintShape, hx: f32, hz: f32) -> Vec<Vec2> {
    let hx = hx.abs().max(0.5);
    let hz = hz.abs().max(0.5);
    match shape {
        FootprintShape::Rect => vec![
            Vec2::new(-hx, -hz),
            Vec2::new(hx, -hz),
            Vec2::new(hx, hz),
            Vec2::new(-hx, hz),
        ],
        FootprintShape::ChamferedOctagon => {
            let c = (hx.min(hz) * 0.30).max(0.1);
            vec![
                Vec2::new(-hx + c, -hz),
                Vec2::new(hx - c, -hz),
                Vec2::new(hx, -hz + c),
                Vec2::new(hx, hz - c),
                Vec2::new(hx - c, hz),
                Vec2::new(-hx + c, hz),
                Vec2::new(-hx, hz - c),
                Vec2::new(-hx, -hz + c),
            ]
        }
        FootprintShape::LShape => vec![
            Vec2::new(-hx, -hz),
            Vec2::new(hx, -hz),
            Vec2::new(hx, -hz * 0.08),
            Vec2::new(-hx * 0.06, -hz * 0.08),
            Vec2::new(-hx * 0.06, hz),
            Vec2::new(-hx, hz),
        ],
        FootprintShape::Cross => {
            let ix = hx * 0.44;
            let iz = hz * 0.44;
            vec![
                Vec2::new(-ix, -hz),
                Vec2::new(ix, -hz),
                Vec2::new(ix, -iz),
                Vec2::new(hx, -iz),
                Vec2::new(hx, iz),
                Vec2::new(ix, iz),
                Vec2::new(ix, hz),
                Vec2::new(-ix, hz),
                Vec2::new(-ix, iz),
                Vec2::new(-hx, iz),
                Vec2::new(-hx, -iz),
                Vec2::new(-ix, -iz),
            ]
        }
        FootprintShape::SteppedTower => {
            let c = (hx.min(hz) * 0.40).max(0.1);
            let s = (hx.min(hz) * 0.22).max(0.05);
            vec![
                Vec2::new(-hx + c, -hz),
                Vec2::new(hx - c, -hz),
                Vec2::new(hx - c, -hz + s),
                Vec2::new(hx - s, -hz + s),
                Vec2::new(hx - s, -hz + c),
                Vec2::new(hx, -hz + c),
                Vec2::new(hx, hz - c),
                Vec2::new(hx - s, hz - c),
                Vec2::new(hx - s, hz - s),
                Vec2::new(hx - c, hz - s),
                Vec2::new(hx - c, hz),
                Vec2::new(-hx + c, hz),
                Vec2::new(-hx + c, hz - s),
                Vec2::new(-hx + s, hz - s),
                Vec2::new(-hx + s, hz - c),
                Vec2::new(-hx, hz - c),
                Vec2::new(-hx, -hz + c),
                Vec2::new(-hx + s, -hz + c),
                Vec2::new(-hx + s, -hz + s),
                Vec2::new(-hx + c, -hz + s),
            ]
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct FaceFrame {
    pub center: Vec2,
    pub side: Vec2,
    pub normal: Vec2,
    pub width: f32,
}

impl FaceFrame {
    pub fn from_edge(a: Vec2, b: Vec2) -> Self {
        let d = b - a;
        let width = d.length().max(1e-4);
        let side = d / width;
        // In XZ with CCW points, (dz, -dx) is the outward normal.
        let normal = Vec2::new(side.y, -side.x);
        Self {
            center: (a + b) * 0.5,
            side,
            normal,
            width,
        }
    }

    pub fn point(&self, u: f32, y: f32, d: f32) -> Vec3 {
        Vec3::new(
            self.center.x + self.side.x * u + self.normal.x * d,
            y,
            self.center.y + self.side.y * u + self.normal.y * d,
        )
    }

    pub fn normal3(&self) -> Vec3 {
        Vec3::new(self.normal.x, 0.0, self.normal.y)
    }

    pub fn side3(&self) -> Vec3 {
        Vec3::new(self.side.x, 0.0, self.side.y)
    }

    fn face_box(
        &self,
        rm: &mut SlotMeshes,
        slot: MatSlot,
        u0: f32,
        u1: f32,
        y0: f32,
        y1: f32,
        d0: f32,
        d1: f32,
    ) {
        if u1 - u0 <= 1e-4 || y1 - y0 <= 1e-4 || d1 - d0 <= 1e-4 {
            return;
        }
        let p = |u: f32, y: f32, d: f32| self.point(u, y, d);
        let n = self.normal3();
        let s = self.side3();
        // Front (+normal)
        rm.add_quad(
            slot,
            [p(u0, y0, d1), p(u1, y0, d1), p(u1, y1, d1), p(u0, y1, d1)],
            n,
        );
        // Back (-normal)
        rm.add_quad(
            slot,
            [p(u0, y0, d0), p(u0, y1, d0), p(u1, y1, d0), p(u1, y0, d0)],
            -n,
        );
        // Right (+u side)
        rm.add_quad(
            slot,
            [p(u1, y0, d0), p(u1, y1, d0), p(u1, y1, d1), p(u1, y0, d1)],
            s,
        );
        // Left (-u side)
        rm.add_quad(
            slot,
            [p(u0, y0, d0), p(u0, y0, d1), p(u0, y1, d1), p(u0, y1, d0)],
            -s,
        );
        // Top
        rm.add_quad(
            slot,
            [p(u0, y1, d0), p(u0, y1, d1), p(u1, y1, d1), p(u1, y1, d0)],
            Vec3::Y,
        );
        // Bottom
        rm.add_quad(
            slot,
            [p(u0, y0, d0), p(u1, y0, d0), p(u1, y0, d1), p(u0, y0, d1)],
            Vec3::NEG_Y,
        );
    }

    /// Face-local rigid transform: local X = -side (so local +Z maps to +normal,
    /// keeping the basis right-handed), local Y = up, local Z = outward normal.
    fn frame_matrix(&self, u: f32, y: f32, d: f32) -> Mat4 {
        let s = -self.side3();
        let n = self.normal3();
        let t = self.point(u, y, d);
        Mat4::from_cols(
            s.extend(0.0),
            Vec3::Y.extend(0.0),
            n.extend(0.0),
            t.extend(1.0),
        )
    }

    /// Full six-sided pier with its two exposed front vertical corners chamfered.
    /// 20 tris (6 side quads + two hexagon caps) and smooth weighted bevel normals.
    #[allow(clippy::too_many_arguments)]
    fn face_box_chamfered(
        &self,
        rm: &mut SlotMeshes,
        slot: MatSlot,
        u0: f32,
        u1: f32,
        y0: f32,
        y1: f32,
        d0: f32,
        d1: f32,
        bevel: f32,
    ) {
        if u1 - u0 <= 1e-4 || y1 - y0 <= 1e-4 || d1 - d0 <= 1e-4 || bevel <= 1e-4 {
            self.face_box(rm, slot, u0, u1, y0, y1, d0, d1);
            return;
        }
        let (dl, dh) = (d0.min(d1), d0.max(d1));
        let b = bevel.clamp(1e-4, (u1 - u0).min(dh - dl) * 0.35);
        let cu = (u0 + u1) * 0.5;
        let hu = (u1 - u0) * 0.5;
        let pts2 = [
            (cu - hu, dl),
            (cu + hu, dl),
            (cu + hu, dh - b),
            (cu + hu - b, dh),
            (cu - hu + b, dh),
            (cu - hu, dh - b),
        ];
        let s = self.side3();
        let n = self.normal3();
        let mut edge_n = [Vec3::ZERO; 6];
        for i in 0..6 {
            let (ua, da) = pts2[i];
            let (ub, db) = pts2[(i + 1) % 6];
            let du = ub - ua;
            let dd = db - da;
            let len = (du * du + dd * dd).sqrt().max(1e-9);
            let n2u = dd / len;
            let n2d = -du / len;
            edge_n[i] = (s * n2u + n * n2d).normalize_or_zero();
        }
        for i in 0..6 {
            let j = (i + 1) % 6;
            let (ua, da) = pts2[i];
            let (ub, db) = pts2[j];
            let flat = edge_n[i];
            let (n0, n1) = if i == 2 || i == 4 {
                (edge_n[(i + 5) % 6], edge_n[j])
            } else {
                (flat, flat)
            };
            let pts = [
                self.point(ua, y0, da),
                self.point(ub, y0, db),
                self.point(ub, y1, db),
                self.point(ua, y1, da),
            ];
            rm.add_quad_weighted(slot, pts, [n0, n0, n1, n1], flat);
        }
        let poly: Vec<Vec2> = pts2.iter().map(|&(u, d)| Vec2::new(u, d)).collect();
        let tris = triangulate(&poly);
        for (yy, capn) in [(y0, Vec3::NEG_Y), (y1, Vec3::Y)] {
            for tri in &tris {
                let (a, b2, c) = (pts2[tri[0]], pts2[tri[1]], pts2[tri[2]]);
                rm.add_tri(
                    slot,
                    [
                        self.point(a.0, yy, a.1),
                        self.point(b2.0, yy, b2.1),
                        self.point(c.0, yy, c.1),
                    ],
                    capn,
                );
            }
        }
    }

    /// Protruding vertical fin with its two exposed front corners chamfered
    /// (10 tris vs 6 un-beveled; open back/top/bottom hidden in the wall).
    #[allow(clippy::too_many_arguments)]
    fn face_vert_fin_chamfered(
        &self,
        rm: &mut SlotMeshes,
        slot: MatSlot,
        u0: f32,
        u1: f32,
        y0: f32,
        y1: f32,
        d0: f32,
        d1: f32,
        bevel: f32,
    ) {
        if u1 - u0 <= 1e-4 || y1 - y0 <= 1e-4 || d1 - d0 <= 1e-4 || bevel <= 1e-4 {
            self.face_vert_fin(rm, slot, u0, u1, y0, y1, d0, d1);
            return;
        }
        let b = bevel.clamp(1e-4, (u1 - u0).min(d1 - d0) * 0.40);
        let n = self.normal3();
        let s = self.side3();
        let p = |u: f32, y: f32, d: f32| self.point(u, y, d);
        rm.add_quad(
            slot,
            [
                p(u0 + b, y0, d1),
                p(u1 - b, y0, d1),
                p(u1 - b, y1, d1),
                p(u0 + b, y1, d1),
            ],
            n,
        );
        rm.add_quad_weighted(
            slot,
            [
                p(u1 - b, y0, d1),
                p(u1, y0, d1 - b),
                p(u1, y1, d1 - b),
                p(u1 - b, y1, d1),
            ],
            [n, s, s, n],
            n + s,
        );
        rm.add_quad_weighted(
            slot,
            [
                p(u0, y0, d1 - b),
                p(u0 + b, y0, d1),
                p(u0 + b, y1, d1),
                p(u0, y1, d1 - b),
            ],
            [-s, n, n, -s],
            n - s,
        );
        rm.add_quad(
            slot,
            [
                p(u1, y0, d0),
                p(u1, y1, d0),
                p(u1, y1, d1 - b),
                p(u1, y0, d1 - b),
            ],
            s,
        );
        rm.add_quad(
            slot,
            [
                p(u0, y0, d0),
                p(u0, y0, d1 - b),
                p(u0, y1, d1 - b),
                p(u0, y1, d0),
            ],
            -s,
        );
    }

    /// Projecting slab / cornice with its exposed top-front edge chamfered
    /// (8 tris vs 6 un-beveled, with weighted normals across the bevel strip).
    #[allow(clippy::too_many_arguments)]
    fn face_horiz_bar_chamfered(
        &self,
        rm: &mut SlotMeshes,
        slot: MatSlot,
        u0: f32,
        u1: f32,
        y0: f32,
        y1: f32,
        d0: f32,
        d1: f32,
        bevel: f32,
    ) {
        if u1 - u0 <= 1e-4 || y1 - y0 <= 1e-4 || d1 - d0 <= 1e-4 || bevel <= 1e-4 {
            self.face_horiz_bar(rm, slot, u0, u1, y0, y1, d0, d1);
            return;
        }
        let b = bevel.clamp(1e-4, (y1 - y0).min(d1 - d0) * 0.40);
        let p = |u: f32, y: f32, d: f32| self.point(u, y, d);
        let n = self.normal3();
        rm.add_quad(
            slot,
            [
                p(u0, y0, d1),
                p(u1, y0, d1),
                p(u1, y1 - b, d1),
                p(u0, y1 - b, d1),
            ],
            n,
        );
        rm.add_quad_weighted(
            slot,
            [
                p(u0, y1 - b, d1),
                p(u1, y1 - b, d1),
                p(u1, y1, d1 - b),
                p(u0, y1, d1 - b),
            ],
            [n, n, Vec3::Y, Vec3::Y],
            n + Vec3::Y,
        );
        rm.add_quad(
            slot,
            [
                p(u0, y1, d0),
                p(u0, y1, d1 - b),
                p(u1, y1, d1 - b),
                p(u1, y1, d0),
            ],
            Vec3::Y,
        );
        rm.add_quad(
            slot,
            [
                p(u0, y0, d0),
                p(u1, y0, d0),
                p(u1, y0, d1),
                p(u0, y0, d1),
            ],
            Vec3::NEG_Y,
        );
    }

    /// Protruding horizontal slab/bar on a face (omits hidden back and end caps buried in piers: 6 tris).
    #[allow(clippy::too_many_arguments)]
    fn face_horiz_bar(
        &self,
        rm: &mut SlotMeshes,
        slot: MatSlot,
        u0: f32,
        u1: f32,
        y0: f32,
        y1: f32,
        d0: f32,
        d1: f32,
    ) {
        if u1 - u0 <= 1e-4 || y1 - y0 <= 1e-4 || d1 - d0 <= 1e-4 {
            return;
        }
        let p = |u: f32, y: f32, d: f32| self.point(u, y, d);
        let n = self.normal3();
        rm.add_quad(slot, [p(u0, y0, d1), p(u1, y0, d1), p(u1, y1, d1), p(u0, y1, d1)], n);
        rm.add_quad(slot, [p(u0, y1, d0), p(u0, y1, d1), p(u1, y1, d1), p(u1, y1, d0)], Vec3::Y);
        rm.add_quad(slot, [p(u0, y0, d0), p(u1, y0, d0), p(u1, y0, d1), p(u0, y0, d1)], Vec3::NEG_Y);
    }

    /// Protruding slim horizontal ledge (window sill / drip lintel): front face + underside shadow
    /// quad (4 tris) for a crisp 3D overhang at half the cost of a full bar.
    #[allow(clippy::too_many_arguments)]
    fn face_ledge(
        &self,
        rm: &mut SlotMeshes,
        slot: MatSlot,
        u0: f32,
        u1: f32,
        y0: f32,
        y1: f32,
        d0: f32,
        d1: f32,
    ) {
        if u1 - u0 <= 1e-4 || y1 - y0 <= 1e-4 || d1 - d0 <= 1e-4 {
            return;
        }
        let p = |u: f32, y: f32, d: f32| self.point(u, y, d);
        let n = self.normal3();
        rm.add_quad(slot, [p(u0, y0, d1), p(u1, y0, d1), p(u1, y1, d1), p(u0, y1, d1)], n);
        rm.add_quad(slot, [p(u0, y0, d0), p(u1, y0, d0), p(u1, y0, d1), p(u0, y0, d1)], Vec3::NEG_Y);
    }

    /// Protruding vertical fin/column on a face (omits hidden back/top/bottom caps: 6 tris).
    #[allow(clippy::too_many_arguments)]
    fn face_vert_fin(
        &self,
        rm: &mut SlotMeshes,
        slot: MatSlot,
        u0: f32,
        u1: f32,
        y0: f32,
        y1: f32,
        d0: f32,
        d1: f32,
    ) {
        if u1 - u0 <= 1e-4 || y1 - y0 <= 1e-4 || d1 - d0 <= 1e-4 {
            return;
        }
        let p = |u: f32, y: f32, d: f32| self.point(u, y, d);
        let n = self.normal3();
        let s = self.side3();
        rm.add_quad(slot, [p(u0, y0, d1), p(u1, y0, d1), p(u1, y1, d1), p(u0, y1, d1)], n);
        rm.add_quad(slot, [p(u1, y0, d0), p(u1, y1, d0), p(u1, y1, d1), p(u1, y0, d1)], s);
        rm.add_quad(slot, [p(u0, y0, d0), p(u0, y0, d1), p(u0, y1, d1), p(u0, y1, d0)], -s);
    }

    /// 3D diagonal structural beam on a face plane from `(u0, y0)` to `(u1, y1)` with width `w`
    /// and depth span `[d0, d1]` (front + 2 visible side thickness faces: 6 tris).
    #[allow(clippy::too_many_arguments)]
    fn face_diag_strut(
        &self,
        rm: &mut SlotMeshes,
        slot: MatSlot,
        u0: f32,
        y0: f32,
        u1: f32,
        y1: f32,
        half_w: f32,
        d0: f32,
        d1: f32,
    ) {
        let du = u1 - u0;
        let dy = y1 - y0;
        let len = (du * du + dy * dy).sqrt();
        if len < 1e-4 || d1 - d0 <= 1e-4 {
            return;
        }
        let nu = -dy / len * half_w;
        let ny = du / len * half_w;
        let p = |u: f32, y: f32, d: f32| self.point(u, y, d);
        let n = self.normal3();
        let perp = (self.side3() * nu + Vec3::Y * ny).normalize_or_zero();
        rm.add_quad(
            slot,
            [
                p(u0 - nu, y0 - ny, d1),
                p(u1 - nu, y1 - ny, d1),
                p(u1 + nu, y1 + ny, d1),
                p(u0 + nu, y0 + ny, d1),
            ],
            n,
        );
        rm.add_quad(
            slot,
            [
                p(u0 + nu, y0 + ny, d0),
                p(u0 + nu, y0 + ny, d1),
                p(u1 + nu, y1 + ny, d1),
                p(u1 + nu, y1 + ny, d0),
            ],
            perp,
        );
        rm.add_quad(
            slot,
            [
                p(u0 - nu, y0 - ny, d0),
                p(u1 - nu, y1 - ny, d0),
                p(u1 - nu, y1 - ny, d1),
                p(u0 - nu, y0 - ny, d1),
            ],
            -perp,
        );
    }

    fn wall_quad(
        &self,
        rm: &mut SlotMeshes,
        slot: MatSlot,
        u0: f32,
        u1: f32,
        y0: f32,
        y1: f32,
        d: f32,
    ) {
        if u1 - u0 <= 1e-4 || y1 - y0 <= 1e-4 {
            return;
        }
        rm.add_quad(
            slot,
            [
                self.point(u0, y0, d),
                self.point(u1, y0, d),
                self.point(u1, y1, d),
                self.point(u0, y1, d),
            ],
            self.normal3(),
        );
    }
}

fn rect_wall_with_opening(
    rm: &mut SlotMeshes,
    facade: &FacadeRule,
    frame: &FaceFrame,
    u0: f32,
    u1: f32,
    y0: f32,
    y1: f32,
    ou0: f32,
    ou1: f32,
    oy0: f32,
    oy1: f32,
) {
    let wall = facade.wall_mat;
    let trim = facade.trim_mat;
    let recess = facade.window_recess_m.clamp(0.04, 0.6);
    // Wall strips around the opening.
    frame.wall_quad(rm, wall, u0, ou0.min(u1), y0, y1, 0.0);
    frame.wall_quad(rm, wall, ou1.max(u0), u1, y0, y1, 0.0);
    frame.wall_quad(rm, wall, ou0, ou1, y0, oy0, 0.0);
    frame.wall_quad(rm, wall, ou0, ou1, oy1, y1, 0.0);
    // Reveals into the recessed opening.
    let n = frame.normal3();
    let s = frame.side3();
    let p = |u: f32, y: f32, d: f32| frame.point(u, y, d);
    rm.add_quad(
        wall,
        [p(ou0, oy0, 0.0), p(ou0, oy1, 0.0), p(ou0, oy1, -recess), p(ou0, oy0, -recess)],
        s,
    );
    rm.add_quad(
        wall,
        [p(ou1, oy0, 0.0), p(ou1, oy0, -recess), p(ou1, oy1, -recess), p(ou1, oy1, 0.0)],
        -s,
    );
    // Recessed glass pane.
    frame.wall_quad(rm, facade.window_mat, ou0, ou1, oy0, oy1, -recess);
    let _ = n;

    let cols = facade.mullion_cols.max(1) as f32;
    let rows = facade.mullion_rows.max(1) as f32;
    let mw = 0.07f32;
    let mull_d = -recess + 0.05;
    for c in 1..facade.mullion_cols.max(1) {
        let u = ou0 + (ou1 - ou0) * c as f32 / cols;
        frame.wall_quad(rm, trim, u - mw * 0.5, u + mw * 0.5, oy0, oy1, mull_d);
    }
    for r in 1..facade.mullion_rows.max(1) {
        let yy = oy0 + (oy1 - oy0) * r as f32 / rows;
        frame.wall_quad(rm, trim, ou0, ou1, yy - mw * 0.5, yy + mw * 0.5, mull_d + 0.005);
    }
    // Frame trim (flat raised bands for GPU-friendly triangle counts) + one projecting sill.
    let ft = 0.09f32;
    let fd = 0.03f32;
    frame.wall_quad(rm, trim, ou0 - ft, ou0, oy0, oy1, fd);
    frame.wall_quad(rm, trim, ou1, ou1 + ft, oy0, oy1, fd);
    frame.wall_quad(rm, trim, ou0 - ft, ou1 + ft, oy1, oy1 + ft, fd);
    frame.wall_quad(rm, trim, ou0 - ft * 1.5, ou1 + ft * 1.5, oy0 - ft * 1.3, oy0, 0.12);
}

fn add_rose_window(
    rm: &mut SlotMeshes,
    facade: &FacadeRule,
    frame: &FaceFrame,
    cu: f32,
    cy: f32,
    radius: f32,
) {
    let r = radius.max(0.25);
    let trim = facade.trim_mat;
    let glass = facade.window_mat;
    let p = |u: f32, y: f32, d: f32| frame.point(u, y, d);
    let n = frame.normal3();
    // Dark stone backing disc.
    let segs = 12usize;
    for i in 0..segs {
        let a0 = TAU * i as f32 / segs as f32;
        let a1 = TAU * (i + 1) as f32 / segs as f32;
        let c = p(cu, cy, 0.02);
        let p0 = p(cu + a0.cos() * r * 0.94, cy + a0.sin() * r * 0.94, 0.025);
        let p1 = p(cu + a1.cos() * r * 0.94, cy + a1.sin() * r * 0.94, 0.025);
        rm.add_tri(facade.wall_mat, [c, p0, p1], n);
    }
    // Stained glass petals (6 radial sectors).
    let petals = 6usize;
    for i in 0..petals {
        let a0 = TAU * i as f32 / petals as f32 - 0.17;
        let a1 = TAU * i as f32 / petals as f32 + 0.17;
        let c = p(cu, cy, 0.04);
        let p0 = p(cu + a0.cos() * r * 0.80, cy + a0.sin() * r * 0.80, 0.04);
        let p1 = p(cu + a1.cos() * r * 0.80, cy + a1.sin() * r * 0.80, 0.04);
        rm.add_tri(glass, [c, p0, p1], n);
        let pm = p(
            cu + (a0 + a1).cos() * r * 0.90,
            cy + (a0 + a1).sin() * r * 0.90,
            0.045,
        );
        rm.add_tri(glass, [p0, pm, p1], n);
    }
    // Stone ring segments + radial tracery spokes + hub.
    let ring_n = 12usize;
    for i in 0..ring_n {
        let a0 = TAU * i as f32 / ring_n as f32;
        let a1 = TAU * (i + 1) as f32 / ring_n as f32;
        let ro = r;
        let ri = r * 0.84;
        let q = [
            p(cu + a0.cos() * ri, cy + a0.sin() * ri, 0.14),
            p(cu + a0.cos() * ro, cy + a0.sin() * ro, 0.14),
            p(cu + a1.cos() * ro, cy + a1.sin() * ro, 0.14),
            p(cu + a1.cos() * ri, cy + a1.sin() * ri, 0.14),
        ];
        rm.add_quad(trim, q, n);
        // inner reveal / thickness feel
        let q2 = [
            p(cu + a0.cos() * ri, cy + a0.sin() * ri, 0.0),
            p(cu + a1.cos() * ri, cy + a1.sin() * ri, 0.0),
            p(cu + a1.cos() * ri, cy + a1.sin() * ri, 0.14),
            p(cu + a0.cos() * ri, cy + a0.sin() * ri, 0.14),
        ];
        rm.add_quad(trim, q2, -n);
    }
    for k in 0..8 {
        let ang = TAU * (k as f32 + 0.5) / 8.0;
        let dx = ang.cos();
        let dy = ang.sin();
        let w = 0.05f32;
        let nx = -dy;
        let ny = dx;
        let a = p(cu + nx * w, cy + ny * w, 0.12);
        let b = p(cu + nx * w + dx * r * 0.82, cy + ny * w + dy * r * 0.82, 0.12);
        let c = p(cu - nx * w + dx * r * 0.82, cy - ny * w + dy * r * 0.82, 0.12);
        let d = p(cu - nx * w, cy - ny * w, 0.12);
        rm.add_quad(trim, [a, b, c, d], n);
    }
    let hub = prims::cylinder(r * 0.14, 0.16, 8, 0.02);
    let hub_rot = rotation_from_normal(n);
    rm.merge_mesh(
        trim,
        &hub,
        &(Mat4::from_translation(p(cu, cy, 0.10)) * hub_rot),
    );
}

fn rotation_from_normal(n: Vec3) -> Mat4 {
    let up = n.normalize_or_zero();
    if up == Vec3::ZERO {
        return Mat4::IDENTITY;
    }
    let x = if up.y.abs() < 0.95 {
        Vec3::Y.cross(up).normalize()
    } else {
        Vec3::X
    };
    let z = x.cross(up).normalize();
    Mat4::from_cols(
        x.extend(0.0),
        up.extend(0.0),
        z.extend(0.0),
        glam::Vec4::W,
    )
}

fn add_pointed_gothic_window(
    rm: &mut SlotMeshes,
    facade: &FacadeRule,
    frame: &FaceFrame,
    ou0: f32,
    ou1: f32,
    oy0: f32,
    spring_y: f32,
    apex_y: f32,
) {
    let wall = facade.wall_mat;
    let trim = facade.trim_mat;
    let glass = facade.window_mat;
    let recess = facade.window_recess_m.clamp(0.04, 0.5);
    let cu = (ou0 + ou1) * 0.5;
    let a = (ou1 - ou0) * 0.5;
    let ah = (apex_y - spring_y).max(0.25);
    let p = |u: f32, y: f32, d: f32| frame.point(u, y, d);
    let n = frame.normal3();
    // Jamb wall strips from opening base to spring line.
    let arc_n = 4usize;
    let mut left_pts: Vec<(f32, f32)> = Vec::with_capacity(arc_n + 1);
    let mut right_pts: Vec<(f32, f32)> = Vec::with_capacity(arc_n + 1);
    for i in 0..=arc_n {
        let t = i as f32 / arc_n as f32;
        let x = a * (1.0 - t).powf(1.25);
        let y = spring_y + ah * t.powf(0.85);
        left_pts.push((cu - x, y));
        right_pts.push((cu + x, y));
    }
    // Spandrel wall panels above spring on both sides of the pointed arch.
    let mut lp: Vec<Vec3> = vec![p(ou0, apex_y, 0.0), p(cu, apex_y, 0.0)];
    for (x, y) in left_pts.iter().rev() {
        lp.push(p(*x, *y, 0.0));
    }
    lp.push(p(ou0, spring_y, 0.0));
    rm.add_poly(wall, &lp, n);
    let mut rp: Vec<Vec3> = vec![p(cu, apex_y, 0.0), p(ou1, apex_y, 0.0)];
    rp.push(p(ou1, spring_y, 0.0));
    for (x, y) in right_pts.iter() {
        rp.push(p(*x, *y, 0.0));
    }
    rm.add_poly(wall, &rp, n);

    // Recessed pointed glass aperture.
    let mut glass_poly: Vec<Vec3> = Vec::new();
    glass_poly.push(p(ou0, oy0, -recess));
    glass_poly.push(p(ou1, oy0, -recess));
    glass_poly.push(p(ou1, spring_y, -recess));
    for (x, y) in right_pts.iter().rev() {
        if *y > spring_y + 1e-4 {
            glass_poly.push(p(*x, *y, -recess));
        }
    }
    for (x, y) in left_pts.iter() {
        if *y > spring_y + 1e-4 {
            glass_poly.push(p(*x, *y, -recess));
        }
    }
    glass_poly.push(p(ou0, spring_y, -recess));
    rm.add_poly(glass, &glass_poly, n);
    // Reveal strips along jambs and arch.
    rm.add_quad(
        wall,
        [p(ou0, oy0, 0.0), p(ou0, spring_y, 0.0), p(ou0, spring_y, -recess), p(ou0, oy0, -recess)],
        frame.side3(),
    );
    rm.add_quad(
        wall,
        [p(ou1, oy0, 0.0), p(ou1, oy0, -recess), p(ou1, spring_y, -recess), p(ou1, spring_y, 0.0)],
        -frame.side3(),
    );
    rm.add_quad(
        wall,
        [p(ou0, oy0, 0.0), p(ou0, oy0, -recess), p(ou1, oy0, -recess), p(ou1, oy0, 0.0)],
        Vec3::Y,
    );
    // Stone arch molding along both curves.
    let rib_w = 0.11f32;
    for i in 0..arc_n {
        let (x0, y0) = left_pts[i];
        let (x1, y1) = left_pts[i + 1];
        let seg_n = (Vec2::new(x1 - x0, y1 - y0).normalize_or_zero().y * 0.0)
            + 1.0; // keep outward plane normal
        let _ = seg_n;
        let q = [
            p(x0 - rib_w * 0.25, y0, 0.14),
            p(x1 - rib_w * 0.25, y1, 0.14),
            p(x1 + rib_w * 0.85, y1, 0.14),
            p(x0 + rib_w * 0.85, y0, 0.14),
        ];
        rm.add_quad(trim, q, n);
        let qr = [
            p(2.0 * cu - x0 - rib_w * 0.25, y0, 0.14),
            p(2.0 * cu - x1 - rib_w * 0.25, y1, 0.14),
            p(2.0 * cu - x1 + rib_w * 0.85, y1, 0.14),
            p(2.0 * cu - x0 + rib_w * 0.85, y0, 0.14),
        ];
        rm.add_quad(trim, qr, n);
    }
    // Central stone mullion + trefoil boss.
    frame.wall_quad(rm, trim, cu - 0.075, cu + 0.075, oy0, spring_y + ah * 0.45, -recess + 0.06);
    let boss_y = spring_y + ah * 0.58;
    let boss = prims::cylinder(a * 0.28, 0.10, 6, 0.0);
    rm.merge_mesh(
        trim,
        &boss,
        &(Mat4::from_translation(p(cu, boss_y, 0.05)) * rotation_from_normal(n)),
    );
    // Jamb trim columns + sill moulding (flat raised bands).
    frame.wall_quad(rm, trim, ou0 - 0.16, ou0, oy0, spring_y, 0.12);
    frame.wall_quad(rm, trim, ou1, ou1 + 0.16, oy0, spring_y, 0.12);
    frame.face_box(rm, trim, ou0 - 0.28, ou1 + 0.28, oy0 - 0.14, oy0, 0.0, 0.24);
    // Vertical stained-glass mullions.
    for k in [-0.42f32, 0.42] {
        let uu = cu + a * k;
        frame.wall_quad(rm, trim, uu - 0.045, uu + 0.045, oy0, spring_y + ah * 0.30, -recess + 0.05);
    }
}

fn add_arcade_bay(
    rm: &mut SlotMeshes,
    facade: &FacadeRule,
    frame: &FaceFrame,
    u0: f32,
    u1: f32,
    y0: f32,
    y1: f32,
    floor_is_ground: bool,
) {
    let wall = facade.wall_mat;
    let trim = facade.trim_mat;
    let glass = facade.window_mat;
    let p = |u: f32, y: f32, d: f32| frame.point(u, y, d);
    let n = frame.normal3();
    let cu = (u0 + u1) * 0.5;
    let half = (u1 - u0) * 0.5;
    let plinth_h = 0.32f32;
    let cap_h = 0.26f32;
    let col_w = 0.24f32;
    let spring_y = y0 + (y1 - y0) * 0.62;
    // Side columns at bay edges (boxed shaft + flat base/capital bands).
    for cu_side in [u0 + col_w * 0.5, u1 - col_w * 0.5] {
        frame.face_box(rm, trim, cu_side - col_w * 0.5, cu_side + col_w * 0.5, y0 + plinth_h, spring_y, 0.0, 0.24);
        frame.wall_quad(rm, trim, cu_side - col_w * 0.7, cu_side + col_w * 0.7, y0, y0 + plinth_h, 0.19);
        frame.wall_quad(rm, trim, cu_side - col_w * 0.75, cu_side + col_w * 0.75, spring_y, spring_y + cap_h, 0.20);
    }
    // Round/segmental arch spandrel above spring.
    let arch_h = (y1 - spring_y - 0.08).max(0.25);
    let arch_n = 8usize;
    let mut arch_pts: Vec<(f32, f32)> = Vec::new();
    for i in 0..=arch_n {
        let t = i as f32 / arch_n as f32;
        let ang = std::f32::consts::PI * (1.0 - t);
        let u = cu - half * ang.cos() * 0.86;
        let y = spring_y + arch_h * ang.sin();
        arch_pts.push((u, y));
    }
    // Spandrel wall left and right of the arch curve up to bay corners.
    let mut lp = vec![p(u0, y1, 0.0), p(cu, y1, 0.0)];
    for (u, y) in arch_pts.iter().rev() {
        if *u < cu - 1e-3 {
            lp.push(p(*u, *y, 0.0));
        }
    }
    lp.push(p(u0, spring_y, 0.0));
    rm.add_poly(wall, &lp, n);
    let mut rp = vec![p(cu, y1, 0.0), p(u1, y1, 0.0)];
    rp.push(p(u1, spring_y, 0.0));
    for (u, y) in arch_pts.iter() {
        if *u > cu + 1e-3 {
            rp.push(p(*u, *y, 0.0));
        }
    }
    rm.add_poly(wall, &rp, n);
    // Arch ring molding.
    for i in 0..arch_n {
        let (ua, ya) = arch_pts[i];
        let (ub, yb) = arch_pts[i + 1];
        let q = [
            p(ua, ya, 0.13),
            p(ub, yb, 0.13),
            p(ub, yb + 0.13, 0.13),
            p(ua, ya + 0.13, 0.13),
        ];
        rm.add_quad(trim, q, n);
    }
    // Recessed shopfront glazing / back wall for the arcade.
    let back_d = -1.05f32;
    frame.wall_quad(rm, wall, u0, u1, y0, y1, back_d);
    let gsy0 = y0 + 0.62;
    let gsy1 = spring_y - 0.12;
    let inset = 0.34f32;
    let _ = floor_is_ground;
    frame.wall_quad(rm, trim, u0 + inset - 0.06, u0 + inset, gsy0, gsy1, back_d + 0.08);
    frame.wall_quad(rm, trim, u1 - inset, u1 - inset + 0.06, gsy0, gsy1, back_d + 0.08);
    frame.wall_quad(rm, trim, u0 + inset, u1 - inset, gsy0 - 0.08, gsy0, back_d + 0.08);
    frame.wall_quad(rm, trim, u0 + inset, u1 - inset, gsy1, gsy1 + 0.08, back_d + 0.08);
    frame.wall_quad(rm, glass, u0 + inset + 0.06, u1 - inset - 0.06, gsy0 + 0.04, gsy1 - 0.04, back_d + 0.025);
    for k in 1..3 {
        let um = u0 + inset + (u1 - u0 - 2.0 * inset) * k as f32 / 3.0;
        frame.wall_quad(rm, trim, um - 0.035, um + 0.035, gsy0, gsy1, back_d + 0.07);
    }
    // Stone floor plinth strip.
    frame.wall_quad(rm, trim, u0, u1, y0, y0 + 0.14, 0.14);
    // Small hanging sign/light under the arch.
    if facade.neon_trim_color.is_some() {
        frame.wall_quad(rm, facade.accent_mat, cu - 0.10, cu + 0.10, spring_y - 0.02, spring_y + 0.06, 0.28);
    }
}

#[inline]
fn facade_hash(seed: u64, a: i32, b: i32) -> f32 {
    let mut x = seed
        ^ (a as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (b as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    ((x >> 40) as f32) * (1.0 / 16_777_216.0)
}

/// True 3D recessed architectural facade builder for modern/sci-fi skyscrapers and mid-rises:
/// protruding vertical structural fins & corner mega-columns, protruding horizontal floor spandrel
/// slab ledges every story, deeply recessed dark reflective glass window bays with selective
/// 15-20% interior lit rooms, recessed mechanical sky-lobby louver floors, optional X-bracing
/// exoskeleton, recessed 0.75 m apartment balconies, wall-mounted AC units, fire-escape landings,
/// projecting double-sided neon blade signs, and external glass elevator shafts.
#[allow(clippy::too_many_arguments)]
fn build_recessed_curtain_facade(
    rm: &mut SlotMeshes,
    facade: &FacadeRule,
    frame: &FaceFrame,
    y_start: f32,
    height: f32,
    tier_stories: u32,
    seed: u64,
    is_ground: bool,
    edge_idx: usize,
    taper: f32,
) {
    let width = frame.width;
    let wall = facade.wall_mat;
    let trim = facade.trim_mat;
    let glass = facade.window_mat;
    let lit_glass = facade.lit_window_mat.unwrap_or(glass);
    let accent = facade.accent_mat;
    let bevel = facade.bevel_m.clamp(0.0, 0.12);

    let recess = facade.window_recess_m.clamp(0.30, 0.60);
    let fin_d = facade.fin_depth_m.clamp(0.32, 0.72);
    let spandrel_d = facade.spandrel_depth_m.clamp(0.24, 0.50);
    let balc_d = facade.recessed_balcony_depth_m.clamp(0.0, 0.90);

    // Narrow chamfered / stepped corner facets become sleek solid structural corner mega-pylons
    // with crisp horizontal architectural shadow reveals (avoids cramped slivers & saves tris).
    if width < 3.4 {
        frame.face_vert_fin(rm, wall, -width * 0.5, width * 0.5, y_start, y_start + height, -0.25, fin_d * 0.55);
        let n_bands = ((height / (facade.story_height_m * 1.5).max(5.0)).round() as usize).clamp(1, 3);
        let bh = height / n_bands as f32;
        for s in 1..=n_bands {
            let yy = y_start + s as f32 * bh;
            frame.face_horiz_bar(
                rm,
                trim,
                -width * 0.5 - 0.03,
                width * 0.5 + 0.03,
                yy - 0.16,
                yy + 0.16,
                fin_d * 0.35,
                fin_d * 0.72,
            );
        }
        return;
    }

    // Real multi-story division per tier (3-5 stories/tier keeps 500m cities well under 2.5M tris).
    let raw_stories = tier_stories.max((height / facade.story_height_m.max(3.2)).round() as u32);
    let n_stories = if is_ground {
        raw_stories.clamp(2, 4) as usize
    } else {
        raw_stories.clamp(2, 5) as usize
    };
    let bay_target = facade.bay_width_m.clamp(3.6, 5.4);
    let bays = (width / bay_target).round().clamp(2.0, 4.0) as i32;
    let bay_w = width / bays as f32;
    let pier_w = facade.pier_width_m.clamp(0.28, (bay_w * 0.32).max(0.28));
    let ground_h = if is_ground && n_stories >= 2 {
        (facade.story_height_m * 1.18).clamp(4.0, 5.4).min(height * 0.42)
    } else {
        height / n_stories as f32
    };
    let upper_h = if is_ground && n_stories >= 2 {
        (height - ground_h) / (n_stories - 1) as f32
    } else {
        height / n_stories as f32
    };

    // Story Y spans helper.
    let story_span = |s: usize| -> (f32, f32) {
        if is_ground && n_stories >= 2 {
            if s == 0 {
                (y_start, y_start + ground_h)
            } else {
                let y0 = y_start + ground_h + (s - 1) as f32 * upper_h;
                (y0, y0 + upper_h)
            }
        } else {
            let y0 = y_start + s as f32 * upper_h;
            (y0, y0 + upper_h)
        }
    };

    // Determine if this tier contains a deeply recessed mechanical sky-lobby / louver floor.
    let sky_lobby_story: Option<usize> = if facade.sky_lobby_every_n_floors > 0 && n_stories >= 4 {
        let target = if is_ground { n_stories - 1 } else { n_stories / 2 };
        if target > 0 { Some(target) } else { None }
    } else {
        None
    };

    // ---- 1) Base plinth & horizontal floor spandrel ledges at EVERY story ----
    let base_out = (spandrel_d + 0.14).max(0.36);
    frame.face_horiz_bar(rm, trim, -width * 0.5 - 0.06, width * 0.5 + 0.06, y_start, y_start + 0.42, -recess, base_out);

    for s in 0..n_stories {
        let (sy0, sy1) = story_span(s);
        let sh = sy1 - sy0;
        let is_ground_shop = is_ground && s == 0;
        let is_sky_lobby = sky_lobby_story == Some(s);
        let has_balcony = balc_d > 0.15 && !is_ground_shop && !is_sky_lobby;

        // Horizontal protruding 3D floor spandrel slab band at the top of each story (6 tris!).
        let spandrel_h = if is_ground_shop {
            (sh * 0.16).clamp(0.48, 0.78)
        } else if is_sky_lobby {
            (sh * 0.14).clamp(0.40, 0.62)
        } else {
            (sh * 0.21).clamp(0.50, 0.84)
        };
        let slab_back = if has_balcony { -balc_d } else if is_sky_lobby { -recess - 0.35 } else { -recess };
        let slab_front = if has_balcony { spandrel_d.max(0.36) } else { spandrel_d };
        frame.face_horiz_bar(
            rm,
            wall,
            -width * 0.5,
            width * 0.5,
            sy1 - spandrel_h,
            sy1,
            slab_back,
            slab_front,
        );

        let win_y0 = sy0 + if is_ground_shop { 0.42 } else if has_balcony { 0.04 } else { 0.08 };
        let win_y1 = sy1 - spandrel_h;

        if is_sky_lobby {
            // Deeply recessed mechanical sky-lobby / louver notch across the full face.
            let notch_d = -(recess + 0.38);
            frame.wall_quad(rm, trim, -width * 0.5, width * 0.5, sy0, win_y1, notch_d);
            // 2 protruding horizontal dark steel ventilation louver blades across full face.
            for l in 0..2 {
                let ly = sy0 + (win_y1 - sy0) * (l as f32 + 0.5) / 2.0;
                frame.face_horiz_bar(
                    rm,
                    trim,
                    -width * 0.5 + pier_w * 0.4,
                    width * 0.5 - pier_w * 0.4,
                    ly - 0.14,
                    ly + 0.14,
                    notch_d + 0.12,
                    -recess + 0.12,
                );
            }
            // Bold structural V-truss columns inside the recessed sky-lobby notch.
            let mid = 0.0f32;
            frame.face_diag_strut(rm, trim, -width * 0.42, sy0, mid, win_y1, 0.12, -recess - 0.10, -recess + 0.10);
            frame.face_diag_strut(rm, trim, width * 0.42, sy0, mid, win_y1, 0.12, -recess - 0.10, -recess + 0.10);
            if facade.neon_trim_color.is_some() || facade.sky_lobby_every_n_floors > 0 {
                frame.wall_quad(
                    rm,
                    accent,
                    -width * 0.5 + pier_w,
                    width * 0.5 - pier_w,
                    win_y1 - 0.15,
                    win_y1 - 0.03,
                    -recess + 0.02,
                );
            }
            continue;
        }

        // Detailed steel balcony guard railing (top guard bar, mid & kick rails + slender dark posts).
        if has_balcony {
            let rail_d = (spandrel_d.max(0.36) - 0.06).clamp(0.24, 0.44);
            // Dark steel edge trim band on the protruding balcony slab lip.
            frame.wall_quad(rm, trim, -width * 0.5, width * 0.5, sy0 + 0.01, sy0 + 0.15, rail_d + 0.06);
            // Top guard bar (real depth) + slim mid & kick guard rails.
            frame.face_horiz_bar(rm, trim, -width * 0.5, width * 0.5, sy0 + 0.95, sy0 + 1.03, rail_d - 0.035, rail_d + 0.035);
            frame.wall_quad(rm, trim, -width * 0.5, width * 0.5, sy0 + 0.56, sy0 + 0.62, rail_d + 0.035);
            frame.wall_quad(rm, trim, -width * 0.5, width * 0.5, sy0 + 0.20, sy0 + 0.25, rail_d + 0.035);
            // Slender vertical guard posts every ~1.6 m.
            let n_posts = ((width / 1.6).round() as i32).clamp(2, 8);
            for p in 0..=n_posts {
                let pu = (-width * 0.5 + width * p as f32 / n_posts as f32)
                    .clamp(-width * 0.5 + 0.04, width * 0.5 - 0.04);
                frame.wall_quad(rm, trim, pu - 0.035, pu + 0.035, sy0 + 0.13, sy0 + 0.96, rail_d + 0.035);
            }
        } else if !is_ground_shop && (win_y1 - win_y0) > 2.0 && facade.aperture != ApertureKind::IndustrialVent {
            // Single continuous recessed horizontal transom bar across the whole face (6 tris!).
            let ty = win_y0 + (win_y1 - win_y0) * 0.68;
            frame.face_horiz_bar(rm, trim, -width * 0.5, width * 0.5, ty - 0.045, ty + 0.045, -recess, -recess + 0.14);
        }

        // Projecting backlit shopfront rain awning: 1.8 m deep canopy with glowing underside strip
        // right above the storefronts (sloped corrugated dark steel sheet + fascia + neon under-strip).
        if is_ground_shop {
            let p = |u: f32, y: f32, d: f32| frame.point(u, y, d);
            let aw = 1.80f32;
            let y_roof = sy1 - spandrel_h + 0.06;
            let y_edge = y_roof - 0.46;
            let au0 = -width * 0.5 + 0.22;
            let au1 = width * 0.5 - 0.22;
            rm.add_quad(
                trim,
                [p(au0, y_roof, 0.06), p(au1, y_roof, 0.06), p(au1, y_edge, aw), p(au0, y_edge, aw)],
                Vec3::new(0.0, 1.0, 0.26).normalize(),
            );
            rm.add_quad(
                trim,
                [
                    p(au0, y_edge - 0.07, aw),
                    p(au1, y_edge - 0.07, aw),
                    p(au1, y_roof - 0.07, 0.06),
                    p(au0, y_roof - 0.07, 0.06),
                ],
                Vec3::new(0.0, -1.0, 0.26).normalize(),
            );
            frame.face_horiz_bar(rm, trim, au0, au1, y_edge - 0.16, y_edge + 0.03, aw - 0.06, aw + 0.05);
            // Glowing under-canopy light strip (faces down onto the sidewalk / storefront).
            if facade.neon_trim_color.is_some() {
                let d0 = aw * 0.56;
                let d1 = aw * 0.94;
                let y_under = |d: f32| -> f32 {
                    let t = ((d - aw) / (0.06 - aw)).clamp(0.0, 1.0);
                    (y_edge - 0.07) + ((y_roof - 0.07) - (y_edge - 0.07)) * t - 0.025
                };
                rm.add_quad(
                    accent,
                    [
                        p(au0 + 0.35, y_under(d1), d1),
                        p(au1 - 0.35, y_under(d1), d1),
                        p(au1 - 0.35, y_under(d0), d0),
                        p(au0 + 0.35, y_under(d0), d0),
                    ],
                    Vec3::NEG_Y,
                );
                // Front fascia neon trim line.
                frame.wall_quad(rm, accent, au0 + 0.25, au1 - 0.25, y_edge - 0.12, y_edge - 0.04, aw + 0.06);
            }
        }

        // Per-bay recessed window glazing, storefronts, vents & AC compressor units.
        for b in 0..bays {
            let u0 = -width * 0.5 + b as f32 * bay_w;
            let u1 = u0 + bay_w;
            let inner0 = u0 + pier_w * 0.42;
            let inner1 = u1 - pier_w * 0.42;

            if is_ground_shop {
                let shop_d = -(recess + 0.20).max(0.52);
                let h = facade_hash(seed, b, edge_idx as i32);
                if h < 0.54 {
                    // Open / lit storefront bay.
                    frame.wall_quad(rm, lit_glass, inner0, inner1, win_y0, win_y1, shop_d);
                } else if h < 0.76 {
                    // Dark reflective shopfront glazing.
                    frame.wall_quad(rm, glass, inner0, inner1, win_y0, win_y1, shop_d);
                } else {
                    // Closed corrugated roll-up shop shutter (corrugation comes from the 1024
                    // IndustrialSteel dark-metal texture) with roll housing, guide rails, ribs & lock.
                    let sh_d = -0.14f32;
                    frame.wall_quad(rm, trim, inner0, inner1, win_y0, win_y1, sh_d);
                    frame.face_horiz_bar(rm, trim, inner0 - 0.06, inner1 + 0.06, win_y1 - 0.02, win_y1 + 0.13, sh_d - 0.02, sh_d + 0.08);
                    frame.wall_quad(rm, trim, inner0 - 0.06, inner0 + 0.03, win_y0, win_y1, sh_d + 0.05);
                    frame.wall_quad(rm, trim, inner1 - 0.03, inner1 + 0.06, win_y0, win_y1, sh_d + 0.05);
                    let mu = (inner0 + inner1) * 0.5;
                    frame.wall_quad(rm, trim, mu - 0.09, mu + 0.09, win_y0 + 0.18, win_y0 + 0.30, sh_d + 0.03);
                    for k in 0..3 {
                        let yy = win_y0 + (win_y1 - win_y0) * (k as f32 + 0.5) / 3.0;
                        frame.wall_quad(rm, trim, inner0 + 0.03, inner1 - 0.03, yy - 0.03, yy + 0.03, sh_d + 0.025);
                    }
                }
            } else if has_balcony {
                let h = facade_hash(seed, s as i32 * 13 + b, edge_idx as i32);
                let pane_mat = if h < 0.20 { lit_glass } else { glass };
                frame.wall_quad(rm, pane_mat, inner0, inner1, win_y0, win_y1, -balc_d);
            } else if facade.aperture == ApertureKind::IndustrialVent {
                let h = facade_hash(seed, s as i32 * 11 + b, edge_idx as i32);
                if h < 0.30 {
                    let pane_mat = if h < 0.14 { lit_glass } else { glass };
                    frame.wall_quad(rm, pane_mat, inner0, inner1, win_y0 + 0.10, win_y1 - 0.10, -recess);
                } else {
                    frame.wall_quad(rm, wall, inner0, inner1, win_y0, win_y1, -recess * 0.6);
                    let vy0 = win_y0 + (win_y1 - win_y0) * 0.26;
                    let vy1 = win_y1 - (win_y1 - win_y0) * 0.22;
                    frame.face_horiz_bar(rm, trim, inner0 + 0.18, inner1 - 0.18, vy0, vy1, -recess * 0.5, 0.24);
                }
            } else {
                // Recessed dark reflective glass window bay (only ~17% selective subtle interior glow!).
                let h = facade_hash(seed, s as i32 * 17 + b, edge_idx as i32);
                let pane_mat = if h < 0.17 { lit_glass } else { glass };
                frame.wall_quad(rm, pane_mat, inner0, inner1, win_y0, win_y1, -recess);
            }

            // Protruding concrete window sills + overhanging drip lintels framing recessed window bays
            // (crisp 4-tri ledges on the lower two stories of each tier; upper floors rely on the
            // rich weathered concrete normal map to stay inside the city triangle budget).
            let show_ledges = s <= 1;
            if show_ledges && !has_balcony && !is_ground_shop && facade.aperture != ApertureKind::CurtainGlassBay {
                frame.face_ledge(
                    rm,
                    wall,
                    inner0 - 0.12,
                    inner1 + 0.12,
                    win_y0 - 0.15,
                    win_y0 + 0.02,
                    -recess - 0.04,
                    0.16,
                );
            }
            if show_ledges {
                if !is_ground_shop {
                    frame.face_ledge(
                        rm,
                        wall,
                        inner0 - 0.17,
                        inner1 + 0.17,
                        win_y1 - 0.02,
                        win_y1 + 0.16,
                        -recess - 0.02,
                        0.21,
                    );
                } else {
                    // Heavy concrete storefront lintel beam under the shopfront awning.
                    frame.face_ledge(rm, wall, inner0 - 0.14, inner1 + 0.14, win_y1 - 0.04, win_y1 + 0.20, -recess, 0.18);
                }
            }

            // 3D wall-mounted AC compressor units (metal casing, dark circular fan grille recess,
            // mounting ledge and louver accents) beside windows on upper floors.
            if facade.ac_unit_density > 0.05 && !is_ground_shop && !has_balcony {
                let ha = facade_hash(seed ^ 0xAC1D, s as i32 * 23 + b, edge_idx as i32);
                if ha < facade.ac_unit_density * 0.28 {
                    let on_right = (s as i32 + b + edge_idx as i32) % 2 == 0;
                    let ax = if on_right { inner1 - 0.46 } else { inner0 + 0.46 };
                    let ay = sy0 + 0.24;
                    let aw_box = 0.72f32;
                    let ah_box = 0.50f32;
                    let ad_box = 0.42f32;
                    let x0 = ax - aw_box * 0.5;
                    let x1 = ax + aw_box * 0.5;
                    let y0 = ay;
                    let y1 = ay + ah_box;
                    // Mounting bracket ledge under the casing (front + underside, 4 tris).
                    frame.face_ledge(rm, trim, x0 - 0.04, x1 + 0.04, y0 - 0.16, y0 + 0.01, 0.0, ad_box * 0.92);
                    // Compressor casing: front, right side and underside (6 tris).
                    frame.wall_quad(rm, trim, x0, x1, y0, y1, ad_box);
                    let p = |u: f32, y: f32, d: f32| frame.point(u, y, d);
                    let s3 = frame.side3();
                    rm.add_quad(trim, [p(x1, y0, 0.0), p(x1, y1, 0.0), p(x1, y1, ad_box), p(x1, y0, ad_box)], s3);
                    rm.add_quad(trim, [p(x0, y0, 0.0), p(x1, y0, 0.0), p(x1, y0, ad_box), p(x0, y0, ad_box)], Vec3::NEG_Y);
                    // Dark circular fan grille recess (octagonal disc) + raised hub cross.
                    let fc_u = ax - 0.08;
                    let fc_y = ay + ah_box * 0.56;
                    let fr = 0.165f32;
                    let mut fan_pts = Vec::with_capacity(8);
                    for k in 0..8 {
                        let a = k as f32 * TAU / 8.0 + 0.3927;
                        fan_pts.push(frame.point(fc_u + a.cos() * fr, fc_y + a.sin() * fr, ad_box + 0.006));
                    }
                    rm.add_poly(wall, &fan_pts, frame.normal3());
                    frame.wall_quad(rm, trim, fc_u - fr, fc_u + fr, fc_y - 0.014, fc_y + 0.014, ad_box + 0.015);
                    frame.wall_quad(rm, trim, fc_u - 0.014, fc_u + 0.014, fc_y - fr, fc_y + fr, ad_box + 0.015);
                    // Louver accent lines on the casing side.
                    for k in 0..2 {
                        let ly = y0 + ah_box * (0.28 + k as f32 * 0.28);
                        frame.wall_quad(rm, trim, x1 - 0.20, x1 - 0.05, ly - 0.016, ly + 0.016, ad_box + 0.02);
                    }
                }
            }
        }
    }

    // ---- 2) Full-height protruding 3D vertical structural fins, corner mega-columns & balcony dividers ----
    let fin_back = if balc_d > 0.15 { -balc_d } else { -recess - 0.05 };
    for b in 0..=bays {
        let u = -width * 0.5 + b as f32 * bay_w;
        let is_corner = b == 0 || b == bays;
        let fw = if is_corner { pier_w * 1.45 } else { pier_w * 0.82 };
        let fd = if is_corner { fin_d + taper.max(0.0) * 0.35 } else { fin_d * 0.84 };
        let mat = if is_corner || balc_d > 0.15 { wall } else { trim };
        if is_corner && bevel > 1e-4 {
            frame.face_vert_fin_chamfered(
                rm,
                mat,
                u - fw * 0.5,
                u + fw * 0.5,
                y_start,
                y_start + height,
                fin_back,
                fd,
                bevel,
            );
        } else {
            frame.face_vert_fin(rm, mat, u - fw * 0.5, u + fw * 0.5, y_start, y_start + height, fin_back, fd);
        }
        if is_corner {
            // Exposed dark steel H-beam flange strips wrapping the corner pier (bold H-profile
            // silhouette; rivets/brushing come from the 1024 IndustrialSteel normal map).
            let fl_w = (fw * 0.18).clamp(0.055, 0.14);
            frame.face_vert_fin(
                rm,
                trim,
                u - fw * 0.5 - 0.015,
                u - fw * 0.5 + fl_w,
                y_start,
                y_start + height,
                fd - 0.03,
                fd + 0.11,
            );
            frame.face_vert_fin(
                rm,
                trim,
                u + fw * 0.5 - fl_w,
                u + fw * 0.5 + 0.015,
                y_start,
                y_start + height,
                fd - 0.03,
                fd + 0.11,
            );
        }
        if is_corner && taper > 0.02 && is_ground {
            frame.face_vert_fin(
                rm,
                wall,
                u - fw * 0.65,
                u + fw * 0.65,
                y_start,
                y_start + ground_h * 1.15,
                0.0,
                fd + 0.28,
            );
        }
    }

    // ---- 3) Full-height recessed 3D vertical sub-mullions inside each bay (6 tris each across ALL floors!) ----
    let sub_cols = facade.mullion_cols.clamp(1, 2);
    if sub_cols >= 2 && balc_d <= 0.15 {
        for b in 0..bays {
            let u0 = -width * 0.5 + b as f32 * bay_w;
            let u1 = u0 + bay_w;
            let um = 0.5 * (u0 + u1);
            frame.face_vert_fin(
                rm,
                trim,
                um - 0.048,
                um + 0.048,
                y_start + 0.42,
                y_start + height - 0.20,
                -recess,
                -recess + 0.16,
            );
        }
    }

    // ---- 4) External diagonal steel X-bracing exoskeleton (Brutalist Megablocks, bold 2-bay mega-X!) ----
    if facade.x_bracing && n_stories >= 2 {
        let xd0 = fin_d * 0.58;
        let xd1 = fin_d * 0.98;
        let mut s = if is_ground { 1 } else { 0 };
        while s < n_stories {
            let s_end = (s + 2).min(n_stories) - 1;
            let (ya, _) = story_span(s);
            let (_, yb) = story_span(s_end);
            let x_spans = if bays >= 4 { 2 } else { 1 };
            let span_w = width / x_spans as f32;
            for k in 0..x_spans {
                let u0 = -width * 0.5 + k as f32 * span_w + pier_w * 0.45;
                let u1 = -width * 0.5 + (k + 1) as f32 * span_w - pier_w * 0.45;
                frame.face_diag_strut(rm, trim, u0, ya, u1, yb, 0.16, xd0, xd1);
                frame.face_diag_strut(rm, trim, u1, ya, u0, yb, 0.16, xd0, xd1);
                // Horizontal gusset tie-plates + riveted corner gusset plates (lean front quads;
                // rivet heads and brushed wear read from the IndustrialSteel normal map).
                for gy in [ya, yb] {
                    frame.wall_quad(rm, trim, u0 - 0.24, u1 + 0.24, gy - 0.11, gy + 0.11, xd1 + 0.055);
                }
                for (gu, gy) in [(u0, ya), (u1, ya), (u0, yb), (u1, yb)] {
                    frame.wall_quad(rm, trim, gu - 0.20, gu + 0.20, gy - 0.20, gy + 0.20, xd1 + 0.10);
                }
            }
            s += 2;
        }
    }

    // ---- 5) Multi-layered projecting perpendicular neon blade signs (Streetfront Mid-Rise) ----
    if matches!(facade.aperture, ApertureKind::NeonSignBay) && (is_ground || edge_idx % 2 == 0) {
        let sign_bays = if bays >= 3 { 2 } else { 1 };
        for sb in 0..sign_bays {
            let b_idx = if sb == 0 { 0 } else { bays - 1 };
            let bu = -width * 0.5 + (b_idx as f32 + 0.5) * bay_w;
            let sy_lo = y_start + if is_ground { ground_h * 0.85 } else { 1.2 };
            let sy_hi = (sy_lo + (if sb == 0 { 4.8 } else { 3.6 })).min(y_start + height - 0.8);
            if sy_hi - sy_lo < 1.8 {
                continue;
            }
            let proj = if sb == 0 { 1.32 } else { 1.05 };
            frame.face_vert_fin(rm, trim, bu - 0.08, bu + 0.08, sy_lo, sy_hi, 0.24, 0.24 + proj);
            let p = |u: f32, y: f32, d: f32| frame.point(u, y, d);
            let s3 = frame.side3();
            rm.add_quad(
                accent,
                [
                    p(bu + 0.095, sy_lo + 0.14, 0.32),
                    p(bu + 0.095, sy_lo + 0.14, 0.16 + proj),
                    p(bu + 0.095, sy_hi - 0.14, 0.16 + proj),
                    p(bu + 0.095, sy_hi - 0.14, 0.32),
                ],
                s3,
            );
            rm.add_quad(
                accent,
                [
                    p(bu - 0.095, sy_lo + 0.14, 0.16 + proj),
                    p(bu - 0.095, sy_lo + 0.14, 0.32),
                    p(bu - 0.095, sy_hi - 0.14, 0.32),
                    p(bu - 0.095, sy_hi - 0.14, 0.16 + proj),
                ],
                -s3,
            );
        }
    }

    // ---- 6) External steel fire-escape stair landings (Night-City Streetfront Mid-Rise) ----
    if facade.fire_escape && edge_idx == 0 && n_stories >= 2 {
        let fe_u0 = -width * 0.5 + pier_w * 0.6;
        let fe_u1 = (fe_u0 + bay_w * 0.92).min(width * 0.5 - pier_w * 0.6);
        let fe_d = 0.92f32;
        for s in 1..n_stories {
            let (sy0, sy1) = story_span(s);
            frame.face_horiz_bar(rm, trim, fe_u0, fe_u1, sy0 - 0.08, sy0 + 0.05, 0.0, fe_d);
            frame.wall_quad(rm, trim, fe_u0, fe_u1, sy0 + 0.86, sy0 + 0.95, fe_d);
            if s + 1 < n_stories {
                let (ua, ub) = if s % 2 == 0 { (fe_u0 + 0.15, fe_u1 - 0.15) } else { (fe_u1 - 0.15, fe_u0 + 0.15) };
                frame.face_diag_strut(rm, trim, ua, sy0 + 0.05, ub, sy1 - 0.05, 0.08, fe_d - 0.24, fe_d - 0.06);
            }
        }
    }

    // ---- 7) Glass-fronted external elevator shaft with illuminated cab (Industrial Cyber-Tech Hub) ----
    if facade.external_elevator && edge_idx == 0 && width >= 6.5 {
        let ew = 1.25f32;
        let ed = 1.48f32;
        let p = |u: f32, y: f32, d: f32| frame.point(u, y, d);
        let n = frame.normal3();
        let s3 = frame.side3();
        for &su in &[-ew, ew] {
            frame.face_vert_fin(rm, trim, su - 0.12, su + 0.12, y_start, y_start + height, 0.0, ed + 0.08);
        }
        for s in 0..=n_stories {
            let yy = if s == n_stories { y_start + height - 0.12 } else { story_span(s).0 };
            frame.face_horiz_bar(rm, trim, -ew - 0.12, ew + 0.12, yy - 0.10, yy + 0.10, 0.0, ed + 0.10);
        }
        rm.add_quad(glass, [p(-ew + 0.10, y_start + 0.3, ed), p(ew - 0.10, y_start + 0.3, ed), p(ew - 0.10, y_start + height - 0.3, ed), p(-ew + 0.10, y_start + height - 0.3, ed)], n);
        rm.add_quad(glass, [p(ew, y_start + 0.3, 0.15), p(ew, y_start + 0.3, ed - 0.08), p(ew, y_start + height - 0.3, ed - 0.08), p(ew, y_start + height - 0.3, 0.15)], s3);
        rm.add_quad(glass, [p(-ew, y_start + 0.3, ed - 0.08), p(-ew, y_start + 0.3, 0.15), p(-ew, y_start + height - 0.3, 0.15), p(-ew, y_start + height - 0.3, ed - 0.08)], -s3);
        let cab_frac = 0.25 + 0.50 * facade_hash(seed ^ 0xE1E7, 1, 7);
        let cab_y0 = y_start + height * cab_frac;
        let cab_y1 = (cab_y0 + 2.6).min(y_start + height - 0.6);
        frame.face_horiz_bar(rm, trim, -ew + 0.24, ew - 0.24, cab_y0, cab_y1, 0.22, ed - 0.16);
        frame.wall_quad(rm, accent, -ew + 0.34, ew - 0.34, cab_y0 + 0.55, cab_y1 - 0.45, ed - 0.12);
    }

    // ---- 8) Vertical exposed steel utility conduit risers along building corners + junction boxes ----
    if facade.pipe_conduit_density > 0.05 && (is_ground || matches!(facade.aperture, ApertureKind::IndustrialVent)) {
        // One vertical utility riser per building corner + clamp straps, a junction box with accent
        // status LED and a horizontal link running into the corner pier.
        for side in [-1.0f32, 1.0] {
            let base_u = side * (width * 0.5 - pier_w * 1.10);
            let u = base_u;
            frame.face_vert_fin(rm, trim, u - 0.075, u + 0.075, y_start + 0.30, y_start + height - 0.26, 0.02, 0.28);
            for c in 0..2 {
                let yy = y_start + 0.75 + (height - 1.5) * (c as f32 + 0.5) / 2.0;
                frame.wall_quad(rm, trim, u - 0.12, u + 0.12, yy - 0.055, yy + 0.055, 0.30);
            }
            let by = y_start + height * 0.42;
            frame.wall_quad(rm, trim, u - 0.20, u + 0.20, by, by + 0.42, 0.34);
            frame.wall_quad(rm, trim, u - 0.20, u + 0.20, by, by + 0.04, 0.34);
            frame.wall_quad(rm, accent, u - 0.10, u + 0.10, by + 0.26, by + 0.34, 0.355);
            let link_a = if side > 0.0 { u + 0.20 } else { base_u - 0.30 };
            let link_b = if side > 0.0 { base_u + 0.30 } else { u - 0.20 };
            let lu0 = link_a.min(link_b);
            let lu1 = link_a.max(link_b);
            if lu1 - lu0 > 0.08 {
                frame.wall_quad(rm, trim, lu0, lu1, by + 0.16, by + 0.24, 0.18);
            }
        }
        if is_ground || matches!(facade.aperture, ApertureKind::IndustrialVent) {
            let n_pipes = ((facade.pipe_conduit_density * 2.0).ceil() as i32).clamp(1, 2);
            for i in 0..n_pipes {
                let u = -width * 0.5 + bay_w * (i as f32 + 0.85).min(bays as f32 - 0.15);
                frame.face_vert_fin(rm, trim, u - 0.08, u + 0.08, y_start + 0.35, y_start + height - 0.30, 0.02, 0.26);
            }
        }
    }

    // ---- 9) Deep layered tier cornice & shadow reveal ----
    let ch = facade.cornice_height_m.max(0.32);
    let co = facade.cornice_outset_m.max(spandrel_d + 0.10);
    if bevel > 1e-4 {
        frame.face_horiz_bar_chamfered(
            rm,
            trim,
            -width * 0.5 - co * 0.30,
            width * 0.5 + co * 0.30,
            y_start + height - ch,
            y_start + height,
            -0.10,
            co,
            bevel.min(ch * 0.35),
        );
    } else {
        frame.face_horiz_bar(rm, trim, -width * 0.5 - co * 0.30, width * 0.5 + co * 0.30, y_start + height - ch, y_start + height, -0.10, co);
    }
}

#[allow(clippy::too_many_arguments)]
fn build_facade_side(
    rm: &mut SlotMeshes,
    facade: &FacadeRule,
    frame: &FaceFrame,
    y_start: f32,
    height: f32,
    tier_stories: u32,
    seed: u64,
    is_ground: bool,
    edge_idx: usize,
    taper: f32,
) {
    let width = frame.width;
    if width < 0.2 || height < 0.2 {
        return;
    }
    if facade.fin_depth_m > 0.05 || facade.spandrel_depth_m > 0.05 {
        build_recessed_curtain_facade(
            rm,
            facade,
            frame,
            y_start,
            height,
            tier_stories,
            seed,
            is_ground,
            edge_idx,
            taper,
        );
        return;
    }
    // Geometry is instanced per building: cap visual storey subdivisions with generous bay
    // modules (the window-grid textures supply fine multi-pane detail) so dense cities stay
    // within the GPU triangle budget at full 500 m scale.
    let bay_target = facade.bay_width_m.max(5.0);
    let bays = (width / bay_target).round().max(1.0).min(4.0) as i32;
    let bay_w = width / bays as f32;
    let stories = if is_ground { 2usize } else { 1usize };
    let ground_h = facade.story_height_m.clamp(3.2, 4.4).min(height * 0.48);
    let pier_w = facade.pier_width_m.min((bay_w * 0.42).max(0.04)).max(0.02);
    let pier_d = facade.pier_depth_m.max(0.02);
    let wall = facade.wall_mat;
    let trim = facade.trim_mat;
    let bevel = facade.bevel_m.clamp(0.0, 0.12);
    let _ = seed;

    // Base course / plinth band around the tier (cheap raised band).
    frame.wall_quad(rm, trim, -width * 0.5 - 0.06, width * 0.5 + 0.06, y_start, y_start + 0.32, 0.16);

    for story in 0..stories {
        let (sy0, sy1) = if is_ground {
            if story == 0 {
                (y_start, y_start + ground_h)
            } else {
                (y_start + ground_h, y_start + height)
            }
        } else {
            (y_start, y_start + height)
        };
        let story_h = sy1 - sy0;
        let ground_story = is_ground && story == 0;

        for b in 0..bays {
            let u0 = -width * 0.5 + b as f32 * bay_w;
            let u1 = u0 + bay_w;
            let cu = (u0 + u1) * 0.5;
            let inner0 = u0 + pier_w * 0.6;
            let inner1 = u1 - pier_w * 0.6;
            let aperture = if ground_story && facade.aperture == ApertureKind::ArcadeColonnade {
                ApertureKind::ArcadeColonnade
            } else {
                facade.aperture
            };

            match aperture {
                ApertureKind::ArcadeColonnade => {
                    add_arcade_bay(rm, facade, frame, inner0, inner1, sy0, sy1, ground_story);
                }
                ApertureKind::RoseWindow => {
                    // Solid wall with a carved stone rose window medallion on the top
                    // floors and a slender lancet below to keep large towers light.
                    frame.wall_quad(rm, wall, u0, u1, sy0, sy1, 0.0);
                    if story + 1 == stories || story % 2 == 0 {
                        let r = ((inner1 - inner0) * 0.32).min(story_h * 0.30).clamp(0.25, 2.0);
                        add_rose_window(rm, facade, frame, cu, sy0 + story_h * 0.54, r);
                    } else {
                        let lu0 = inner0 + (inner1 - inner0) * 0.36;
                        let lu1 = inner1 - (inner1 - inner0) * 0.36;
                        let ly0 = sy0 + story_h * 0.26;
                        let ly1 = sy1 - story_h * 0.20;
                        frame.wall_quad(rm, facade.window_mat, lu0, lu1, ly0, ly1, -0.16);
                        frame.wall_quad(rm, trim, lu0 - 0.10, lu0, ly0, ly1, 0.04);
                        frame.wall_quad(rm, trim, lu1, lu1 + 0.10, ly0, ly1, 0.04);
                        frame.wall_quad(rm, trim, lu0 - 0.12, lu1 + 0.12, ly0 - 0.10, ly0, 0.06);
                    }
                }
                ApertureKind::PointedGothicArch => {
                    let ou0 = inner0 + (inner1 - inner0) * 0.12;
                    let ou1 = inner1 - (inner1 - inner0) * 0.12;
                    let oy0 = sy0 + story_h * 0.20;
                    let apex_y = sy1 - story_h * 0.14;
                    let spring_y = sy0 + story_h * 0.58;
                    // Build jambs, sill band and upper spandrel band, then the arch window.
                    frame.wall_quad(rm, wall, u0, ou0, sy0, sy1, 0.0);
                    frame.wall_quad(rm, wall, ou1, u1, sy0, sy1, 0.0);
                    frame.wall_quad(rm, wall, ou0, ou1, sy0, oy0, 0.0);
                    frame.wall_quad(rm, wall, ou0, ou1, apex_y, sy1, 0.0);
                    add_pointed_gothic_window(rm, facade, frame, ou0, ou1, oy0, spring_y, apex_y);
                }
                ApertureKind::NeonSignBay => {
                    let ou0 = inner0 + (inner1 - inner0) * 0.16;
                    let ou1 = inner1 - (inner1 - inner0) * 0.16;
                    let oy0 = sy0 + story_h * 0.26;
                    let oy1 = sy1 - story_h * 0.20;
                    rect_wall_with_opening(rm, facade, frame, u0, u1, sy0, sy1, ou0, ou1, oy0, oy1);
                    // Vertical neon sign fin protruding from the facade.
                    let fin_w = ((ou1 - ou0) * 0.40).clamp(0.26, 1.1);
                    let fin_d = 0.62f32;
                    let fy0 = sy0 + story_h * 0.16;
                    let fy1 = sy1 - story_h * 0.12;
                    frame.face_box(
                        rm,
                        trim,
                        cu - fin_w * 0.5,
                        cu + fin_w * 0.5,
                        fy0,
                        fy1,
                        0.18,
                        0.18 + fin_d,
                    );
                    // Neon glyph bars on both fin faces.
                    let bars = 4usize;
                    for i in 0..bars {
                        let yy0 = fy0 + 0.18 + (fy1 - fy0 - 0.36) * i as f32 / bars as f32;
                        let yy1 = yy0 + (fy1 - fy0 - 0.36) / bars as f32 * 0.52;
                        let n_face = frame.normal3();
                        let p = |u: f32, y: f32, d: f32| frame.point(u, y, d);
                        rm.add_quad(
                            facade.accent_mat,
                            [
                                p(cu - fin_w * 0.30, yy0, 0.18 + fin_d + 0.015),
                                p(cu + fin_w * 0.30, yy0, 0.18 + fin_d + 0.015),
                                p(cu + fin_w * 0.30, yy1, 0.18 + fin_d + 0.015),
                                p(cu - fin_w * 0.30, yy1, 0.18 + fin_d + 0.015),
                            ],
                            n_face,
                        );
                        rm.add_quad(
                            facade.accent_mat,
                            [
                                p(cu - fin_w * 0.30, yy0, 0.165),
                                p(cu - fin_w * 0.30, yy1, 0.165),
                                p(cu + fin_w * 0.30, yy1, 0.165),
                                p(cu + fin_w * 0.30, yy0, 0.165),
                            ],
                            -n_face,
                        );
                    }
                    // Neon trim above shop window.
                    if facade.neon_trim_color.is_some() {
                        frame.face_box(rm, facade.accent_mat, ou0, ou1, oy1 + 0.04, oy1 + 0.12, 0.02, 0.16);
                    }
                }
                ApertureKind::IndustrialVent => {
                    let ou0 = inner0 + (inner1 - inner0) * 0.14;
                    let ou1 = inner1 - (inner1 - inner0) * 0.14;
                    let oy0 = sy0 + story_h * 0.34;
                    let oy1 = sy1 - story_h * 0.26;
                    rect_wall_with_opening(rm, facade, frame, u0, u1, sy0, sy1, ou0, ou1, oy0, oy1);
                    // Three flat louver slats across the vent + exhaust hood.
                    let d_slat = -facade.window_recess_m.min(0.28) + 0.05;
                    for s in 0..3 {
                        let yy = oy0 + (oy1 - oy0) * (s as f32 + 0.5) / 3.0;
                        frame.wall_quad(rm, trim, ou0 + 0.04, ou1 - 0.04, yy - 0.07, yy + 0.07, d_slat + 0.02);
                    }
                    frame.wall_quad(rm, trim, ou0 - 0.10, ou1 + 0.10, oy1, oy1 + 0.16, 0.30);
                }
                _ => {
                    let is_glass = aperture == ApertureKind::CurtainGlassBay;
                    let mx = if is_glass { 0.05 } else { (inner1 - inner0) * 0.12 };
                    let ou0 = inner0 + mx;
                    let ou1 = inner1 - mx;
                    let oy0 = sy0 + if is_glass { 0.20 } else { story_h * 0.24 };
                    let oy1 = sy1 - if is_glass { 0.24 } else { story_h * 0.22 };
                    rect_wall_with_opening(rm, facade, frame, u0, u1, sy0, sy1, ou0, ou1, oy0, oy1);
                    if is_glass {
                        // Spandrel band + thin vertical fins on curtain walls.
                        frame.face_box(rm, trim, u0, u1, sy1 - 0.08, sy1 + 0.02, -0.02, 0.14);
                    }
                }
            }

            // Exposed half-timber framing on jettied medieval storeys.
            if facade.timber_framing {
                let p = |u: f32, y: f32, d: f32| frame.point(u, y, d);
                let n = frame.normal3();
                frame.face_box(rm, trim, u0, u1, sy1 - 0.24, sy1 - 0.04, 0.0, 0.10);
                frame.face_box(rm, trim, u0, u1, sy0 + 0.04, sy0 + 0.20, 0.0, 0.09);
                frame.face_box(rm, trim, u0 - 0.07, u0 + 0.07, sy0, sy1, 0.0, 0.11);
                frame.face_box(rm, trim, u1 - 0.07, u1 + 0.07, sy0, sy1, 0.0, 0.11);
                if (b + story as i32 + (seed as i32 & 1)) % 2 == 0 {
                    // Corner to mid-rail diagonal brace (raised flat timber strap).
                    let x0 = u0 + 0.10;
                    let x1 = cu - 0.12;
                    let ya = sy0 + 0.22;
                    let yb = sy1 - 0.26;
                    let dx = x1 - x0;
                    let dy = yb - ya;
                    let len = (dx * dx + dy * dy).sqrt().max(0.1);
                    let nx = -dy / len * 0.075;
                    let ny = dx / len * 0.075;
                    rm.add_quad(
                        trim,
                        [
                            p(x0 - nx, ya - ny, 0.115),
                            p(x1 - nx, yb - ny, 0.115),
                            p(x1 + nx, yb + ny, 0.115),
                            p(x0 + nx, ya + ny, 0.115),
                        ],
                        n,
                    );
                }
            }

            // Ground-floor cyber shopfront rain awnings + illuminated fascia bands.
            if is_ground
                && story == 0
                && facade.neon_trim_color.is_some()
                && !matches!(aperture, ApertureKind::ArcadeColonnade)
            {
                let p = |u: f32, y: f32, d: f32| frame.point(u, y, d);
                let n = frame.normal3();
                let aw = 0.98f32;
                let y_edge = sy1 - 0.30;
                let y_roof = sy1 - 0.02;
                let au0 = u0 + 0.10;
                let au1 = u1 - 0.10;
                // Sloped dark steel rain awning (cheap double-sided sheet + fascia).
                rm.add_quad(
                    trim,
                    [p(au0, y_roof, 0.06), p(au1, y_roof, 0.06), p(au1, y_edge, aw), p(au0, y_edge, aw)],
                    Vec3::new(0.0, 1.0, 0.35).normalize(),
                );
                rm.add_quad(
                    trim,
                    [p(au0, y_edge - 0.06, aw), p(au1, y_edge - 0.06, aw), p(au1, y_roof - 0.06, 0.06), p(au0, y_roof - 0.06, 0.06)],
                    Vec3::new(0.0, -1.0, 0.35).normalize(),
                );
                frame.wall_quad(rm, trim, au0, au1, y_edge - 0.16, y_edge, aw + 0.02);
                frame.wall_quad(rm, trim, au0 + 0.10, au0 + 0.18, y_edge, y_roof, 0.06);
                frame.wall_quad(rm, trim, au1 - 0.18, au1 - 0.10, y_edge, y_roof, 0.06);
                if b % 2 == 0 {
                    frame.wall_quad(rm, facade.accent_mat, au0 + 0.08, au1 - 0.08, y_edge - 0.14, y_edge - 0.03, aw + 0.055);
                }
                // Crisp storefront sign strip above the awning (some bays dark for contrast).
                if (b + (seed as i32 & 3)) % 3 == 0 {
                    frame.wall_quad(rm, facade.accent_mat, au0 + 0.15, au1 - 0.15, sy1 - 0.52, sy1 - 0.28, 0.14);
                }
                let _ = n;
            }

            // Balconies every N floors (slab + flat detailed railing).
            let n_bal = facade.balcony_every_n_floors;
            if n_bal > 0
                && story > 0
                && story % n_bal as usize == 0
                && !matches!(aperture, ApertureKind::ArcadeColonnade)
                && (b + story as i32) % 2 == 0
            {
                let bw0 = inner0 + 0.15;
                let bw1 = inner1 - 0.15;
                let by = sy0 - 0.04;
                let out = 1.05f32;
                frame.wall_quad(rm, trim, bw0, bw1, by - 0.16, by, out);
                frame.wall_quad(rm, trim, bw0 - 0.04, bw1 + 0.04, by - 0.24, by - 0.16, out * 0.9);
                frame.wall_quad(rm, trim, bw0, bw1, by + 0.82, by + 0.94, out - 0.04);
                frame.wall_quad(rm, trim, bw0, bw1, by + 0.34, by + 0.44, out - 0.04);
                for u in [bw0, bw1 - 0.06] {
                    frame.wall_quad(rm, trim, u, u + 0.06, by, by + 0.94, out - 0.04);
                }
            }
        }

        // String course at each story line (flat raised band).
        frame.wall_quad(
            rm,
            trim,
            -width * 0.5 - 0.05,
            width * 0.5 + 0.05,
            sy1 - 0.07,
            sy1 + 0.03,
            0.09,
        );
    }

    // Full-height piers at bay boundaries (strong vertical rhythm).
    let pier_count = 2;
    for p in 0..pier_count {
        let u = if p == 0 { -width * 0.5 } else { width * 0.5 };
        let pw = if p == 0 || p == bays { pier_w * 1.05 } else { pier_w * 0.80 };
        let d = if is_ground { pier_d + 0.12 } else { pier_d };
        if bevel > 1e-4 {
            frame.face_box_chamfered(
                rm,
                trim,
                u - pw * 0.5,
                u + pw * 0.5,
                y_start,
                y_start + height,
                0.0,
                d,
                bevel.min(pw * 0.30),
            );
        } else {
            frame.face_box(rm, trim, u - pw * 0.5, u + pw * 0.5, y_start, y_start + height, 0.0, d);
        }
    }

    // Buttresses on gothic / heavy masonry ground storeys.
    if facade.buttress_depth_m > 0.06 && is_ground {
        let bd = facade.buttress_depth_m.min(2.2);
        let bw = (pier_w * 1.15).clamp(0.34, 0.85);
        let count = bays + 1;
        for i in 0..count {
            if (i + (seed as i32 & 1)) % 2 == 1 && count > 2 {
                continue;
            }
            let u = -width * 0.5 + i as f32 * bay_w;
            frame.face_box(rm, facade.wall_mat, u - bw * 0.5, u + bw * 0.5, y_start, y_start + height, 0.0, bd);
            frame.face_box(rm, trim, u - bw * 0.62, u + bw * 0.62, y_start, y_start + 0.55, 0.0, bd + 0.10);
            // Sloped weather cap.
            let cap_y0 = y_start + height - 0.85;
            let cap_y1 = y_start + height - 0.25;
            let p = |uu: f32, y: f32, d: f32| frame.point(uu, y, d);
            let n = frame.normal3();
            let s = frame.side3();
            rm.add_quad(
                trim,
                [
                    p(u - bw * 0.5, cap_y0, bd),
                    p(u + bw * 0.5, cap_y0, bd),
                    p(u + bw * 0.32, cap_y1, bd * 0.35),
                    p(u - bw * 0.32, cap_y1, bd * 0.35),
                ],
                n,
            );
            rm.add_quad(
                trim,
                [
                    p(u - bw * 0.62, cap_y1, 0.0),
                    p(u + bw * 0.62, cap_y1, 0.0),
                    p(u + bw * 0.32, cap_y1, bd * 0.35),
                    p(u - bw * 0.32, cap_y1, bd * 0.35),
                ],
                Vec3::Y,
            );
            let _ = s;
        }
    }

    // Pipes and wall conduits.
    if facade.pipe_conduit_density > 0.02
        && (is_ground || matches!(facade.aperture, ApertureKind::IndustrialVent))
    {
        let n_pipes = ((facade.pipe_conduit_density * 2.0).ceil() as i32).clamp(1, 3);
        for i in 0..n_pipes {
            let u = -width * 0.5 + bay_w * ((i as f32 + 0.42) / n_pipes as f32) + (seed as f32 * 0.013).sin() * bay_w * 0.1;
            let u_lim = width * 0.5 - 0.3;
            let u = if u_lim > 0.05 { u.clamp(-u_lim, u_lim) } else { 0.0 };
            frame.wall_quad(rm, trim, u - 0.055, u + 0.055, y_start + 0.5, y_start + height - 0.35, 0.15);
            // Clamps and junction boxes.
            let clamps = ((height / 6.0).floor() as i32).clamp(1, 4);
            for c in 0..clamps {
                let yy = y_start + height * (c as f32 + 0.5) / clamps as f32;
                frame.wall_quad(rm, trim, u - 0.11, u + 0.11, yy - 0.06, yy + 0.06, 0.18);
            }
            frame.wall_quad(rm, facade.accent_mat, u - 0.13, u + 0.13, y_start + height * 0.42, y_start + height * 0.42 + 0.34, 0.20);
        }
    }

    // Tier top cornice: layered outset moldings with dentils.
    let ch = facade.cornice_height_m.max(0.12);
    let co = facade.cornice_outset_m.max(0.05);
    let cy0 = y_start + height - ch;
    frame.face_box(rm, trim, -width * 0.5 - co * 0.4, width * 0.5 + co * 0.4, cy0, y_start + height, 0.0, co * 0.62);
    frame.wall_quad(rm, trim, -width * 0.5 - co, width * 0.5 + co, y_start + height - ch * 0.44, y_start + height - ch * 0.16, co);
}

fn tier_bounds(arch: &ArchitectureBlueprint, tier_idx: usize) -> (f32, f32, Vec<Vec2>) {
    let tier: &MassingTier = &arch.tiers[tier_idx.min(arch.tiers.len().saturating_sub(1))];
    let cant = if tier_idx > 0 { tier.cantilever_m.max(0.0) } else { 0.0 };
    let hx = 5.0 * tier.footprint_scale[0].abs().max(0.35) + cant;
    let hz = 5.0 * tier.footprint_scale[1].abs().max(0.35) + cant;
    let poly = footprint_polygon(tier.shape, hx, hz);
    (hx, hz, poly)
}

/// Build the complete multi-tier building shell, facade detail and roof into per-slot meshes.
pub(crate) fn build_architecture_meshes(arch: &ArchitectureBlueprint) -> BTreeMap<MatSlot, MeshData> {
    let mut rm = SlotMeshes::new();
    if arch.tiers.is_empty() {
        return rm.finish();
    }
    let mut y_cursor = 0.0f32;
    let n_tiers = arch.tiers.len();
    for (ti, tier) in arch.tiers.iter().enumerate() {
        let (hx, hz, poly) = tier_bounds(arch, ti);
        let facade = if ti == 0 {
            &arch.ground_facade
        } else {
            &arch.upper_facade
        };
        let height = tier.height_m.max(2.0);
        let n_edges = poly.len();
        if ti > 0 {
            let cant = tier.cantilever_m.max(0.0);
            if cant > 0.01 {
                // Projecting jetty floor beam and timber corbel brackets under the overhang.
                add_footprint_slab(
                    &mut rm,
                    facade.trim_mat,
                    &poly,
                    y_cursor - 0.26,
                    y_cursor + 0.02,
                );
                for e in 0..n_edges {
                    let a = poly[e];
                    let b = poly[(e + 1) % n_edges];
                    let frame = FaceFrame::from_edge(a, b);
                    frame.face_box(
                        &mut rm,
                        facade.trim_mat,
                        -frame.width * 0.5 - 0.04,
                        frame.width * 0.5 + 0.04,
                        y_cursor - 0.34,
                        y_cursor - 0.04,
                        -0.02,
                        0.14,
                    );
                    let n_brackets = ((frame.width / 1.7).floor() as i32).max(2);
                    for k in 0..=n_brackets {
                        let u = -frame.width * 0.5 + frame.width * k as f32 / n_brackets as f32;
                        frame.face_box(
                            &mut rm,
                            facade.trim_mat,
                            u - 0.09,
                            u + 0.09,
                            y_cursor - 0.62,
                            y_cursor - 0.26,
                            -cant,
                            0.04,
                        );
                    }
                }
            }
        }
        for e in 0..n_edges {
            let a = poly[e];
            let b = poly[(e + 1) % n_edges];
            let frame = FaceFrame::from_edge(a, b);
            let seed = arch.seed ^ ((ti as u64) << 32) ^ ((e as u64) << 16);
            build_facade_side(
                &mut rm,
                facade,
                &frame,
                y_cursor,
                height,
                tier.stories.max(1),
                seed,
                ti == 0,
                e,
                tier.taper,
            );
        }

        // Tier floor / transition slab at the bottom and top of this tier.
        add_footprint_slab(
            &mut rm,
            facade.wall_mat,
            &poly,
            y_cursor - 0.16,
            y_cursor + 0.02,
        );
        if ti + 1 < n_tiers {
            // Terrace deck and parapet at the setback line.
            add_footprint_slab(
                &mut rm,
                facade.trim_mat,
                &poly,
                y_cursor + height - 0.05,
                y_cursor + height + 0.16,
            );
            let out = facade.cornice_outset_m.max(0.08) + 0.12;
            for e in 0..n_edges {
                let a = poly[e];
                let b = poly[(e + 1) % n_edges];
                let frame = FaceFrame::from_edge(a, b);
                let u0 = -frame.width * 0.5 - out;
                let u1 = frame.width * 0.5 + out;
                frame.face_box(
                    &mut rm,
                    facade.trim_mat,
                    u0,
                    u1,
                    y_cursor + height + 0.16,
                    y_cursor + height + 0.72,
                    -0.20,
                    0.02,
                );
                frame.face_box(
                    &mut rm,
                    facade.trim_mat,
                    u0 - 0.06,
                    u1 + 0.06,
                    y_cursor + height + 0.72,
                    y_cursor + height + 0.84,
                    -0.25,
                    0.08,
                );
            }
            // A few roof vents / condensers on the terrace.
            let seed2 = arch.seed ^ (ti as u64 * 0x9e37 + 0x5511);
            let n_units = 2 + (seed2 as usize % 3);
            for k in 0..n_units {
                let u = ((seed2 >> (k * 7)) % 1000) as f32 / 1000.0 * 2.0 - 1.0;
                let w = ((seed2 >> (k * 11 + 3)) % 1000) as f32 / 1000.0 * 2.0 - 1.0;
                let cx = u * hx * 0.55;
                let cz = w * hz * 0.55;
                let size = 0.65 + ((seed2 >> k) % 5) as f32 * 0.12;
                rm.add_bevel_box(
                    facade.trim_mat,
                    Vec3::new(cx, y_cursor + height + 0.16 + size * 0.45, cz),
                    Vec3::new(size, size * 0.45, size),
                    0.06,
                    &Mat4::IDENTITY,
                );
            }
        } else {
            // Roof on the top tier.
            build_roof(
                &mut rm,
                &arch.roof,
                y_cursor + height,
                hx,
                hz,
                arch.seed ^ ROOF_SEED,
                facade.wall_mat,
                facade.trim_mat,
                facade.accent_mat,
            );
        }
        y_cursor += height;
    }
    rm.finish()
}

const ROOF_SEED: u64 = 0x00F0_0F01;

fn add_footprint_slab(rm: &mut SlotMeshes, slot: MatSlot, poly: &[Vec2], y0: f32, y1: f32) {
    if y1 <= y0 {
        return;
    }
    let n = poly.len();
    if n < 3 {
        return;
    }
    let top: Vec<Vec3> = poly.iter().map(|p| Vec3::new(p.x, y1, p.y)).collect();
    let bot: Vec<Vec3> = poly.iter().map(|p| Vec3::new(p.x, y0, p.y)).collect();
    rm.add_poly(slot, &top, Vec3::Y);
    let mut bot_rev = bot.clone();
    bot_rev.reverse();
    rm.add_poly(slot, &bot_rev, Vec3::NEG_Y);
    for i in 0..n {
        let j = (i + 1) % n;
        let a = poly[i];
        let b = poly[j];
        let frame = FaceFrame::from_edge(a, b);
        if frame.width < 1e-4 {
            continue;
        }
        rm.add_quad(
            slot,
            [
                Vec3::new(a.x, y0, a.y),
                Vec3::new(b.x, y0, b.y),
                Vec3::new(b.x, y1, b.y),
                Vec3::new(a.x, y1, a.y),
            ],
            frame.normal3(),
        );
    }
}

// ------------------------------------------------------------------------------------------------
// Roof builders
// ------------------------------------------------------------------------------------------------

fn roof_parapet(
    rm: &mut SlotMeshes,
    wall: MatSlot,
    trim: MatSlot,
    y: f32,
    hx: f32,
    hz: f32,
    h: f32,
    thick: f32,
) {
    // Deck slab.
    rm.add_box(
        trim,
        Vec3::new(-hx, y, -hz),
        Vec3::new(hx, y + 0.12, hz),
    );
    // Four parapet walls with coping.
    for (min, max) in [
        (Vec3::new(-hx, y, -hz), Vec3::new(hx, y + h, -hz + thick)),
        (Vec3::new(-hx, y, hz - thick), Vec3::new(hx, y + h, hz)),
        (Vec3::new(-hx, y, -hz), Vec3::new(-hx + thick, y + h, hz)),
        (Vec3::new(hx - thick, y, -hz), Vec3::new(hx, y + h, hz)),
    ] {
        rm.add_box(wall, min, max);
        rm.add_box(
            trim,
            Vec3::new(min.x - 0.05, max.y, min.z - 0.05),
            Vec3::new(max.x + 0.05, max.y + 0.12, max.z + 0.05),
        );
    }
    // Corner piers.
    for sx in [-1.0f32, 1.0] {
        for sz in [-1.0f32, 1.0] {
            let c = Vec3::new(sx * (hx - thick * 0.5), y + h * 0.5 + 0.2, sz * (hz - thick * 0.5));
            rm.add_bevel_box(trim, c, Vec3::new(thick * 0.8, h * 0.62, thick * 0.8), 0.0, &Mat4::IDENTITY);
            rm.add_cone(trim, Vec3::new(c.x, c.y + h * 0.60, c.z), thick * 0.72, 0.42, 6);
        }
    }
}

fn build_roof(
    rm: &mut SlotMeshes,
    roof: &RoofRule,
    y: f32,
    hx: f32,
    hz: f32,
    seed: u64,
    wall: MatSlot,
    trim: MatSlot,
    accent: MatSlot,
) {
    match roof {
        RoofRule::FlatParapet => {
            roof_parapet(rm, wall, trim, y, hx, hz, 1.05, 0.28);
            // Rooftop access bulkhead + vents.
            let bx = hx * 0.35;
            let bz = hz * 0.30;
            rm.add_box(
                wall,
                Vec3::new(bx - 1.1, y + 0.12, bz - 0.9),
                Vec3::new(bx + 1.1, y + 2.4, bz + 0.9),
            );
            rm.add_box(
                trim,
                Vec3::new(bx - 1.2, y + 2.38, bz - 1.0),
                Vec3::new(bx + 1.2, y + 2.52, bz + 1.0),
            );
            for k in 0..3 {
                let vx = -hx * 0.45 + k as f32 * hx * 0.38;
                let vz = -hz * 0.42 + (k as f32 * 0.7).sin() * 0.7;
                rm.add_cyl(trim, Vec3::new(vx, y + 0.12, vz), 0.22, 0.75, 8);
                rm.add_cone(trim, Vec3::new(vx, y + 0.87, vz), 0.32, 0.22, 8);
            }
        }
        RoofRule::PitchedGable { pitch_m } => {
            let ridge_h = pitch_m.clamp(0.8, hx.max(hz) * 1.6);
            let over = 0.45f32;
            // Ridge along X for wider buildings, otherwise along Z.
            if hx >= hz {
                let x0 = -hx - over;
                let x1 = hx + over;
                let z = hz + over;
                // Two roof planes (thickened with eave fascia).
                for sgn in [-1.0f32, 1.0] {
                    let eave = Vec3::new(0.0, y, sgn * z);
                    let ridge = Vec3::new(0.0, y + ridge_h, 0.0);
                    let q = [
                        Vec3::new(x0, eave.y, eave.z),
                        Vec3::new(x1, eave.y, eave.z),
                        Vec3::new(x1, ridge.y, ridge.z),
                        Vec3::new(x0, ridge.y, ridge.z),
                    ];
                    let n = Vec3::new(0.0, ridge_h, sgn * z).normalize();
                    rm.add_quad(accent, q, n);
                    rm.add_quad(
                        accent,
                        [
                            Vec3::new(x1, eave.y - 0.14, eave.z),
                            Vec3::new(x0, eave.y - 0.14, eave.z),
                            Vec3::new(x0, ridge.y - 0.14, ridge.z),
                            Vec3::new(x1, ridge.y - 0.14, ridge.z),
                        ],
                        -n,
                    );
                    // Eave fascia and gutter.
                    rm.add_box(
                        trim,
                        Vec3::new(x0, y - 0.16, sgn * z - 0.10),
                        Vec3::new(x1, y + 0.06, sgn * z + 0.10),
                    );
                }
                // Gable end triangles.
                for sx in [-hx, hx] {
                    let n = Vec3::new(sx.signum(), 0.0, 0.0);
                    let pts = [
                        Vec3::new(sx, y, -hz),
                        Vec3::new(sx, y + ridge_h, 0.0),
                        Vec3::new(sx, y, hz),
                    ];
                    rm.add_tri(wall, pts, n);
                }
                // Ridge cap beam + roof battens.
                rm.add_box(
                    trim,
                    Vec3::new(x0, y + ridge_h - 0.08, -0.16),
                    Vec3::new(x1, y + ridge_h + 0.14, 0.16),
                );
                let battens = ((x1 - x0) / 1.4).floor().max(2.0) as i32;
                for i in 1..battens {
                    let xx = x0 + (x1 - x0) * i as f32 / battens as f32;
                    for sgn in [-1.0f32, 1.0] {
                        let q = [
                            Vec3::new(xx - 0.06, y + 0.04, sgn * (z * 0.97)),
                            Vec3::new(xx + 0.06, y + 0.04, sgn * (z * 0.97)),
                            Vec3::new(xx + 0.06, y + ridge_h * 0.97 + 0.04, sgn * 0.05),
                            Vec3::new(xx - 0.06, y + ridge_h * 0.97 + 0.04, sgn * 0.05),
                        ];
                        rm.add_quad(trim, q, Vec3::new(0.0, ridge_h, sgn * z).normalize());
                    }
                }
                // Chimney stack.
                let cx = hx * 0.48;
                let cz = -hz * 0.34;
                rm.add_box(
                    wall,
                    Vec3::new(cx - 0.36, y + 0.2, cz - 0.42),
                    Vec3::new(cx + 0.36, y + ridge_h + 0.85, cz + 0.42),
                );
                rm.add_box(
                    trim,
                    Vec3::new(cx - 0.48, y + ridge_h + 0.85, cz - 0.52),
                    Vec3::new(cx + 0.48, y + ridge_h + 1.0, cz + 0.52),
                );
            } else {
                // Ridge along Z.
                let z0 = -hz - over;
                let z1 = hz + over;
                let x = hx + over;
                for sgn in [-1.0f32, 1.0] {
                    let eave = Vec3::new(sgn * x, y, 0.0);
                    let ridge = Vec3::new(0.0, y + ridge_h, 0.0);
                    let q = [
                        Vec3::new(eave.x, eave.y, z0),
                        Vec3::new(eave.x, eave.y, z1),
                        Vec3::new(ridge.x, ridge.y, z1),
                        Vec3::new(ridge.x, ridge.y, z0),
                    ];
                    let n = Vec3::new(sgn * x, ridge_h, 0.0).normalize();
                    rm.add_quad(accent, q, n);
                    rm.add_quad(
                        accent,
                        [
                            Vec3::new(eave.x, eave.y - 0.14, z1),
                            Vec3::new(eave.x, eave.y - 0.14, z0),
                            Vec3::new(ridge.x, ridge.y - 0.14, z0),
                            Vec3::new(ridge.x, ridge.y - 0.14, z1),
                        ],
                        -n,
                    );
                    rm.add_box(
                        trim,
                        Vec3::new(sgn * x - 0.10, y - 0.16, z0),
                        Vec3::new(sgn * x + 0.10, y + 0.06, z1),
                    );
                }
                for sz in [-hz, hz] {
                    let n = Vec3::new(0.0, 0.0, sz.signum());
                    let pts = [
                        Vec3::new(-hx, y, sz),
                        Vec3::new(0.0, y + ridge_h, sz),
                        Vec3::new(hx, y, sz),
                    ];
                    rm.add_tri(wall, pts, n);
                }
                rm.add_box(
                    trim,
                    Vec3::new(-hx, y + ridge_h - 0.08, z0),
                    Vec3::new(hx, y + ridge_h + 0.14, z1),
                );
                let cx = hx * 0.36;
                let cz = hz * 0.42;
                rm.add_box(
                    wall,
                    Vec3::new(cx - 0.36, y + 0.2, cz - 0.42),
                    Vec3::new(cx + 0.36, y + ridge_h + 0.85, cz + 0.42),
                );
                rm.add_box(
                    trim,
                    Vec3::new(cx - 0.48, y + ridge_h + 0.85, cz - 0.52),
                    Vec3::new(cx + 0.48, y + ridge_h + 1.0, cz + 0.52),
                );
                // Dormer box on the front slope.
                let dx = 0.0;
                let dz = hz * 0.45;
                rm.add_box(
                    wall,
                    Vec3::new(dx - 0.65, y + 0.15, dz),
                    Vec3::new(dx + 0.65, y + ridge_h * 0.55, dz + 0.75),
                );
                rm.add_poly(
                    accent,
                    &[
                        Vec3::new(dx - 0.78, y + ridge_h * 0.55, dz - 0.08),
                        Vec3::new(dx + 0.78, y + ridge_h * 0.55, dz - 0.08),
                        Vec3::new(dx, y + ridge_h * 0.86, dz + 0.42),
                    ],
                    Vec3::Z,
                );
            }
            let _ = seed;
        }
        RoofRule::GothicSpire {
            spire_height_m,
            pinnacles,
        } => {
            // Crenellated crown base + octagonal spire + corner pinnacles.
            roof_parapet(rm, wall, trim, y, hx, hz, 1.15, 0.34);
            let sh = spire_height_m.clamp(3.0, 90.0);
            let base_r = hx.min(hz) * 0.62;
            let base_y = y + 1.15;
            // Octagonal drum and tall recessed spire profile.
            rm.add_cyl(wall, Vec3::new(0.0, y, 0.0), base_r * 0.92, 1.15, 8);
            let profile = [
                (base_r, base_y),
                (base_r * 0.94, base_y + sh * 0.12),
                (base_r * 0.72, base_y + sh * 0.38),
                (base_r * 0.38, base_y + sh * 0.66),
                (base_r * 0.12, base_y + sh * 0.88),
                (0.02, base_y + sh),
            ];
            let spire = prims::lathe(&profile, 8, false, 35.0);
            rm.merge_mesh(accent, &spire, &Mat4::IDENTITY);
            // Spire ribs / crockets and finial.
            for k in 0..8 {
                let a = TAU * k as f32 / 8.0 + 0.393;
                let (ax, az) = (a.cos(), a.sin());
                for j in 0..5 {
                    let t0 = j as f32 / 5.0;
                    let t1 = (j as f32 + 0.62) / 5.0;
                    let r0 = base_r * (1.0 - t0 * 0.88);
                    let r1 = base_r * (1.0 - t1 * 0.88);
                    let y0 = base_y + sh * t0;
                    let y1 = base_y + sh * t1;
                    let w = 0.09f32;
                    let q = [
                        Vec3::new(ax * r0 - az * w, y0, az * r0 + ax * w),
                        Vec3::new(ax * r0 + az * w, y0, az * r0 - ax * w),
                        Vec3::new(ax * r1 + az * w, y1, az * r1 - ax * w),
                        Vec3::new(ax * r1 - az * w, y1, az * r1 + ax * w),
                    ];
                    let n = Vec3::new(ax, 0.25, az).normalize();
                    rm.add_quad(trim, q, n);
                }
            }
            rm.add_cyl(trim, Vec3::new(0.0, base_y + sh, 0.0), 0.16, 0.8, 8);
            rm.add_bevel_box(
                trim,
                Vec3::new(0.0, base_y + sh + 0.98, 0.0),
                Vec3::new(0.12, 0.18, 0.12),
                0.05,
                &Mat4::IDENTITY,
            );
            if *pinnacles {
                for sx in [-1.0f32, 1.0] {
                    for sz in [-1.0f32, 1.0] {
                        let px = sx * (hx - 0.42);
                        let pz = sz * (hz - 0.42);
                        let ph = sh * 0.30;
                        rm.add_cyl(trim, Vec3::new(px, y + 1.15, pz), 0.24, 0.7, 6);
                        rm.add_frustum(wall, Vec3::new(px, y + 1.85, pz), 0.34, 0.02, ph, 6);
                        rm.add_cone(trim, Vec3::new(px, y + 1.85 + ph, pz), 0.10, 0.55, 6);
                    }
                }
            }
        }
        RoofRule::SteppedCrown { tiers } => {
            roof_parapet(rm, wall, trim, y, hx, hz, 0.75, 0.24);
            let n = (*tiers).clamp(1, 6) as f32;
            let mut cur_y = y + 0.75;
            let mut cx = hx * 0.80;
            let mut cz = hz * 0.80;
            let tier_h = 2.4f32;
            for i in 0..(*tiers).clamp(1, 6) {
                let is_top = i + 1 == (*tiers).clamp(1, 6);
                rm.add_box(
                    wall,
                    Vec3::new(-cx, cur_y, -cz),
                    Vec3::new(cx, cur_y + tier_h, cz),
                );
                rm.add_box(
                    trim,
                    Vec3::new(-cx - 0.18, cur_y + tier_h - 0.16, -cz - 0.18),
                    Vec3::new(cx + 0.18, cur_y + tier_h + 0.06, cz + 0.18),
                );
                // Vertical accent strips on the corners of each crown tier.
                for sx in [-1.0f32, 1.0] {
                    for sz in [-1.0f32, 1.0] {
                        rm.add_box(
                            accent,
                            Vec3::new(sx * cx - 0.09, cur_y + 0.2, sz * cz - 0.09),
                            Vec3::new(sx * cx + 0.09, cur_y + tier_h - 0.25, sz * cz + 0.09),
                        );
                    }
                }
                if is_top {
                    rm.add_cyl(trim, Vec3::new(0.0, cur_y + tier_h, 0.0), 0.12, 4.2, 8);
                    rm.add_bevel_box(
                        accent,
                        Vec3::new(0.0, cur_y + tier_h + 4.35, 0.0),
                        Vec3::new(0.18, 0.22, 0.18),
                        0.06,
                        &Mat4::IDENTITY,
                    );
                }
                cur_y += tier_h + 0.05;
                cx *= 0.78;
                cz *= 0.78;
                let _ = n;
            }
        }
        RoofRule::Dome { height_m } => {
            roof_parapet(rm, wall, trim, y, hx, hz, 0.85, 0.26);
            let r = hx.min(hz) * 0.72;
            let dh = height_m.clamp(1.8, 40.0);
            rm.add_cyl(wall, Vec3::new(0.0, y + 0.85, 0.0), r * 1.04, 1.1, 16);
            let mut profile: Vec<(f32, f32)> = Vec::new();
            let steps = 8usize;
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                let ang = t * std::f32::consts::FRAC_PI_2;
                profile.push((r * ang.cos().max(0.02), y + 1.95 + dh * ang.sin()));
            }
            let dome = prims::lathe(&profile, 16, false, 75.0);
            rm.merge_mesh(accent, &dome, &Mat4::IDENTITY);
            // Meridian ribs.
            for k in 0..8 {
                let a = TAU * k as f32 / 8.0;
                let (s, c) = a.sin_cos();
                for i in 0..steps {
                    let t0 = i as f32 / steps as f32;
                    let t1 = (i + 1) as f32 / steps as f32;
                    let a0 = t0 * std::f32::consts::FRAC_PI_2;
                    let a1 = t1 * std::f32::consts::FRAC_PI_2;
                    let r0 = r * a0.cos();
                    let r1 = r * a1.cos();
                    let y0 = y + 1.95 + dh * a0.sin();
                    let y1 = y + 1.95 + dh * a1.sin();
                    let w = 0.08f32;
                    let p0 = Vec3::new(c * r0, y0, s * r0);
                    let p1 = Vec3::new(c * r1, y1, s * r1);
                    let tangent = Vec3::new(-s, 0.0, c) * w;
                    let n = Vec3::new(c * 0.3, 0.6, s * 0.3).normalize();
                    rm.add_quad(trim, [p0 - tangent, p0 + tangent, p1 + tangent, p1 - tangent], n);
                }
            }
            // Lantern + finial.
            rm.add_cyl(trim, Vec3::new(0.0, y + 1.95 + dh, 0.0), r * 0.18, 0.9, 8);
            rm.add_cone(trim, Vec3::new(0.0, y + 2.85 + dh, 0.0), r * 0.22, 0.8, 8);
            rm.add_cyl(trim, Vec3::new(0.0, y + 3.5 + dh, 0.0), 0.05, 0.8, 6);
        }
        RoofRule::RooftopMechanical {
            antennas,
            cooling_towers,
            helipad,
        } => {
            roof_parapet(rm, wall, trim, y, hx, hz, 0.95, 0.26);
            let deck_y = y + 0.12;
            // AC / mechanical boxes with fan rings.
            for k in 0..4 {
                let ang = k as f32 * 1.7 + seed as f32 * 0.001;
                let rad = hx.min(hz) * 0.36;
                let cx = ang.cos() * rad;
                let cz = ang.sin() * rad;
                rm.add_bevel_box(
                    trim,
                    Vec3::new(cx, deck_y + 0.55, cz),
                    Vec3::new(0.9, 0.55, 0.7),
                    0.0,
                    &Mat4::from_rotation_y(ang),
                );
                rm.add_cyl(
                    wall,
                    Vec3::new(cx, deck_y + 1.10, cz),
                    0.36,
                    0.12,
                    10,
                );
                // Fan blades cross.
                rm.add_box(
                    wall,
                    Vec3::new(cx - 0.28, deck_y + 1.22, cz - 0.04),
                    Vec3::new(cx + 0.28, deck_y + 1.27, cz + 0.04),
                );
                rm.add_box(
                    wall,
                    Vec3::new(cx - 0.04, deck_y + 1.22, cz - 0.28),
                    Vec3::new(cx + 0.04, deck_y + 1.27, cz + 0.28),
                );
            }
            // Cooling towers.
            for k in 0..(*cooling_towers).min(4) {
                let cx = -hx * 0.45 + k as f32 * hx * 0.42;
                let cz = -hz * 0.36;
                rm.add_frustum(trim, Vec3::new(cx, deck_y, cz), 0.58, 0.42, 2.3, 10);
                rm.add_cyl(wall, Vec3::new(cx, deck_y + 2.3, cz), 0.52, 0.18, 10);
                rm.add_cyl(trim, Vec3::new(cx, deck_y + 2.48, cz), 0.16, 0.28, 8);
                // Steam plume / vent glow ring.
                rm.add_cyl(
                    accent,
                    Vec3::new(cx, deck_y + 2.42, cz),
                    0.38,
                    0.06,
                    10,
                );
            }
            // Antenna masts with crossbars and beacon tips.
            for k in 0..(*antennas).min(6) {
                let ang = k as f32 * 2.1 + seed as f32 * 0.002;
                let rad = hx.min(hz) * (0.22 + 0.07 * k as f32);
                let cx = ang.cos() * rad;
                let cz = ang.sin() * rad;
                let mh = 4.5 + (k % 3) as f32 * 2.2;
                rm.add_cyl(trim, Vec3::new(cx, deck_y, cz), 0.07, mh, 6);
                for b in 0..3 {
                    let by = deck_y + mh * (0.45 + 0.17 * b as f32);
                    let bl = 0.7 - b as f32 * 0.14;
                    rm.add_box(
                        trim,
                        Vec3::new(cx - bl, by, cz - 0.035),
                        Vec3::new(cx + bl, by + 0.07, cz + 0.035),
                    );
                }
                rm.add_bevel_box(
                    accent,
                    Vec3::new(cx, deck_y + mh + 0.16, cz),
                    Vec3::new(0.09, 0.12, 0.09),
                    0.03,
                    &Mat4::IDENTITY,
                );
            }
            if *helipad {
                let cx = hx * 0.18;
                let cz = hz * 0.18;
                let rr = (hx.min(hz) * 0.34).clamp(1.5, 6.0);
                rm.add_cyl(wall, Vec3::new(cx, deck_y + 0.02, cz), rr, 0.10, 20);
                rm.add_cyl(trim, Vec3::new(cx, deck_y + 0.13, cz), rr * 0.82, 0.03, 20);
                // Painted H.
                let hw = rr * 0.12;
                let hh = rr * 0.42;
                rm.add_box(
                    accent,
                    Vec3::new(cx - rr * 0.30 - hw, deck_y + 0.17, cz - hh),
                    Vec3::new(cx - rr * 0.30 + hw, deck_y + 0.20, cz + hh),
                );
                rm.add_box(
                    accent,
                    Vec3::new(cx + rr * 0.30 - hw, deck_y + 0.17, cz - hh),
                    Vec3::new(cx + rr * 0.30 + hw, deck_y + 0.20, cz + hh),
                );
                rm.add_box(
                    accent,
                    Vec3::new(cx - rr * 0.30, deck_y + 0.17, cz - hw),
                    Vec3::new(cx + rr * 0.30, deck_y + 0.20, cz + hw),
                );
                // Perimeter marker lights.
                for i in 0..8 {
                    let a = TAU * i as f32 / 8.0;
                    rm.add_bevel_box(
                        accent,
                        Vec3::new(cx + a.cos() * rr * 0.86, deck_y + 0.25, cz + a.sin() * rr * 0.86),
                        Vec3::new(0.08, 0.08, 0.08),
                        0.03,
                        &Mat4::IDENTITY,
                    );
                }
            }
            // Rooftop holographic steel truss gantry frame on high-antenna industrial/cyber hubs.
            if *antennas >= 3 {
                let gz = hz * 0.52;
                let gx = hx * 0.62;
                let gh = 4.6f32;
                for &sx in &[-gx, gx] {
                    rm.add_box(trim, Vec3::new(sx - 0.12, deck_y, gz - 0.12), Vec3::new(sx + 0.12, deck_y + gh, gz + 0.12));
                }
                rm.add_box(trim, Vec3::new(-gx - 0.14, deck_y + gh - 0.18, gz - 0.14), Vec3::new(gx + 0.14, deck_y + gh + 0.14, gz + 0.14));
                rm.add_box(trim, Vec3::new(-gx - 0.10, deck_y + 1.35, gz - 0.10), Vec3::new(gx + 0.10, deck_y + 1.55, gz + 0.10));
                rm.add_quad(
                    accent,
                    [
                        Vec3::new(-gx + 0.24, deck_y + 1.65, gz + 0.04),
                        Vec3::new(gx - 0.24, deck_y + 1.65, gz + 0.04),
                        Vec3::new(gx - 0.24, deck_y + gh - 0.26, gz + 0.04),
                        Vec3::new(-gx + 0.24, deck_y + gh - 0.26, gz + 0.04),
                    ],
                    Vec3::Z,
                );
                rm.add_quad(
                    accent,
                    [
                        Vec3::new(gx - 0.24, deck_y + 1.65, gz - 0.04),
                        Vec3::new(-gx + 0.24, deck_y + 1.65, gz - 0.04),
                        Vec3::new(-gx + 0.24, deck_y + gh - 0.26, gz - 0.04),
                        Vec3::new(gx - 0.24, deck_y + gh - 0.26, gz - 0.04),
                    ],
                    Vec3::NEG_Z,
                );
            }
        }
        RoofRule::AngledCrown {
            slant_height_m,
            twin_spires,
            helipad,
        } => {
            // Iconic slanted corporate skyscraper blade crown with titanium vertical fins & twin spires.
            roof_parapet(rm, wall, trim, y, hx, hz, 0.85, 0.26);
            let deck_y = y + 0.12;
            let sh = slant_height_m.clamp(3.0, 18.0);
            let cx = hx * 0.90;
            let cz = hz * 0.90;
            let y0 = y + 0.85;
            let y1 = y0 + sh;
            rm.add_quad(
                wall,
                [
                    Vec3::new(-cx, y0, cz),
                    Vec3::new(cx, y0, cz),
                    Vec3::new(cx, y1, cz),
                    Vec3::new(-cx, y1, cz),
                ],
                Vec3::Z,
            );
            let slope_n = Vec3::new(0.0, 2.0 * cz, -sh).normalize();
            rm.add_quad(
                trim,
                [
                    Vec3::new(-cx, y0, -cz),
                    Vec3::new(cx, y0, -cz),
                    Vec3::new(cx, y1, cz),
                    Vec3::new(-cx, y1, cz),
                ],
                slope_n,
            );
            rm.add_tri(wall, [Vec3::new(cx, y0, -cz), Vec3::new(cx, y0, cz), Vec3::new(cx, y1, cz)], Vec3::X);
            rm.add_tri(wall, [Vec3::new(-cx, y0, cz), Vec3::new(-cx, y0, -cz), Vec3::new(-cx, y1, cz)], Vec3::NEG_X);
            for k in 0..5 {
                let fx = -cx + (2.0 * cx) * k as f32 / 4.0;
                rm.add_box(
                    trim,
                    Vec3::new(fx - 0.16, y0, cz - 0.10),
                    Vec3::new(fx + 0.16, y1 + 0.45, cz + 0.38),
                );
            }
            rm.add_box(
                accent,
                Vec3::new(-cx + 0.2, y1 - 0.22, cz + 0.08),
                Vec3::new(cx - 0.2, y1 - 0.06, cz + 0.24),
            );
            if *twin_spires {
                for sx in [-1.0f32, 1.0] {
                    let px = sx * (cx * 0.42);
                    let pz = cz * 0.62;
                    let spire_h = sh * 1.45 + 6.5;
                    rm.add_frustum(trim, Vec3::new(px, y0 + sh * 0.65, pz), 0.24, 0.05, spire_h, 6);
                    for b in 0..3 {
                        let by = y0 + sh * 0.65 + spire_h * (0.40 + 0.20 * b as f32);
                        let bl = 0.72 - b as f32 * 0.16;
                        rm.add_box(trim, Vec3::new(px - bl, by, pz - 0.04), Vec3::new(px + bl, by + 0.07, pz + 0.04));
                    }
                    rm.add_bevel_box(
                        accent,
                        Vec3::new(px, y0 + sh * 0.65 + spire_h + 0.18, pz),
                        Vec3::new(0.11, 0.16, 0.11),
                        0.03,
                        &Mat4::IDENTITY,
                    );
                }
            }
            if *helipad {
                let rr = (hx.min(hz) * 0.32).clamp(1.6, 5.2);
                let hz_p = -cz * 0.35;
                rm.add_cyl(wall, Vec3::new(0.0, deck_y + 0.02, hz_p), rr, 0.14, 16);
                rm.add_cyl(trim, Vec3::new(0.0, deck_y + 0.16, hz_p), rr * 0.84, 0.04, 16);
                let hw = rr * 0.11;
                let hh = rr * 0.40;
                rm.add_box(accent, Vec3::new(-rr * 0.28 - hw, deck_y + 0.20, hz_p - hh), Vec3::new(-rr * 0.28 + hw, deck_y + 0.23, hz_p + hh));
                rm.add_box(accent, Vec3::new(rr * 0.28 - hw, deck_y + 0.20, hz_p - hh), Vec3::new(rr * 0.28 + hw, deck_y + 0.23, hz_p + hh));
                rm.add_box(accent, Vec3::new(-rr * 0.28, deck_y + 0.20, hz_p - hw), Vec3::new(rr * 0.28, deck_y + 0.23, hz_p + hw));
            }
        }
        RoofRule::CrenellatedBattlement => {
            roof_parapet(rm, wall, trim, y, hx, hz, 1.25, 0.34);
            // Merlons along all four sides.
            let step = 1.55f32;
            let n_x = ((hx * 2.0) / step).floor().max(2.0) as i32;
            let n_z = ((hz * 2.0) / step).floor().max(2.0) as i32;
            for i in 0..n_x {
                if i % 2 == 1 {
                    continue;
                }
                let x = -hx + (i as f32 + 0.5) * (2.0 * hx / n_x as f32);
                for sz in [-1.0f32, 1.0] {
                    let z = sz * (hz - 0.17);
                    rm.add_box(
                        wall,
                        Vec3::new(x - 0.46, y + 1.25, z - 0.26),
                        Vec3::new(x + 0.46, y + 2.05, z + 0.26),
                    );
                    rm.add_box(
                        trim,
                        Vec3::new(x - 0.50, y + 2.05, z - 0.30),
                        Vec3::new(x + 0.50, y + 2.18, z + 0.30),
                    );
                }
            }
            for i in 0..n_z {
                if i % 2 == 1 {
                    continue;
                }
                let z = -hz + (i as f32 + 0.5) * (2.0 * hz / n_z as f32);
                for sx in [-1.0f32, 1.0] {
                    let x = sx * (hx - 0.17);
                    rm.add_box(
                        wall,
                        Vec3::new(x - 0.26, y + 1.25, z - 0.46),
                        Vec3::new(x + 0.26, y + 2.05, z + 0.46),
                    );
                    rm.add_box(
                        trim,
                        Vec3::new(x - 0.30, y + 2.05, z - 0.50),
                        Vec3::new(x + 0.30, y + 2.18, z + 0.50),
                    );
                }
            }
            // Corner turrets with conical roofs.
            for sx in [-1.0f32, 1.0] {
                for sz in [-1.0f32, 1.0] {
                    let tx = sx * (hx - 0.42);
                    let tz = sz * (hz - 0.42);
                    rm.add_cyl(wall, Vec3::new(tx, y, tz), 0.78, 2.6, 8);
                    rm.add_cyl(trim, Vec3::new(tx, y + 2.6, tz), 0.92, 0.22, 8);
                    rm.add_cone(accent, Vec3::new(tx, y + 2.82, tz), 0.95, 1.75, 8);
                    rm.add_cyl(trim, Vec3::new(tx, y + 4.57, tz), 0.04, 0.5, 5);
                }
            }
            // Central keep-like watch box.
            let kx = hx * 0.32;
            let kz = hz * 0.28;
            rm.add_box(
                wall,
                Vec3::new(-kx, y, -kz),
                Vec3::new(kx, y + 3.0, kz),
            );
            rm.add_box(
                trim,
                Vec3::new(-kx - 0.14, y + 3.0, -kz - 0.14),
                Vec3::new(kx + 0.14, y + 3.18, kz + 0.14),
            );
            for i in 0..4 {
                let x = -kx + (i as f32 + 0.5) * (2.0 * kx / 4.0);
                rm.add_box(
                    wall,
                    Vec3::new(x - 0.28, y + 3.18, kz - 0.22),
                    Vec3::new(x + 0.28, y + 3.72, kz + 0.22),
                );
            }
        }
    }
}

/// Build facade meshes for a one-off hero building (same data rules, no theme branch).
pub(crate) fn build_hero_shell(
    arch: &ArchitectureBlueprint,
    width: f32,
    depth: f32,
    wall_height: f32,
    door_width: f32,
    door_height: f32,
    rm: &mut SlotMeshes,
) -> HeroShellInfo {
    let hx = width * 0.5;
    let hz = depth * 0.5;
    let facade = &arch.ground_facade;
    let upper = &arch.upper_facade;
    let wall = facade.wall_mat;
    let trim = facade.trim_mat;
    let glass = facade.window_mat;
    let accent = facade.accent_mat;
    let wt = 0.44f32;
    let floor_y = 0.18f32;
    let clear_w = door_width.clamp(1.5, 2.8);
    let clear_h = door_height.clamp(2.45, 4.2);
    let jamb_w = 0.14f32;
    let jamb_clear = 0.10f32;
    let leaf_w = clear_w - 2.0 * jamb_clear;
    // Foundation skirt extends well below local zero (world base_y is above the lowest corner).
    let skirt_depth = 6.0f32;
    rm.add_box(
        facade.wall_mat,
        Vec3::new(-hx - 0.22, -skirt_depth, -hz - 0.22),
        Vec3::new(hx + 0.22, 0.0, hz + 0.22),
    );
    // Plinth course (split around the doorway on the front face).
    let pl_jamb = 0.14f32;
    let pl_left = -door_width.clamp(1.5, 2.8) * 0.5 - pl_jamb;
    let pl_right = door_width.clamp(1.5, 2.8) * 0.5 + pl_jamb;
    for (min, max) in [
        (Vec3::new(-hx - 0.30, 0.0, -hz - 0.30), Vec3::new(hx + 0.30, 0.42, -hz + wt)),
        (Vec3::new(-hx - 0.30, 0.0, -hz), Vec3::new(-hx + wt, 0.42, hz)),
        (Vec3::new(hx - wt, 0.0, -hz), Vec3::new(hx + 0.30, 0.42, hz)),
        (Vec3::new(-hx - 0.30, 0.0, hz - wt), Vec3::new(pl_left, 0.42, hz + 0.30)),
        (Vec3::new(pl_right, 0.0, hz - wt), Vec3::new(hx + 0.30, 0.42, hz + 0.30)),
    ] {
        rm.add_box(trim, min, max);
    }

    // Floor slab (solid, walkable). The floor gets its own surface recipe instead of reusing the wall
    // trim: medieval guild halls lay warm aged dark oak plank flooring (slot 7) and sci-fi lobbies lay
    // sleek dark metal / slate plates (slot 6, "plaza plates"). No glowing ribs or carved arch stencils.
    let floor_slot = if trim == MatSlot(1) {
        MatSlot(7)
    } else if trim == MatSlot(12) {
        MatSlot(6)
    } else {
        facade.wall_mat
    };
    rm.add_box(
        floor_slot,
        Vec3::new(-hx + wt, 0.0, -hz + wt),
        Vec3::new(hx - wt, floor_y, hz - wt),
    );

    let wall_y0 = 0.0f32;
    let wall_y1 = wall_height;
    let ix0 = -hx + wt;
    let ix1 = hx - wt;
    let iz0 = -hz + wt;
    let iz1 = hz - wt;

    // Solid wall builder on a face frame with openings (boxes so interiors see thick walls).
    let face_edges = [
        // front (+Z)
        FaceFrame::from_edge(Vec2::new(hx, hz), Vec2::new(-hx, hz)),
        // right (+X)
        FaceFrame::from_edge(Vec2::new(hx, -hz), Vec2::new(hx, hz)),
        // back (-Z)
        FaceFrame::from_edge(Vec2::new(-hx, -hz), Vec2::new(hx, -hz)),
        // left (-X)
        FaceFrame::from_edge(Vec2::new(-hx, hz), Vec2::new(-hx, -hz)),
    ];
    let mut window_portals: Vec<(Vec3, Vec3, f32, f32)> = Vec::new();

    for (side_idx, frame) in face_edges.iter().enumerate() {
        let w = frame.width;
        let is_front = side_idx == 0;
        let bays = (w / facade.bay_width_m.max(2.0)).round().max(1.0) as i32;
        let bay_w = w / bays as f32;
        let pier_w = facade.pier_width_m.clamp(0.20, bay_w * 0.32);
        let upper_aperture = upper.aperture;

        // Lower wall bays with door/window openings.
        for b in 0..bays {
            let u0 = -w * 0.5 + b as f32 * bay_w;
            let u1 = u0 + bay_w;
            let cu = (u0 + u1) * 0.5;
            if is_front && b == bays / 2 {
                // Doorway: wall strips around clear opening and jambs.
                let xl = -clear_w * 0.5;
                let xr = clear_w * 0.5;
                let floor_top = floor_y;
                // Left/right wall strips from footprint edge to opening.
                let left_u1 = (xl - jamb_w).min(u1);
                if left_u1 > u0 + 1e-4 {
                    add_face_solid_box(rm, wall, frame, u0, left_u1, wall_y0, wall_y1, 0.0, -wt);
                }
                let right_u0 = (xr + jamb_w).max(u0);
                if u1 > right_u0 + 1e-4 {
                    add_face_solid_box(rm, wall, frame, right_u0, u1, wall_y0, wall_y1, 0.0, -wt);
                }
                // Above door.
                add_face_solid_box(
                    rm,
                    wall,
                    frame,
                    xl - jamb_w,
                    xr + jamb_w,
                    floor_top + clear_h + 0.16,
                    wall_y1,
                    0.0,
                    -wt,
                );
                // Jambs (stone/trim) and lintel.
                for (a, bb) in [(xl - jamb_w, xl), (xr, xr + jamb_w)] {
                    add_face_solid_box(
                        rm,
                        trim,
                        frame,
                        a,
                        bb,
                        0.0,
                        floor_top + clear_h + 0.10,
                        -0.02,
                        0.16,
                    );
                    // inner reveal face into thickness
                    add_face_solid_box(
                        rm,
                        trim,
                        frame,
                        a,
                        bb,
                        0.0,
                        floor_top + clear_h,
                        -wt + 0.02,
                        0.0,
                    );
                }
                // Door header lintel with keystone.
                add_face_solid_box(
                    rm,
                    trim,
                    frame,
                    xl - jamb_w - 0.24,
                    xr + jamb_w + 0.24,
                    floor_top + clear_h + 0.06,
                    floor_top + clear_h + 0.34,
                    0.0,
                    0.24,
                );
                add_face_solid_box(
                    rm,
                    accent,
                    frame,
                    -0.13,
                    0.13,
                    floor_top + clear_h + 0.04,
                    floor_top + clear_h + 0.40,
                    0.02,
                    0.30,
                );
                // Spear / arcade hoods above the portal (data driven from facade depth).
                if facade.pier_depth_m > 0.12 {
                    add_face_solid_box(
                        rm,
                        trim,
                        frame,
                        xl - 0.55,
                        xr + 0.55,
                        floor_top + clear_h + 0.36,
                        floor_top + clear_h + 0.52,
                        0.0,
                        0.55,
                    );
                }
            } else {
                let aperture = facade.aperture;
                if aperture == ApertureKind::ArcadeColonnade {
                    add_face_solid_box(rm, trim, frame, u0, u0 + pier_w, 0.0, wall_y0 + wall_height, 0.0, 0.28);
                    add_face_solid_box(rm, trim, frame, u1 - pier_w, u1, 0.0, wall_y0 + wall_height, 0.0, 0.28);
                    add_face_solid_box(rm, wall, frame, u0 + pier_w, u1 - pier_w, wall_y0 + wall_height * 0.74, wall_y1, 0.0, -wt);
                    add_face_solid_box(rm, wall, frame, u0 + pier_w, u1 - pier_w, 0.0, floor_y + 0.32, 0.0, -wt);
                    // Recessed shop glass.
                    let gy0 = floor_y + 0.42;
                    let gy1 = wall_y0 + wall_height * 0.72;
                    let p = |u: f32, y: f32, d: f32| frame.point(u, y, d);
                    rm.add_quad(
                        glass,
                        [p(u0 + pier_w + 0.12, gy0, -0.30), p(u1 - pier_w - 0.12, gy0, -0.30), p(u1 - pier_w - 0.12, gy1, -0.30), p(u0 + pier_w + 0.12, gy1, -0.30)],
                        frame.normal3(),
                    );
                    // Inner face of the arch glazing so the enterable interior sees glowing glass from inside.
                    rm.add_quad(
                        glass,
                        [p(u0 + pier_w + 0.12, gy0, -0.295), p(u1 - pier_w - 0.12, gy0, -0.295), p(u1 - pier_w - 0.12, gy1, -0.295), p(u0 + pier_w + 0.12, gy1, -0.295)],
                        -frame.normal3(),
                    );
                    window_portals.push((
                        frame.point(cu, (gy0 + gy1) * 0.5, 0.0),
                        frame.normal3(),
                        (u1 - u0 - 2.0 * pier_w).max(0.6),
                        (gy1 - gy0).max(1.0),
                    ));
                } else {
                    // Wall panel with a central window opening.
                    let mx = bay_w * 0.20;
                    let ou0 = u0 + mx;
                    let ou1 = u1 - mx;
                    let oy0 = wall_y0 + wall_height * 0.24;
                    let oy1 = wall_y0 + wall_height * 0.74;
                    add_face_solid_box(rm, wall, frame, u0, ou0, wall_y0, wall_y1, 0.0, -wt);
                    add_face_solid_box(rm, wall, frame, ou1, u1, wall_y0, wall_y1, 0.0, -wt);
                    add_face_solid_box(rm, wall, frame, ou0, ou1, wall_y0, oy0, 0.0, -wt);
                    add_face_solid_box(rm, wall, frame, ou0, ou1, oy1, wall_y1, 0.0, -wt);
                    // Glass recessed inside the wall aperture + trim.
                    let p = |u: f32, y: f32, d: f32| frame.point(u, y, d);
                    rm.add_quad(
                        glass,
                        [p(ou0, oy0, -0.26), p(ou1, oy0, -0.26), p(ou1, oy1, -0.26), p(ou0, oy1, -0.26)],
                        frame.normal3(),
                    );
                    // Inner face of the window glazing for the enterable interior.
                    rm.add_quad(
                        glass,
                        [p(ou0, oy0, -0.255), p(ou1, oy0, -0.255), p(ou1, oy1, -0.255), p(ou0, oy1, -0.255)],
                        -frame.normal3(),
                    );
                    // Mullions.
                    let cols = facade.mullion_cols.max(1);
                    let rows = facade.mullion_rows.max(1);
                    for c in 1..cols {
                        let um = ou0 + (ou1 - ou0) * c as f32 / cols as f32;
                        add_face_solid_box(rm, trim, frame, um - 0.04, um + 0.04, oy0, oy1, -0.26, -0.14);
                    }
                    for r in 1..rows {
                        let ym = oy0 + (oy1 - oy0) * r as f32 / rows as f32;
                        add_face_solid_box(rm, trim, frame, ou0, ou1, ym - 0.04, ym + 0.04, -0.26, -0.14);
                    }
                    let fw = 0.11f32;
                    let frame_m = chamfered_window_frame(
                        (ou1 - ou0) + fw * 2.0,
                        (oy1 - oy0) + fw * 2.0,
                        fw,
                        0.20,
                        facade.bevel_m.clamp(0.008, 0.035),
                    );
                    let xf = frame.frame_matrix(cu, (oy0 + oy1) * 0.5, 0.04);
                    rm.merge_mesh(trim, &frame_m, &xf);
                    add_face_solid_box(rm, trim, frame, ou0 - 0.16, ou1 + 0.16, oy0 - 0.12, oy0, -0.02, 0.24);
                    // Interior recessed stone window embrasure (carved inner sill, lintel & splayed jambs).
                    add_face_solid_box(rm, trim, frame, ou0 - 0.12, ou0, oy0, oy1, -wt - 0.08, -0.24);
                    add_face_solid_box(rm, trim, frame, ou1, ou1 + 0.12, oy0, oy1, -wt - 0.08, -0.24);
                    add_face_solid_box(rm, trim, frame, ou0 - 0.18, ou1 + 0.18, oy0 - 0.12, oy0, -wt - 0.14, -0.24);
                    add_face_solid_box(rm, trim, frame, ou0 - 0.14, ou1 + 0.14, oy1, oy1 + 0.11, -wt - 0.10, -0.24);
                    window_portals.push((
                        frame.point(cu, (oy0 + oy1) * 0.5, -0.20),
                        frame.normal3(),
                        (ou1 - ou0).max(0.5),
                        (oy1 - oy0).max(0.8),
                    ));
                }
            }
            // Upper clerestory band windows in the tall hero shell.
            let up_y0 = wall_height * 0.76;
            let up_y1 = wall_height * 0.92;
            let up_u0 = u0 + bay_w * 0.20;
            let up_u1 = u1 - bay_w * 0.20;
            if true {
                let p = |u: f32, y: f32, d: f32| frame.point(u, y, d);
                rm.add_quad(
                    glass,
                    [p(up_u0, up_y0, 0.015), p(up_u1, up_y0, 0.015), p(up_u1, up_y1, 0.015), p(up_u0, up_y1, 0.015)],
                    frame.normal3(),
                );
                rm.add_quad(
                    glass,
                    [p(up_u0, up_y0, 0.010), p(up_u1, up_y0, 0.010), p(up_u1, up_y1, 0.010), p(up_u0, up_y1, 0.010)],
                    -frame.normal3(),
                );
                add_face_solid_box(rm, trim, frame, up_u0 - 0.09, up_u0, up_y0 - 0.08, up_y1 + 0.08, 0.0, 0.13);
                add_face_solid_box(rm, trim, frame, up_u1, up_u1 + 0.09, up_y0 - 0.08, up_y1 + 0.08, 0.0, 0.13);
                add_face_solid_box(rm, trim, frame, up_u0 - 0.12, up_u1 + 0.12, up_y0 - 0.14, up_y0, 0.0, 0.19);
                add_face_solid_box(rm, trim, frame, up_u0 - 0.10, up_u1 + 0.10, up_y1, up_y1 + 0.08, 0.0, 0.16);
                let _ = upper_aperture;
            }
            // Piers.
            let u_p = -w * 0.5 + b as f32 * bay_w;
            add_face_solid_box(
                rm,
                trim,
                frame,
                u_p - pier_w * 0.5,
                u_p + pier_w * 0.5,
                0.0,
                wall_height,
                -0.01,
                facade.pier_depth_m.max(0.10) + 0.08,
            );
            let _ = cu;
        }
        // Final right-edge pier.
        add_face_solid_box(
            rm,
            trim,
            frame,
            w * 0.5 - pier_w * 0.5,
            w * 0.5 + pier_w * 0.5,
            0.0,
            wall_height,
            -0.01,
            facade.pier_depth_m.max(0.10) + 0.08,
        );
        // Cornice: two stacked beveled moldings catching the rim light.
        let ch = facade.cornice_height_m.max(0.22);
        let co = facade.cornice_outset_m.max(0.15);
        let bevel = facade.bevel_m.clamp(0.012, 0.06);
        let upper = beveled_cornice(
            Vec3::new(w * 0.5 + co, ch * 0.55 * 0.5, co * 0.5),
            bevel.min(ch * 0.12),
        );
        rm.merge_mesh(
            trim,
            &upper,
            &frame.frame_matrix(0.0, wall_height - ch * 0.55 * 0.5, co * 0.5),
        );
        let lower = beveled_cornice(
            Vec3::new(w * 0.5 + co * 0.5, ch * 0.45 * 0.5, co * 0.55 * 0.5),
            bevel.min(ch * 0.10),
        );
        rm.merge_mesh(
            trim,
            &lower,
            &frame.frame_matrix(0.0, wall_height - ch * 0.775, co * 0.55 * 0.5),
        );
        // Buttresses for gothic facades.
        if facade.buttress_depth_m > 0.10 {
            let bd = facade.buttress_depth_m.min(1.8);
            for b in 0..=bays {
                let u = -w * 0.5 + b as f32 * bay_w;
                add_face_solid_box(rm, wall, frame, u - 0.30, u + 0.30, 0.0, wall_height * 0.86, 0.0, bd);
                add_face_solid_box(rm, trim, frame, u - 0.38, u + 0.38, wall_height * 0.86, wall_height * 0.90, 0.0, bd * 0.6);
                add_face_solid_box(rm, trim, frame, u - 0.40, u + 0.40, 0.0, 0.70, 0.0, bd + 0.10);
            }
        }
        // Vertical neon trim corners for cyberpunk facades.
        if facade.neon_trim_color.is_some() {
            for sx in [-w * 0.5, w * 0.5] {
                add_face_solid_box(rm, accent, frame, sx - 0.07, sx + 0.07, 0.8, wall_height - ch, 0.02, 0.12);
            }
        }
    }

    // Ceiling deck slab.
    rm.add_box(
        trim,
        Vec3::new(-hx, wall_height, -hz),
        Vec3::new(hx, wall_height + 0.24, hz),
    );
    // Optional interior columns.
    let n_cols = 2.max((width / 5.0).floor() as i32);
    for ix in 0..n_cols {
        let x = ix0 + 1.2 + (ix1 - ix0 - 2.4) * ix as f32 / (n_cols - 1).max(1) as f32;
        for z in [-hz * 0.28, hz * 0.22] {
            if x.abs() < clear_w * 0.5 + 0.9 && z > 0.0 {
                continue;
            }
            rm.add_bevel_box(trim, Vec3::new(x, floor_y + 1.25, z), Vec3::new(0.26, 1.25, 0.26), 0.04, &Mat4::IDENTITY);
            rm.add_bevel_box(trim, Vec3::new(x, floor_y + 0.10, z), Vec3::new(0.34, 0.10, 0.34), 0.03, &Mat4::IDENTITY);
            rm.add_bevel_box(trim, Vec3::new(x, floor_y + 2.48, z), Vec3::new(0.36, 0.12, 0.36), 0.03, &Mat4::IDENTITY);
        }
    }

    // Roof from the blueprint rule.
    build_roof(
        rm,
        &arch.roof,
        wall_height + 0.24,
        hx,
        hz,
        arch.seed ^ 0xA11CE,
        facade.wall_mat,
        facade.trim_mat,
        facade.accent_mat,
    );

    HeroShellInfo {
        hx,
        hz,
        wall_thickness: wt,
        ix0,
        ix1,
        iz0,
        iz1,
        floor_y,
        wall_height,
        clear_w,
        jamb_w,
        jamb_clearance: jamb_clear,
        leaf_w,
        window_portals,
    }
}

/// Wall segment on a face frame with thickness into the building (d 0 -> -wt).
#[allow(clippy::too_many_arguments)]
fn add_face_solid_box(
    rm: &mut SlotMeshes,
    slot: MatSlot,
    frame: &FaceFrame,
    u0: f32,
    u1: f32,
    y0: f32,
    y1: f32,
    d0: f32,
    d1: f32,
) {
    if u1 - u0 <= 1e-4 || y1 - y0 <= 1e-4 {
        return;
    }
    let (dl, dh) = (d0.min(d1), d0.max(d1));
    let p = |u: f32, y: f32, d: f32| frame.point(u, y, d);
    let n = frame.normal3();
    let s = frame.side3();
    // All six faces so the wall is visible from both interior and exterior.
    rm.add_quad(slot, [p(u0, y0, dh), p(u1, y0, dh), p(u1, y1, dh), p(u0, y1, dh)], n);
    rm.add_quad(slot, [p(u0, y0, dl), p(u0, y1, dl), p(u1, y1, dl), p(u1, y0, dl)], -n);
    rm.add_quad(slot, [p(u1, y0, dl), p(u1, y1, dl), p(u1, y1, dh), p(u1, y0, dh)], s);
    rm.add_quad(slot, [p(u0, y0, dl), p(u0, y0, dh), p(u0, y1, dh), p(u0, y1, dl)], -s);
    rm.add_quad(slot, [p(u0, y1, dl), p(u0, y1, dh), p(u1, y1, dh), p(u1, y1, dl)], Vec3::Y);
    rm.add_quad(slot, [p(u0, y0, dl), p(u1, y0, dl), p(u1, y0, dh), p(u0, y0, dh)], Vec3::NEG_Y);
}

pub(crate) struct HeroShellInfo {
    pub hx: f32,
    pub hz: f32,
    pub wall_thickness: f32,
    pub ix0: f32,
    pub ix1: f32,
    pub iz0: f32,
    pub iz1: f32,
    pub floor_y: f32,
    pub wall_height: f32,
    pub clear_w: f32,
    pub jamb_w: f32,
    pub jamb_clearance: f32,
    pub leaf_w: f32,
    pub window_portals: Vec<(Vec3, Vec3, f32, f32)>,
}

// ------------------------------------------------------------------------------------------------
// Elevated bridge / viaduct kit builders
// ------------------------------------------------------------------------------------------------

/// Build one reusable elevated bridge span kit in local space: X spans [-span/2, span/2],
/// y = 0 is the walkable deck top, Z is deck width.
pub(crate) fn build_bridge_meshes(
    kind: super::blueprint::BridgeKind,
    span: f32,
    width: f32,
    deck_thick: f32,
    arch_radius: f32,
    elevation: f32,
    material: MatSlot,
    trim: MatSlot,
    accent: MatSlot,
    seed: u64,
) -> BTreeMap<MatSlot, MeshData> {
    let mut rm = SlotMeshes::new();
    let half = span * 0.5;
    let hw = width * 0.5;
    let thick = deck_thick.max(0.25);
    match kind {
        super::blueprint::BridgeKind::Skybridge => {
            // Deck slab + inset walking surface.
            let deck_mesh = beveled_viaduct_deck(Vec3::new(half, thick * 0.5, hw), 0.04);
            rm.merge_mesh(trim, &deck_mesh, &Mat4::IDENTITY);
            rm.add_box(material, Vec3::new(-half + 0.25, 0.0, -hw + 0.25), Vec3::new(half - 0.25, 0.025, hw - 0.25));
            // Glowing lane strips + underside neon.
            for sz in [-hw + 0.45f32, hw - 0.45] {
                rm.add_box(accent, Vec3::new(-half + 0.3, 0.022, sz - 0.05), Vec3::new(half - 0.3, 0.045, sz + 0.05));
            }
            rm.add_box(accent, Vec3::new(-half + 0.6, -thick - 0.08, -0.08), Vec3::new(half - 0.6, -thick, 0.08));
            // Side trusses, glass, overhead ribs.
            let bays = ((span / 2.2).floor() as i32).max(3);
            for sz in [-hw, hw] {
                let z = sz;
                let inner = if sz < 0.0 { 0.06 } else { -0.06 };
                rm.add_box(trim, Vec3::new(-half, -thick - 0.10, z - 0.08), Vec3::new(half, 0.12, z + 0.08));
                rm.add_box(trim, Vec3::new(-half, 2.65, z - 0.09), Vec3::new(half, 2.85, z + 0.09));
                rm.add_box(trim, Vec3::new(-half, 1.35, z - 0.07), Vec3::new(half, 1.48, z + 0.07));
                for b in 0..=bays {
                    let x = -half + span * b as f32 / bays as f32;
                    rm.add_box(trim, Vec3::new(x - 0.07, -thick, z - 0.06), Vec3::new(x + 0.07, 2.85, z + 0.06));
                }
                for b in 0..bays {
                    let x0 = -half + span * b as f32 / bays as f32;
                    let x1 = -half + span * (b + 1) as f32 / bays as f32;
                    // Diagonal truss strut.
                    let mid = Vec3::new((x0 + x1) * 0.5, (0.1 + 2.65) * 0.5, z);
                    let len = ((x1 - x0).powi(2) + (2.55f32).powi(2)).sqrt();
                    let ang = (2.55f32).atan2(x1 - x0) * if b % 2 == 0 { 1.0 } else { -1.0 };
                    rm.add_bevel_box(trim, mid, Vec3::new(len * 0.5, 0.055, 0.06), 0.02, &Mat4::from_rotation_z(ang));
                    // Glass infill panel.
                    let zc = z + inner;
                    rm.add_quad(
                        material,
                        [
                            Vec3::new(x0 + 0.12, 0.15, zc),
                            Vec3::new(x1 - 0.12, 0.15, zc),
                            Vec3::new(x1 - 0.12, 1.35, zc),
                            Vec3::new(x0 + 0.12, 1.35, zc),
                        ],
                        if sz < 0.0 { Vec3::NEG_Z } else { Vec3::Z },
                    );
                }
            }
            // Overhead arch ribs with light bar.
            for b in 1..bays {
                let x = -half + span * b as f32 / bays as f32;
                rm.add_box(trim, Vec3::new(x - 0.08, 2.85, -hw), Vec3::new(x + 0.08, 3.05, hw));
                rm.add_box(accent, Vec3::new(x - 0.10, 2.70, -hw * 0.65), Vec3::new(x + 0.10, 2.78, hw * 0.65));
            }
            // End portal frames.
            for sx in [-half, half] {
                for sz in [-hw, hw] {
                    rm.add_bevel_box(material, Vec3::new(sx, 1.5, sz), Vec3::new(0.22, 1.5, 0.22), 0.04, &Mat4::IDENTITY);
                }
                rm.add_bevel_box(trim, Vec3::new(sx, 3.05, 0.0), Vec3::new(0.28, 0.18, hw + 0.2), 0.04, &Mat4::IDENTITY);
            }
            let _ = (seed, arch_radius);
        }
        super::blueprint::BridgeKind::HighwayViaduct => {
            // Highway viaducts are emitted as world-space unique meshes with terrain-planted piers.
            let _ = (span, width, deck_thick, arch_radius, elevation, material, trim, accent, seed);
        }
        super::blueprint::BridgeKind::StoneViaduct => {
            let elev = elevation.max(4.0);
            // Stone deck + parapets.
            let deck_mesh = beveled_viaduct_deck(Vec3::new(half, thick * 0.5, hw), 0.05);
            rm.merge_mesh(material, &deck_mesh, &Mat4::IDENTITY);
            rm.add_box(trim, Vec3::new(-half, 0.0, -hw + 0.25), Vec3::new(half, 0.035, hw - 0.25));
            for sz in [-hw, hw] {
                let z = sz;
                rm.add_box(material, Vec3::new(-half, 0.0, z - 0.26), Vec3::new(half, 0.95, z + 0.26));
                rm.add_box(trim, Vec3::new(-half, 0.95, z - 0.32), Vec3::new(half, 1.10, z + 0.32));
                // Balustrade posts + carved rail openings.
                let posts = ((span / 2.4).floor() as i32).max(3);
                for p in 0..=posts {
                    let x = -half + span * p as f32 / posts as f32;
                    rm.add_bevel_box(trim, Vec3::new(x, 1.28, z), Vec3::new(0.14, 0.30, 0.20), 0.03, &Mat4::IDENTITY);
                }
            }
            // Arch barrel below the deck. prims::arch extrudes along Z (deck width).
            let a = arch_radius.clamp(span * 0.22, span * 0.38);
            let hs = 0.85f32;
            let t = 0.62f32;
            let arch = prims::arch(a, hs, t, width - 0.35, 12);
            let arch_h = hs + a + t;
            rm.merge_mesh(
                material,
                &arch,
                &Mat4::from_translation(Vec3::new(0.0, -thick - arch_h, 0.0)),
            );
            // Voussoir ring blocks around the arch opening (front + back faces).
            for side in [-1.0f32, 1.0] {
                let zc = side * (hw - 0.12);
                for i in 0..9 {
                    let ang = std::f32::consts::PI * (i as f32 + 0.5) / 9.0;
                    let x = ang.cos() * (a + t * 0.45);
                    let y = -thick - arch_h + hs + ang.sin() * (a + t * 0.45);
                    rm.add_bevel_box(
                        trim,
                        Vec3::new(x, y, zc),
                        Vec3::new(0.22, 0.20, 0.16),
                        0.03,
                        &Mat4::from_rotation_z(ang - std::f32::consts::FRAC_PI_2),
                    );
                }
            }
            // Keystone block.
            rm.add_bevel_box(
                trim,
                Vec3::new(0.0, -thick - arch_h + hs + a + t * 0.55, 0.0),
                Vec3::new(0.30, 0.36, hw + 0.08),
                0.04,
                &Mat4::IDENTITY,
            );
            // Massive buttress piers at both span ends, extending down into the terrain.
            let pier_h = elev + arch_h + thick + 1.5;
            for sx in [-half + 0.55, half - 0.55] {
                let cy = -thick - arch_h + (arch_h * 0.5) - (pier_h * 0.0);
                let _ = cy;
                rm.add_bevel_box(
                    material,
                    Vec3::new(sx, -(pier_h * 0.5) + 0.0, 0.0),
                    Vec3::new(0.65, pier_h * 0.5, hw + 0.28),
                    0.06,
                    &Mat4::IDENTITY,
                );
                rm.add_bevel_box(
                    trim,
                    Vec3::new(sx, -thick - arch_h + arch_h * 0.72, 0.0),
                    Vec3::new(0.80, 0.30, hw + 0.42),
                    0.05,
                    &Mat4::IDENTITY,
                );
                // Deep footing plinth.
                rm.add_bevel_box(
                    material,
                    Vec3::new(sx, -elev - 0.7, 0.0),
                    Vec3::new(0.95, 0.7, hw + 0.55),
                    0.05,
                    &Mat4::IDENTITY,
                );
            }
            let _ = seed;
        }
    }
    rm.finish()
}
