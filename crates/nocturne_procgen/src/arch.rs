//! Generic, data-driven procedural architecture kit: enterable timber-and-stone cottages, lantern posts, village
//! wells and conforming cobblestone lanes. Every piece is built from `nocturne_core::MeshData` via `meshkit`
//! primitives with outward normals, tangents, metric UVs and vertex colours; nothing here is tied to a particular
//! game or settlement layout.

use crate::meshkit::core::MeshExt;
use crate::meshkit::prims::{self, Mb};
use glam::{Mat4, Vec3};
use nocturne_core::MeshData;

/// Data-driven dimensions for an enterable stone-and-timber cottage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CottageSpec {
    pub width_m: f32,
    pub depth_m: f32,
    pub wall_height_m: f32,
    /// Ridge rise above the wall top, metres.
    pub roof_pitch_m: f32,
    /// Wall thickness, metres (clamped to at least 0.35 m so walls are genuinely thick).
    pub wall_thickness_m: f32,
    pub door_width_m: f32,
    pub door_height_m: f32,
    pub window_count: u32,
    pub seed: u64,
}

impl Default for CottageSpec {
    fn default() -> Self {
        Self {
            width_m: 7.0,
            depth_m: 6.0,
            wall_height_m: 3.1,
            roof_pitch_m: 2.2,
            wall_thickness_m: 0.42,
            door_width_m: 1.35,
            door_height_m: 2.2,
            window_count: 3,
            seed: 1,
        }
    }
}

/// Cleanly separated material-role meshes plus data-driven anchor positions (cottage local space, metres; the
/// origin sits on the ground at the footprint centre, +Y up, front doorway on +Z).
#[derive(Clone, Debug)]
pub struct CottageMeshes {
    pub stone: MeshData,
    pub plaster: MeshData,
    pub timber: MeshData,
    pub roof: MeshData,
    pub hearth_ember: MeshData,
    pub lantern_glass: MeshData,
    /// Where a warm hearth point light belongs inside the fireplace surround.
    pub hearth_local_pos: Vec3,
    /// Where a porch lantern glass core / light sits just outside the front doorway.
    pub porch_lantern_local_pos: Vec3,
    /// Standing eye/camera anchor inside the room.
    pub interior_center_local: Vec3,
}

#[derive(Clone, Copy)]
struct Opening {
    u0: f32,
    u1: f32,
    v0: f32,
    v1: f32,
}

fn add_box(mesh: &mut MeshData, min: Vec3, max: Vec3) {
    let half = (max - min) * 0.5;
    if half.x <= 1e-5 || half.y <= 1e-5 || half.z <= 1e-5 {
        return;
    }
    let center = (min + max) * 0.5;
    mesh.merge_xf(&prims::box_(half), &Mat4::from_translation(center));
}

