//! Enterable hero interior builder for the grammar engine.
//!
//! Builds a detailed, theme-agnostic ground-floor hall with a real hinged `DoorSpec` (fixed
//! jamb clearance >= 0.10 m), walkable stairs to a mezzanine gallery, sculpted furniture,
//! `shelter_boxes`, `acoustic_portals`, lights, banner anchors and matching Rapier colliders.

use super::bevel::{beveled_box, beveled_pillar};
use super::blueprint::{ArchitectureBlueprint, FacadeRule, MatSlot};
use super::facade::{build_hero_shell, HeroShellInfo, SlotMeshes};
use crate::building::{DoorSpec, StairStepInfo};
use super::facade::finalize_mesh_checked;
use crate::interior::{BannerAnchor, ColliderBox, LightAnchor, PortalSpec};
use crate::meshkit::core::MeshExt;
use crate::meshkit::prims;
use glam::{Mat4, Vec3};
use nocturne_core::{MeshData, Rng};
use std::collections::BTreeMap;
use std::f32::consts::TAU;

pub(crate) const HERO_JAMB_CLEARANCE_M: f32 = 0.10;

/// Local-space result of building an enterable hero interior.
pub(crate) struct HeroBuild {
    pub meshes: BTreeMap<MatSlot, MeshData>,
    pub doors: Vec<DoorSpec>,
    pub stair_steps: Vec<StairStepInfo>,
    pub shelter_boxes: Vec<([f32; 3], [f32; 3])>,
    pub acoustic_portals: Vec<PortalSpec>,
    pub collider_boxes: Vec<ColliderBox>,
    pub furniture_colliders: Vec<ColliderBox>,
    pub doorway_clearance_boxes: Vec<ColliderBox>,
    pub light_anchors: Vec<LightAnchor>,
    pub banner_anchors: Vec<BannerAnchor>,
    pub jamb_clearance_m: f32,
    pub floor_y: f32,
    pub wall_height: f32,
    pub door_approach_local: Vec3,
    pub interior_waypoint_local: Vec3,
    pub stair_waypoint_local: Vec3,
}

fn push_col(cols: &mut Vec<ColliderBox>, min: Vec3, max: Vec3) {
    if max.x - min.x <= 1e-4 || max.y - min.y <= 1e-4 || max.z - min.z <= 1e-4 {
        return;
    }
    cols.push(ColliderBox::new((min + max) * 0.5, (max - min) * 0.5, 0.0));
}

fn build_door_leaf_mesh(leaf_w: f32, leaf_h: f32, leaf_t: f32, seed: u64) -> MeshData {
    let mut m = MeshData::default();
    let hw = leaf_w * 0.5;
    let center = Vec3::new(hw, leaf_h * 0.5, 0.0);
    // Slab with chamfered edges.
    let slab = beveled_box(Vec3::new(hw, leaf_h * 0.5, leaf_t * 0.5), 0.018);
    m.merge_xf(&slab, &Mat4::from_translation(center));
    // Raised stile/rail framing on both faces and recessed panel boxes.
    let inset = 0.12f32;
    let panel_w = (leaf_w - inset * 2.4).max(0.35);
    let panel_h = (leaf_h * 0.40).max(0.45);
    for face in [-1.0f32, 1.0] {
        let z = face * (leaf_t * 0.5 + 0.018);
        for py in [leaf_h * 0.27, leaf_h * 0.70] {
            let panel = beveled_box(
                Vec3::new(panel_w * 0.5, panel_h * 0.5, 0.022),
                0.012,
            );
            m.merge_xf(
                &panel,
                &Mat4::from_translation(Vec3::new(hw, py, z)),
            );
        }
        // Horizontal iron straps + rivets.
        for sy in [0.10f32, 0.50, 0.90] {
            let strap = prims::box_(Vec3::new(hw - 0.035, 0.035, 0.014));
            m.merge_xf(
                &strap,
                &Mat4::from_translation(Vec3::new(hw, leaf_h * sy, z * 1.12)),
            );
        }
    }
    // Hinge barrels along the hinge edge.
    for hy in [leaf_h * 0.16, leaf_h * 0.5, leaf_h * 0.84] {
        let barrel = prims::cylinder(0.032, 0.16, 8, 0.0);
        m.merge_xf(
            &barrel,
            &Mat4::from_translation(Vec3::new(0.0, hy, 0.0)),
        );
    }
    // Handle lever on both sides.
    let handle_cyl = prims::cylinder(0.025, 0.12, 8, 0.0);
    m.merge_xf(
        &handle_cyl,
        &(Mat4::from_translation(Vec3::new(leaf_w - 0.14, leaf_h * 0.46, 0.0))
            * Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2)),
    );
    let knob = prims::uv_sphere(0.045, 8, 6);
    for face in [-1.0f32, 1.0] {
        m.merge_xf(
            &knob,
            &Mat4::from_translation(Vec3::new(leaf_w - 0.22, leaf_h * 0.46, face * 0.085)),
        );
    }
    // Decorative boss / crest in the upper panel.
    let crest = prims::cylinder(0.10 + (seed % 3) as f32 * 0.015, 0.035, 8, 0.01);
    for face in [-1.0f32, 1.0] {
        m.merge_xf(
            &crest,
            &(Mat4::from_translation(Vec3::new(hw, leaf_h * 0.70, face * (leaf_t * 0.5 + 0.045)))
                * Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2)),
        );
    }
    finalize_mesh_checked(m)
}

