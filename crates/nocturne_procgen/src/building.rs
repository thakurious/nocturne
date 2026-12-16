//! Multi-story enterable timber-and-stone buildings, physically hinged doors (`DoorSpec` ready
//! for a Rapier revolute joint) and 3D WFC-driven ruined/fortified masonry towers.
//!
//! Local frame: origin on the ground at the footprint centre, +Y up, front doorway on +Z.
//! Every building returns separated meshes per [`MaterialRole`], exact interior shelter AABBs,
//! acoustic portals, collider boxes, light anchors, stair-step metadata and hinged doors.

use crate::interior::{
    self, add_box_rot, add_flat_quad, add_flat_tri, finalize_mesh,
    doorway_clearance_box, populate_room, ColliderBox, LightAnchor, MaterialRole, PortalSpec,
    RoleMeshes, RoomFurnitureSpec, RoomKind,
};
use crate::meshkit::core::MeshExt;
use crate::meshkit::prims;
use crate::wfc3d::{rotate_sockets, Dir3D, SocketId, WfcGridConfig, WfcSolver3D, WfcTileDesc};
use glam::{Mat4, Vec3};
use nocturne_core::{MeshData, Rng};
use std::collections::BTreeMap;

pub const STORY_HEIGHT_M: f32 = 2.90;
pub const FLOOR_SURFACE_Y: f32 = 0.25;
const WALL_BASE_Y: f32 = 0.10;
const FLOOR_THICKNESS: f32 = 0.15;

/// Building archetype selector.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BuildingArchetype {
    Cottage,
    TwoStoryHouse,
    TavernHall,
    Watchtower,
    RuinedTower,
}

/// Data-driven building specification.
#[derive(Clone, Debug, PartialEq)]
pub struct BuildingSpec {
    pub archetype: BuildingArchetype,
    pub footprint_m: [f32; 2],
    /// Stories, clamped to `1..=3`.
    pub stories: u8,
    /// Wall thickness in metres (clamped to at least 0.36 m).
    pub wall_thickness_m: f32,
    /// Foundation skirt depth below local `y = 0` (buildings never float on sloped terrain).
    pub foundation_depth_m: f32,
    pub seed: u64,
}

impl Default for BuildingSpec {
    fn default() -> Self {
        Self::for_archetype(BuildingArchetype::TwoStoryHouse, 1)
    }
}

impl BuildingSpec {
    /// Sensible default dimensions per archetype.
    pub fn for_archetype(archetype: BuildingArchetype, seed: u64) -> Self {
        let (footprint_m, stories) = match archetype {
            BuildingArchetype::Cottage => ([7.2, 5.8], 1),
            BuildingArchetype::TwoStoryHouse => ([8.4, 6.8], 2),
            BuildingArchetype::TavernHall => ([11.6, 8.6], 2),
            BuildingArchetype::Watchtower => ([6.2, 6.2], 3),
            BuildingArchetype::RuinedTower => ([6.4, 6.4], 2),
        };
        Self {
            archetype,
            footprint_m,
            stories,
            wall_thickness_m: 0.44,
            foundation_depth_m: 1.0,
            seed,
        }
    }
}

/// Metadata for a physically hinged door leaf.
///
/// The leaf mesh is authored in its own **hinge-local** frame: origin at the hinge line, the leaf
/// spans `x in [0, leaf_size.x]`, `y in [0, leaf_size.y]`, `z in [-t/2, t/2]`. The closed world
/// transform is `translation(hinge_pos_local) * rotation_y(closed_yaw)`. Mounting in Rapier: fixed
/// hinge body at `hinge_pos_local`, door body box at `hinge_pos_local + rot * (w/2, h/2, 0)`,
/// revolute joint anchor on the door at `(-w/2, -h/2, 0)`, axis = `hinge_axis`.
#[derive(Clone, Debug)]
pub struct DoorSpec {
    pub hinge_pos_local: Vec3,
    pub hinge_axis: Vec3,
    /// `(width, height, thickness)`.
    pub leaf_size: Vec3,
    pub open_angle_range: [f32; 2],
    pub mesh: MeshData,
    /// Yaw of the closed door frame (0 in building-local space; building yaw in settlements).
    pub closed_yaw: f32,
}

/// One walkable stair tread.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StairStepInfo {
    pub center: Vec3,
    pub half_extents: Vec3,
    pub riser: f32,
    pub tread: f32,
    pub story: u8,
}

/// Complete building output: role meshes plus cross-system metadata in building-local space.
#[derive(Clone, Debug)]
pub struct BuildingMeshes {
    pub meshes: BTreeMap<MaterialRole, MeshData>,
    pub doors: Vec<DoorSpec>,
    pub stair_steps: Vec<StairStepInfo>,
    pub shelter_boxes_local: Vec<([f32; 3], [f32; 3])>,
    pub acoustic_portals_local: Vec<PortalSpec>,
    pub collider_boxes_local: Vec<ColliderBox>,
    pub light_anchors_local: Vec<LightAnchor>,
    /// Subset of `collider_boxes_local` produced by interior furniture (for clearance tests).
    pub furniture_colliders_local: Vec<ColliderBox>,
    /// Doorway clearance corridors (kept free of furniture).
    pub doorway_clearance_local: Vec<ColliderBox>,
    pub story_floor_heights: Vec<f32>,
    pub interior_center_local: Vec3,
    pub wall_height_m: f32,
    pub ridge_height_m: f32,
}

#[derive(Clone, Copy)]
struct Opening {
    u0: f32,
    u1: f32,
    v0: f32,
    v1: f32,
}

fn push_collider(cols: &mut Vec<ColliderBox>, min: Vec3, max: Vec3) {
    if max.x - min.x <= 1e-4 || max.y - min.y <= 1e-4 || max.z - min.z <= 1e-4 {
        return;
    }
    cols.push(ColliderBox::new(
        (min + max) * 0.5,
        (max - min) * 0.5,
        0.0,
    ));
}

fn wall_solid_x(
    rm: &mut RoleMeshes,
    cols: &mut Vec<ColliderBox>,
    role: MaterialRole,
    min: Vec3,
    max: Vec3,
) {
    if max.x - min.x <= 1e-4 || max.y - min.y <= 1e-4 || max.z - min.z <= 1e-4 {
        return;
    }
    rm.add_flat_box(role, min, max);
    push_collider(cols, min, max);
}

fn wall_x(
    rm: &mut RoleMeshes,
    cols: &mut Vec<ColliderBox>,
    role: MaterialRole,
    x0: f32,
    x1: f32,
    z0: f32,
    z1: f32,
    y0: f32,
    y1: f32,
    openings: &[Opening],
) {
    let (lo, hi) = (x0.min(x1), x0.max(x1));
    let (zl, zh) = (z0.min(z1), z0.max(z1));
    let mut ops = openings.to_vec();
    ops.sort_by(|a, b| a.u0.total_cmp(&b.u0));
    let mut cursor = lo;
    for o in ops {
        let u0 = o.u0.clamp(lo, hi);
        let u1 = o.u1.clamp(lo, hi);
        if u1 <= u0 {
            continue;
        }
        if u0 > cursor + 1e-4 {
            wall_solid_x(
                rm,
                cols,
                role,
                Vec3::new(cursor, y0, zl),
                Vec3::new(u0, y1, zh),
            );
        }
        let a = u0.max(cursor);
        let v0 = o.v0.clamp(y0, y1);
        let v1 = o.v1.clamp(y0, y1);
        if v0 > y0 + 1e-4 {
            wall_solid_x(
                rm,
                cols,
                role,
                Vec3::new(a, y0, zl),
                Vec3::new(u1, v0, zh),
            );
        }
        if v1 < y1 - 1e-4 {
            wall_solid_x(
                rm,
                cols,
                role,
                Vec3::new(a, v1, zl),
                Vec3::new(u1, y1, zh),
            );
        }
        cursor = cursor.max(u1);
    }
    if cursor < hi - 1e-4 {
        wall_solid_x(
            rm,
            cols,
            role,
            Vec3::new(cursor, y0, zl),
            Vec3::new(hi, y1, zh),
        );
    }
}

fn wall_z(
    rm: &mut RoleMeshes,
    cols: &mut Vec<ColliderBox>,
    role: MaterialRole,
    x0: f32,
    x1: f32,
    z0: f32,
    z1: f32,
    y0: f32,
    y1: f32,
    openings: &[Opening],
) {
    let (lo, hi) = (z0.min(z1), z0.max(z1));
    let (xl, xh) = (x0.min(x1), x0.max(x1));
    let mut ops = openings.to_vec();
    ops.sort_by(|a, b| a.u0.total_cmp(&b.u0));
    let mut cursor = lo;
    for o in ops {
        let u0 = o.u0.clamp(lo, hi);
        let u1 = o.u1.clamp(lo, hi);
        if u1 <= u0 {
            continue;
        }
        if u0 > cursor + 1e-4 {
            wall_solid_x(
                rm,
                cols,
                role,
                Vec3::new(xl, y0, cursor),
                Vec3::new(xh, y1, u0),
            );
        }
        let a = u0.max(cursor);
        let v0 = o.v0.clamp(y0, y1);
        let v1 = o.v1.clamp(y0, y1);
        if v0 > y0 + 1e-4 {
            wall_solid_x(
                rm,
                cols,
                role,
                Vec3::new(xl, y0, a),
                Vec3::new(xh, v0, u1),
            );
        }
        if v1 < y1 - 1e-4 {
            wall_solid_x(
                rm,
                cols,
                role,
                Vec3::new(xl, v1, a),
                Vec3::new(xh, y1, u1),
            );
        }
        cursor = cursor.max(u1);
    }
    if cursor < hi - 1e-4 {
        wall_solid_x(
            rm,
            cols,
            role,
            Vec3::new(xl, y0, cursor),
            Vec3::new(xh, y1, hi),
        );
    }
}

fn window_frame_x(
    rm: &mut RoleMeshes,
    cols: &mut Vec<ColliderBox>,
    uc: f32,
    w: f32,
    v0: f32,
    v1: f32,
    z0: f32,
    z1: f32,
    outward: f32,
) -> PortalSpec {
    let u0 = uc - w * 0.5;
    let u1 = uc + w * 0.5;
    let (zl, zh) = (z0.min(z1), z0.max(z1));
    let midz = (zl + zh) * 0.5;
    let reveal = 0.055f32;
    // Stone sill + timber lintel + recessed jambs + cross mullions.
    rm.add_flat_box(
        MaterialRole::Stone,
        Vec3::new(u0 - 0.07, v0 - 0.085, zl - 0.06),
        Vec3::new(u1 + 0.07, v0, zh + 0.06),
    );
    rm.add_flat_box(
        MaterialRole::Timber,
        Vec3::new(u0 - 0.09, v1, zl - 0.04),
        Vec3::new(u1 + 0.09, v1 + 0.10, zh + 0.04),
    );
    for (ua, ub) in [(u0, u0 + reveal), (u1 - reveal, u1)] {
        rm.add_flat_box(
            MaterialRole::Timber,
            Vec3::new(ua, v0, zl + 0.05),
            Vec3::new(ub, v1, zh - 0.05),
        );
    }
    let mw = 0.024f32;
    rm.add_flat_box(
        MaterialRole::Timber,
        Vec3::new(uc - mw, v0, midz - 0.028),
        Vec3::new(uc + mw, v1, midz + 0.028),
    );
    let vc = (v0 + v1) * 0.5;
    rm.add_flat_box(
        MaterialRole::Timber,
        Vec3::new(u0 + reveal, vc - mw, midz - 0.028),
        Vec3::new(u1 - reveal, vc + mw, midz + 0.028),
    );
    // Window reveal collider blocks passage.
    push_collider(
        cols,
        Vec3::new(u0, v0, midz - 0.06),
        Vec3::new(u1, v1, midz + 0.06),
    );
    PortalSpec {
        center: Vec3::new(uc, vc, midz),
        normal: Vec3::new(0.0, 0.0, outward.signum()),
        width: w - 2.0 * reveal,
        height: v1 - v0,
        is_door: false,
    }
}

fn window_frame_z(
    rm: &mut RoleMeshes,
    cols: &mut Vec<ColliderBox>,
    uc: f32,
    w: f32,
    v0: f32,
    v1: f32,
    x0: f32,
    x1: f32,
    outward: f32,
) -> PortalSpec {
    let u0 = uc - w * 0.5;
    let u1 = uc + w * 0.5;
    let (xl, xh) = (x0.min(x1), x0.max(x1));
    let midx = (xl + xh) * 0.5;
    let reveal = 0.055f32;
    rm.add_flat_box(
        MaterialRole::Stone,
        Vec3::new(xl - 0.06, v0 - 0.085, u0 - 0.07),
        Vec3::new(xh + 0.06, v0, u1 + 0.07),
    );
    rm.add_flat_box(
        MaterialRole::Timber,
        Vec3::new(xl - 0.04, v1, u0 - 0.09),
        Vec3::new(xh + 0.04, v1 + 0.10, u1 + 0.09),
    );
    for (ua, ub) in [(u0, u0 + reveal), (u1 - reveal, u1)] {
        rm.add_flat_box(
            MaterialRole::Timber,
            Vec3::new(xl + 0.05, v0, ua),
            Vec3::new(xh - 0.05, v1, ub),
        );
    }
    let mw = 0.024f32;
    rm.add_flat_box(
        MaterialRole::Timber,
        Vec3::new(midx - 0.028, v0, uc - mw),
        Vec3::new(midx + 0.028, v1, uc + mw),
    );
    let vc = (v0 + v1) * 0.5;
    rm.add_flat_box(
        MaterialRole::Timber,
        Vec3::new(midx - 0.028, vc - mw, u0 + reveal),
        Vec3::new(midx + 0.028, vc + mw, u1 - reveal),
    );
    push_collider(
        cols,
        Vec3::new(midx - 0.06, v0, u0),
        Vec3::new(midx + 0.06, v1, u1),
    );
    PortalSpec {
        center: Vec3::new(midx, vc, uc),
        normal: Vec3::new(outward.signum(), 0.0, 0.0),
        width: w - 2.0 * reveal,
        height: v1 - v0,
        is_door: false,
    }
}