/// Append one flat planar quad with its own four vertices and explicit face normal so normals are never
/// averaged across 90-degree corners, window/door cut-outs or abutting wall panels. Corners are ordered CCW
/// seen from `normal`, and UVs are planar in metres (one UV unit = one metre) so normal maps never crease.
fn add_flat_quad(mesh: &mut MeshData, p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, normal: Vec3) {
    let n = normal.normalize_or_zero();
    let a = n.abs();
    let uv = |p: Vec3| -> [f32; 2] {
        if a.x >= a.y && a.x >= a.z {
            [p.z, p.y]
        } else if a.y >= a.z {
            [p.x, p.z]
        } else {
            [p.x, p.y]
        }
    };
    let base = mesh.positions.len() as u32;
    for p in [p0, p1, p2, p3] {
        mesh.positions.push(p.to_array());
        mesh.normals.push(n.to_array());
        mesh.tangents.push([1.0, 0.0, 0.0, 1.0]);
        mesh.uvs.push(uv(p));
        mesh.colors.push([1.0, 1.0, 1.0, 1.0]);
    }
    mesh.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

fn add_flat_tri(mesh: &mut MeshData, p0: Vec3, p1: Vec3, p2: Vec3, normal: Vec3) {
    let n = normal.normalize_or_zero();
    let a = n.abs();
    let uv = |p: Vec3| -> [f32; 2] {
        if a.x >= a.y && a.x >= a.z {
            [p.z, p.y]
        } else if a.y >= a.z {
            [p.x, p.z]
        } else {
            [p.x, p.y]
        }
    };
    let base = mesh.positions.len() as u32;
    for p in [p0, p1, p2] {
        mesh.positions.push(p.to_array());
        mesh.normals.push(n.to_array());
        mesh.tangents.push([1.0, 0.0, 0.0, 1.0]);
        mesh.uvs.push(uv(p));
        mesh.colors.push([1.0, 1.0, 1.0, 1.0]);
    }
    mesh.indices.extend_from_slice(&[base, base + 1, base + 2]);
}

/// Axis-aligned box made only of hard-edged planar faces with exact axis-aligned normals and metre UVs.
fn add_flat_box(mesh: &mut MeshData, min: Vec3, max: Vec3) {
    if max.x - min.x <= 1e-5 || max.y - min.y <= 1e-5 || max.z - min.z <= 1e-5 {
        return;
    }
    let (x0, y0, z0) = (min.x, min.y, min.z);
    let (x1, y1, z1) = (max.x, max.y, max.z);
    add_flat_quad(mesh, Vec3::new(x1, y0, z0), Vec3::new(x1, y1, z0), Vec3::new(x1, y1, z1), Vec3::new(x1, y0, z1), Vec3::X);
    add_flat_quad(mesh, Vec3::new(x0, y0, z0), Vec3::new(x0, y0, z1), Vec3::new(x0, y1, z1), Vec3::new(x0, y1, z0), Vec3::NEG_X);
    add_flat_quad(mesh, Vec3::new(x0, y1, z0), Vec3::new(x0, y1, z1), Vec3::new(x1, y1, z1), Vec3::new(x1, y1, z0), Vec3::Y);
    add_flat_quad(mesh, Vec3::new(x0, y0, z0), Vec3::new(x1, y0, z0), Vec3::new(x1, y0, z1), Vec3::new(x0, y0, z1), Vec3::NEG_Y);
    add_flat_quad(mesh, Vec3::new(x0, y0, z1), Vec3::new(x1, y0, z1), Vec3::new(x1, y1, z1), Vec3::new(x0, y1, z1), Vec3::Z);
    add_flat_quad(mesh, Vec3::new(x0, y0, z0), Vec3::new(x0, y1, z0), Vec3::new(x1, y1, z0), Vec3::new(x1, y0, z0), Vec3::NEG_Z);
}

fn add_box_rot(mesh: &mut MeshData, center: Vec3, half: Vec3, rot: Mat4) {
    mesh.merge_xf(&prims::box_(half), &(Mat4::from_translation(center) * rot));
}

fn add_cylinder(
    mesh: &mut MeshData,
    center: Vec3,
    radius: f32,
    height: f32,
    segs: usize,
    rot: Mat4,
) {
    mesh.merge_xf(
        &prims::cylinder(radius, height, segs, 0.0),
        &(Mat4::from_translation(center) * rot),
    );
}

/// Wall spanning x0..x1 in XZ and z0..z1 in thickness, with rectangular holes in (x, y). Segments around each
/// opening keep the wall solid, thick and watertight without CSG.
fn add_wall_x(
    mesh: &mut MeshData,
    x0: f32,
    x1: f32,
    z0: f32,
    z1: f32,
    y0: f32,
    y1: f32,
    openings: &[Opening],
) {
    let mut ops = openings.to_vec();
    ops.sort_by(|a, b| a.u0.total_cmp(&b.u0));
    let mut cursor = x0;
    for o in ops {
        let u0 = o.u0.clamp(x0, x1);
        let u1 = o.u1.clamp(x0, x1);
        if u1 <= u0 {
            continue;
        }
        if u0 > cursor + 1e-4 {
            add_flat_box(
                mesh,
                Vec3::new(cursor, y0, z0.min(z1)),
                Vec3::new(u0, y1, z0.max(z1)),
            );
        }
        let v0 = o.v0.clamp(y0, y1);
        let v1 = o.v1.clamp(y0, y1);
        if v0 > y0 + 1e-4 {
            add_flat_box(
                mesh,
                Vec3::new(u0.max(cursor), y0, z0.min(z1)),
                Vec3::new(u1, v0, z0.max(z1)),
            );
        }
        if v1 < y1 - 1e-4 {
            add_flat_box(
                mesh,
                Vec3::new(u0.max(cursor), v1, z0.min(z1)),
                Vec3::new(u1, y1, z0.max(z1)),
            );
        }
        cursor = cursor.max(u1);
    }
    if cursor < x1 - 1e-4 {
        add_flat_box(
            mesh,
            Vec3::new(cursor, y0, z0.min(z1)),
            Vec3::new(x1, y1, z0.max(z1)),
        );
    }
}

/// Wall spanning z0..z1 with rectangular holes in (z, y), thickness x0..x1.
fn add_wall_z(
    mesh: &mut MeshData,
    x0: f32,
    x1: f32,
    z0: f32,
    z1: f32,
    y0: f32,
    y1: f32,
    openings: &[Opening],
) {
    let mut ops = openings.to_vec();
    ops.sort_by(|a, b| a.u0.total_cmp(&b.u0));
    let mut cursor = z0;
    for o in ops {
        let u0 = o.u0.clamp(z0, z1);
        let u1 = o.u1.clamp(z0, z1);
        if u1 <= u0 {
            continue;
        }
        if u0 > cursor + 1e-4 {
            add_flat_box(
                mesh,
                Vec3::new(x0.min(x1), y0, cursor),
                Vec3::new(x0.max(x1), y1, u0),
            );
        }
        let v0 = o.v0.clamp(y0, y1);
        let v1 = o.v1.clamp(y0, y1);
        if v0 > y0 + 1e-4 {
            add_flat_box(
                mesh,
                Vec3::new(x0.min(x1), y0, u0.max(cursor)),
                Vec3::new(x0.max(x1), v0, u1),
            );
        }
        if v1 < y1 - 1e-4 {
            add_flat_box(
                mesh,
                Vec3::new(x0.min(x1), v1, u0.max(cursor)),
                Vec3::new(x0.max(x1), y1, u1),
            );
        }
        cursor = cursor.max(u1);
    }
    if cursor < z1 - 1e-4 {
        add_flat_box(
            mesh,
            Vec3::new(x0.min(x1), y0, cursor),
            Vec3::new(x0.max(x1), y1, z1),
        );
    }
}

fn finalize(mut mesh: MeshData) -> MeshData {
    mesh.fill_missing();
    mesh.recompute_tangents();
    mesh
}

/// Build an enterable stone-and-timber cottage from `spec`. Returns cleanly separated sub-meshes by material role
/// (stone plinth/quoins/chimney/hearth surround, thick punched plaster walls, dark oak timber framing and floor,
/// thick pitched gable roof with overhanging eaves, emissive hearth embers and porch lantern glass) plus anchor
/// positions for hearth light, porch lantern light and an interior camera.
pub fn build_cottage(spec: &CottageSpec) -> CottageMeshes {
    let w = spec.width_m.max(4.0);
    let d = spec.depth_m.max(4.0);
    let wall_h = spec.wall_height_m.max(2.5);
    let ridge_rise = spec.roof_pitch_m.max(0.9);
    let wt = spec.wall_thickness_m.max(0.35);
    let door_w = spec.door_width_m.clamp(1.0, (w - 2.0).max(1.0));
    let door_h = spec.door_height_m.clamp(2.0, (wall_h - 0.35).max(2.0));
    let base_y = 0.30f32;
    let plinth_top = 0.25f32;
    let wall_base = base_y;
    let wall_top = wall_base + wall_h;
    let ridge_y = wall_top + ridge_rise;
    let eave = 0.45f32;
    let hx = w * 0.5;
    let hz = d * 0.5;

    let mut stone = MeshData::default();
    let mut plaster = MeshData::default();
    let mut timber = MeshData::default();
    let mut roof = MeshData::default();
    let mut hearth_ember = MeshData::default();
    let mut lantern_glass = MeshData::default();

    // ---- stone: grounded plinth extending 1.0 m below grade, threshold step, corner quoins, hearth, chimney.
    add_box(
        &mut stone,
        Vec3::new(-hx - 0.10, -1.0, -hz - 0.10),
        Vec3::new(hx + 0.10, plinth_top, hz + 0.10),
    );
    add_box(
        &mut stone,
        Vec3::new(-door_w * 0.5 - 0.28, -0.20, hz),
        Vec3::new(door_w * 0.5 + 0.28, base_y - 0.03, hz + 0.80),
    );
    // Corner quoins: alternating stone blocks from the plinth to just below the eaves.
    let quoin_levels = 6usize;
    let quoin_h = (wall_top - plinth_top) / quoin_levels as f32;
    for sx in [-1.0f32, 1.0] {
        for sz in [-1.0f32, 1.0] {
            for lvl in 0..quoin_levels {
                let y0 = plinth_top + quoin_h * lvl as f32;
                let y1 = y0 + quoin_h + 0.004;
                let (ext_x, ext_z) = if lvl % 2 == 0 {
                    (0.32, 0.24)
                } else {
                    (0.24, 0.32)
                };
                let x0 = sx * (hx + 0.07) - ext_x;
                let x1 = sx * (hx + 0.07) + ext_x;
                let z0 = sz * (hz + 0.07) - ext_z;
                let z1 = sz * (hz + 0.07) + ext_z;
                add_box(
                    &mut stone,
                    Vec3::new(x0.min(x1), y0, z0.min(z1)),
                    Vec3::new(x0.max(x1), y1, z0.max(z1)),
                );
            }
        }
    }
    // Interior Hearth fireplace surround on the back (-Z) wall, centred on x = 0.
    let inner_back_z = -hz + wt;
    let hearth_w = (w * 0.30).clamp(1.9, 2.4);
    let hearth_depth = (d * 0.14).clamp(0.58, 0.86);
    let firebox_w = (hearth_w * 0.60).clamp(1.0, 1.5);
    let pillar_w = ((hearth_w - firebox_w) * 0.5).max(0.22);
    let hearth_h = 1.95f32;
    let hearth_slab_top = wall_base + 0.16;
    add_box(
        &mut stone,
        Vec3::new(-hearth_w * 0.5, wall_base - 0.05, inner_back_z),
        Vec3::new(hearth_w * 0.5, hearth_slab_top, inner_back_z + hearth_depth),
    );
    for sx in [-1.0f32, 1.0] {
        let cx = sx * (firebox_w * 0.5 + pillar_w * 0.5);
        add_box(
            &mut stone,
            Vec3::new(cx - pillar_w * 0.5, hearth_slab_top, inner_back_z),
            Vec3::new(
                cx + pillar_w * 0.5,
                wall_base + hearth_h,
                inner_back_z + hearth_depth,
            ),
        );
    }
    add_box(
        &mut stone,
        Vec3::new(-firebox_w * 0.5, hearth_slab_top, inner_back_z),
        Vec3::new(firebox_w * 0.5, wall_base + hearth_h, inner_back_z + 0.13),
    );
    add_box(
        &mut stone,
        Vec3::new(-hearth_w * 0.5 - 0.05, wall_base + hearth_h, inner_back_z),
        Vec3::new(
            hearth_w * 0.5 + 0.05,
            wall_base + hearth_h + 0.30,
            inner_back_z + hearth_depth + 0.12,
        ),
    );
    add_box(
        &mut stone,
        Vec3::new(-hearth_w * 0.34, wall_base + hearth_h + 0.30, inner_back_z),
        Vec3::new(hearth_w * 0.34, wall_top, inner_back_z + 0.42),
    );
    // Chimney stack rising through the roof with a stone cap.
    let chim_z = -d * 0.20;
    let chim_half = (w * 0.052).clamp(0.32, 0.42);
    let chim_base = wall_top + ridge_rise * 0.20;
    let chim_top = ridge_y + 0.95;
    add_box(
        &mut stone,
        Vec3::new(-chim_half, chim_base, chim_z - chim_half),
        Vec3::new(chim_half, chim_top, chim_z + chim_half),
    );
    add_box(
        &mut stone,
        Vec3::new(-chim_half - 0.09, chim_top, chim_z - chim_half - 0.09),
        Vec3::new(chim_half + 0.09, chim_top + 0.16, chim_z + chim_half + 0.09),
    );

    // ---- plaster: thick walls with real punched openings, plus gable triangles on the +/-X ends.
    let win_w = (w * 0.17).clamp(0.85, 1.35);
    let win_h = (wall_h * 0.36).clamp(0.85, 1.30);
    let sill_y = wall_base + (wall_h * 0.32).clamp(0.90, 1.20);
    let win_hi = (sill_y + win_h).min(wall_top - 0.40);
    let win_h = (win_hi - sill_y).max(0.65);
    let front_win_x = (hx - win_w * 0.5 - 0.55).max(door_w * 0.5 + win_w * 0.5 + 0.40);
    let mut front_ops = vec![Opening {
        u0: -door_w * 0.5,
        u1: door_w * 0.5,
        v0: wall_base,
        v1: wall_base + door_h,
    }];
    let mut left_ops = Vec::new();
    let mut right_ops = Vec::new();
    let mut window_frames: Vec<(u8, f32, f32, f32, f32)> = Vec::new(); // (wall id, u_center, v_center, w, h)
                                                                       // Wall ids: 0 left(-X, along Z), 1 right(+X, along Z), 2 front(+Z, along X).
    if spec.window_count >= 1 {
        left_ops.push(Opening {
            u0: -win_w * 0.5,
            u1: win_w * 0.5,
            v0: sill_y,
            v1: sill_y + win_h,
        });
        window_frames.push((0, 0.0, sill_y + win_h * 0.5, win_w, win_h));
    }
    if spec.window_count >= 2 {
        right_ops.push(Opening {
            u0: -win_w * 0.5,
            u1: win_w * 0.5,
            v0: sill_y,
            v1: sill_y + win_h,
        });
        window_frames.push((1, 0.0, sill_y + win_h * 0.5, win_w, win_h));
    }
    if spec.window_count >= 3 && front_win_x + win_w * 0.5 <= hx - 0.12 {
        front_ops.push(Opening {
            u0: front_win_x - win_w * 0.5,
            u1: front_win_x + win_w * 0.5,
            v0: sill_y,
            v1: sill_y + win_h,
        });
        window_frames.push((2, front_win_x, sill_y + win_h * 0.5, win_w, win_h));
    }
    if spec.window_count >= 4 {
        let second_x = -front_win_x;
        if second_x + win_w * 0.5 <= -door_w * 0.5 - 0.30 && second_x - win_w * 0.5 >= -hx + 0.12 {
            front_ops.push(Opening {
                u0: second_x - win_w * 0.5,
                u1: second_x + win_w * 0.5,
                v0: sill_y,
                v1: sill_y + win_h,
            });
            window_frames.push((2, second_x, sill_y + win_h * 0.5, win_w, win_h));
        }
    }
    add_wall_x(
        &mut plaster,
        -hx,
        hx,
        hz - wt,
        hz,
        wall_base,
        wall_top,
        &front_ops,
    );
    add_wall_x(
        &mut plaster,
        -hx,
        hx,
        -hz,
        -hz + wt,
        wall_base,
        wall_top,
        &[],
    );
    add_wall_z(
        &mut plaster,
        -hx,
        -hx + wt,
        -hz,
        hz,
        wall_base,
        wall_top,
        &left_ops,
    );
    add_wall_z(
        &mut plaster,
        hx - wt,
        hx,
        -hz,
        hz,
        wall_base,
        wall_top,
        &right_ops,
    );
    // Gable end triangles above the wall top, matching wall thickness, built flat-faced so normals are never
    // averaged between the gable caps and the sloped side faces.
    let gx0 = -hx;
    let gx1 = -hx + wt;
    let gx2 = hx - wt;
    let gx3 = hx;
    for (x0, x1) in [(gx0, gx1), (gx2, gx3)] {
        // Caps: triangle (z, y) = (-hz, wall_top), (0, ridge_y), (hz, wall_top).
        add_flat_tri(
            &mut plaster,
            Vec3::new(x1, wall_top, -hz),
            Vec3::new(x1, ridge_y, 0.0),
            Vec3::new(x1, wall_top, hz),
            Vec3::X,
        );
        add_flat_tri(
            &mut plaster,
            Vec3::new(x0, wall_top, -hz),
            Vec3::new(x0, wall_top, hz),
            Vec3::new(x0, ridge_y, 0.0),
            Vec3::NEG_X,
        );
        // Underside and the two sloped roof-bearing faces.
        add_flat_quad(
            &mut plaster,
            Vec3::new(x0, wall_top, -hz),
            Vec3::new(x1, wall_top, -hz),
            Vec3::new(x1, wall_top, hz),
            Vec3::new(x0, wall_top, hz),
            Vec3::NEG_Y,
        );
        let rise = ridge_y - wall_top;
        let n_left = Vec3::new(0.0, hz, -rise).normalize();
        add_flat_quad(
            &mut plaster,
            Vec3::new(x0, wall_top, -hz),
            Vec3::new(x0, ridge_y, 0.0),
            Vec3::new(x1, ridge_y, 0.0),
            Vec3::new(x1, wall_top, -hz),
            n_left,
        );
        let n_right = Vec3::new(0.0, hz, rise).normalize();
        add_flat_quad(
            &mut plaster,
            Vec3::new(x0, ridge_y, 0.0),
            Vec3::new(x0, wall_top, hz),
            Vec3::new(x1, wall_top, hz),
            Vec3::new(x1, ridge_y, 0.0),
            n_right,
        );
    }

    // ---- timber: corner posts, tie beams, frames/mullions, plank floor, ceiling beams, porch lantern + rafters.
    for sx in [-1.0f32, 1.0] {
        for sz in [-1.0f32, 1.0] {
            let cx = sx * (hx - wt * 0.5 - 0.04);
            let cz = sz * (hz - wt * 0.5 - 0.04);
            add_box(
                &mut timber,
                Vec3::new(cx - 0.10, wall_base, cz - 0.10),
                Vec3::new(cx + 0.10, wall_top + 0.04, cz + 0.10),
            );
        }
    }
    // Horizontal tie beams around the eaves.
    for sz in [-1.0f32, 1.0] {
        add_box(
            &mut timber,
            Vec3::new(-hx - 0.12, wall_top - 0.14, sz * hz - 0.11),
            Vec3::new(hx + 0.12, wall_top + 0.06, sz * hz + 0.11),
        );
    }
    for sx in [-1.0f32, 1.0] {
        add_box(
            &mut timber,
            Vec3::new(sx * hx - 0.11, wall_top - 0.14, -hz - 0.10),
            Vec3::new(sx * hx + 0.11, wall_top + 0.06, hz + 0.10),
        );
    }
    // Door frame: jambs and lintel around the open doorway.
    let frame_z = hz - wt * 0.5;
    for sx in [-1.0f32, 1.0] {
        let cx = sx * (door_w * 0.5 + 0.075);
        add_box(
            &mut timber,
            Vec3::new(cx - 0.075, wall_base, frame_z - wt * 0.5 - 0.045),
            Vec3::new(
                cx + 0.075,
                wall_base + door_h + 0.10,
                frame_z + wt * 0.5 + 0.045,
            ),
        );
    }
    add_box(
        &mut timber,
        Vec3::new(
            -door_w * 0.5 - 0.16,
            wall_base + door_h,
            frame_z - wt * 0.5 - 0.05,
        ),
        Vec3::new(
            door_w * 0.5 + 0.16,
            wall_base + door_h + 0.16,
            frame_z + wt * 0.5 + 0.05,
        ),
    );
    // Window frames + cross mullions.
    for &(wall_id, uc, vc, ow, oh) in &window_frames {
        let u0 = uc - ow * 0.5;
        let u1 = uc + ow * 0.5;
        let v0 = vc - oh * 0.5;
        let v1 = vc + oh * 0.5;
        match wall_id {
            0 | 1 => {
                let xc = if wall_id == 0 {
                    -hx + wt * 0.5
                } else {
                    hx - wt * 0.5
                };
                let x0 = xc - wt * 0.5 - 0.04;
                let x1 = xc + wt * 0.5 + 0.04;
                add_box(
                    &mut timber,
                    Vec3::new(x0, v0 - 0.07, u0 - 0.07),
                    Vec3::new(x1, v0, u1 + 0.07),
                );
                add_box(
                    &mut timber,
                    Vec3::new(x0, v1, u0 - 0.07),
                    Vec3::new(x1, v1 + 0.07, u1 + 0.07),
                );
                for uu in [u0 - 0.07, u1] {
                    add_box(
                        &mut timber,
                        Vec3::new(x0, v0, uu),
                        Vec3::new(x1, v1, uu + 0.07),
                    );
                }
                let midx0 = xc - 0.035;
                let midx1 = xc + 0.035;
                add_box(
                    &mut timber,
                    Vec3::new(midx0, v0, uc - 0.028),
                    Vec3::new(midx1, v1, uc + 0.028),
                );
                add_box(
                    &mut timber,
                    Vec3::new(midx0, vc - 0.028, u0),
                    Vec3::new(midx1, vc + 0.028, u1),
                );
            }
            _ => {
                let zc = hz - wt * 0.5;
                let z0 = zc - wt * 0.5 - 0.04;
                let z1 = zc + wt * 0.5 + 0.04;
                add_box(
                    &mut timber,
                    Vec3::new(u0 - 0.07, v0 - 0.07, z0),
                    Vec3::new(u1 + 0.07, v0, z1),
                );
                add_box(
                    &mut timber,
                    Vec3::new(u0 - 0.07, v1, z0),
                    Vec3::new(u1 + 0.07, v1 + 0.07, z1),
                );
                for uu in [u0 - 0.07, u1] {
                    add_box(
                        &mut timber,
                        Vec3::new(uu, v0, z0),
                        Vec3::new(uu + 0.07, v1, z1),
                    );
                }
                add_box(
                    &mut timber,
                    Vec3::new(uc - 0.028, v0, zc - 0.035),
                    Vec3::new(uc + 0.028, v1, zc + 0.035),
                );
                add_box(
                    &mut timber,
                    Vec3::new(u0, vc - 0.028, zc - 0.035),
                    Vec3::new(u1, vc + 0.028, zc + 0.035),
                );
            }
        }
    }
    // Interior plank floor.
    let in_x0 = -hx + wt + 0.01;
    let in_x1 = hx - wt - 0.01;
    let in_z0 = -hz + wt + 0.01;
    let in_z1 = hz - wt - 0.01;
    let plank_n = (((in_z1 - in_z0) / 0.30).round() as usize).max(4);
    let plank_pitch = (in_z1 - in_z0) / plank_n as f32;
    for i in 0..plank_n {
        let z0 = in_z0 + plank_pitch * i as f32 + 0.008;
        let z1 = in_z0 + plank_pitch * (i + 1) as f32 - 0.008;
        add_box(
            &mut timber,
            Vec3::new(in_x0, base_y - 0.06, z0),
            Vec3::new(in_x1, base_y, z1),
        );
    }
    // Interior tie beams and principal ridge beam.
    for zc in [-d * 0.24, 0.0, d * 0.24] {
        add_box(
            &mut timber,
            Vec3::new(in_x0, wall_top - 0.14, zc - 0.09),
            Vec3::new(in_x1, wall_top + 0.04, zc + 0.09),
        );
    }
    add_box(
        &mut timber,
        Vec3::new(in_x0, ridge_y - 0.22, -0.10),
        Vec3::new(in_x1, ridge_y - 0.02, 0.10),
    );
    // Roof structure: ridge beam + eaves rafters following the slope under the slabs.
    let slope_angle = (ridge_rise / hz).atan();
    let z_eave = hz + eave;
    let tan_a = ridge_rise / hz;
    let slope_len = z_eave / slope_angle.cos();
    add_box(
        &mut timber,
        Vec3::new(-hx - eave - 0.1, ridge_y - 0.20, -0.10),
        Vec3::new(hx + eave + 0.1, ridge_y + 0.02, 0.10),
    );
    let rafter_n = ((w + 2.0 * eave) / 1.1).round().max(4.0) as usize;
    for i in 0..rafter_n {
        let x = -(hx + eave) + (2.0 * (hx + eave)) * i as f32 / (rafter_n - 1) as f32;
        for side in [-1.0f32, 1.0] {
            let rot = if side > 0.0 {
                Mat4::from_rotation_x(slope_angle)
            } else {
                Mat4::from_rotation_x(std::f32::consts::PI - slope_angle)
            };
            let cz = side * z_eave * 0.5;
            let cy = ridge_y - z_eave * 0.5 * tan_a - 0.14;
            add_box_rot(
                &mut timber,
                Vec3::new(x, cy, cz),
                Vec3::new(0.065, 0.075, slope_len * 0.5),
                rot,
            );
        }
    }
    // Porch lantern bracket, arm and hanging cage.
    let porch_x = -(door_w * 0.5 + 0.58).clamp(0.0, (hx - 0.45).max(0.0));
    let arm_y = (wall_base + door_h + 0.48).min(wall_top - 0.12);
    let glass_y = arm_y - 0.34;
    let porch_z = hz + 0.40;
    add_box(
        &mut timber,
        Vec3::new(porch_x - 0.045, arm_y - 0.045, hz - 0.03),
        Vec3::new(porch_x + 0.045, arm_y + 0.045, porch_z + 0.08),
    );
    add_box(
        &mut timber,
        Vec3::new(porch_x - 0.035, arm_y - 0.60, hz),
        Vec3::new(porch_x + 0.035, arm_y - 0.55, hz + 0.06),
    );
    timber.merge_xf(
        &prims::strut_cyl(
            Vec3::new(porch_x, arm_y - 0.55, hz + 0.05),
            Vec3::new(porch_x, arm_y, porch_z - 0.10),
            0.024,
            6,
        ),
        &Mat4::IDENTITY,
    );
    add_box(
        &mut timber,
        Vec3::new(porch_x - 0.018, glass_y + 0.16, porch_z - 0.018),
        Vec3::new(porch_x + 0.018, arm_y, porch_z + 0.018),
    );
    add_box(
        &mut timber,
        Vec3::new(porch_x - 0.16, glass_y + 0.15, porch_z - 0.16),
        Vec3::new(porch_x + 0.16, glass_y + 0.21, porch_z + 0.16),
    );
    add_box(
        &mut timber,
        Vec3::new(porch_x - 0.14, glass_y - 0.20, porch_z - 0.14),
        Vec3::new(porch_x + 0.14, glass_y - 0.16, porch_z + 0.14),
    );
    for bx in [-1.0f32, 1.0] {
        for bz in [-1.0f32, 1.0] {
            add_box(
                &mut timber,
                Vec3::new(
                    porch_x + bx * 0.12 - 0.016,
                    glass_y - 0.17,
                    porch_z + bz * 0.12 - 0.016,
                ),
                Vec3::new(
                    porch_x + bx * 0.12 + 0.016,
                    glass_y + 0.16,
                    porch_z + bz * 0.12 + 0.016,
                ),
            );
        }
    }
    add_box(
        &mut lantern_glass,
        Vec3::new(porch_x - 0.105, glass_y - 0.145, porch_z - 0.105),
        Vec3::new(porch_x + 0.105, glass_y + 0.145, porch_z + 0.105),
    );

    // ---- roof: two thick pitched slabs with generous overhanging eaves plus a sealed ridge cap.
    let roof_len_x = w + 4.0 * eave;
    let roof_half_len = slope_len * 0.5 + 0.10;
    let thickness = 0.20f32;
    for side in [-1.0f32, 1.0] {
        let rot = if side > 0.0 {
            Mat4::from_rotation_x(slope_angle)
        } else {
            Mat4::from_rotation_x(std::f32::consts::PI - slope_angle)
        };
        let cz = side * z_eave * 0.5;
        let cy = ridge_y - z_eave * 0.5 * tan_a;
        add_box_rot(
            &mut roof,
            Vec3::new(0.0, cy, cz),
            Vec3::new(roof_len_x * 0.5, thickness * 0.5, roof_half_len),
            rot,
        );
    }
    add_box(
        &mut roof,
        Vec3::new(-roof_len_x * 0.5, ridge_y - 0.08, -0.22),
        Vec3::new(roof_len_x * 0.5, ridge_y + 0.26, 0.22),
    );

    // ---- hearth embers: glowing coal bed and charred log cylinders inside the firebox.
    let firebox_center_z = inner_back_z + 0.13 + (hearth_depth - 0.13) * 0.48;
    let ember_y = hearth_slab_top;
    add_box(
        &mut hearth_ember,
        Vec3::new(-firebox_w * 0.30, ember_y, firebox_center_z - 0.22),
        Vec3::new(firebox_w * 0.30, ember_y + 0.11, firebox_center_z + 0.22),
    );
    for (k, (zoff, yoff)) in [(-0.10f32, 0.14f32), (0.08, 0.15), (0.0, 0.23)]
        .into_iter()
        .enumerate()
    {
        let rot = Mat4::from_rotation_y(0.35 * (k as f32 - 1.0))
            * Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2);
        add_cylinder(
            &mut hearth_ember,
            Vec3::new(0.0, ember_y + yoff, firebox_center_z + zoff),
            0.065,
            firebox_w * 0.48,
            9,
            rot,
        );
    }

    CottageMeshes {
        stone: finalize(stone),
        plaster: finalize(plaster),
        timber: finalize(timber),
        roof: finalize(roof),
        hearth_ember: finalize(hearth_ember),
        lantern_glass: finalize(lantern_glass),
        hearth_local_pos: Vec3::new(0.0, ember_y + 0.72, inner_back_z + hearth_depth + 0.30),
        porch_lantern_local_pos: Vec3::new(porch_x, glass_y, porch_z),
        interior_center_local: Vec3::new(0.0, base_y + 1.62, 0.15 * d),
    }
}