fn add_table(
    rm: &mut SlotMeshes,
    cols: &mut Vec<ColliderBox>,
    furn: &mut Vec<ColliderBox>,
    slots: &FacadeRule,
    center: Vec3,
    size: Vec3,
) {
    let top_h = 0.08;
    let leg = 0.075;
    let y = center.y;
    let half = Vec3::new(size.x * 0.5, 0.0, size.z * 0.5);
    // Table top + aprons + 4 legs.
    rm.add_box(
        slots.trim_mat,
        Vec3::new(center.x - half.x, y + 0.72, center.z - half.z),
        Vec3::new(center.x + half.x, y + 0.72 + top_h, center.z + half.z),
    );
    for sx in [-1.0f32, 1.0] {
        for sz in [-1.0f32, 1.0] {
            let lx = center.x + sx * (half.x - 0.13);
            let lz = center.z + sz * (half.z - 0.13);
            rm.add_box(
                slots.trim_mat,
                Vec3::new(lx - leg * 0.5, y, lz - leg * 0.5),
                Vec3::new(lx + leg * 0.5, y + 0.72, lz + leg * 0.5),
            );
        }
    }
    rm.add_box(
        slots.trim_mat,
        Vec3::new(center.x - half.x + 0.08, y + 0.58, center.z - half.z + 0.08),
        Vec3::new(center.x + half.x - 0.08, y + 0.72, center.z + half.z - 0.08),
    );
    let col = ColliderBox::new(
        Vec3::new(center.x, y + 0.45, center.z),
        Vec3::new(half.x, 0.45, half.z),
        0.0,
    );
    cols.push(col);
    furn.push(col);
}

fn add_bench(
    rm: &mut SlotMeshes,
    cols: &mut Vec<ColliderBox>,
    furn: &mut Vec<ColliderBox>,
    slots: &FacadeRule,
    center: Vec3,
    along_x: bool,
    len: f32,
) {
    let y = center.y;
    let hw = if along_x { len * 0.5 } else { 0.22 };
    let hd = if along_x { 0.22 } else { len * 0.5 };
    rm.add_box(
        slots.trim_mat,
        Vec3::new(center.x - hw, y + 0.42, center.z - hd),
        Vec3::new(center.x + hw, y + 0.50, center.z + hd),
    );
    for s in [-1.0f32, 1.0] {
        if along_x {
            let x = center.x + s * (len * 0.5 - 0.15);
            rm.add_box(
                slots.trim_mat,
                Vec3::new(x - 0.06, y, center.z - 0.18),
                Vec3::new(x + 0.06, y + 0.42, center.z + 0.18),
            );
        } else {
            let z = center.z + s * (len * 0.5 - 0.15);
            rm.add_box(
                slots.trim_mat,
                Vec3::new(center.x - 0.18, y, z - 0.06),
                Vec3::new(center.x + 0.18, y + 0.42, z + 0.06),
            );
        }
    }
    let col = ColliderBox::new(
        Vec3::new(center.x, y + 0.28, center.z),
        Vec3::new(hw.max(0.18), 0.28, hd.max(0.18)),
        0.0,
    );
    cols.push(col);
    furn.push(col);
}