/// Build a plank door leaf mesh in hinge-local coordinates (`x` along leaf width, `y` up).
fn build_door_mesh(width: f32, height: f32, thickness: f32, seed: u64) -> MeshData {
    let mut m = MeshData::default();
    let planks = 4usize;
    let gap = 0.006f32;
    let pw = width / planks as f32;
    for i in 0..planks {
        let x0 = i as f32 * pw + gap * 0.5;
        let x1 = (i + 1) as f32 * pw - gap * 0.5;
        let inset = 0.012f32;
        interior::add_box(
            &mut m,
            Vec3::new(x0, inset, -thickness * 0.5),
            Vec3::new(x1, height - inset, thickness * 0.5),
        );
    }
    // Batten boards / iron straps across the leaf.
    for y in [0.30f32, height * 0.52, height - 0.32] {
        for sz in [-1.0f32, 1.0] {
            interior::add_box(
                &mut m,
                Vec3::new(0.04, y - 0.055, sz * (thickness * 0.5 + 0.012) - 0.012),
                Vec3::new(width - 0.04, y + 0.055, sz * (thickness * 0.5 + 0.012) + 0.012),
            );
        }
    }
    // Iron strap plates and ring handle.
    let rng = Rng::new(seed ^ 0x5EED_D00D);
    let _ = rng;
    for sx in [0.18f32, width - 0.18] {
        for sz in [-1.0f32, 1.0] {
            interior::add_box(
                &mut m,
                Vec3::new(sx - 0.07, 0.18, sz * (thickness * 0.5 + 0.028) - 0.014),
                Vec3::new(sx + 0.07, height - 0.18, sz * (thickness * 0.5 + 0.028) + 0.014),
            );
        }
    }
    // Ring handle on both faces.
    for sz in [-1.0f32, 1.0] {
        let c = Vec3::new(width - 0.16, height * 0.48, sz * (thickness * 0.5 + 0.055));
        let rot = Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2);
        m.merge_xf(
            &prims::torus(0.075, 0.014, 12, 5),
            &(Mat4::from_translation(c) * rot),
        );
    }
    finalize_mesh(m)
}

/// Build the hinged door spec at a wall opening on the +Z wall.
#[allow(clippy::too_many_arguments)]
fn build_door_spec(
    clear_w: f32,
    clear_h: f32,
    hinge_x: f32,
    hinge_z: f32,
    floor_y: f32,
    closed_yaw: f32,
    seed: u64,
) -> DoorSpec {
    let leaf_w = (clear_w - 0.032).max(0.6);
    let leaf_h = (clear_h - 0.032).max(1.8);
    let leaf_t = 0.075f32;
    DoorSpec {
        hinge_pos_local: Vec3::new(hinge_x, floor_y + 0.012, hinge_z),
        hinge_axis: Vec3::Y,
        leaf_size: Vec3::new(leaf_w, leaf_h, leaf_t),
        open_angle_range: [0.0, 2.15],
        mesh: build_door_mesh(leaf_w, leaf_h, leaf_t, seed),
        closed_yaw,
    }
}

/// Add door jambs/lintel/portal/stoop for a doorway centred on the front (+Z) wall.
#[allow(clippy::too_many_arguments)]
fn add_door_frame_and_portal(
    rm: &mut RoleMeshes,
    cols: &mut Vec<ColliderBox>,
    portals: &mut Vec<PortalSpec>,
    center_x: f32,
    clear_w: f32,
    clear_h: f32,
    floor_y: f32,
    wall_z0: f32,
    wall_z1: f32,
    foundation_depth: f32,
) {
    let (zl, zh) = (wall_z0.min(wall_z1), wall_z0.max(wall_z1));
    let jamb_w = 0.08f32;
    let jamb_h = clear_h;
    let lintel_h = 0.15f32;
    let xl = center_x - clear_w * 0.5;
    let xr = center_x + clear_w * 0.5;
    for (a, b) in [
        (xl - jamb_w, xl),
        (xr, xr + jamb_w),
    ] {
        let min = Vec3::new(a, floor_y, zl - 0.035);
        let max = Vec3::new(b, floor_y + jamb_h, zh + 0.035);
        rm.add_flat_box(MaterialRole::Timber, min, max);
        push_collider(cols, min, max);
    }
    let lintel_min = Vec3::new(xl - jamb_w - 0.12, floor_y + clear_h, zl - 0.04);
    let lintel_max = Vec3::new(xr + jamb_w + 0.12, floor_y + clear_h + lintel_h, zh + 0.04);
    rm.add_flat_box(MaterialRole::Timber, lintel_min, lintel_max);
    push_collider(cols, lintel_min, lintel_max);
    // Stone threshold under the leaf.
    let thr_min = Vec3::new(xl, WALL_BASE_Y, zl);
    let thr_max = Vec3::new(xr, floor_y, zh);
    if floor_y > WALL_BASE_Y + 1e-3 {
        rm.add_flat_box(MaterialRole::Stone, thr_min, thr_max);
    }
    portals.push(PortalSpec {
        center: Vec3::new(center_x, floor_y + clear_h * 0.5, (zl + zh) * 0.5),
        normal: Vec3::Z,
        width: clear_w,
        height: clear_h,
        is_door: true,
    });
    // Exterior stone stoop grounded all the way down to the foundation skirt depth.
    let stoop_half_w = clear_w * 0.5 + 0.45;
    let step1_min = Vec3::new(center_x - stoop_half_w, -foundation_depth, zh);
    let step1_max = Vec3::new(center_x + stoop_half_w, floor_y, zh + 0.85);
    rm.add_flat_box(MaterialRole::Stone, step1_min, step1_max);
    push_collider(cols, step1_min, step1_max);
    let step2_min = Vec3::new(center_x - stoop_half_w - 0.25, -foundation_depth, zh + 0.85);
    let step2_max = Vec3::new(center_x + stoop_half_w + 0.25, floor_y - 0.14, zh + 1.40);
    rm.add_flat_box(MaterialRole::Stone, step2_min, step2_max);
    push_collider(cols, step2_min, step2_max);
}

/// Porch lantern beside the front door: timber bracket, iron cage, glowing glass core and light.
#[allow(clippy::too_many_arguments)]
fn add_porch_lantern(
    rm: &mut RoleMeshes,
    lights: &mut Vec<LightAnchor>,
    x: f32,
    y: f32,
    z_wall: f32,
) {
    let arm_y = y + 1.75;
    let glass_y = arm_y - 0.34;
    let porch_z = z_wall + 0.42;
    rm.add_flat_box(
        MaterialRole::Timber,
        Vec3::new(x - 0.045, arm_y - 0.045, z_wall - 0.02),
        Vec3::new(x + 0.045, arm_y + 0.045, porch_z + 0.08),
    );
    rm.add_flat_box(
        MaterialRole::Iron,
        Vec3::new(x - 0.035, arm_y - 0.62, z_wall),
        Vec3::new(x + 0.035, arm_y - 0.56, z_wall + 0.06),
    );
    rm.merge(
        MaterialRole::Iron,
        &prims::strut_cyl(
            Vec3::new(x, arm_y - 0.56, z_wall + 0.05),
            Vec3::new(x, arm_y, porch_z - 0.10),
            0.022,
            6,
        ),
        &Mat4::IDENTITY,
    );
    rm.add_flat_box(
        MaterialRole::Iron,
        Vec3::new(x - 0.018, glass_y + 0.16, porch_z - 0.018),
        Vec3::new(x + 0.018, arm_y, porch_z + 0.018),
    );
    rm.add_flat_box(
        MaterialRole::Iron,
        Vec3::new(x - 0.15, glass_y + 0.15, porch_z - 0.15),
        Vec3::new(x + 0.15, glass_y + 0.21, porch_z + 0.15),
    );
    rm.add_flat_box(
        MaterialRole::Iron,
        Vec3::new(x - 0.13, glass_y - 0.20, porch_z - 0.13),
        Vec3::new(x + 0.13, glass_y - 0.16, porch_z + 0.13),
    );
    for bx in [-1.0f32, 1.0] {
        for bz in [-1.0f32, 1.0] {
            rm.add_flat_box(
                MaterialRole::Iron,
                Vec3::new(
                    x + bx * 0.115 - 0.016,
                    glass_y - 0.17,
                    porch_z + bz * 0.115 - 0.016,
                ),
                Vec3::new(
                    x + bx * 0.115 + 0.016,
                    glass_y + 0.16,
                    porch_z + bz * 0.115 + 0.016,
                ),
            );
        }
    }
    rm.add_flat_box(
        MaterialRole::LanternGlass,
        Vec3::new(x - 0.10, glass_y - 0.14, porch_z - 0.10),
        Vec3::new(x + 0.10, glass_y + 0.14, porch_z + 0.10),
    );
    lights.push(LightAnchor {
        position: Vec3::new(x, glass_y, porch_z),
        color: [1.0, 0.68, 0.36],
        intensity: 8.5,
        radius: 9.0,
    });
}

/// Timber-framed upper-story decoration: corner posts, sill/head plates, studs and diagonal braces.
#[allow(clippy::too_many_arguments)]
fn add_timber_frame_story(
    rm: &mut RoleMeshes,
    hx: f32,
    hz: f32,
    y0: f32,
    y1: f32,
    seed: u64,
) {
    let post = 0.11f32;
    let off = 0.035f32;
    for sx in [-1.0f32, 1.0] {
        for sz in [-1.0f32, 1.0] {
            let cx = sx * (hx + off);
            let cz = sz * (hz + off);
            rm.add_flat_box(
                MaterialRole::Timber,
                Vec3::new(cx - post * 0.5, y0, cz - post * 0.5),
                Vec3::new(cx + post * 0.5, y1, cz + post * 0.5),
            );
        }
    }
    // Sill and top plate beams around the perimeter.
    for sz in [-1.0f32, 1.0] {
        let z = sz * (hz + off);
        rm.add_flat_box(
            MaterialRole::Timber,
            Vec3::new(-hx - off - 0.02, y0, z - 0.065),
            Vec3::new(hx + off + 0.02, y0 + 0.15, z + 0.065),
        );
        rm.add_flat_box(
            MaterialRole::Timber,
            Vec3::new(-hx - off - 0.02, y1 - 0.15, z - 0.065),
            Vec3::new(hx + off + 0.02, y1, z + 0.065),
        );
    }
    for sx in [-1.0f32, 1.0] {
        let x = sx * (hx + off);
        rm.add_flat_box(
            MaterialRole::Timber,
            Vec3::new(x - 0.065, y0, -hz - off - 0.02),
            Vec3::new(x + 0.065, y0 + 0.15, hz + off + 0.02),
        );
        rm.add_flat_box(
            MaterialRole::Timber,
            Vec3::new(x - 0.065, y1 - 0.15, -hz - off - 0.02),
            Vec3::new(x + 0.065, y1, hz + off + 0.02),
        );
    }
    // Vertical studs along front/back and sides (skip near window centre lines where they may be cut;
    // they sit proud of the wall so they never z-fight with plaster).
    let mut rng = Rng::new(seed ^ 0x71_BE_EE);
    for sz in [-1.0f32, 1.0] {
        let z = sz * (hz + off + 0.03);
        let n = ((hx * 2.0) / 1.15).round().max(3.0) as usize;
        for i in 1..n {
            let x = -hx + (2.0 * hx) * i as f32 / n as f32 + rng.range(-0.05, 0.05);
            rm.add_flat_box(
                MaterialRole::Timber,
                Vec3::new(x - 0.055, y0 + 0.15, z - 0.028),
                Vec3::new(x + 0.055, y1 - 0.15, z + 0.028),
            );
        }
        // Diagonal braces near the corners.
        for sx in [-1.0f32, 1.0] {
            let x0 = sx * (hx - 0.10);
            let x1 = sx * (hx - 0.95);
            let yb = y0 + 0.18;
            let yt = y0 + 1.15;
            if rng.chance(0.5) {
                rm.merge(
                    MaterialRole::Timber,
                    &prims::strut_box(
                        Vec3::new(x0, yb, z),
                        Vec3::new(x1, yt, z),
                        0.065,
                    ),
                    &Mat4::IDENTITY,
                );
            }
        }
    }
    for sx in [-1.0f32, 1.0] {
        let x = sx * (hx + off + 0.03);
        let n = ((hz * 2.0) / 1.25).round().max(3.0) as usize;
        for i in 1..n {
            let z = -hz + (2.0 * hz) * i as f32 / n as f32 + rng.range(-0.05, 0.05);
            rm.add_flat_box(
                MaterialRole::Timber,
                Vec3::new(x - 0.028, y0 + 0.15, z - 0.055),
                Vec3::new(x + 0.028, y1 - 0.15, z + 0.055),
            );
        }
    }
}

fn build_stair_run(
    rm: &mut RoleMeshes,
    cols: &mut Vec<ColliderBox>,
    steps: &mut Vec<StairStepInfo>,
    x0: f32,
    x1: f32,
    z_start: f32,
    floor_y: f32,
    story_index: u8,
) {
    let n_risers = (STORY_HEIGHT_M / 0.21).ceil() as usize;
    let riser = STORY_HEIGHT_M / n_risers as f32;
    let tread = 0.27f32;
    let n_treads = n_risers - 1;
    let run = tread * n_treads as f32;
    let z_end = z_start - run;
    let mut rng = Rng::new(0x57A1_2u64.wrapping_mul(story_index as u64 + 1));
    for i in 0..n_treads {
        let z1 = z_start - tread * i as f32;
        let z0 = z1 - tread;
        let top = floor_y + riser * (i + 1) as f32;
        let min = Vec3::new(x0, floor_y, z0);
        let max = Vec3::new(x1, top, z1);
        rm.add_flat_box(MaterialRole::Timber, min, max);
        let col = ColliderBox::new((min + max) * 0.5, (max - min) * 0.5, 0.0);
        cols.push(col);
        steps.push(StairStepInfo {
            center: col.center,
            half_extents: col.half_extents,
            riser,
            tread,
            story: story_index,
        });
    }
    // Stringer board along the open outer edge (sloped) and base skirting.
    let outer_x = x0 + 0.045;
    let y_bot = floor_y + riser;
    let y_top = floor_y + STORY_HEIGHT_M;
    rm.merge(
        MaterialRole::Timber,
        &prims::strut_box(
            Vec3::new(outer_x, y_bot - 0.10, z_start - 0.05),
            Vec3::new(outer_x, y_top - 0.10, z_end + 0.05),
            0.075,
        ),
        &Mat4::IDENTITY,
    );
    // Newel posts and handrail.
    let rail_h = 0.96f32;
    let newel_bottom = Vec3::new(outer_x, floor_y, z_start);
    let newel_top = Vec3::new(outer_x, floor_y + STORY_HEIGHT_M, z_end);
    for (p, h, top_y) in [
        (newel_bottom, 1.08f32, floor_y),
        (newel_top, 1.08f32, floor_y + STORY_HEIGHT_M),
    ] {
        let min = Vec3::new(p.x - 0.075, top_y, p.z - 0.075);
        let max = Vec3::new(p.x + 0.075, top_y + h, p.z + 0.075);
        rm.add_flat_box(MaterialRole::Timber, min, max);
        push_collider(cols, min, max);
    }
    rm.merge(
        MaterialRole::Timber,
        &prims::strut_box(
            Vec3::new(outer_x, floor_y + riser + rail_h, z_start - 0.08),
            Vec3::new(outer_x, floor_y + STORY_HEIGHT_M + rail_h, z_end + 0.08),
            0.065,
        ),
        &Mat4::IDENTITY,
    );
    // Balusters every two treads.
    let mut i = 1;
    while i < n_treads {
        let frac = i as f32 / n_treads as f32;
        let z = z_start - run * frac;
        let step_top = floor_y + riser * (i as f32 + 1.0);
        let rail_y = floor_y + riser + rail_h + (STORY_HEIGHT_M - riser) * frac;
        let bx = outer_x + rng.range(-0.005, 0.005);
        if rail_y > step_top + 0.1 {
            rm.add_flat_box(
                MaterialRole::Timber,
                Vec3::new(bx - 0.02, step_top, z - 0.02),
                Vec3::new(bx + 0.02, rail_y, z + 0.02),
            );
        }
        i += 2;
    }
}