/// Charming wrought-iron / timber lantern post with curved arm, hanging cage and glowing glass core.
/// Returns `(iron_wood, lantern_glass, light_offset)` with `light_offset` relative to the post base.
pub fn build_lantern_post(height_m: f32) -> (MeshData, MeshData, Vec3) {
    let h = height_m.clamp(2.2, 6.0);
    let mut metal = MeshData::default();
    let mut glass = MeshData::default();
    // Foot block and tapered base collar.
    add_box(
        &mut metal,
        Vec3::new(-0.20, 0.0, -0.20),
        Vec3::new(0.20, 0.22, 0.20),
    );
    add_box(
        &mut metal,
        Vec3::new(-0.12, 0.22, -0.12),
        Vec3::new(0.12, 0.42, 0.12),
    );
    // Timber/iron post.
    add_box(
        &mut metal,
        Vec3::new(-0.075, 0.42, -0.075),
        Vec3::new(0.075, h, 0.075),
    );
    // Curved arm ending in a downward hook.
    let arm = prims::round_path(
        &[
            Vec3::new(0.0, h - 0.35, 0.0),
            Vec3::new(0.05, h - 0.02, 0.0),
            Vec3::new(0.48, h + 0.10, 0.0),
            Vec3::new(0.80, h - 0.02, 0.0),
            Vec3::new(0.88, h - 0.30, 0.0),
        ],
        0.14,
        5,
    );
    metal.merge_xf(&prims::pipe(&arm, 0.038, 8, 0.10), &Mat4::IDENTITY);
    metal.merge_xf(
        &prims::strut_cyl(
            Vec3::new(0.0, h - 0.72, 0.0),
            Vec3::new(0.46, h + 0.04, 0.0),
            0.024,
            6,
        ),
        &Mat4::IDENTITY,
    );
    // Hanging cage frame around the glowing glass core.
    let lx = 0.88f32;
    let glass_y = h - 0.66;
    add_box(
        &mut metal,
        Vec3::new(lx - 0.02, h - 0.38, -0.02),
        Vec3::new(lx + 0.02, h - 0.30, 0.02),
    );
    add_box(
        &mut metal,
        Vec3::new(lx - 0.15, glass_y - 0.24, -0.15),
        Vec3::new(lx + 0.15, glass_y - 0.19, 0.15),
    );
    add_box(
        &mut metal,
        Vec3::new(lx - 0.17, glass_y + 0.19, -0.17),
        Vec3::new(lx + 0.17, glass_y + 0.25, 0.17),
    );
    for bx in [-1.0f32, 1.0] {
        for bz in [-1.0f32, 1.0] {
            add_box(
                &mut metal,
                Vec3::new(
                    lx + bx * 0.115 - 0.018,
                    glass_y - 0.20,
                    0.0 + bz * 0.115 - 0.018,
                ),
                Vec3::new(
                    lx + bx * 0.115 + 0.018,
                    glass_y + 0.21,
                    0.0 + bz * 0.115 + 0.018,
                ),
            );
        }
    }
    // Pointed little cap roof over the lantern.
    let cap = prims::cone(0.20, 0.16, 8);
    metal.merge_xf(
        &cap,
        &Mat4::from_translation(Vec3::new(lx, glass_y + 0.33, 0.0)),
    );
    // Glowing glass core.
    add_box(
        &mut glass,
        Vec3::new(lx - 0.095, glass_y - 0.17, -0.095),
        Vec3::new(lx + 0.095, glass_y + 0.17, 0.095),
    );
    (
        finalize(metal),
        finalize(glass),
        Vec3::new(lx, glass_y, 0.0),
    )
}