fn add_shelf(
    rm: &mut SlotMeshes,
    cols: &mut Vec<ColliderBox>,
    furn: &mut Vec<ColliderBox>,
    slots: &FacadeRule,
    center: Vec3,
    width: f32,
    height: f32,
    along_x: bool,
    rng: &mut Rng,
) {
    let y = center.y;
    let depth = 0.38f32;
    let (hw, hd) = if along_x { (width * 0.5, depth * 0.5) } else { (depth * 0.5, width * 0.5) };
    rm.add_box(
        slots.wall_mat,
        Vec3::new(center.x - hw, y, center.z - hd),
        Vec3::new(center.x + hw, y + height, center.z + hd),
    );
    // Shelf boards and a few props along the front.
    let shelves = (height / 0.42).floor().max(1.0) as i32;
    for s in 1..shelves {
        let sy = y + s as f32 * height / shelves as f32;
        if along_x {
            rm.add_box(
                slots.trim_mat,
                Vec3::new(center.x - hw - 0.03, sy - 0.03, center.z - hd + 0.03),
                Vec3::new(center.x + hw + 0.03, sy + 0.03, center.z + hd - 0.03),
            );
        } else {
            rm.add_box(
                slots.trim_mat,
                Vec3::new(center.x - hw + 0.03, sy - 0.03, center.z - hd - 0.03),
                Vec3::new(center.x + hw - 0.03, sy + 0.03, center.z + hd + 0.03),
            );
        }
    }
    for _k in 0..4 {
        let off = (rng.f32() - 0.5) * (width - 0.45);
        let bh = 0.18 + rng.f32() * 0.22;
        let (px, pz) = if along_x {
            (center.x + off, center.z + (rng.f32() - 0.5) * 0.10)
        } else {
            (center.x + (rng.f32() - 0.5) * 0.10, center.z + off)
        };
        rm.add_bevel_box(
            slots.accent_mat,
            Vec3::new(px, y + height * 0.45 + bh * 0.5, pz),
            Vec3::new(0.14, bh * 0.5, 0.14),
            0.025,
            &Mat4::IDENTITY,
        );
    }
    let col = ColliderBox::new(
        Vec3::new(center.x, y + height * 0.5, center.z),
        Vec3::new(hw, height * 0.5, hd),
        0.0,
    );
    cols.push(col);
    furn.push(col);
}

fn add_crate_stack(
    rm: &mut SlotMeshes,
    cols: &mut Vec<ColliderBox>,
    furn: &mut Vec<ColliderBox>,
    slots: &FacadeRule,
    center: Vec3,
    rng: &mut Rng,
) {
    let n = 2 + (rng.next_u32() % 3) as usize;
    let mut y = center.y;
    for i in 0..n {
        let s = 0.42 + rng.f32() * 0.26;
        let ox = (rng.f32() - 0.5) * 0.55 * if i == 0 { 0.0 } else { 1.0 };
        let oz = (rng.f32() - 0.5) * 0.55 * if i == 0 { 0.0 } else { 1.0 };
        let c = Vec3::new(center.x + ox, y + s * 0.5, center.z + oz);
        rm.add_bevel_box(
            slots.accent_mat,
            c,
            Vec3::new(s * 0.5, s * 0.5, s * 0.5),
            0.035,
            &Mat4::from_rotation_y(rng.range(-0.4, 0.4)),
        );
        // Banding strips.
        rm.add_box(
            slots.trim_mat,
            Vec3::new(c.x - s * 0.52, c.y - 0.035, c.z - s * 0.52),
            Vec3::new(c.x + s * 0.52, c.y + 0.035, c.z + s * 0.52),
        );
        if i == 0 {
            let col = ColliderBox::new(c, Vec3::new(s * 0.5, s * 0.5, s * 0.5), 0.0);
            cols.push(col);
            furn.push(col);
        }
        y += s;
    }
}

fn add_brazier(
    rm: &mut SlotMeshes,
    lights: &mut Vec<LightAnchor>,
    slots: &FacadeRule,
    pos: Vec3,
    light_color: [f32; 3],
    light_intensity: f32,
) {
    // Tripod feet + bowl + ember core.
    for k in 0..3 {
        let a = TAU * k as f32 / 3.0;
        let dx = a.cos() * 0.26;
        let dz = a.sin() * 0.26;
        rm.add_box(
            slots.trim_mat,
            Vec3::new(pos.x + dx * 0.45 - 0.035, pos.y, pos.z + dz * 0.45 - 0.035),
            Vec3::new(pos.x + dx * 0.45 + 0.035, pos.y + 0.74, pos.z + dz * 0.45 + 0.035),
        );
    }
    rm.add_frustum(slots.trim_mat, Vec3::new(pos.x, pos.y + 0.68, pos.z), 0.26, 0.46, 0.24, 10);
    rm.add_cyl(slots.accent_mat, Vec3::new(pos.x, pos.y + 0.90, pos.z), 0.36, 0.14, 10);
    // Ember tongues.
    for k in 0..4 {
        let a = TAU * k as f32 / 4.0 + 0.3;
        rm.add_cone(
            slots.accent_mat,
            Vec3::new(pos.x + a.cos() * 0.13, pos.y + 1.02, pos.z + a.sin() * 0.13),
            0.13,
            0.34,
            5,
        );
    }
    lights.push(LightAnchor {
        position: Vec3::new(pos.x, pos.y + 1.35, pos.z),
        color: light_color,
        intensity: light_intensity,
        radius: 7.5,
    });
}