/// Split a floor slab into rectangles around a rectangular stairwell hole.
fn add_floor_with_hole(
    rm: &mut RoleMeshes,
    cols: &mut Vec<ColliderBox>,
    x0: f32,
    x1: f32,
    z0: f32,
    z1: f32,
    y_top: f32,
    thickness: f32,
    hole: Option<(f32, f32, f32, f32)>,
    planks: bool,
) {
    let y_bottom = y_top - thickness;
    let mut pieces: Vec<(f32, f32, f32, f32)> = Vec::new();
    if let Some((hx0, hx1, hz0, hz1)) = hole {
        let hx0 = hx0.clamp(x0, x1);
        let hx1 = hx1.clamp(x0, x1);
        let hz0 = hz0.clamp(z0, z1);
        let hz1 = hz1.clamp(z0, z1);
        if hx0 > x0 {
            pieces.push((x0, hx0, z0, z1));
        }
        if hx1 < x1 {
            pieces.push((hx1, x1, z0, z1));
        }
        if hx1 > hx0 {
            if hz0 > z0 {
                pieces.push((hx0, hx1, z0, hz0));
            }
            if hz1 < z1 {
                pieces.push((hx0, hx1, hz1, z1));
            }
        }
    } else {
        pieces.push((x0, x1, z0, z1));
    }
    for (a0, a1, b0, b1) in pieces {
        if a1 - a0 <= 1e-4 || b1 - b0 <= 1e-4 {
            continue;
        }
        if planks {
            // Individual plank boards along X with small seams.
            let n = ((b1 - b0) / 0.30).round().max(2.0) as usize;
            let pitch = (b1 - b0) / n as f32;
            for k in 0..n {
                let zz0 = b0 + pitch * k as f32 + 0.008;
                let zz1 = b0 + pitch * (k + 1) as f32 - 0.008;
                rm.add_flat_box(
                    MaterialRole::Timber,
                    Vec3::new(a0, y_bottom + 0.03, zz0),
                    Vec3::new(a1, y_top, zz1),
                );
            }
            // Subfloor slab beneath the planks.
            rm.add_flat_box(
                MaterialRole::Timber,
                Vec3::new(a0, y_bottom, b0),
                Vec3::new(a1, y_bottom + 0.03, b1),
            );
        } else {
            rm.add_flat_box(
                MaterialRole::Timber,
                Vec3::new(a0, y_bottom, b0),
                Vec3::new(a1, y_top, b1),
            );
        }
        push_collider(
            cols,
            Vec3::new(a0, y_bottom, b0),
            Vec3::new(a1, y_top, b1),
        );
    }
}

fn story_room_kind(archetype: BuildingArchetype, story: u8) -> RoomKind {
    match archetype {
        BuildingArchetype::Cottage => RoomKind::LivingRoom,
        BuildingArchetype::TwoStoryHouse => match story {
            0 => RoomKind::LivingRoom,
            1 => RoomKind::Bedroom,
            _ => RoomKind::Storage,
        },
        BuildingArchetype::TavernHall => match story {
            0 => RoomKind::TavernHall,
            1 => RoomKind::Bedroom,
            _ => RoomKind::TavernHall,
        },
        BuildingArchetype::Watchtower => match story {
            0 => RoomKind::Guardhouse,
            _ => RoomKind::Storage,
        },
        BuildingArchetype::RuinedTower => RoomKind::Guardhouse,
    }
}