/// Circular stone village well with a timber A-frame roof and windlass crossbar.
pub fn build_stone_well(radius_m: f32) -> (MeshData, MeshData) {
    let r = radius_m.clamp(0.8, 3.0);
    let mut stone = MeshData::default();
    let mut timber = MeshData::default();
    // Ground ring, circular wall ring, lip and inner floor.
    stone.merge_xf(
        &prims::cylinder(r * 1.14, 0.16, 24, 0.02),
        &Mat4::from_translation(Vec3::new(0.0, 0.08, 0.0)),
    );
    stone.merge_xf(
        &prims::tube(r, r * 0.77, 0.88, 24, 0.02),
        &Mat4::from_translation(Vec3::new(0.0, 0.16 + 0.44, 0.0)),
    );
    stone.merge_xf(
        &prims::torus(r * 0.885, 0.075, 24, 8),
        &Mat4::from_translation(Vec3::new(0.0, 1.04, 0.0)),
    );
    stone.merge_xf(
        &prims::cylinder(r * 0.77, 0.08, 24, 0.0),
        &Mat4::from_translation(Vec3::new(0.0, 0.13, 0.0)),
    );
    // Two timber posts + crossbar + crank handle.
    let post_x = r + 0.18;
    let post_top = 2.45f32;
    for sx in [-1.0f32, 1.0] {
        add_box(
            &mut timber,
            Vec3::new(sx * post_x - 0.075, 0.90, -0.075),
            Vec3::new(sx * post_x + 0.075, post_top, 0.075),
        );
        // Braces to the stone rim.
        timber.merge_xf(
            &prims::strut_box(
                Vec3::new(sx * (r * 0.82), 1.0, 0.0),
                Vec3::new(sx * (post_x - 0.06), 1.75, 0.0),
                0.075,
            ),
            &Mat4::IDENTITY,
        );
    }
    timber.merge_xf(
        &prims::strut_cyl(
            Vec3::new(-post_x, 2.10, 0.0),
            Vec3::new(post_x, 2.10, 0.0),
            0.08,
            12,
        ),
        &Mat4::IDENTITY,
    );
    timber.merge_xf(
        &prims::cylinder(0.045, 0.28, 8, 0.0),
        &Mat4::from_translation(Vec3::new(post_x + 0.12, 2.10, 0.0)),
    );
    // Pitched little A-frame roof over the well.
    let eave = 0.52f32;
    let z_eave = r + eave;
    let ridge_y = 3.05f32;
    let eave_y = 2.45f32;
    let rise = ridge_y - eave_y;
    let angle = (rise / z_eave).atan();
    let tan_a = rise / z_eave;
    let slope_len = z_eave / angle.cos();
    let roof_half_x = r + 0.48;
    for side in [-1.0f32, 1.0] {
        let rot = if side > 0.0 {
            Mat4::from_rotation_x(angle)
        } else {
            Mat4::from_rotation_x(std::f32::consts::PI - angle)
        };
        let cz = side * z_eave * 0.5;
        let cy = ridge_y - z_eave * 0.5 * tan_a;
        add_box_rot(
            &mut timber,
            Vec3::new(0.0, cy, cz),
            Vec3::new(roof_half_x, 0.065, slope_len * 0.5 + 0.05),
            rot,
        );
    }
    add_box(
        &mut timber,
        Vec3::new(-roof_half_x, ridge_y - 0.06, -0.12),
        Vec3::new(roof_half_x, ridge_y + 0.10, 0.12),
    );
    (finalize(stone), finalize(timber))
}