fn add_chandelier(
    rm: &mut SlotMeshes,
    slots: &FacadeRule,
    pos: Vec3,
    radius: f32,
) {
    // Chain/rod, ring, hanging candles.
    rm.add_cyl(slots.trim_mat, Vec3::new(pos.x, pos.y + 0.9, pos.z), 0.035, 1.6, 6);
    let ring = prims::torus(radius, 0.05, 12, 5);
    rm.merge_mesh(
        slots.trim_mat,
        &ring,
        &Mat4::from_translation(Vec3::new(pos.x, pos.y + 0.82, pos.z)),
    );
    for k in 0..8 {
        let a = TAU * k as f32 / 8.0;
        let x = pos.x + a.cos() * radius;
        let z = pos.z + a.sin() * radius;
        rm.add_cyl(
            slots.accent_mat,
            Vec3::new(x, pos.y + 0.72, z),
            0.045,
            0.20,
            6,
        );
    }
    let hub = prims::uv_sphere(0.15, 8, 6);
    rm.merge_mesh(slots.trim_mat, &hub, &Mat4::from_translation(Vec3::new(pos.x, pos.y + 0.55, pos.z)));
}

/// Build a complete enterable hero ground-floor interior in local building space.
pub(crate) fn build_grammar_hero(
    arch: &ArchitectureBlueprint,
    width: f32,
    depth: f32,
    wall_height: f32,
    seed: u64,
) -> HeroBuild {
    let mut rm = SlotMeshes::new();
    let facade = &arch.ground_facade;
    let clear_w = arch.door_width_m.clamp(1.5, 2.8);
    let clear_h = arch.door_height_m.clamp(2.45, 4.2);
    let info: HeroShellInfo = build_hero_shell(
        arch,
        width,
        depth,
        wall_height,
        clear_w,
        clear_h,
        &mut rm,
    );
    let mut cols: Vec<ColliderBox> = Vec::new();
    let mut furn_cols: Vec<ColliderBox> = Vec::new();
    let mut doors: Vec<DoorSpec> = Vec::new();
    let mut portals: Vec<PortalSpec> = Vec::new();
    let mut lights: Vec<LightAnchor> = Vec::new();
    let mut stairs: Vec<StairStepInfo> = Vec::new();
    let mut banners: Vec<BannerAnchor> = Vec::new();
    let mut clearance_boxes: Vec<ColliderBox> = Vec::new();
    let mut rng = Rng::new(seed ^ arch.seed ^ 0x600D_1EAF);

    let hx = info.hx;
    let hz = info.hz;
    let wt = info.wall_thickness;
    let floor_y = info.floor_y;
    let ix0 = info.ix0;
    let ix1 = info.ix1;
    let iz0 = info.iz0;
    let iz1 = info.iz1;
    let xl = -info.clear_w * 0.5;
    let xr = info.clear_w * 0.5;
    let jw = info.jamb_w;

    // ---------------- colliders: grounded slab, walls, jambs, header ----------------
    // Foundation skirt collider (deep enough to never float on slopes; scaled by city placement).
    push_col(
        &mut cols,
        Vec3::new(-hx - 0.22, -6.0, -hz - 0.22),
        Vec3::new(hx + 0.22, 0.0, hz + 0.22),
    );
    // Floor slab (also fills under the walls).
    push_col(
        &mut cols,
        Vec3::new(-hx, 0.0, -hz),
        Vec3::new(hx, floor_y, hz),
    );
    // Back and side walls.
    push_col(
        &mut cols,
        Vec3::new(-hx, 0.0, -hz),
        Vec3::new(hx, info.wall_height, -hz + wt),
    );
    push_col(
        &mut cols,
        Vec3::new(-hx, 0.0, -hz),
        Vec3::new(-hx + wt, info.wall_height, hz),
    );
    push_col(
        &mut cols,
        Vec3::new(hx - wt, 0.0, -hz),
        Vec3::new(hx, info.wall_height, hz),
    );
    // Front wall left/right of the doorway + jamb returns.
    push_col(
        &mut cols,
        Vec3::new(-hx, 0.0, hz - wt),
        Vec3::new(xl - jw, info.wall_height, hz),
    );
    push_col(
        &mut cols,
        Vec3::new(xr + jw, 0.0, hz - wt),
        Vec3::new(hx, info.wall_height, hz),
    );
    push_col(
        &mut cols,
        Vec3::new(xl - jw, 0.0, hz - wt - 0.02),
        Vec3::new(xl, floor_y + clear_h + 0.10, hz + 0.16),
    );
    push_col(
        &mut cols,
        Vec3::new(xr, 0.0, hz - wt - 0.02),
        Vec3::new(xr + jw, floor_y + clear_h + 0.10, hz + 0.16),
    );
    // Header above the doorway.
    push_col(
        &mut cols,
        Vec3::new(xl - jw, floor_y + clear_h + 0.06, hz - wt),
        Vec3::new(xr + jw, info.wall_height, hz),
    );
    // Stoop steps in front of the door (walkable).
    let step1_top = floor_y + 0.02;
    let step1_half_y = (step1_top + 0.20) * 0.5;
    let step1 = beveled_box(
        Vec3::new(info.clear_w * 0.5 + 1.1, step1_half_y, 0.80),
        0.04,
    );
    rm.merge_mesh(
        facade.trim_mat,
        &step1,
        &Mat4::from_translation(Vec3::new(0.0, step1_top - step1_half_y, hz + 0.80)),
    );
    push_col(
        &mut cols,
        Vec3::new(-info.clear_w * 0.5 - 1.1, -0.4, hz),
        Vec3::new(info.clear_w * 0.5 + 1.1, step1_top, hz + 1.6),
    );
    let step2_top = floor_y * 0.55;
    let step2_half_y = (step2_top + 0.20) * 0.5;
    let step2 = beveled_box(
        Vec3::new(info.clear_w * 0.5 + 1.55, step2_half_y, 0.42),
        0.04,
    );
    rm.merge_mesh(
        facade.trim_mat,
        &step2,
        &Mat4::from_translation(Vec3::new(0.0, step2_top - step2_half_y, hz + 1.95)),
    );
    push_col(
        &mut cols,
        Vec3::new(-info.clear_w * 0.5 - 1.55, -0.4, hz + 1.53),
        Vec3::new(info.clear_w * 0.5 + 1.55, step2_top, hz + 2.37),
    );

    // ---------------- door ----------------
    let leaf_t = 0.085f32;
    let hinge_x = xl + info.jamb_clearance;
    let hinge_z = hz - wt * 0.5;
    let door = DoorSpec {
        hinge_pos_local: Vec3::new(hinge_x, floor_y + 0.012, hinge_z),
        hinge_axis: Vec3::Y,
        leaf_size: Vec3::new(info.leaf_w, clear_h - 0.06, leaf_t),
        open_angle_range: [0.0, 1.9],
        mesh: build_door_leaf_mesh(info.leaf_w, clear_h - 0.06, leaf_t, seed),
        closed_yaw: 0.0,
    };
    doors.push(door);
    // Door portal + frame lanterns.
    portals.push(PortalSpec {
        center: Vec3::new(0.0, floor_y + clear_h * 0.5, hz - wt * 0.5),
        normal: Vec3::Z,
        width: info.clear_w,
        height: clear_h,
        is_door: true,
    });
    for (center, normal, w, h) in &info.window_portals {
        portals.push(PortalSpec {
            center: *center,
            normal: *normal,
            width: *w,
            height: *h,
            is_door: false,
        });
    }

    // Porch lanterns flanking the door.
    let porch_color = facade.neon_trim_color.unwrap_or([1.0, 0.72, 0.36]);
    for sx in [-1.0f32, 1.0] {
        let px = sx * (info.clear_w * 0.5 + 0.95);
        let pz = hz + 0.18;
        rm.add_bevel_box(
            facade.trim_mat,
            Vec3::new(px, floor_y + 2.25, pz + 0.15),
            Vec3::new(0.11, 0.24, 0.11),
            0.03,
            &Mat4::IDENTITY,
        );
        rm.add_box(
            facade.accent_mat,
            Vec3::new(px - 0.075, floor_y + 2.17, pz + 0.09),
            Vec3::new(px + 0.075, floor_y + 2.41, pz + 0.22),
        );
        rm.add_box(
            facade.trim_mat,
            Vec3::new(px - 0.15, floor_y + 2.08, pz + 0.06),
            Vec3::new(px + 0.15, floor_y + 2.172, pz + 0.25),
        );
        lights.push(LightAnchor {
            position: Vec3::new(px, floor_y + 2.28, pz + 0.35),
            color: porch_color,
            intensity: 1.8,
            radius: 8.0,
        });
    }
    // Banner poles flanking the entrance.
    for sx in [-1.0f32, 1.0] {
        let px = sx * (hx * 0.72);
        let pz = hz + 0.42;
        rm.add_cyl(facade.trim_mat, Vec3::new(px, floor_y, pz), 0.055, 4.6, 6);
        rm.add_bevel_box(
            facade.accent_mat,
            Vec3::new(px, floor_y + 4.66, pz),
            Vec3::new(0.10, 0.14, 0.10),
            0.03,
            &Mat4::IDENTITY,
        );
        banners.push(BannerAnchor {
            position: Vec3::new(px, floor_y + 4.55, pz),
            normal: Vec3::Z,
            height: 2.1,
            width: 1.15,
        });
    }

    // ---------------- walkable stair + mezzanine gallery ----------------
    let stair_w = 1.38f32;
    let stair_x0 = ix0 + 0.25;
    let stair_x1 = stair_x0 + stair_w;
    let stair_z_start = iz1 - 1.35;
    let n_steps = 10usize;
    let rise = 0.20f32;
    let tread = 0.32f32;
    let mezz_top = floor_y + n_steps as f32 * rise;
    let mut steps_info: Vec<StairStepInfo> = Vec::new();
    for k in 0..n_steps {
        let top = floor_y + (k + 1) as f32 * rise;
        let z1 = stair_z_start - k as f32 * tread;
        let z0 = z1 - tread;
        rm.add_box(
            facade.wall_mat,
            Vec3::new(stair_x0, floor_y, z0),
            Vec3::new(stair_x1, top, z1),
        );
        rm.add_box(
            facade.trim_mat,
            Vec3::new(stair_x0 - 0.05, top - 0.055, z0),
            Vec3::new(stair_x1 + 0.05, top + 0.015, z1),
        );
        let col = ColliderBox::new(
            Vec3::new((stair_x0 + stair_x1) * 0.5, (floor_y + top) * 0.5, (z0 + z1) * 0.5),
            Vec3::new(stair_w * 0.5, (top - floor_y) * 0.5, tread * 0.5),
            0.0,
        );
        cols.push(col);
        steps_info.push(StairStepInfo {
            center: Vec3::new((stair_x0 + stair_x1) * 0.5, top, (z0 + z1) * 0.5),
            half_extents: Vec3::new(stair_w * 0.5, (top - floor_y) * 0.5, tread * 0.5),
            riser: rise,
            tread,
            story: 0,
        });
    }
    let mezz_edge_z = stair_z_start - n_steps as f32 * tread;
    let mezz_x1 = (ix0 + 4.4).min(ix1 - 0.2);
    // Mezzanine deck slab.
    rm.add_box(
        facade.trim_mat,
        Vec3::new(ix0, mezz_top - 0.16, iz0),
        Vec3::new(mezz_x1, mezz_top, mezz_edge_z),
    );
    push_col(
        &mut cols,
        Vec3::new(ix0, mezz_top - 0.16, iz0),
        Vec3::new(mezz_x1, mezz_top, mezz_edge_z),
    );
    // Railing around the gallery opening.
    let rail_h = 0.98f32;
    for k in 0..=6 {
        let x = stair_x1 + (mezz_x1 - stair_x1) * k as f32 / 6.0;
        rm.add_box(
            facade.trim_mat,
            Vec3::new(x - 0.03, mezz_top, mezz_edge_z - 0.04),
            Vec3::new(x + 0.03, mezz_top + rail_h, mezz_edge_z + 0.04),
        );
    }
    rm.add_box(
        facade.trim_mat,
        Vec3::new(stair_x1, mezz_top + rail_h - 0.06, mezz_edge_z - 0.05),
        Vec3::new(mezz_x1, mezz_top + rail_h + 0.02, mezz_edge_z + 0.05),
    );
    rm.add_box(
        facade.trim_mat,
        Vec3::new(mezz_x1 - 0.05, mezz_top, iz0),
        Vec3::new(mezz_x1 + 0.05, mezz_top + rail_h, mezz_edge_z),
    );
    rm.add_box(
        facade.trim_mat,
        Vec3::new(mezz_x1 - 0.05, mezz_top + rail_h - 0.06, iz0),
        Vec3::new(mezz_x1 + 0.05, mezz_top + rail_h + 0.02, mezz_edge_z),
    );
    push_col(
        &mut cols,
        Vec3::new(stair_x1, mezz_top, mezz_edge_z - 0.05),
        Vec3::new(mezz_x1, mezz_top + rail_h, mezz_edge_z + 0.05),
    );
    push_col(
        &mut cols,
        Vec3::new(mezz_x1 - 0.05, mezz_top, iz0),
        Vec3::new(mezz_x1 + 0.05, mezz_top + rail_h, mezz_edge_z),
    );

    // ---------------- doorway clearance corridor ----------------
    let corridor_hw = info.clear_w * 0.5 + 0.35;
    let corridor_z0 = iz1 - 2.1;
    let corridor_z1 = hz + 2.3;
    let clearance = ColliderBox::new(
        Vec3::new(0.0, floor_y + 1.25, (corridor_z0 + corridor_z1) * 0.5),
        Vec3::new(corridor_hw, 1.25, (corridor_z1 - corridor_z0) * 0.5),
        0.0,
    );
    clearance_boxes.push(clearance);

    let stair_zone = ColliderBox::new(
        Vec3::new((stair_x0 + stair_x1) * 0.5, floor_y + 1.0, (stair_z_start + mezz_edge_z) * 0.5 - 0.2),
        Vec3::new(stair_w * 0.5 + 0.25, 1.0, (stair_z_start - mezz_edge_z) * 0.5 + 0.35),
        0.0,
    );

    // ---------------- interior furniture ----------------
    // Place along the right wall and rear, keeping the aisle, stair and doorway clear.
    if ix1 - ix0 > 8.0 {
        let shelf_x = ix1 - 0.70;
        add_shelf(
            &mut rm,
            &mut cols,
            &mut furn_cols,
            facade,
            Vec3::new(shelf_x, floor_y, iz0 + 2.8),
            3.0,
            2.3,
            false,
            &mut rng,
        );
        add_shelf(
            &mut rm,
            &mut cols,
            &mut furn_cols,
            facade,
            Vec3::new(shelf_x, floor_y, iz0 + 6.0),
            2.8,
            2.3,
            false,
            &mut rng,
        );
    }
    let table_pos = Vec3::new(ix1 - 3.0, floor_y, -0.6);
    let table_box = ColliderBox::new(
        table_pos + Vec3::new(0.0, 0.6, 0.0),
        Vec3::new(1.35, 0.6, 0.8),
        0.0,
    );
    let table_clear = !table_box.intersects(&clearance) && !table_box.intersects(&stair_zone);
    if table_clear {
        add_table(
            &mut rm,
            &mut cols,
            &mut furn_cols,
            facade,
            table_pos,
            Vec3::new(2.4, 0.0, 1.25),
        );
        for (dz, sx) in [(-0.95f32, 1.0), (0.95, 1.0), (0.0, -0.95)] {
            let bx = if dz == 0.0 { table_pos.x + sx * 1.8 } else { table_pos.x + (rng.f32() - 0.5) * 1.2 };
            let bz = if dz == 0.0 { table_pos.z } else { table_pos.z + dz };
            let bcol = ColliderBox::new(Vec3::new(bx, floor_y + 0.38, bz), Vec3::new(0.7, 0.38, 0.34), 0.0);
            if !bcol.intersects(&clearance) && !bcol.intersects(&stair_zone) {
                add_bench(&mut rm, &mut cols, &mut furn_cols, facade, Vec3::new(bx, floor_y, bz), dz == 0.0, 1.4);
            }
        }
    }
    // Rear crates / storage.
    for k in 0..3 {
        let cx = ix1 - 1.2 - k as f32 * 1.7;
        let cz = iz0 + 0.9 + (rng.f32() - 0.5) * 0.5;
        let test = ColliderBox::new(Vec3::new(cx, floor_y + 0.5, cz), Vec3::new(0.55, 0.5, 0.55), 0.0);
        if !test.intersects(&clearance) && !test.intersects(&stair_zone) && cx > stair_x1 + 1.2 {
            add_crate_stack(&mut rm, &mut cols, &mut furn_cols, facade, Vec3::new(cx, floor_y, cz), &mut rng);
        }
    }
    // Interior columns with colliders.
    let col_x = ix0 + (ix1 - ix0) * 0.56;
    for cz in [iz0 + 1.8, iz1 - 2.2] {
        if cz > 0.0 && (col_x - 0.4) < corridor_hw + 0.4 && (col_x + 0.4) > -(corridor_hw + 0.4) {
            continue;
        }
        let base = Vec3::new(col_x, floor_y, cz);
        let column = beveled_pillar(
            Vec3::new(0.24, 1.30, 0.24),
            facade.bevel_m.clamp(0.02, 0.05),
        );
        rm.merge_mesh(
            facade.trim_mat,
            &column,
            &Mat4::from_translation(base + Vec3::new(0.0, 1.30, 0.0)),
        );
        push_col(
            &mut cols,
            base + Vec3::new(-0.28, 0.0, -0.28),
            base + Vec3::new(0.28, 2.6, 0.28),
        );
    }
    // Braziers and chandeliers for warm light.
    let light_color = facade.neon_trim_color.unwrap_or([1.0, 0.62, 0.30]);
    let brazier_pos = Vec3::new(ix0 + 1.1, floor_y, iz0 + 1.1);
    if !ColliderBox::new(brazier_pos + Vec3::new(0.0, 0.7, 0.0), Vec3::new(0.5, 0.7, 0.5), 0.0).intersects(&clearance) {
        add_brazier(&mut rm, &mut lights, facade, brazier_pos, light_color, 3.2);
    }
    let chandelier_pos = Vec3::new(0.0, floor_y, 0.0);
    add_chandelier(&mut rm, facade, chandelier_pos, (width * 0.10).clamp(0.75, 1.55));
    lights.push(LightAnchor {
        position: Vec3::new(0.0, floor_y + 2.1, 0.0),
        color: light_color,
        intensity: 2.6,
        radius: 12.0,
    });
    // Second chandelier / gallery lamps.
    let gallery_light = Vec3::new((ix0 + mezz_x1) * 0.5, mezz_top + 1.6, (iz0 + mezz_edge_z) * 0.5);
    lights.push(LightAnchor {
        position: gallery_light,
        color: light_color,
        intensity: 1.8,
        radius: 8.5,
    });
    // A little wall-mounted lantern in the entrance.
    for sx in [-1.0f32, 1.0] {
        let lx = sx * (info.clear_w * 0.5 + 0.7);
        let lz = iz1 + 0.05;
        rm.add_bevel_box(
            facade.trim_mat,
            Vec3::new(lx, floor_y + 2.15, lz - 0.08),
            Vec3::new(0.09, 0.16, 0.08),
            0.02,
            &Mat4::IDENTITY,
        );
        rm.add_box(
            facade.accent_mat,
            Vec3::new(lx - 0.06, floor_y + 2.07, lz - 0.16),
            Vec3::new(lx + 0.06, floor_y + 2.23, lz - 0.06),
        );
    }
    let _ = chandelier_pos;

    // Filter doorway clearance boxes out of furnishings.
    let doorway_clearance_boxes = clearance_boxes.clone();
    let _ = &doorway_clearance_boxes;

    // Shelter boxes cover the interior volume.
    let shelter_boxes = vec![(
        [ix0, floor_y, iz0],
        [ix1, floor_y + info.wall_height - 0.12, iz1],
    )];

    let door_approach_local = Vec3::new(0.0, floor_y * 0.55 + 0.01, hz + 1.95);
    let interior_waypoint_local = Vec3::new(0.0, floor_y, iz1 - 2.6);
    let stair_waypoint_local = Vec3::new((stair_x0 + stair_x1) * 0.5, mezz_top, mezz_edge_z + 0.8);
    stairs.extend(steps_info);

    let meshes = rm.finish();
    // Ensure every entry is finalized/consistent (SlotMeshes::finish already does this).
    for mesh in meshes.values() {
        debug_assert!(mesh.is_consistent());
    }

    HeroBuild {
        meshes,
        doors,
        stair_steps: stairs,
        shelter_boxes,
        acoustic_portals: portals,
        collider_boxes: cols,
        furniture_colliders: furn_cols,
        doorway_clearance_boxes,
        light_anchors: lights,
        banner_anchors: banners,
        jamb_clearance_m: info.jamb_clearance,
        floor_y,
        wall_height: info.wall_height,
        door_approach_local,
        interior_waypoint_local,
        stair_waypoint_local,
    }
}