/// Build a multi-story timber-and-stone enterable house (Cottage / TwoStoryHouse / TavernHall).
fn build_house(spec: &BuildingSpec) -> BuildingMeshes {
    let is_tavern = spec.archetype == BuildingArchetype::TavernHall;
    let w = spec.footprint_m[0].max(5.6);
    let d = spec.footprint_m[1].max(5.2);
    if is_tavern {
        // ensure extra room for multiple tavern tables
    }
    let wt = spec.wall_thickness_m.clamp(0.36, 0.75);
    let stories = spec.stories.clamp(1, 3) as usize;
    let foundation_depth = spec.foundation_depth_m.max(0.40);
    let seed = spec.seed;
    let mut rng = Rng::new(seed ^ 0x0B1111_D1);
    let hx0 = w * 0.5;
    let hz0 = d * 0.5;
    let jetty = if stories >= 2 { 0.26 } else { 0.0 };
    let hx_top = hx0 + jetty;
    let hz_top = hz0 + jetty;

    let mut rm = RoleMeshes::new();
    let mut cols: Vec<ColliderBox> = Vec::new();
    let mut portals: Vec<PortalSpec> = Vec::new();
    let mut lights: Vec<LightAnchor> = Vec::new();
    let mut doors: Vec<DoorSpec> = Vec::new();
    let mut steps: Vec<StairStepInfo> = Vec::new();
    let mut shelter: Vec<([f32; 3], [f32; 3])> = Vec::new();
    let mut furn_cols: Vec<ColliderBox> = Vec::new();
    let mut door_clear: Vec<ColliderBox> = Vec::new();
    let mut floor_heights: Vec<f32> = Vec::new();

    let wall_top_y = FLOOR_SURFACE_Y + stories as f32 * STORY_HEIGHT_M;

    // ---------------- foundation plinth + corner quoins + interior ground floor ----------------
    rm.add_flat_box(
        MaterialRole::Stone,
        Vec3::new(-hx0 - 0.12, -foundation_depth, -hz0 - 0.12),
        Vec3::new(hx0 + 0.12, WALL_BASE_Y, hz0 + 0.12),
    );
    push_collider(
        &mut cols,
        Vec3::new(-hx0 - 0.12, -foundation_depth, -hz0 - 0.12),
        Vec3::new(hx0 + 0.12, WALL_BASE_Y, hz0 + 0.12),
    );
    // Ground floor interior timber floor surface.
    let in_x0 = -hx0 + wt;
    let in_x1 = hx0 - wt;
    let in_z0 = -hz0 + wt;
    let in_z1 = hz0 - wt;
    add_floor_with_hole(
        &mut rm,
        &mut cols,
        in_x0,
        in_x1,
        in_z0,
        in_z1,
        FLOOR_SURFACE_Y,
        FLOOR_THICKNESS,
        None,
        true,
    );
    // Quoined stone corners on the ground story.
    let quoin_levels = (((STORY_HEIGHT_M + 0.1) / 0.42).round() as usize).max(5);
    let quoin_h = STORY_HEIGHT_M / quoin_levels as f32;
    for sx in [-1.0f32, 1.0] {
        for sz in [-1.0f32, 1.0] {
            for lvl in 0..quoin_levels {
                let y0 = FLOOR_SURFACE_Y + quoin_h * lvl as f32;
                let y1 = y0 + quoin_h + 0.004;
                let (ex, ez) = if lvl % 2 == 0 { (0.34, 0.24) } else { (0.24, 0.34) };
                let cx = sx * (hx0 + 0.05);
                let cz = sz * (hz0 + 0.05);
                rm.add_flat_box(
                    MaterialRole::Stone,
                    Vec3::new(cx - ex, y0, cz - ez),
                    Vec3::new(cx + ex, y1, cz + ez),
                );
            }
        }
    }

    // ---------------- per-story walls, openings, windows, frames ----------------
    let clear_door_w = (w * 0.15).clamp(1.05, 1.28);
    let clear_door_h = 2.12f32;
    let door_jamb = 0.08f32;
    let door_lintel = 0.15f32;
    // Hinge on the right jamb so the leaf swings outward onto the street, leaving the
    // interior doorway aperture unobstructed when open.
    let door_hinge_x = clear_door_w * 0.5 - 0.016;
    let door_wall_z = hz0 - wt * 0.5;

    for story in 0..stories {
        let floor_y = FLOOR_SURFACE_Y + story as f32 * STORY_HEIGHT_M;
        let y1 = floor_y + STORY_HEIGHT_M;
        let (hx, hz) = if story == 0 {
            (hx0, hz0)
        } else {
            (hx0 + jetty, hz0 + jetty)
        };
        floor_heights.push(floor_y);
        let wall_role = if story == 0 {
            MaterialRole::Stone
        } else {
            MaterialRole::Plaster
        };
        let y0_wall = if story == 0 { WALL_BASE_Y } else { floor_y };
        let win_w = 0.80f32;
        let win_h = 1.05f32;
        let sill_y = floor_y + 0.96;
        let win_top = (sill_y + win_h).min(y1 - 0.38);
        let win_h = (win_top - sill_y).max(0.65);

        let mut front_ops: Vec<Opening> = Vec::new();
        let mut back_ops: Vec<Opening> = Vec::new();
        let mut left_ops: Vec<Opening> = Vec::new();
        let mut right_ops: Vec<Opening> = Vec::new();

        if story == 0 {
            front_ops.push(Opening {
                u0: -clear_door_w * 0.5 - door_jamb,
                u1: clear_door_w * 0.5 + door_jamb,
                v0: FLOOR_SURFACE_Y,
                v1: FLOOR_SURFACE_Y + clear_door_h + door_lintel,
            });
        }
        // Front windows (beside the doorway on ground floor, symmetric on upper floors).
        if story == 0 {
            let wx = (hx - win_w * 0.5 - 0.85).max(clear_door_w * 0.5 + door_jamb + win_w * 0.5 + 0.35);
            if wx + win_w * 0.5 <= hx - 0.25 {
                for sx in [-1.0f32, 1.0] {
                    front_ops.push(Opening {
                        u0: sx * wx - win_w * 0.5,
                        u1: sx * wx + win_w * 0.5,
                        v0: sill_y,
                        v1: sill_y + win_h,
                    });
                }
            }
        } else {
            let wx = (hx - win_w * 0.5 - 0.65).max(0.0);
            if wx > 0.8 {
                for sx in [-1.0f32, 1.0] {
                    front_ops.push(Opening {
                        u0: sx * wx - win_w * 0.5,
                        u1: sx * wx + win_w * 0.5,
                        v0: sill_y,
                        v1: sill_y + win_h,
                    });
                }
            }
        }
        // Side and back windows.
        let n_side = if is_tavern && story == 0 { 2usize } else { 1usize };
        for wall_i in 0..3 {
            let ops = match wall_i {
                0 => &mut left_ops,
                1 => &mut right_ops,
                _ => &mut back_ops,
            };
            let half_len = if wall_i == 2 { hx } else { hz };
            if n_side == 2 && half_len > 3.4 {
                let wz = (half_len * 0.45).max(win_w * 0.5 + 0.75);
                if wz + win_w * 0.5 <= half_len - 0.3 {
                    for sx in [-1.0f32, 1.0] {
                        ops.push(Opening {
                            u0: sx * wz - win_w * 0.5,
                            u1: sx * wz + win_w * 0.5,
                            v0: sill_y,
                            v1: sill_y + win_h,
                        });
                    }
                }
            } else if half_len > win_w * 0.5 + 0.9 {
                // Back wall has a chimney breast in the middle on the ground story; offset windows.
                let shift = if wall_i == 2 && story == 0 { 0.0 } else { 0.0 };
                let _ = shift;
                if wall_i == 2 && story == 0 {
                    let off = 1.15f32.max(win_w * 0.5 + 0.3);
                    if off + win_w * 0.5 <= half_len - 0.35 {
                        for sx in [-1.0f32, 1.0] {
                            ops.push(Opening {
                                u0: sx * off - win_w * 0.5,
                                u1: sx * off + win_w * 0.5,
                                v0: sill_y,
                                v1: sill_y + win_h,
                            });
                        }
                    }
                } else {
                    ops.push(Opening {
                        u0: -win_w * 0.5,
                        u1: win_w * 0.5,
                        v0: sill_y,
                        v1: sill_y + win_h,
                    });
                }
            }
        }

        // Build the four walls.
        wall_x(
            &mut rm,
            &mut cols,
            wall_role,
            -hx,
            hx,
            hz - wt,
            hz,
            y0_wall,
            y1,
            &front_ops,
        );
        wall_x(
            &mut rm,
            &mut cols,
            wall_role,
            -hx,
            hx,
            -hz,
            -hz + wt,
            y0_wall,
            y1,
            &back_ops,
        );
        wall_z(
            &mut rm,
            &mut cols,
            wall_role,
            -hx,
            -hx + wt,
            -hz,
            hz,
            y0_wall,
            y1,
            &left_ops,
        );
        wall_z(
            &mut rm,
            &mut cols,
            wall_role,
            hx - wt,
            hx,
            -hz,
            hz,
            y0_wall,
            y1,
            &right_ops,
        );

        // Window frames + portals for this story.
        if story == 0 {
            for o in &front_ops {
                if (o.v0 - FLOOR_SURFACE_Y).abs() < 1e-3 {
                    continue;
                }
                portals.push(window_frame_x(
                    &mut rm,
                    &mut cols,
                    (o.u0 + o.u1) * 0.5,
                    o.u1 - o.u0,
                    o.v0,
                    o.v1,
                    hz - wt,
                    hz,
                    1.0,
                ));
            }
        } else {
            for o in &front_ops {
                portals.push(window_frame_x(
                    &mut rm,
                    &mut cols,
                    (o.u0 + o.u1) * 0.5,
                    o.u1 - o.u0,
                    o.v0,
                    o.v1,
                    hz - wt,
                    hz,
                    1.0,
                ));
            }
        }
        for o in &back_ops {
            portals.push(window_frame_x(
                &mut rm,
                &mut cols,
                (o.u0 + o.u1) * 0.5,
                o.u1 - o.u0,
                o.v0,
                o.v1,
                -hz,
                -hz + wt,
                -1.0,
            ));
        }
        for o in &left_ops {
            portals.push(window_frame_z(
                &mut rm,
                &mut cols,
                (o.u0 + o.u1) * 0.5,
                o.u1 - o.u0,
                o.v0,
                o.v1,
                -hx,
                -hx + wt,
                -1.0,
            ));
        }
        for o in &right_ops {
            portals.push(window_frame_z(
                &mut rm,
                &mut cols,
                (o.u0 + o.u1) * 0.5,
                o.u1 - o.u0,
                o.v0,
                o.v1,
                hx - wt,
                hx,
                1.0,
            ));
        }

        // Timber framing on upper stories (and gable/roof handled after loop).
        if story > 0 {
            add_timber_frame_story(
                &mut rm,
                hx,
                hz,
                floor_y,
                y1,
                seed.wrapping_add(story as u64 * 17),
            );
            // Jetty joist ends under the overhanging upper floor.
            if story == 1 {
                let jy = floor_y - 0.16;
                let n_joists = ((hx * 2.0 + jetty * 2.0) / 0.62).round().max(6.0) as usize;
                for i in 0..=n_joists {
                    let x = -(hx + jetty) + (2.0 * (hx + jetty)) * i as f32 / n_joists as f32;
                    for sz in [-1.0f32, 1.0] {
                        if sz > 0.0 {
                            rm.add_flat_box(
                                MaterialRole::Timber,
                                Vec3::new(x - 0.065, jy - 0.08, hz0 - 0.05),
                                Vec3::new(x + 0.065, jy + 0.10, hz + 0.07),
                            );
                        } else {
                            rm.add_flat_box(
                                MaterialRole::Timber,
                                Vec3::new(x - 0.065, jy - 0.08, -hz - 0.07),
                                Vec3::new(x + 0.065, jy + 0.10, -hz0 + 0.05),
                            );
                        }
                    }
                }
                let n_joists_z = ((hz * 2.0 + jetty * 2.0) / 0.62).round().max(6.0) as usize;
                for i in 0..=n_joists_z {
                    let z = -(hz + jetty) + (2.0 * (hz + jetty)) * i as f32 / n_joists_z as f32;
                    for sx in [-1.0f32, 1.0] {
                        if sx > 0.0 {
                            rm.add_flat_box(
                                MaterialRole::Timber,
                                Vec3::new(hx0 - 0.05, jy - 0.08, z - 0.065),
                                Vec3::new(hx + 0.07, jy + 0.10, z + 0.065),
                            );
                        } else {
                            rm.add_flat_box(
                                MaterialRole::Timber,
                                Vec3::new(-hx - 0.07, jy - 0.08, z - 0.065),
                                Vec3::new(-hx0 + 0.05, jy + 0.10, z + 0.065),
                            );
                        }
                    }
                }
            }
        }
    }

    // ---------------- ground floor hearth ----------------
    let inner_back_z = -hz0 + wt;
    let hearth_w = (w * 0.26).clamp(1.8, 2.35);
    let hearth_depth = (d * 0.14).clamp(0.58, 0.82);
    let firebox_w = (hearth_w * 0.58).clamp(0.95, 1.45);
    let pillar_w = ((hearth_w - firebox_w) * 0.5).max(0.22);
    let hearth_h = 1.90f32;
    let slab_top = FLOOR_SURFACE_Y + 0.16;
    let ceiling0 = FLOOR_SURFACE_Y + STORY_HEIGHT_M - 0.20;
    // Base slab, pillars, firebox back, mantel, chimney breast up to the ceiling.
    let mut hearth_box = |mn: Vec3, mx: Vec3| {
        rm.add_flat_box(MaterialRole::Stone, mn, mx);
        push_collider(&mut cols, mn, mx);
    };
    hearth_box(
        Vec3::new(-hearth_w * 0.5, WALL_BASE_Y, inner_back_z),
        Vec3::new(hearth_w * 0.5, slab_top, inner_back_z + hearth_depth),
    );
    for sx in [-1.0f32, 1.0] {
        let cx = sx * (firebox_w * 0.5 + pillar_w * 0.5);
        hearth_box(
            Vec3::new(cx - pillar_w * 0.5, slab_top, inner_back_z),
            Vec3::new(
                cx + pillar_w * 0.5,
                FLOOR_SURFACE_Y + hearth_h,
                inner_back_z + hearth_depth,
            ),
        );
    }
    hearth_box(
        Vec3::new(-firebox_w * 0.5, slab_top, inner_back_z),
        Vec3::new(firebox_w * 0.5, FLOOR_SURFACE_Y + hearth_h, inner_back_z + 0.12),
    );
    hearth_box(
        Vec3::new(-hearth_w * 0.5 - 0.06, FLOOR_SURFACE_Y + hearth_h, inner_back_z),
        Vec3::new(
            hearth_w * 0.5 + 0.06,
            FLOOR_SURFACE_Y + hearth_h + 0.26,
            inner_back_z + hearth_depth + 0.12,
        ),
    );
    hearth_box(
        Vec3::new(-hearth_w * 0.36, FLOOR_SURFACE_Y + hearth_h + 0.26, inner_back_z),
        Vec3::new(hearth_w * 0.36, ceiling0, inner_back_z + 0.44),
    );
    // Dark iron fireback plate.
    rm.add_flat_box(
        MaterialRole::Iron,
        Vec3::new(-firebox_w * 0.42, slab_top + 0.05, inner_back_z + 0.12),
        Vec3::new(firebox_w * 0.42, FLOOR_SURFACE_Y + hearth_h - 0.28, inner_back_z + 0.15),
    );
    let firebox_cz = inner_back_z + 0.12 + (hearth_depth - 0.12) * 0.52;
    let hearth_pos = Vec3::new(0.0, slab_top + 0.55, firebox_cz);

    // ---------------- doors, porch lantern, floors + staircases ----------------
    add_door_frame_and_portal(
        &mut rm,
        &mut cols,
        &mut portals,
        0.0,
        clear_door_w,
        clear_door_h,
        FLOOR_SURFACE_Y,
        hz0 - wt,
        hz0,
        foundation_depth,
    );
    let door = build_door_spec(
        clear_door_w,
        clear_door_h,
        door_hinge_x,
        door_wall_z,
        FLOOR_SURFACE_Y,
        std::f32::consts::PI,
        seed,
    );
    doors.push(door);

    // Porch lantern beside door (clamped inside the wall width).
    let porch_x = -(clear_door_w * 0.5 + 0.60).min(hx0 - 0.50);
    add_porch_lantern(&mut rm, &mut lights, porch_x, FLOOR_SURFACE_Y, hz0);

    // Compute staircase footprint for story 0 geometry.
    let stair_w = 0.98f32;
    let stair_x1 = in_x1;
    let stair_x0 = in_x1 - stair_w;
    let stair_z_start = in_z1 - 0.16f32;
    let stair_rise = STORY_HEIGHT_M;
    let n_risers = (stair_rise / 0.21).ceil() as usize;
    let stair_tread = 0.27f32;
    let stair_run = stair_tread * (n_risers - 1) as f32;
    let stair_z_end = stair_z_start - stair_run;

    // For each floor above ground build slabs with stairwell hole, ceiling beams and stairs.
    for story in 0..stories {
        let floor_y = FLOOR_SURFACE_Y + story as f32 * STORY_HEIGHT_M;
        let (hx, hz) = if story == 0 {
            (hx0, hz0)
        } else {
            (hx0 + jetty, hz0 + jetty)
        };
        let ix0 = -hx + wt;
        let ix1 = hx - wt;
        let iz0 = -hz + wt;
        let iz1 = hz - wt;
        // Upper floor slab for this story (story >= 1) with stairwell opening.
        if story > 0 {
            let hole = (
                stair_x0 - 0.04,
                stair_x1 + 0.04,
                stair_z_end - 0.03,
                stair_z_start + 0.12,
            );
            add_floor_with_hole(
                &mut rm,
                &mut cols,
                ix0,
                ix1,
                iz0,
                iz1,
                floor_y,
                STORY_HEIGHT_M * 0.0 + 0.22,
                Some(hole),
                true,
            );
            // Exposed joists under the upper floor (skipping the stairwell hole).
            let beam_y = floor_y - 0.29;
            let n = ((ix1 - ix0) / 1.05).round().max(3.0) as usize;
            for k in 0..=n {
                let x = ix0 + (ix1 - ix0) * k as f32 / n as f32;
                if x > stair_x0 - 0.06 && x < stair_x1 + 0.06 {
                    // Split joist around the stairwell opening.
                    if stair_z_end > iz0 + 0.2 {
                        rm.add_flat_box(
                            MaterialRole::Timber,
                            Vec3::new(x - 0.06, beam_y, iz0),
                            Vec3::new(x + 0.06, beam_y + 0.13, stair_z_end),
                        );
                    }
                    if stair_z_start + 0.12 < iz1 - 0.2 {
                        rm.add_flat_box(
                            MaterialRole::Timber,
                            Vec3::new(x - 0.06, beam_y, stair_z_start + 0.12),
                            Vec3::new(x + 0.06, beam_y + 0.13, iz1),
                        );
                    }
                } else {
                    rm.add_flat_box(
                        MaterialRole::Timber,
                        Vec3::new(x - 0.06, beam_y, iz0),
                        Vec3::new(x + 0.06, beam_y + 0.13, iz1),
                    );
                }
            }
        }
        // Ceiling beams under the next slab / roof for every story (decorative timber).
        if story == stories - 1 {
            let ceil_y = wall_top_y - 0.19;
            let n = ((ix1 - ix0) / 1.15).round().max(3.0) as usize;
            for k in 0..=n {
                let x = ix0 + (ix1 - ix0) * k as f32 / n as f32;
                rm.add_flat_box(
                    MaterialRole::Timber,
                    Vec3::new(x - 0.055, ceil_y, iz0),
                    Vec3::new(x + 0.055, ceil_y + 0.13, iz1),
                );
            }
        }
        // Stair connecting this story to the next.
        if story + 1 < stories {
            build_stair_run(
                &mut rm,
                &mut cols,
                &mut steps,
                stair_x0,
                stair_x1,
                stair_z_start,
                floor_y,
                story as u8,
            );
        }
    }

    // ---------------- roof, gables, chimney, rafters ----------------
    let ridge_rise = (hz_top * 0.58).clamp(1.7, 2.65);
    let ridge_y = wall_top_y + ridge_rise;
    let eave = 0.45f32;
    let z_eave = hz_top + eave;
    let slope_angle = (ridge_rise / hz_top).atan();
    let tan_a = ridge_rise / hz_top;
    let slope_len = z_eave / slope_angle.cos();
    let roof_len_x = 2.0 * (hx_top + eave);
    let thickness = 0.22f32;
    for side in [-1.0f32, 1.0] {
        let rot = if side > 0.0 {
            Mat4::from_rotation_x(slope_angle)
        } else {
            Mat4::from_rotation_x(std::f32::consts::PI - slope_angle)
        };
        let cz = side * z_eave * 0.5;
        let cy = ridge_y - z_eave * 0.5 * tan_a;
        add_box_rot(
            rm.role(MaterialRole::Roof),
            Vec3::new(0.0, cy, cz),
            Vec3::new(roof_len_x * 0.5, thickness * 0.5, slope_len * 0.5 + 0.10),
            rot,
        );
    }
    // Ridge cap.
    rm.add_flat_box(
        MaterialRole::Roof,
        Vec3::new(-roof_len_x * 0.5, ridge_y - 0.09, -0.22),
        Vec3::new(roof_len_x * 0.5, ridge_y + 0.24, 0.22),
    );
    // Ridge beam and rafters.
    rm.add_flat_box(
        MaterialRole::Timber,
        Vec3::new(-hx_top - eave - 0.08, ridge_y - 0.24, -0.10),
        Vec3::new(hx_top + eave + 0.08, ridge_y - 0.02, 0.10),
    );
    let rafter_n = ((roof_len_x) / 1.05).round().max(4.0) as usize;
    for i in 0..rafter_n {
        let x = -roof_len_x * 0.5 + roof_len_x * i as f32 / (rafter_n - 1) as f32;
        for side in [-1.0f32, 1.0] {
            let rot = if side > 0.0 {
                Mat4::from_rotation_x(slope_angle)
            } else {
                Mat4::from_rotation_x(std::f32::consts::PI - slope_angle)
            };
            let cz = side * z_eave * 0.5;
            let cy = ridge_y - z_eave * 0.5 * tan_a - 0.15;
            add_box_rot(
                rm.role(MaterialRole::Timber),
                Vec3::new(x, cy, cz),
                Vec3::new(0.06, 0.075, slope_len * 0.5),
                rot,
            );
        }
    }
    // Gable end triangles (plaster) with timber framing.
    for sx in [-1.0f32, 1.0] {
        let xo = sx * hx_top;
        let xi = sx * (hx_top - wt * 0.72);
        let (x_lo, x_hi) = (xi.min(xo), xi.max(xo));
        // Caps (both faces + underside + sloped faces) as flat-shaded triangles/quads.
        if sx > 0.0 {
            add_flat_tri(
                rm.role(MaterialRole::Plaster),
                Vec3::new(xo, wall_top_y, -hz_top),
                Vec3::new(xo, ridge_y, 0.0),
                Vec3::new(xo, wall_top_y, hz_top),
                Vec3::X,
            );
            add_flat_tri(
                rm.role(MaterialRole::Plaster),
                Vec3::new(xi, wall_top_y, -hz_top),
                Vec3::new(xi, wall_top_y, hz_top),
                Vec3::new(xi, ridge_y, 0.0),
                Vec3::NEG_X,
            );
        } else {
            add_flat_tri(
                rm.role(MaterialRole::Plaster),
                Vec3::new(xo, wall_top_y, -hz_top),
                Vec3::new(xo, wall_top_y, hz_top),
                Vec3::new(xo, ridge_y, 0.0),
                Vec3::NEG_X,
            );
            add_flat_tri(
                rm.role(MaterialRole::Plaster),
                Vec3::new(xi, wall_top_y, -hz_top),
                Vec3::new(xi, ridge_y, 0.0),
                Vec3::new(xi, wall_top_y, hz_top),
                Vec3::X,
            );
        }
        // Sloped top faces and underside closing the gable volume.
        add_flat_quad(
            rm.role(MaterialRole::Plaster),
            Vec3::new(x_lo, wall_top_y, -hz_top),
            Vec3::new(x_hi, wall_top_y, -hz_top),
            Vec3::new(x_hi, wall_top_y, hz_top),
            Vec3::new(x_lo, wall_top_y, hz_top),
            Vec3::NEG_Y,
        );
        let rise = ridge_rise;
        let n_left = Vec3::new(0.0, hz_top, -rise).normalize();
        add_flat_quad(
            rm.role(MaterialRole::Plaster),
            Vec3::new(x_lo, wall_top_y, -hz_top),
            Vec3::new(x_lo, ridge_y, 0.0),
            Vec3::new(x_hi, ridge_y, 0.0),
            Vec3::new(x_hi, wall_top_y, -hz_top),
            n_left,
        );
        let n_right = Vec3::new(0.0, hz_top, rise).normalize();
        add_flat_quad(
            rm.role(MaterialRole::Plaster),
            Vec3::new(x_lo, ridge_y, 0.0),
            Vec3::new(x_lo, wall_top_y, hz_top),
            Vec3::new(x_hi, wall_top_y, hz_top),
            Vec3::new(x_hi, ridge_y, 0.0),
            n_right,
        );
        // Gable king post and raking struts (slightly proud of the gable face).
        let gx = sx * (hx_top + 0.045);
        rm.add_flat_box(
            MaterialRole::Timber,
            Vec3::new(gx - 0.045, wall_top_y, -0.075),
            Vec3::new(gx + 0.045, ridge_y - 0.08, 0.075),
        );
        rm.add_flat_box(
            MaterialRole::Timber,
            Vec3::new(gx - 0.04, wall_top_y - 0.02, -0.06),
            Vec3::new(gx + 0.04, wall_top_y + 0.14, 0.06),
        );
        for sz in [-1.0f32, 1.0] {
            rm.merge(
                MaterialRole::Timber,
                &prims::strut_box(
                    Vec3::new(gx, wall_top_y + 0.08, sz * (hz_top - 0.35)),
                    Vec3::new(gx, ridge_y - 0.16, 0.0),
                    0.075,
                ),
                &Mat4::IDENTITY,
            );
            // Bargeboard along the roof edge.
            rm.merge(
                MaterialRole::Timber,
                &prims::strut_box(
                    Vec3::new(sx * (hx_top + eave), wall_top_y - 0.12, sz * z_eave),
                    Vec3::new(sx * (hx_top + eave), ridge_y - 0.10, 0.0),
                    0.085,
                ),
                &Mat4::IDENTITY,
            );
        }
    }
    // Chimney stack aligned over the hearth, rising through the roof.
    let chim_half_x = 0.34f32;
    let chim_half_z = 0.30f32;
    let chim_z = -hz_top * 0.52;
    let chim_top = ridge_y + 0.85;
    let chim_base = wall_top_y + 0.10;
    rm.add_flat_box(
        MaterialRole::Stone,
        Vec3::new(-chim_half_x, chim_base, chim_z - chim_half_z),
        Vec3::new(chim_half_x, chim_top, chim_z + chim_half_z),
    );
    rm.add_flat_box(
        MaterialRole::Stone,
        Vec3::new(-chim_half_x - 0.09, chim_top, chim_z - chim_half_z - 0.09),
        Vec3::new(chim_half_x + 0.09, chim_top + 0.16, chim_z + chim_half_z + 0.09),
    );
    rm.add_flat_box(
        MaterialRole::Iron,
        Vec3::new(-chim_half_x * 0.55, chim_top + 0.16, chim_z - 0.03),
        Vec3::new(chim_half_x * 0.55, chim_top + 0.50, chim_z + 0.03),
    );

    // Roof colliders: stepped slope strips.
    let roof_col_steps = 4usize;
    for side in [-1.0f32, 1.0] {
        for i in 0..roof_col_steps {
            let z_a = z_eave * i as f32 / roof_col_steps as f32;
            let z_b = z_eave * (i + 1) as f32 / roof_col_steps as f32;
            let zc = side * (z_a + z_b) * 0.5;
            let y_far = ridge_y - z_a * tan_a - 0.12;
            let y_near = ridge_y - z_b * tan_a - 0.12;
            let cy = (y_far + y_near) * 0.5;
            let half_z = (z_b - z_a) * 0.5;
            let half_y = ((y_far - y_near).abs() * 0.5).max(0.08);
            push_collider(
                &mut cols,
                Vec3::new(-hx_top - eave, cy - half_y, zc - half_z),
                Vec3::new(hx_top + eave, cy + half_y, zc + half_z),
            );
        }
    }

    // ---------------- interiors: populate every story ----------------
    let mut interior_center = Vec3::new(0.0, FLOOR_SURFACE_Y + 1.55, 0.2 * d * 0.5);
    let mut billboard_room_bounds: Vec<(f32, f32, f32, f32, f32, f32, f32)> = Vec::new();
    for story in 0..stories {
        let floor_y = FLOOR_SURFACE_Y + story as f32 * STORY_HEIGHT_M;
        let (hx, hz) = if story == 0 {
            (hx0, hz0)
        } else {
            (hx0 + jetty, hz0 + jetty)
        };
        let ix0 = -hx + wt;
        let ix1 = hx - wt;
        let iz0 = -hz + wt;
        let iz1 = hz - wt;
        let room_max_y = if story + 1 < stories {
            floor_y + STORY_HEIGHT_M - 0.26
        } else {
            wall_top_y - 0.24
        };
        let door_pos = if story == 0 {
            Vec3::new(0.0, floor_y, iz1)
        } else {
            Vec3::new(0.0, floor_y, iz1)
        };
        let st_fp = Some((
            Vec3::new(stair_x0 - 0.30, floor_y, stair_z_end - 0.45),
            Vec3::new(stair_x1 + 0.28, floor_y + STORY_HEIGHT_M, stair_z_start + 0.40),
        ));
        let ispec = RoomFurnitureSpec {
            room_min: Vec3::new(ix0, floor_y, iz0),
            room_max: Vec3::new(ix1, room_max_y, iz1),
            doorway_pos: door_pos,
            doorway_dir: Vec3::NEG_Z,
            hearth_pos: if story == 0 { Some(hearth_pos) } else { None },
            stair_footprint: st_fp,
            room_kind: story_room_kind(spec.archetype, story as u8),
            seed: seed.wrapping_add(story as u64 * 0x9E37 + 0x1234_5678),
        };
        let layout = populate_room(&ispec);
        for (role, mesh) in layout.meshes {
            rm.merge(role, &mesh, &Mat4::IDENTITY);
        }
        furn_cols.extend(layout.collider_boxes.iter().copied());
        cols.extend(layout.collider_boxes.iter().copied());
        lights.extend(layout.light_anchors.iter().copied());
        door_clear.push(doorway_clearance_box(&ispec));
        billboard_room_bounds.push((
            ix0,
            ix1,
            iz0,
            iz1,
            floor_y,
            floor_y + STORY_HEIGHT_M,
            room_max_y,
        ));
        if story == 0 {
            interior_center = Vec3::new(ix0 + 1.2, floor_y + 1.55, iz1 - 1.3);
        }
        shelter.push((
            [ix0, floor_y, iz0],
            [ix1, floor_y + STORY_HEIGHT_M, iz1],
        ));
    }
    let _ = billboard_room_bounds;
    let _ = rng;

    BuildingMeshes {
        meshes: rm.finish(),
        doors,
        stair_steps: steps,
        shelter_boxes_local: shelter,
        acoustic_portals_local: portals,
        collider_boxes_local: cols,
        light_anchors_local: lights,
        furniture_colliders_local: furn_cols,
        doorway_clearance_local: door_clear,
        story_floor_heights: floor_heights,
        interior_center_local: interior_center,
        wall_height_m: wall_top_y,
        ridge_height_m: ridge_y,
    }
}