/// Conforms a gentle cobblestone village lane strip along 3D waypoints, sitting 0.04 m above the sampled path
/// height with a slight crown and thin side skirt. Returns an empty mesh if fewer than two finite points are given.
pub fn build_cobble_strip(points: &[[f32; 3]], half_width: f32) -> MeshData {
    let hw = half_width.clamp(0.2, 12.0);
    let mut pts: Vec<Vec3> = Vec::new();
    for p in points {
        let v = Vec3::from_array(*p);
        if v.is_finite()
            && pts
                .last()
                .map_or(true, |l| (*l - v).length_squared() > 1e-6)
        {
            pts.push(v);
        }
    }
    if pts.len() < 2 {
        return finalize(MeshData::default());
    }
    let mut sections: Vec<(Vec3, Vec3)> = Vec::with_capacity(pts.len());
    for i in 0..pts.len() {
        let a = pts[i.saturating_sub(1)];
        let b = pts[(i + 1).min(pts.len() - 1)];
        let mut fwd = Vec3::new(b.x - a.x, 0.0, b.z - a.z);
        if fwd.length_squared() < 1e-8 {
            fwd = Vec3::new(0.0, 0.0, 1.0);
        }
        let fwd = fwd.normalize();
        let right = fwd.cross(Vec3::Y).normalize_or_zero();
        sections.push((pts[i], right));
    }
    let mut mb = Mb::new();
    let top_off = 0.04f32;
    let crown = 0.018f32;
    let skirt = 0.06f32;
    for w in sections.windows(2) {
        let (p0, r0) = w[0];
        let (p1, r1) = w[1];
        let p0t = Vec3::new(p0.x, p0.y + top_off, p0.z);
        let p1t = Vec3::new(p1.x, p1.y + top_off, p1.z);
        let l0 = p0t - r0 * hw;
        let m0 = p0t + Vec3::Y * crown;
        let rr0 = p0t + r0 * hw;
        let l1 = p1t - r1 * hw;
        let m1 = p1t + Vec3::Y * crown;
        let rr1 = p1t + r1 * hw;
        // Top surface, left and right halves, CCW seen from above.
        mb.face(&[l0, m0, m1, l1]);
        mb.face(&[m0, rr0, rr1, m1]);
        // Thin side skirts so the lane has visible thickness against the terrain.
        let l0b = Vec3::new(l0.x, l0.y - skirt, l0.z);
        let l1b = Vec3::new(l1.x, l1.y - skirt, l1.z);
        mb.face(&[l0, l1, l1b, l0b]);
        let r0b = Vec3::new(rr0.x, rr0.y - skirt, rr0.z);
        let r1b = Vec3::new(rr1.x, rr1.y - skirt, rr1.z);
        mb.face(&[rr0, r0b, r1b, rr1]);
    }
    finalize(mb.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_mesh(name: &str, mesh: &MeshData) {
        assert!(mesh.is_consistent(), "{name}: inconsistent arrays");
        assert!(!mesh.indices.is_empty(), "{name}: no triangles");
        assert!(
            mesh.validate().is_ok(),
            "{name}: validate failed: {:?}",
            mesh.validate()
        );
        for (i, n) in mesh.normals.iter().enumerate() {
            let v = Vec3::from_array(*n);
            assert!(
                v.is_finite() && (v.length() - 1.0).abs() < 1e-3,
                "{name}: bad normal {i} {v:?}"
            );
        }
    }

    #[test]
    fn cottage_meshes_are_valid_and_enterable() {
        let spec = CottageSpec::default();
        let c = build_cottage(&spec);
        check_mesh("stone", &c.stone);
        check_mesh("plaster", &c.plaster);
        check_mesh("timber", &c.timber);
        check_mesh("roof", &c.roof);
        check_mesh("hearth_ember", &c.hearth_ember);
        check_mesh("lantern_glass", &c.lantern_glass);
        // Anchor points are finite, inside the footprint, and the interior has real standing clearance.
        let hx = spec.width_m * 0.5;
        let hz = spec.depth_m * 0.5;
        let wt = spec.wall_thickness_m.max(0.35);
        assert!(c.interior_center_local.is_finite());
        assert!(c.interior_center_local.x.abs() < hx - wt - 0.8);
        assert!(c.interior_center_local.z.abs() < hz - wt - 0.8);
        assert!(c.porch_lantern_local_pos.is_finite() && c.porch_lantern_local_pos.z > hz);
        assert!(c.hearth_local_pos.is_finite() && c.hearth_local_pos.z < hz - wt);
        // Doorway clearance: no plaster triangle lies inside the open door aperture.
        let wall_base = 0.30f32;
        let door_half = spec.door_width_m * 0.5;
        let door_top = wall_base + spec.door_height_m;
        for tri in c.plaster.indices.chunks_exact(3) {
            let p = tri
                .iter()
                .map(|&i| Vec3::from_array(c.plaster.positions[i as usize]))
                .sum::<Vec3>()
                / 3.0;
            let inside_door = p.x.abs() < door_half - 0.08
                && p.y > wall_base + 0.08
                && p.y < door_top - 0.08
                && (p.z - hz).abs() < wt + 0.05;
            assert!(!inside_door, "plaster blocks doorway at {p:?}");
        }
    }

    #[test]
    fn plaster_wall_normals_are_flat_and_axis_aligned() {
        let spec = CottageSpec::default();
        let c = build_cottage(&spec);
        let wall_top = 0.30 + spec.wall_height_m.max(2.5);
        let mut wall_tris = 0usize;
        for tri in c.plaster.indices.chunks_exact(3) {
            let p = tri
                .iter()
                .map(|&i| Vec3::from_array(c.plaster.positions[i as usize]))
                .collect::<Vec<_>>();
            let max_y = p[0].y.max(p[1].y).max(p[2].y);
            // Wall panels and horizontal cut-out faces stay at or below wall_top; gable slopes rise above.
            if max_y > wall_top + 1e-3 {
                continue;
            }
            let geo = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
            if geo == Vec3::ZERO {
                continue;
            }
            let axis = |n: Vec3| {
                let a = n.abs();
                (a.x > 1.0 - 1e-3 && a.y < 1e-3 && a.z < 1e-3)
                    || (a.y > 1.0 - 1e-3 && a.x < 1e-3 && a.z < 1e-3)
                    || (a.z > 1.0 - 1e-3 && a.x < 1e-3 && a.y < 1e-3)
            };
            assert!(axis(geo), "plaster wall triangle has non-axis-aligned normal {geo:?}");
            let mut first = None;
            for &i in tri {
                let n = Vec3::from_array(c.plaster.normals[i as usize]);
                assert!(axis(n), "plaster wall vertex normal {n:?} is not axis-aligned unit");
                assert!(
                    n.dot(geo) > 1.0 - 1e-3,
                    "plaster wall vertex normal {n:?} disagrees with face {geo:?}"
                );
                if let Some(f) = first {
                    assert!(n.distance(f) < 1e-3, "plaster face normal averaging detected: {n:?} vs {f:?}");
                } else {
                    first = Some(n);
                }
            }
            wall_tris += 1;
        }
        assert!(wall_tris > 100, "expected a full set of plaster wall faces, got {wall_tris}");
    }

    #[test]
    fn lantern_well_and_cobble_are_valid() {
        let (post, glass, offset) = build_lantern_post(3.4);
        check_mesh("lantern post", &post);
        check_mesh("lantern glass", &glass);
        assert!(offset.is_finite() && offset.y > 1.0 && offset.y < 3.4);
        let (stone, timber) = build_stone_well(1.3);
        check_mesh("well stone", &stone);
        check_mesh("well timber", &timber);
        let lane = build_cobble_strip(
            &[[0.0, 20.0, 0.0], [4.0, 20.4, 6.0], [9.0, 21.0, 13.0]],
            1.6,
        );
        check_mesh("cobble strip", &lane);
    }
}