// ================================================================================================
// WFC-driven ruined/fortified masonry towers and standalone ruined keep
// ================================================================================================

const T_AIR: u16 = 0;
const T_FLOOR: u16 = 1;
const T_WALL: u16 = 2;
const T_ARCH: u16 = 3;
const T_CORNER: u16 = 4;
const T_BATTLEMENT: u16 = 5;
const T_BROKEN: u16 = 6;
const T_PILLAR: u16 = 7;
const T_RUBBLE: u16 = 8;
const T_FLOOR_OPEN: u16 = 9;
const T_BATTLEMENT_CORNER: u16 = 10;

fn ruin_tile_set() -> Vec<WfcTileDesc> {
    let s = SocketId;
    vec![
        WfcTileDesc {
            id: T_AIR,
            name: "air",
            weight: 1.3,
            sockets: [s(0); 6],
            allow_rotations: false,
            vertical_symmetric: true,
        },
        WfcTileDesc {
            id: T_FLOOR,
            name: "floor",
            weight: 0.55,
            sockets: [s(0), s(0), s(1), s(0), s(0), s(0)],
            allow_rotations: false,
            vertical_symmetric: false,
        },
        WfcTileDesc {
            id: T_WALL,
            name: "wall",
            weight: 2.2,
            sockets: [s(1), s(1), s(1), s(1), s(0), s(0)],
            allow_rotations: true,
            vertical_symmetric: false,
        },
        WfcTileDesc {
            id: T_ARCH,
            name: "arch",
            weight: 1.4,
            sockets: [s(1), s(1), s(1), s(1), s(0), s(0)],
            allow_rotations: true,
            vertical_symmetric: false,
        },
        WfcTileDesc {
            id: T_CORNER,
            name: "corner",
            weight: 1.5,
            sockets: [s(1), s(0), s(1), s(1), s(1), s(0)],
            allow_rotations: true,
            vertical_symmetric: false,
        },
        WfcTileDesc {
            id: T_BATTLEMENT,
            name: "battlement",
            weight: 1.05,
            sockets: [s(1), s(1), s(0), s(1), s(0), s(0)],
            allow_rotations: true,
            vertical_symmetric: false,
        },
        WfcTileDesc {
            id: T_BROKEN,
            name: "broken",
            weight: 2.6,
            sockets: [s(1), s(1), s(0), s(1), s(0), s(0)],
            allow_rotations: true,
            vertical_symmetric: false,
        },
        WfcTileDesc {
            id: T_PILLAR,
            name: "pillar",
            weight: 0.35,
            sockets: [s(0), s(0), s(0), s(1), s(0), s(0)],
            allow_rotations: false,
            vertical_symmetric: true,
        },
        WfcTileDesc {
            id: T_RUBBLE,
            name: "rubble",
            weight: 0.45,
            sockets: [s(0); 6],
            allow_rotations: false,
            vertical_symmetric: true,
        },
        WfcTileDesc {
            id: T_FLOOR_OPEN,
            name: "floor_open",
            weight: 2.2,
            sockets: [s(0); 6],
            allow_rotations: false,
            vertical_symmetric: true,
        },
        WfcTileDesc {
            id: T_BATTLEMENT_CORNER,
            name: "battlement_corner",
            weight: 1.5,
            sockets: [s(1), s(0), s(0), s(1), s(1), s(0)],
            allow_rotations: true,
            vertical_symmetric: false,
        },
    ]
}

/// Pin a grid into a perimeter-walled courtyard ruin: floor/rubble at the base, air above the top,
/// continuous wall ring with arches/corners and battlement/broken top, open courtyard + columns inside.
fn pin_ruin_grid(
    solver: &mut WfcSolver3D,
    dims: [usize; 3],
) -> Result<(), crate::wfc3d::WfcError> {
    let [nx, ny, nz] = dims;
    for y in 0..ny {
        for z in 0..nz {
            for x in 0..nx {
                let on_ring = x == 0 || z == 0 || x == nx - 1 || z == nz - 1;
                let corner = (x == 0 || x == nx - 1) && (z == 0 || z == nz - 1);
                let mut allowed: Vec<u16> = Vec::new();
                if y == 0 {
                    if on_ring {
                        allowed.push(T_FLOOR);
                        allowed.push(T_RUBBLE);
                    } else {
                        allowed.push(T_FLOOR_OPEN);
                        allowed.push(T_FLOOR);
                        allowed.push(T_RUBBLE);
                    }
                } else if y == ny - 1 {
                    allowed.push(T_AIR);
                } else if on_ring {
                    if y == ny - 2 {
                        if corner {
                            allowed.push(T_BATTLEMENT_CORNER);
                        } else {
                            allowed.push(T_BATTLEMENT);
                            allowed.push(T_BROKEN);
                        }
                    } else if corner {
                        allowed.push(T_CORNER);
                    } else {
                        allowed.push(T_WALL);
                        allowed.push(T_ARCH);
                    }
                } else {
                    allowed.push(T_AIR);
                    allowed.push(T_PILLAR);
                }
                solver.pin_cell(x, y, z, &allowed)?;
            }
        }
    }
    Ok(())
}

fn cell_hash(seed: u64, x: usize, y: usize, z: usize) -> u64 {
    let mut h = seed
        ^ (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (y as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9)
        ^ (z as u64).wrapping_mul(0x94D0_49BB_1331_11EB);
    h ^= h >> 30;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94D0_49BB_1331_11EB);
    h ^ (h >> 31)
}

fn hash_f(h: u64) -> f32 {
    ((h >> 40) & 0xFFFF) as f32 / 65535.0
}

/// Output of `build_wfc_ruined_keep`: modular WFC ruined stone keep local to origin (ground at y=0).
#[derive(Clone, Debug)]
pub struct WfcRuinedKeep {
    pub meshes: BTreeMap<MaterialRole, MeshData>,
    pub collider_boxes: Vec<ColliderBox>,
    pub footprint_m: [f32; 2],
    pub height_m: f32,
    pub cell_size_m: f32,
    pub foundation_depth_m: f32,
}

fn ruinate_wall_axis(sockets: [SocketId; 6]) -> bool {
    // true => wall runs along X (stone along +/-X, open faces +/-Z).
    sockets[Dir3D::PosX.index()].0 != 0 && sockets[Dir3D::NegX.index()].0 != 0
}

fn emit_ruin_cell(
    rm: &mut RoleMeshes,
    cols: &mut Vec<ColliderBox>,
    tile_id: u16,
    rot_sockets: [SocketId; 6],
    cx: f32,
    y_base: f32,
    cz: f32,
    cs: f32,
    cy: f32,
    seed: u64,
    step: usize,
    base_layer: bool,
) {
    let thickness = 0.46f32;
    let h = cell_hash(seed, (cx * 100.0) as usize, (y_base * 100.0) as usize, (cz * 100.0) as usize);
    match tile_id {
        T_FLOOR | T_FLOOR_OPEN => {
            // Stone foundation block with a cobbled top.
            let base = if base_layer { -0.85 } else { y_base };
            let top = if base_layer { 0.26 } else { y_base + 0.26 };
            let min = Vec3::new(cx - cs * 0.5, base, cz - cs * 0.5);
            let max = Vec3::new(cx + cs * 0.5, top, cz + cs * 0.5);
            rm.add_flat_box(MaterialRole::Stone, min, max);
            push_collider(cols, min, max);
            let cob = Vec3::new(cx - cs * 0.5 + 0.03, top, cz - cs * 0.5 + 0.03);
            let cob2 = Vec3::new(cx + cs * 0.5 - 0.03, top + 0.045, cz + cs * 0.5 - 0.03);
            rm.add_flat_box(MaterialRole::Cobble, cob, cob2);
        }
        T_RUBBLE => {
            let n = 4 + (h % 3) as usize;
            for i in 0..n {
                let hh = cell_hash(seed ^ 0xABCD, i, step, (cx * 50.0) as usize + (cz * 50.0) as usize);
                let a = hash_f(hh) * std::f32::consts::TAU;
                let r = 0.15 + 0.42 * hash_f(hh.rotate_left(17));
                let sx = 0.14 + 0.20 * hash_f(hh.rotate_left(29));
                let sy = 0.10 + 0.17 * hash_f(hh.rotate_left(41));
                let px = cx + a.cos() * r;
                let pz = cz + a.sin() * r;
                let rot = Mat4::from_rotation_y(hash_f(hh.rotate_left(7)) * std::f32::consts::TAU);
                add_box_rot(
                    rm.role(MaterialRole::Stone),
                    Vec3::new(px, 0.02 + sy, pz),
                    Vec3::new(sx, sy, sx * (0.7 + 0.5 * hash_f(hh.rotate_left(53)))),
                    rot,
                );
            }
        }
        T_PILLAR => {
            let half = 0.28f32;
            let min = Vec3::new(cx - half, y_base, cz - half);
            let max = Vec3::new(cx + half, y_base + cy, cz + half);
            rm.add_flat_box(MaterialRole::Stone, min, max);
            push_collider(cols, min, max);
            let cap_min = Vec3::new(cx - half - 0.07, y_base + cy - 0.18, cz - half - 0.07);
            let cap_max = Vec3::new(cx + half + 0.07, y_base + cy, cz + half + 0.07);
            rm.add_flat_box(MaterialRole::Stone, cap_min, cap_max);
            let base_min = Vec3::new(cx - half - 0.08, y_base, cz - half - 0.08);
            let base_max = Vec3::new(cx + half + 0.08, y_base + 0.18, cz + half + 0.08);
            rm.add_flat_box(MaterialRole::Stone, base_min, base_max);
        }
        T_WALL | T_ARCH | T_BATTLEMENT | T_BROKEN => {
            let along_x = ruinate_wall_axis(rot_sockets);
            let full_h = match tile_id {
                T_BROKEN => cy * (0.34 + 0.26 * hash_f(h)),
                _ => cy,
            };
            if tile_id == T_ARCH {
                // Two piers + arched ring, opening along the wall-normal direction.
                let a = 0.40f32;
                let t = (cs * 0.5 - a).max(0.18);
                let hs = (cy - a - t).max(0.2);
                let arch_mesh = prims::arch(a, hs, t, thickness, 6);
                let rot = if along_x {
                    Mat4::IDENTITY
                } else {
                    Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2)
                };
                let xf = Mat4::from_translation(Vec3::new(cx, y_base, cz)) * rot;
                rm.merge(MaterialRole::Stone, &arch_mesh, &xf);
                // Top filler above the arch to the cell height.
                let arch_top = hs + a + t;
                if cy > arch_top + 0.02 {
                    let fill_min = if along_x {
                        Vec3::new(cx - cs * 0.5, y_base + arch_top, cz - thickness * 0.5)
                    } else {
                        Vec3::new(cx - thickness * 0.5, y_base + arch_top, cz - cs * 0.5)
                    };
                    let fill_max = if along_x {
                        Vec3::new(cx + cs * 0.5, y_base + cy, cz + thickness * 0.5)
                    } else {
                        Vec3::new(cx + thickness * 0.5, y_base + cy, cz + cs * 0.5)
                    };
                    rm.add_flat_box(MaterialRole::Stone, fill_min, fill_max);
                }
                // Colliders for the two side piers.
                let pier = cs * 0.5 - a;
                if along_x {
                    for sd in [-1.0f32, 1.0] {
                        let cxy = cx + sd * (a + pier * 0.5);
                        push_collider(
                            cols,
                            Vec3::new(cxy - pier * 0.5, y_base, cz - thickness * 0.5),
                            Vec3::new(cxy + pier * 0.5, y_base + cy, cz + thickness * 0.5),
                        );
                    }
                } else {
                    for sd in [-1.0f32, 1.0] {
                        let czz = cz + sd * (a + pier * 0.5);
                        push_collider(
                            cols,
                            Vec3::new(cx - thickness * 0.5, y_base, czz - pier * 0.5),
                            Vec3::new(cx + thickness * 0.5, y_base + cy, czz + pier * 0.5),
                        );
                    }
                }
                // Header above the opening for physics.
                let header_min = if along_x {
                    Vec3::new(cx - cs * 0.5, y_base + hs, cz - thickness * 0.5)
                } else {
                    Vec3::new(cx - thickness * 0.5, y_base + hs, cz - cs * 0.5)
                };
                let header_max = if along_x {
                    Vec3::new(cx + cs * 0.5, y_base + cy, cz + thickness * 0.5)
                } else {
                    Vec3::new(cx + thickness * 0.5, y_base + cy, cz + cs * 0.5)
                };
                push_collider(cols, header_min, header_max);
                // A few radial voussoir accent blocks proud of the wall face.
                for k in 0..5 {
                    let ang = std::f32::consts::PI * (k as f32 + 0.5) / 5.0;
                    let rr = a + t * 0.5;
                    let lx = rr * ang.cos();
                    let ly = hs + rr * ang.sin();
                    if along_x {
                        add_box_rot(
                            rm.role(MaterialRole::Stone),
                            Vec3::new(cx + lx, y_base + ly, cz),
                            Vec3::new(0.10, 0.13, thickness * 0.5 + 0.035),
                            Mat4::from_rotation_z(ang - std::f32::consts::FRAC_PI_2),
                        );
                    } else {
                        add_box_rot(
                            rm.role(MaterialRole::Stone),
                            Vec3::new(cx, y_base + ly, cz + lx),
                            Vec3::new(thickness * 0.5 + 0.035, 0.13, 0.10),
                            Mat4::from_rotation_z(ang - std::f32::consts::FRAC_PI_2),
                        );
                    }
                }
            } else if tile_id == T_BATTLEMENT {
                let body_h = (cy - 0.34).max(0.3);
                let min = if along_x {
                    Vec3::new(cx - cs * 0.5, y_base, cz - thickness * 0.5)
                } else {
                    Vec3::new(cx - thickness * 0.5, y_base, cz - cs * 0.5)
                };
                let max = if along_x {
                    Vec3::new(cx + cs * 0.5, y_base + body_h, cz + thickness * 0.5)
                } else {
                    Vec3::new(cx + thickness * 0.5, y_base + body_h, cz + cs * 0.5)
                };
                rm.add_flat_box(MaterialRole::Stone, min, max);
                push_collider(cols, min, max);
                let merlon_n = 3usize;
                let merlon_w = 0.30f32;
                for m in 0..merlon_n {
                    let off = (m as f32 - (merlon_n as f32 - 1.0) * 0.5) * 0.43;
                    let (mn, mx) = if along_x {
                        (
                            Vec3::new(cx + off - merlon_w * 0.5, y_base + body_h, cz - thickness * 0.5),
                            Vec3::new(cx + off + merlon_w * 0.5, y_base + cy, cz + thickness * 0.5),
                        )
                    } else {
                        (
                            Vec3::new(cx - thickness * 0.5, y_base + body_h, cz + off - merlon_w * 0.5),
                            Vec3::new(cx + thickness * 0.5, y_base + cy, cz + off + merlon_w * 0.5),
                        )
                    };
                    rm.add_flat_box(MaterialRole::Stone, mn, mx);
                }
            } else {
                // Wall or jagged broken wall with chipped chunks on top.
                let (min, max) = if along_x {
                    (
                        Vec3::new(cx - cs * 0.5, y_base, cz - thickness * 0.5),
                        Vec3::new(cx + cs * 0.5, y_base + full_h, cz + thickness * 0.5),
                    )
                } else {
                    (
                        Vec3::new(cx - thickness * 0.5, y_base, cz - cs * 0.5),
                        Vec3::new(cx + thickness * 0.5, y_base + full_h, cz + cs * 0.5),
                    )
                };
                rm.add_flat_box(MaterialRole::Stone, min, max);
                push_collider(cols, min, max);
                if tile_id == T_BROKEN {
                    // Jagged stepped blocks along the break line.
                    let chunks = 3usize;
                    for c in 0..chunks {
                        let hh = cell_hash(seed ^ 0x777, c, step, (cx * 33.0) as usize + (cz * 33.0) as usize);
                        let extra = 0.10 + 0.22 * hash_f(hh);
                        let off = (c as f32 - 1.0) * cs * 0.30;
                        let (cmn, cmx) = if along_x {
                            (
                                Vec3::new(cx + off - cs * 0.16, y_base + full_h - 0.03, cz - thickness * 0.42),
                                Vec3::new(cx + off + cs * 0.16, y_base + full_h + extra, cz + thickness * 0.42),
                            )
                        } else {
                            (
                                Vec3::new(cx - thickness * 0.42, y_base + full_h - 0.03, cz + off - cs * 0.16),
                                Vec3::new(cx + thickness * 0.42, y_base + full_h + extra, cz + off + cs * 0.16),
                            )
                        };
                        rm.add_flat_box(MaterialRole::Stone, cmn, cmx);
                    }
                } else if tile_id == T_WALL {
                    // Occasional proud quoin/ashlar blocks for silhouette break-up.
                    for q in 0..2usize {
                        let hh = cell_hash(seed ^ 0x999, q, step, (cx * 41.0) as usize + (cz * 41.0) as usize);
                        if hash_f(hh) > 0.55 {
                            let off = (hash_f(hh.rotate_left(9)) - 0.5) * cs * 0.5;
                            let y = y_base + cy * (0.2 + 0.55 * hash_f(hh.rotate_left(21)));
                            let (bmin, bmax) = if along_x {
                                (
                                    Vec3::new(cx + off - 0.20, y, cz - thickness * 0.5 - 0.045),
                                    Vec3::new(cx + off + 0.20, y + 0.22, cz + thickness * 0.5 + 0.045),
                                )
                            } else {
                                (
                                    Vec3::new(cx - thickness * 0.5 - 0.045, y, cz + off - 0.20),
                                    Vec3::new(cx + thickness * 0.5 + 0.045, y + 0.22, cz + off + 0.20),
                                )
                            };
                            rm.add_flat_box(MaterialRole::Stone, bmin, bmax);
                        }
                    }
                }
            }
        }
        T_BATTLEMENT_CORNER => {
            // Corner battlement: lower corner body plus a merlon block on each connected arm.
            let half = thickness * 0.5;
            let body_top = y_base + (cy - 0.34).max(0.3);
            let arms = [
                (Dir3D::PosX, 1.0f32, 0.0f32),
                (Dir3D::NegX, -1.0f32, 0.0f32),
                (Dir3D::PosZ, 0.0f32, 1.0f32),
                (Dir3D::NegZ, 0.0f32, -1.0f32),
            ];
            for (d, sx, sz) in arms {
                if rot_sockets[d.index()].0 == 0 {
                    continue;
                }
                let (mn, mx) = if sx != 0.0 {
                    let x0 = if sx > 0.0 { cx } else { cx - cs * 0.5 };
                    let x1 = if sx > 0.0 { cx + cs * 0.5 } else { cx };
                    (
                        Vec3::new(x0, y_base, cz - half),
                        Vec3::new(x1, body_top, cz + half),
                    )
                } else {
                    let z0 = if sz > 0.0 { cz } else { cz - cs * 0.5 };
                    let z1 = if sz > 0.0 { cz + cs * 0.5 } else { cz };
                    (
                        Vec3::new(cx - half, y_base, z0),
                        Vec3::new(cx + half, body_top, z1),
                    )
                };
                rm.add_flat_box(MaterialRole::Stone, mn, mx);
                push_collider(cols, mn, mx);
                let (m2n, m2x) = if sx != 0.0 {
                    let x_lo = cx + sx * 0.20;
                    let x_hi = x_lo + sx * 0.30;
                    (
                        Vec3::new(x_lo.min(x_hi), body_top, cz - half),
                        Vec3::new(x_lo.max(x_hi), y_base + cy, cz + half),
                    )
                } else {
                    let z_lo = cz + sz * 0.20;
                    let z_hi = z_lo + sz * 0.30;
                    (
                        Vec3::new(cx - half, body_top, z_lo.min(z_hi)),
                        Vec3::new(cx + half, y_base + cy, z_lo.max(z_hi)),
                    )
                };
                rm.add_flat_box(MaterialRole::Stone, m2n, m2x);
            }
            rm.add_flat_box(
                MaterialRole::Stone,
                Vec3::new(cx - half, y_base, cz - half),
                Vec3::new(cx + half, body_top, cz + half),
            );
        }
        T_CORNER => {
            // Arms from the cell centre to each neighbouring stone socket.
            let half = thickness * 0.5;
            let arms = [
                (Dir3D::PosX, 1.0f32, 0.0f32),
                (Dir3D::NegX, -1.0f32, 0.0f32),
                (Dir3D::PosZ, 0.0f32, 1.0f32),
                (Dir3D::NegZ, 0.0f32, -1.0f32),
            ];
            let mut connected = 0usize;
            for (d, sx, sz) in arms {
                if rot_sockets[d.index()].0 == 0 {
                    continue;
                }
                connected += 1;
                let (mn, mx) = if sx != 0.0 {
                    let x0 = if sx > 0.0 { cx } else { cx - cs * 0.5 };
                    let x1 = if sx > 0.0 { cx + cs * 0.5 } else { cx };
                    (
                        Vec3::new(x0, y_base, cz - half),
                        Vec3::new(x1, y_base + cy, cz + half),
                    )
                } else {
                    let z0 = if sz > 0.0 { cz } else { cz - cs * 0.5 };
                    let z1 = if sz > 0.0 { cz + cs * 0.5 } else { cz };
                    (
                        Vec3::new(cx - half, y_base, z0),
                        Vec3::new(cx + half, y_base + cy, z1),
                    )
                };
                rm.add_flat_box(MaterialRole::Stone, mn, mx);
                push_collider(cols, mn, mx);
            }
            if connected == 0 {
                rm.add_flat_box(
                    MaterialRole::Stone,
                    Vec3::new(cx - half, y_base, cz - half),
                    Vec3::new(cx + half, y_base + cy, cz + half),
                );
            }
        }
        _ => {}
    }
}

/// Generate a 3D WFC modular ruined stone keep / watchtower compound (arches, battlements,
/// broken walls, courtyard pillars & rubble). Deterministic from `seed`.
pub fn build_wfc_ruined_keep(seed: u64) -> WfcRuinedKeep {
    let dims = [9usize, 6usize, 9usize];
    let tiles = ruin_tile_set();
    let mut rm = RoleMeshes::new();
    let mut cols: Vec<ColliderBox> = Vec::new();
    let cs = 1.45f32;
    let cy = 1.35f32;
    let footprint = [cs * dims[0] as f32, cs * dims[2] as f32];
    let height;
    let solved = WfcSolver3D::new(
        &tiles,
        WfcGridConfig {
            dims,
            seed,
            max_backtracks: 8000,
        },
    )
    .and_then(|mut solver| {
        pin_ruin_grid(&mut solver, dims)?;
        solver.solve()
    });
    if let Ok(sol) = solved {
        height = 0.30 + (dims[1] as f32 - 1.0) * cy;
        let x0 = -footprint[0] * 0.5;
        let z0 = -footprint[1] * 0.5;
        for y in 0..dims[1] {
            for z in 0..dims[2] {
                for x in 0..dims[0] {
                    let mut v = sol.cells[x + dims[0] * (z + dims[2] * y)];
                    let on_ring = x == 0 || z == 0 || x == dims[0] - 1 || z == dims[2] - 1;
                    if y == dims[1] - 2 && on_ring && v.tile_id == T_BATTLEMENT {
                        let h = cell_hash(seed ^ 0xB40C, x, y, z);
                        if (h % 100) < 38 {
                            v.tile_id = T_BROKEN;
                        }
                    }
                    let tile = tiles.iter().find(|t| t.id == v.tile_id).copied().unwrap();
                    let socks = rotate_sockets(tile.sockets, v.rot_y);
                    let cx = x0 + (x as f32 + 0.5) * cs;
                    let cz = z0 + (z as f32 + 0.5) * cs;
                    do_emit_keep_cell(
                        &mut rm,
                        &mut cols,
                        &v,
                        socks,
                        cx,
                        y,
                        cz,
                        cs,
                        cy,
                        seed,
                        y == 0,
                    );
                }
            }
        }
        // Extra scattered rubble chunks near the courtyard edges.
        for i in 0..14u32 {
            let h = cell_hash(seed, i as usize, 11, 7);
            let ang = hash_f(h) * std::f32::consts::TAU;
            let rr = footprint[0] * (0.16 + 0.24 * hash_f(h.rotate_left(17)));
            let px = ang.cos() * rr;
            let pz = ang.sin() * rr;
            let s = 0.16 + 0.20 * hash_f(h.rotate_left(31));
            add_box_rot(
                rm.role(MaterialRole::Stone),
                Vec3::new(px, 0.30 + s * 0.7, pz),
                Vec3::new(s * 1.3, s * 0.7, s),
                Mat4::from_rotation_y(hash_f(h.rotate_left(43)) * std::f32::consts::TAU),
            );
        }
    } else {
        // Extremely defensive fallback: a ring of broken walls so the output is never empty.
        let x0 = -footprint[0] * 0.5;
        let z0 = -footprint[1] * 0.5;
        for z in 0..dims[2] {
            for x in 0..dims[0] {
                let on_ring = x == 0 || z == 0 || x == dims[0] - 1 || z == dims[2] - 1;
                let cx = x0 + (x as f32 + 0.5) * cs;
                let cz = z0 + (z as f32 + 0.5) * cs;
                let base = Vec3::new(cx, 0.30, cz);
                rm.add_flat_box(
                    MaterialRole::Cobble,
                    Vec3::new(base.x - cs * 0.47, 0.26, base.z - cs * 0.47),
                    Vec3::new(base.x + cs * 0.47, 0.30, base.z + cs * 0.47),
                );
                if on_ring && (x + z) % 5 != 0 {
                    rm.add_flat_box(
                        MaterialRole::Stone,
                        Vec3::new(cx - cs * 0.5, 0.30, cz - 0.23),
                        Vec3::new(cx + cs * 0.5, 0.30 + cy * 1.7, cz + 0.23),
                    );
                }
            }
        }
        height = 0.30 + cy * 2.0;
    }
    WfcRuinedKeep {
        meshes: rm.finish(),
        collider_boxes: cols,
        footprint_m: footprint,
        height_m: height,
        cell_size_m: cs,
        foundation_depth_m: 0.85,
    }
}

#[allow(clippy::too_many_arguments)]
fn do_emit_keep_cell(
    rm: &mut RoleMeshes,
    cols: &mut Vec<ColliderBox>,
    v: &crate::wfc3d::TileVariant,
    socks: [SocketId; 6],
    cx: f32,
    y: usize,
    cz: f32,
    cs: f32,
    cy: f32,
    seed: u64,
    base_layer: bool,
) {
    let y_base = if y == 0 { 0.0 } else { 0.30 + (y as f32 - 1.0) * cy };
    emit_ruin_cell(
        rm,
        cols,
        v.tile_id,
        socks,
        cx,
        y_base,
        cz,
        cs,
        cy,
        seed,
        y,
        base_layer,
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PanelKind {
    Solid,
    Arch,
    Broken,
    Battlement,
    Open,
}

fn panel_from_tile(tile_id: u16) -> PanelKind {
    match tile_id {
        T_ARCH => PanelKind::Arch,
        T_BROKEN => PanelKind::Broken,
        T_BATTLEMENT => PanelKind::Battlement,
        T_AIR => PanelKind::Open,
        _ => PanelKind::Solid,
    }
}

/// WFC plan for a rectangular tower: per layer, per side (0=+X, 1=-X, 2=+Z, 3=-Z) a panel kind.
fn solve_tower_plan(seed: u64, layers: usize) -> Vec<[PanelKind; 4]> {
    let dims = [4usize, layers.clamp(3, 5), 4usize];
    let tiles = ruin_tile_set();
    let mut plan = vec![[PanelKind::Solid; 4]; dims[1]];
    let solved = WfcSolver3D::new(
        &tiles,
        WfcGridConfig {
            dims,
            seed: seed ^ 0x70E5,
            max_backtracks: 4000,
        },
    )
    .and_then(|mut solver| {
        pin_ruin_grid(&mut solver, dims)?;
        solver.solve()
    });
    if let Ok(sol) = solved {
        for y in 0..dims[1] {
            let get = |x: usize, z: usize| -> u16 { sol.cells[x + dims[0] * (z + dims[2] * y)].tile_id };
            plan[y][0] = panel_from_tile(get(dims[0] - 1, 1));
            plan[y][1] = panel_from_tile(get(0, 1));
            plan[y][2] = panel_from_tile(get(1, dims[2] - 1));
            plan[y][3] = panel_from_tile(get(1, 0));
        }
    } else {
        for (y, row) in plan.iter_mut().enumerate() {
            let h = cell_hash(seed, y, 0, 0);
            row[0] = if hash_f(h) > 0.7 { PanelKind::Broken } else { PanelKind::Solid };
        }
    }
    plan
}

/// Build a Watchtower (fortified, crenellated stone tower) or RuinedTower (WFC-broken shell),
/// both with a hinged ground-floor door, walkable timber stairs between floors and interior metadata.
fn build_tower(spec: &BuildingSpec, ruined: bool) -> BuildingMeshes {
    let w = spec.footprint_m[0].max(5.6);
    let d = spec.footprint_m[1].max(5.6);
    let wt = spec.wall_thickness_m.clamp(0.40, 0.80);
    let stories = spec.stories.clamp(1, 3) as usize;
    let foundation_depth = spec.foundation_depth_m.max(0.40);
    let seed = spec.seed;
    let hx = w * 0.5;
    let hz = d * 0.5;
    let mut rm = RoleMeshes::new();
    let mut cols: Vec<ColliderBox> = Vec::new();
    let mut portals: Vec<PortalSpec> = Vec::new();
    let mut lights: Vec<LightAnchor> = Vec::new();
    let mut doors: Vec<DoorSpec> = Vec::new();
    let mut steps: Vec<StairStepInfo> = Vec::new();
    let mut shelter: Vec<([f32; 3], [f32; 3])> = Vec::new();
    let mut furn_cols: Vec<ColliderBox> = Vec::new();
    let mut door_clear: Vec<ColliderBox> = Vec::new();
    let mut floor_heights: Vec<f32> = Vec::new();

    let plan = solve_tower_plan(seed, stories + 1);
    let wall_top_y = FLOOR_SURFACE_Y + stories as f32 * STORY_HEIGHT_M;

    // Foundation plinth (grounded skirt).
    rm.add_flat_box(
        MaterialRole::Stone,
        Vec3::new(-hx - 0.14, -foundation_depth, -hz - 0.14),
        Vec3::new(hx + 0.14, WALL_BASE_Y, hz + 0.14),
    );
    push_collider(
        &mut cols,
        Vec3::new(-hx - 0.14, -foundation_depth, -hz - 0.14),
        Vec3::new(hx + 0.14, WALL_BASE_Y, hz + 0.14),
    );
    let in_x0 = -hx + wt;
    let in_x1 = hx - wt;
    let in_z0 = -hz + wt;
    let in_z1 = hz - wt;
    add_floor_with_hole(
        &mut rm,
        &mut cols,
        in_x0,
        in_x1,
        in_z0,
        in_z1,
        FLOOR_SURFACE_Y,
        FLOOR_THICKNESS,
        None,
        true,
    );

    let clear_door_w = 1.15f32;
    let clear_door_h = 2.10f32;
    let door_jamb = 0.09f32;
    let door_lintel = 0.16f32;
    let door_wall_z = hz - wt * 0.5;

    // Determine wall heights per side (ruined towers break down selectively according to WFC plan).
    let mut side_top = [wall_top_y; 4];
    if ruined {
        for side in 0..4 {
            // Front (+Z) ground story always stands with the doorway.
            let mut top = wall_top_y;
            for story in 0..stories {
                let layer = (story + 1).min(plan.len() - 1);
                let kind = plan[layer][side];
                let fy = FLOOR_SURFACE_Y + story as f32 * STORY_HEIGHT_M;
                if side == 2 && story == 0 {
                    continue;
                }
                match kind {
                    PanelKind::Open => {
                        top = fy;
                        break;
                    }
                    PanelKind::Broken => {
                        top = fy + STORY_HEIGHT_M * 0.55;
                        break;
                    }
                    _ => {}
                }
                if story + 1 == stories {
                    // Top story of a ruin is always partially broken.
                    let h = cell_hash(seed, side, 9, 3);
                    top = fy + STORY_HEIGHT_M * (0.58 + 0.32 * hash_f(h));
                }
            }
            side_top[side] = top.max(WALL_BASE_Y + 0.5);
        }
    }

    for story in 0..stories {
        let floor_y = FLOOR_SURFACE_Y + story as f32 * STORY_HEIGHT_M;
        let y1 = floor_y + STORY_HEIGHT_M;
        floor_heights.push(floor_y);
        let layer = (story + 1).min(plan.len() - 1);
        let slit_w = 0.34f32;
        let slit_h = 0.86f32;
        let arch_w = 0.78f32;
        let arch_h = 1.05f32;
        let sill = floor_y + 0.98;

        // Helper to make wall openings for a side.
        let mut side_ops = [Vec::<Opening>::new(), Vec::new(), Vec::new(), Vec::new()];
        for side in 0..4 {
            if ruined && side_top[side] <= floor_y + 0.05 {
                continue;
            }
            let is_front = side == 2;
            if is_front && story == 0 {
                side_ops[2].push(Opening {
                    u0: -clear_door_w * 0.5 - door_jamb,
                    u1: clear_door_w * 0.5 + door_jamb,
                    v0: FLOOR_SURFACE_Y,
                    v1: FLOOR_SURFACE_Y + clear_door_h + door_lintel,
                });
                continue;
            }
            let kind = plan[layer][side];
            let half_len = if side < 2 { hz } else { hx };
            if half_len < 1.2 {
                continue;
            }
            let (ww, wh) = match kind {
                PanelKind::Arch => (arch_w, arch_h),
                _ => (slit_w, slit_h),
            };
            let top_limit = if ruined { side_top[side] } else { y1 };
            if sill + wh + 0.28 < top_limit && half_len > ww * 0.5 + 0.45 {
                side_ops[side].push(Opening {
                    u0: -ww * 0.5,
                    u1: ww * 0.5,
                    v0: sill.min(top_limit - wh - 0.25),
                    v1: (sill + wh).min(top_limit - 0.20),
                });
            }
        }
        // Build each side up to its (possibly broken) top height.
        for side in 0..4 {
            let top = if ruined {
                side_top[side].clamp(WALL_BASE_Y, wall_top_y)
            } else {
                y1
            };
            if top <= floor_y + 0.02 && story > 0 {
                continue;
            }
            if ruined && top <= floor_y + 0.02 {
                continue;
            }
            let y0 = if story == 0 { WALL_BASE_Y } else { floor_y };
            let build_top = if ruined && side_top[side] <= y1 {
                side_top[side]
            } else {
                y1
            };
            if build_top <= y0 + 0.05 {
                continue;
            }
            let ops = &side_ops[side];
            match side {
                0 => wall_z(&mut rm, &mut cols, MaterialRole::Stone, hx - wt, hx, -hz, hz, y0, build_top, ops),
                1 => wall_z(&mut rm, &mut cols, MaterialRole::Stone, -hx, -hx + wt, -hz, hz, y0, build_top, ops),
                2 => wall_x(&mut rm, &mut cols, MaterialRole::Stone, -hx, hx, hz - wt, hz, y0, build_top, ops),
                _ => wall_x(&mut rm, &mut cols, MaterialRole::Stone, -hx, hx, -hz, -hz + wt, y0, build_top, ops),
            }
            if ruined && build_top < y1 - 0.05 {
                // Jagged stone break along the top of the broken wall.
                let n = 4usize;
                for i in 0..n {
                    let h = cell_hash(seed ^ 0xBEEF, side, story, i);
                    let extra = 0.12 + 0.34 * hash_f(h);
                    let along = -1.0 + 2.0 * (i as f32 + 0.5) / n as f32;
                    let (mn, mx) = match side {
                        0 | 1 => {
                            let xc = if side == 0 { hx - wt * 0.5 } else { -hx + wt * 0.5 };
                            let zc = along * (hz - 0.22);
                            (
                                Vec3::new(xc - wt * 0.52, build_top - 0.04, zc - hz * 0.11),
                                Vec3::new(xc + wt * 0.52, build_top + extra, zc + hz * 0.11),
                            )
                        }
                        _ => {
                            let zc = if side == 2 { hz - wt * 0.5 } else { -hz + wt * 0.5 };
                            let xc = along * (hx - 0.22);
                            (
                                Vec3::new(xc - hx * 0.11, build_top - 0.04, zc - wt * 0.52),
                                Vec3::new(xc + hx * 0.11, build_top + extra, zc + wt * 0.52),
                            )
                        }
                    };
                    rm.add_flat_box(MaterialRole::Stone, mn, mx);
                }
            }
        }
        // Window frames + portals.
        for side in 0..4 {
            if story == 0 && side == 2 {
                // Doorway opening handled separately.
            }
            for o in &side_ops[side] {
                if side == 2 && story == 0 && (o.v0 - FLOOR_SURFACE_Y).abs() < 1e-3 {
                    continue;
                }
                match side {
                    0 => portals.push(window_frame_z(
                        &mut rm,
                        &mut cols,
                        (o.u0 + o.u1) * 0.5,
                        o.u1 - o.u0,
                        o.v0,
                        o.v1,
                        hx - wt,
                        hx,
                        1.0,
                    )),
                    1 => portals.push(window_frame_z(
                        &mut rm,
                        &mut cols,
                        (o.u0 + o.u1) * 0.5,
                        o.u1 - o.u0,
                        o.v0,
                        o.v1,
                        -hx,
                        -hx + wt,
                        -1.0,
                    )),
                    2 => portals.push(window_frame_x(
                        &mut rm,
                        &mut cols,
                        (o.u0 + o.u1) * 0.5,
                        o.u1 - o.u0,
                        o.v0,
                        o.v1,
                        hz - wt,
                        hz,
                        1.0,
                    )),
                    _ => portals.push(window_frame_x(
                        &mut rm,
                        &mut cols,
                        (o.u0 + o.u1) * 0.5,
                        o.u1 - o.u0,
                        o.v0,
                        o.v1,
                        -hz,
                        -hz + wt,
                        -1.0,
                    )),
                }
            }
        }
        // Stone string course / plinth band around the tower between stories.
        if story > 0 {
            let band_y = floor_y - 0.16;
            for sz in [-1.0f32, 1.0] {
                rm.add_flat_box(
                    MaterialRole::Stone,
                    Vec3::new(-hx - 0.06, band_y, sz * hz - 0.05),
                    Vec3::new(hx + 0.06, band_y + 0.22, sz * hz + 0.05),
                );
            }
            for sx in [-1.0f32, 1.0] {
                rm.add_flat_box(
                    MaterialRole::Stone,
                    Vec3::new(sx * hx - 0.05, band_y, -hz - 0.06),
                    Vec3::new(sx * hx + 0.05, band_y + 0.22, hz + 0.06),
                );
            }
        }
    }

    // Hinged door + portal + porch lantern.
    doors.push(build_door_spec(
        clear_door_w,
        clear_door_h,
        clear_door_w * 0.5 - 0.016,
        door_wall_z,
        FLOOR_SURFACE_Y,
        std::f32::consts::PI,
        seed,
    ));
    add_door_frame_and_portal(
        &mut rm,
        &mut cols,
        &mut portals,
        0.0,
        clear_door_w,
        clear_door_h,
        FLOOR_SURFACE_Y,
        hz - wt,
        hz,
        foundation_depth,
    );
    let porch_x = -(clear_door_w * 0.5 + 0.58).min(hx - 0.5);
    add_porch_lantern(&mut rm, &mut lights, porch_x, FLOOR_SURFACE_Y, hz);

    // Interior staircase + upper floors.
    let stair_w = 0.95f32;
    let stair_x1 = in_x1;
    let stair_x0 = in_x1 - stair_w;
    let stair_z_start = in_z1 - 0.16f32;
    let n_risers = (STORY_HEIGHT_M / 0.21).ceil() as usize;
    let stair_tread = 0.27f32;
    let stair_run = stair_tread * (n_risers - 1) as f32;
    let stair_z_end = stair_z_start - stair_run;
    let stair_x0 = stair_x0.min(in_x1 - 0.94f32).max(in_x0 + 0.6);
    for story in 1..stories {
        let floor_y = FLOOR_SURFACE_Y + story as f32 * STORY_HEIGHT_M;
        if ruined && story > 1 {
            // Upper floors partly collapsed: still add a slab strip around the stairwell.
        }
        let hole = (
            stair_x0 - 0.04,
            stair_x1 + 0.04,
            stair_z_end - 0.03,
            stair_z_start + 0.12,
        );
        add_floor_with_hole(
            &mut rm,
            &mut cols,
            in_x0,
            in_x1,
            in_z0,
            in_z1,
            floor_y,
            0.22,
            Some(hole),
            true,
        );
    }
    for story in 0..stories.saturating_sub(1) {
        let floor_y = FLOOR_SURFACE_Y + story as f32 * STORY_HEIGHT_M;
        build_stair_run(
            &mut rm,
            &mut cols,
            &mut steps,
            stair_x0,
            stair_x1,
            stair_z_start,
            floor_y,
            story as u8,
        );
    }

    // Roof: flat crenellated stone deck for Watchtower; open broken top for RuinedTower.
    if !ruined {
        let deck_y = wall_top_y;
        // Close the top with a stone roof slab.
        rm.add_flat_box(
            MaterialRole::Stone,
            Vec3::new(-hx - 0.08, deck_y - 0.24, -hz - 0.08),
            Vec3::new(hx + 0.08, deck_y, hz + 0.08),
        );
        push_collider(
            &mut cols,
            Vec3::new(-hx - 0.08, deck_y - 0.24, -hz - 0.08),
            Vec3::new(hx + 0.08, deck_y, hz + 0.08),
        );
        // Parapet wall with crenellations around the perimeter.
        let par_h = 0.85f32;
        // WFC top-layer panel kinds choose battlement/merlon pattern per side.
        let top_layer = plan.len() - 1;
        for side in 0..4 {
            let kind = plan[top_layer][side];
            let merlons = match kind {
                PanelKind::Arch => 4usize,
                PanelKind::Battlement => 4,
                PanelKind::Broken => 3,
                PanelKind::Open => 2,
                PanelKind::Solid => 3,
            };
            let (mn, mx) = match side {
                0 => (
                    Vec3::new(hx - 0.36, deck_y, -hz + 0.10),
                    Vec3::new(hx, deck_y + par_h * 0.62, hz - 0.10),
                ),
                1 => (
                    Vec3::new(-hx, deck_y, -hz + 0.10),
                    Vec3::new(-hx + 0.36, deck_y + par_h * 0.62, hz - 0.10),
                ),
                2 => (
                    Vec3::new(-hx + 0.10, deck_y, hz - 0.36),
                    Vec3::new(hx - 0.10, deck_y + par_h * 0.62, hz),
                ),
                _ => (
                    Vec3::new(-hx + 0.10, deck_y, -hz),
                    Vec3::new(hx - 0.10, deck_y + par_h * 0.62, -hz + 0.36),
                ),
            };
            rm.add_flat_box(MaterialRole::Stone, mn, mx);
            push_collider(&mut cols, mn, mx);
            let span = if side < 2 { hz * 2.0 - 0.5 } else { hx * 2.0 - 0.5 };
            for m in 0..merlons {
                let t = if merlons == 1 {
                    0.5
                } else {
                    m as f32 / (merlons - 1) as f32
                };
                let off = (t - 0.5) * span;
                let mw = (span / merlons as f32) * 0.55;
                let (mmn, mmx) = match side {
                    0 => (
                        Vec3::new(hx - 0.34, deck_y + par_h * 0.62, off - mw * 0.5),
                        Vec3::new(hx, deck_y + par_h, off + mw * 0.5),
                    ),
                    1 => (
                        Vec3::new(-hx, deck_y + par_h * 0.62, off - mw * 0.5),
                        Vec3::new(-hx + 0.34, deck_y + par_h, off + mw * 0.5),
                    ),
                    2 => (
                        Vec3::new(off - mw * 0.5, deck_y + par_h * 0.62, hz - 0.34),
                        Vec3::new(off + mw * 0.5, deck_y + par_h, hz),
                    ),
                    _ => (
                        Vec3::new(off - mw * 0.5, deck_y + par_h * 0.62, -hz),
                        Vec3::new(off + mw * 0.5, deck_y + par_h, -hz + 0.34),
                    ),
                };
                rm.add_flat_box(MaterialRole::Stone, mmn, mmx);
            }
        }
        // Corner turret caps.
        for sx in [-1.0f32, 1.0] {
            for sz in [-1.0f32, 1.0] {
                rm.add_flat_box(
                    MaterialRole::Stone,
                    Vec3::new(sx * hx - 0.36, deck_y, sz * hz - 0.36),
                    Vec3::new(sx * hx + 0.36, deck_y + par_h + 0.15, sz * hz + 0.36),
                );
            }
        }
    } else {
        // Broken top battlements: a couple of surviving merlon chunks per top wall.
        for side in 0..4 {
            let top = side_top[side];
            if top < FLOOR_SURFACE_Y + 0.8 {
                continue;
            }
            for k in 0..2usize {
                let h = cell_hash(seed ^ 0xF00D, side, 3, k);
                let along = (hash_f(h) - 0.5) * 1.4;
                let (mn, mx) = match side {
                    0 | 1 => {
                        let xc = if side == 0 { hx - wt * 0.5 } else { -hx + wt * 0.5 };
                        let zc = along;
                        (
                            Vec3::new(xc - wt * 0.5, top, zc - 0.25),
                            Vec3::new(xc + wt * 0.5, top + 0.42, zc + 0.25),
                        )
                    }
                    _ => {
                        let zc = if side == 2 { hz - wt * 0.5 } else { -hz + wt * 0.5 };
                        let xc = along;
                        (
                            Vec3::new(xc - 0.25, top, zc - wt * 0.5),
                            Vec3::new(xc + 0.25, top + 0.42, zc + wt * 0.5),
                        )
                    }
                };
                rm.add_flat_box(MaterialRole::Stone, mn, mx);
            }
        }
        // Rubble scatter at the ruined tower base.
        for i in 0..16u32 {
            let h = cell_hash(seed ^ 0xA1B2, i as usize, 5, 9);
            let ang = hash_f(h) * std::f32::consts::TAU;
            let r = (hx + 0.5) + hash_f(h.rotate_left(19)) * 1.6;
            let px = ang.cos() * r;
            let pz = ang.sin() * r;
            let s = 0.16 + 0.22 * hash_f(h.rotate_left(33));
            add_box_rot(
                rm.role(MaterialRole::Stone),
                Vec3::new(px, 0.02 + s * 0.6, pz),
                Vec3::new(s * 1.4, s * 0.7, s),
                Mat4::from_rotation_y(hash_f(h.rotate_left(47)) * std::f32::consts::TAU),
            );
        }
    }

    // Interiors for each story.
    let mut interior_center = Vec3::new(0.0, FLOOR_SURFACE_Y + 1.55, 0.0);
    for story in 0..stories {
        let floor_y = FLOOR_SURFACE_Y + story as f32 * STORY_HEIGHT_M;
        let room_max_y = if story + 1 < stories {
            floor_y + STORY_HEIGHT_M - 0.26
        } else {
            wall_top_y - 0.24
        };
        let st_fp = Some((
            Vec3::new(stair_x0 - 0.30, floor_y, stair_z_end - 0.45),
            Vec3::new(stair_x1 + 0.28, floor_y + STORY_HEIGHT_M, stair_z_start + 0.40),
        ));
        let ispec = RoomFurnitureSpec {
            room_min: Vec3::new(in_x0, floor_y, in_z0),
            room_max: Vec3::new(in_x1, room_max_y, in_z1),
            doorway_pos: Vec3::new(0.0, floor_y, in_z1),
            doorway_dir: Vec3::NEG_Z,
            hearth_pos: None,
            stair_footprint: st_fp,
            room_kind: if ruined && story > 0 {
                RoomKind::Storage
            } else {
                story_room_kind(
                    if ruined {
                        BuildingArchetype::RuinedTower
                    } else {
                        BuildingArchetype::Watchtower
                    },
                    story as u8,
                )
            },
            seed: seed.wrapping_add(story as u64 * 0x9E37 + 0x7777),
        };
        let layout = populate_room(&ispec);
        for (role, mesh) in layout.meshes {
            rm.merge(role, &mesh, &Mat4::IDENTITY);
        }
        furn_cols.extend(layout.collider_boxes.iter().copied());
        cols.extend(layout.collider_boxes.iter().copied());
        lights.extend(layout.light_anchors.iter().copied());
        door_clear.push(doorway_clearance_box(&ispec));
        if story == 0 {
            interior_center = Vec3::new(in_x0 + 1.0, floor_y + 1.55, in_z1 - 1.2);
        }
        shelter.push((
            [in_x0, floor_y, in_z0],
            [in_x1, floor_y + STORY_HEIGHT_M, in_z1],
        ));
    }

    BuildingMeshes {
        meshes: rm.finish(),
        doors,
        stair_steps: steps,
        shelter_boxes_local: shelter,
        acoustic_portals_local: portals,
        collider_boxes_local: cols,
        light_anchors_local: lights,
        furniture_colliders_local: furn_cols,
        doorway_clearance_local: door_clear,
        story_floor_heights: floor_heights,
        interior_center_local: interior_center,
        wall_height_m: wall_top_y,
        ridge_height_m: wall_top_y,
    }
}

/// Build any building archetype. Deterministic from `BuildingSpec::seed`.
pub fn build_building(spec: &BuildingSpec) -> BuildingMeshes {
    match spec.archetype {
        BuildingArchetype::Cottage
        | BuildingArchetype::TwoStoryHouse
        | BuildingArchetype::TavernHall => build_house(spec),
        BuildingArchetype::Watchtower => build_tower(spec, false),
        BuildingArchetype::RuinedTower => build_tower(spec, true),
    }
}
