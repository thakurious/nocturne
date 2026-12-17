//! Anatomical landmark skeleton fitting for real sculpted hero meshes.
//!
//! Both templates in [`crate::skeleton`] use `+Y` up, `-Z` forward, `-X` left
//! and `+X` right. The fitters below start from those exact templates so joint
//! count, names, parent links, semantic roles, swing-twist limits and socket
//! names are preserved for the animation crates, then place every joint on the
//! measured anatomical landmark of the target mesh (scaled from the mesh AABB)
//! and gently refine limb / wing / tail pivots toward local vertex slices.
//! `bind_local`, `inverse_bind` and `bone_length` are rebuilt through
//! [`Skeleton::new`].

use nocturne_core::{MeshData, Transform, Vec3};

use crate::skeleton::{JointDesc, Skeleton, SocketDesc};

/// Tuning knobs for [`fit_humanoid_warrior_to_mesh`] and
/// [`fit_winged_quadruped_wyvern_to_mesh`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeroFitConfig {
    /// When false, only the scaled canonical landmark positions are used.
    pub refine_enabled: bool,
    /// Fraction of the local slice-centroid offset applied to a joint.
    pub refine_strength: f32,
    /// Multiplier on the per-joint vertex-slice search radii.
    pub limb_radius_scale: f32,
    /// Multiplier on the per-joint maximum refinement displacement.
    pub max_refine_scale: f32,
    /// Minimum vertices in a slice before it can pull a joint.
    pub min_slice_vertices: usize,
}

impl Default for HeroFitConfig {
    fn default() -> Self {
        Self {
            refine_enabled: true,
            refine_strength: 0.35,
            limb_radius_scale: 1.0,
            max_refine_scale: 1.0,
            min_slice_vertices: 6,
        }
    }
}

impl HeroFitConfig {
    fn sanitized(self) -> Self {
        Self {
            refine_enabled: self.refine_enabled,
            refine_strength: if self.refine_strength.is_finite() {
                self.refine_strength.clamp(0.0, 1.0)
            } else {
                0.35
            },
            limb_radius_scale: if self.limb_radius_scale.is_finite() && self.limb_radius_scale > 0.0 {
                self.limb_radius_scale.clamp(0.1, 4.0)
            } else {
                1.0
            },
            max_refine_scale: if self.max_refine_scale.is_finite() && self.max_refine_scale >= 0.0 {
                self.max_refine_scale.clamp(0.0, 4.0)
            } else {
                1.0
            },
            min_slice_vertices: self.min_slice_vertices.max(1),
        }
    }
}

fn mesh_bounds(mesh: &MeshData) -> Option<(Vec3, Vec3)> {
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    let mut any = false;
    for p in &mesh.positions {
        let v = Vec3::from_array(*p);
        if v.is_finite() {
            min = min.min(v);
            max = max.max(v);
            any = true;
        }
    }
    if any {
        Some((min, max))
    } else {
        None
    }
}

/// Fit the canonical 1.88 m landmark table to the target mesh.
fn scale_params(mesh: &MeshData, reference_extent: f32, extent_axis: u8) -> (f32, f32) {
    let Some((min, max)) = mesh_bounds(mesh) else {
        return (1.0, 0.0);
    };
    let extent = match extent_axis {
        1 => (max.y - min.y).max(0.0),
        _ => (max.z - min.z).max(0.0),
    };
    if !extent.is_finite() || extent <= 1e-5 || reference_extent <= 1e-5 {
        (1.0, min.y)
    } else {
        (extent / reference_extent, min.y)
    }
}

#[derive(Clone, Copy)]
struct RefineSpec {
    name: &'static str,
    /// Reference-mesh search radius in metres.
    radius: f32,
    /// Reference-mesh maximum displacement in metres.
    max_disp: f32,
    /// Restrict the slice to one side of the symmetry plane.
    side_from_x: bool,
    /// Only refine Y/Z so the joint stays at its measured X.
    yz_only: bool,
}

fn slice_centroid(
    mesh: &MeshData,
    center: Vec3,
    radius: f32,
    side: f32,
    yz_only: bool,
    min_vertices: usize,
) -> Option<Vec3> {
    if !(radius.is_finite() && radius > 1e-6) || !center.is_finite() {
        return None;
    }
    let r2 = radius * radius;
    let mut sum = Vec3::ZERO;
    let mut count = 0usize;
    for p in &mesh.positions {
        let v = Vec3::from_array(*p);
        if !v.is_finite() {
            continue;
        }
        if side < 0.0 && v.x >= 0.0 {
            continue;
        }
        if side > 0.0 && v.x <= 0.0 {
            continue;
        }
        let d = v - center;
        if d.length_squared() <= r2 {
            sum += v;
            count += 1;
        }
    }
    if count < min_vertices.max(1) {
        return None;
    }
    let c = sum / count as f32;
    Some(if yz_only {
        Vec3::new(center.x, c.y, c.z)
    } else {
        c
    })
}

/// Refine `world[index]` toward its local vertex slice under the shared
/// clamps; returns the reference points untouched on the non-refined axes.
#[allow(clippy::too_many_arguments)]
fn refine_joint(
    mesh: &MeshData,
    canonical: Vec3,
    current: Vec3,
    radius: f32,
    max_disp: f32,
    side: f32,
    yz_only: bool,
    strength: f32,
    min_vertices: usize,
) -> Vec3 {
    let Some(centroid) = slice_centroid(mesh, current, radius, side, yz_only, min_vertices) else {
        return current;
    };
    let delta = if yz_only {
        Vec3::new(0.0, centroid.y - current.y, centroid.z - current.z)
    } else {
        centroid - current
    };
    let mut candidate = current + delta * strength;
    if yz_only {
        candidate.x = canonical.x;
    }
    let total = candidate - canonical;
    let dist = total.length();
    if dist > max_disp && dist > 1e-9 {
        candidate = canonical + total * (max_disp / dist);
    }
    if !candidate.is_finite() {
        return canonical;
    }
    candidate
}

fn name_pos(skeleton: &Skeleton, name: &str) -> Vec3 {
    skeleton
        .joint_index(name)
        .map(|i| skeleton.bind_positions()[i])
        .unwrap_or(Vec3::ZERO)
}

fn set_named(world: &mut [Vec3], skeleton: &Skeleton, name: &str, pos: Vec3) {
    if let Some(i) = skeleton.joint_index(name) {
        if i < world.len() {
            world[i] = pos;
        }
    }
}

fn map_point(p: Vec3, scale: f32, y0: f32) -> Vec3 {
    Vec3::new(p.x * scale, p.y * scale + y0, p.z * scale)
}

/// Build a new skeleton from the template's metadata with new world positions,
/// keeping exact joint names, parents, roles and limits.
fn rebuild_with_world(
    template: &Skeleton,
    world: &[Vec3],
    socket_world: &[Vec3],
) -> Skeleton {
    if world.len() != template.joints.len() {
        return template.clone();
    }
    let joints: Vec<JointDesc> = template
        .joints
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let local_pos = match t.parent {
                Some(p) if p < world.len() => world[i] - world[p],
                _ => world[i],
            };
            JointDesc {
                name: t.name.clone(),
                parent: t.parent,
                role: t.role,
                bind_local: Transform::from_pos(local_pos),
                inverse_bind: t.inverse_bind,
                limit: t.limit,
                bone_length: 0.0,
            }
        })
        .collect();
    let sockets: Vec<SocketDesc> = template
        .sockets
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let wp = socket_world.get(i).copied().unwrap_or(Vec3::ZERO);
            let parent_world = world.get(s.parent_joint).copied().unwrap_or(Vec3::ZERO);
            SocketDesc {
                name: s.name.clone(),
                parent_joint: s.parent_joint,
                local: Transform::from_pos(wp - parent_world),
            }
        })
        .collect();
    Skeleton::new(joints, sockets).unwrap_or_else(|_| template.clone())
}

/// Apply slice refinement and then revert any joint that would invert a bone
/// segment, stretch it beyond 2x / below 0.5x, or cross the symmetry plane.
fn apply_refinements(
    mesh: &MeshData,
    template: &Skeleton,
    canonical: &[Vec3],
    specs: &[RefineSpec],
    scale: f32,
    cfg: &HeroFitConfig,
) -> Vec<Vec3> {
    let mut world = canonical.to_vec();
    if !cfg.refine_enabled || cfg.refine_strength <= 0.0 || mesh.positions.is_empty() {
        return world;
    }
    let mut refined = vec![false; world.len()];
    for spec in specs {
        let Some(index) = template.joint_index(spec.name) else {
            continue;
        };
        if index >= world.len() {
            continue;
        }
        let canonical_pos = canonical[index];
        let side = if spec.side_from_x {
            if canonical_pos.x < -1e-4 {
                -1.0
            } else if canonical_pos.x > 1e-4 {
                1.0
            } else {
                0.0
            }
        } else {
            0.0
        };
        let radius = spec.radius * scale * cfg.limb_radius_scale;
        let max_disp = spec.max_disp * scale * cfg.max_refine_scale;
        let candidate = refine_joint(
            mesh,
            canonical_pos,
            world[index],
            radius,
            max_disp,
            side,
            spec.yz_only,
            cfg.refine_strength,
            cfg.min_slice_vertices,
        );
        if candidate.distance_squared(canonical_pos) > 1e-12 {
            world[index] = candidate;
            refined[index] = true;
        }
    }

    // Parent/child segment checks; repeat until no further reverts occur.
    let n = template.joints.len();
    for _ in 0..n {
        let mut changed = false;
        for (i, j) in template.joints.iter().enumerate() {
            if i >= world.len() || !refined[i] {
                continue;
            }
            let mut ok = world[i].is_finite();
            if ok {
                // Never cross the symmetry plane for side-tagged limbs.
                if canonical[i].x.abs() > 0.02 * scale && world[i].x * canonical[i].x < 0.0 {
                    ok = false;
                }
                if canonical[i].x.abs() > 0.15 * scale && world[i].x.abs() < 0.03 * scale {
                    ok = false;
                }
            }
            if ok {
                let check_segment = |a: usize, b: usize| -> bool {
                    if a >= world.len() || b >= world.len() {
                        return true;
                    }
                    let canon = canonical[b] - canonical[a];
                    let moved = world[b] - world[a];
                    if canon.length_squared() <= 1e-12 {
                        return true;
                    }
                    let dot = moved.normalize_or_zero().dot(canon.normalize_or_zero());
                    let ratio = moved.length() / canon.length();
                    dot >= 0.5 && ratio >= 0.5 && ratio <= 2.0
                };
                if let Some(p) = j.parent {
                    if p < i && !check_segment(p, i) {
                        ok = false;
                    }
                }
                if ok {
                    for (c, child) in template.joints.iter().enumerate() {
                        if child.parent == Some(i) && c < world.len() && !check_segment(i, c) {
                            ok = false;
                            break;
                        }
                    }
                }
            }
            if !ok {
                world[i] = canonical[i];
                refined[i] = false;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    world
}

/// Fit the 58-joint humanoid warrior skeleton to a sculpted A-pose mesh.
///
/// Canonical landmarks are authored for the 1.88 m hero mesh and scaled by
/// `mesh_height / 1.88`; limb joints are then gently pulled toward local
/// vertex slices without crossing symmetry planes or inverting bones.
pub fn fit_humanoid_warrior_to_mesh(mesh: &MeshData) -> Skeleton {
    fit_humanoid_warrior_with_config(mesh, &HeroFitConfig::default())
}

/// Same as [`fit_humanoid_warrior_to_mesh`] with explicit tuning.
pub fn fit_humanoid_warrior_with_config(mesh: &MeshData, config: &HeroFitConfig) -> Skeleton {
    let template = Skeleton::humanoid_warrior();
    let cfg = config.sanitized();
    let (scale, y0) = scale_params(mesh, 1.88, 1);
    let n = template.joints.len();
    // Canonical reference positions (1.88 m hero, +Y up, -Z forward, -X left).
    let mut reference = vec![Vec3::ZERO; n];
    let set = |world: &mut Vec<Vec3>, name: &str, pos: Vec3| {
        set_named(world, &template, name, pos);
    };

    set(&mut reference, "pelvis", Vec3::new(0.0, 1.00, 0.0));
    set(&mut reference, "spine", Vec3::new(0.0, 1.15, 0.0));
    set(&mut reference, "chest", Vec3::new(0.0, 1.33, 0.0));
    set(&mut reference, "neck", Vec3::new(0.0, 1.54, -0.02));
    set(&mut reference, "head", Vec3::new(0.0, 1.67, -0.08));
    set(&mut reference, "jaw", Vec3::new(0.0, 1.61, -0.14));

    for (sign, suffix) in [(-1.0f32, "l"), (1.0f32, "r")] {
        set(&mut reference, &format!("clavicle_{suffix}"), Vec3::new(sign * 0.07, 1.46, 0.01));
        set(&mut reference, &format!("upperarm_{suffix}"), Vec3::new(sign * 0.22, 1.43, 0.01));
        set(&mut reference, &format!("upperarm_twist_{suffix}"), Vec3::new(sign * 0.30, 1.31, 0.01));
        set(&mut reference, &format!("forearm_{suffix}"), Vec3::new(sign * 0.37, 1.21, 0.01));
        set(&mut reference, &format!("forearm_twist_{suffix}"), Vec3::new(sign * 0.44, 1.09, -0.03));
        set(&mut reference, &format!("hand_{suffix}"), Vec3::new(sign * 0.50, 0.94, -0.07));

        set(&mut reference, &format!("thigh_{suffix}"), Vec3::new(sign * 0.13, 0.92, 0.01));
        set(&mut reference, &format!("thigh_twist_{suffix}"), Vec3::new(sign * 0.145, 0.70, 0.05));
        set(&mut reference, &format!("shin_{suffix}"), Vec3::new(sign * 0.157, 0.48, 0.09));
        set(&mut reference, &format!("foot_{suffix}"), Vec3::new(sign * 0.182, 0.10, 0.11));
        set(&mut reference, &format!("toe_{suffix}"), Vec3::new(sign * 0.192, 0.03, -0.04));

        // Fingers fan downward-outward along the forearm-to-hand direction,
        // spread slightly in Z ([-0.028, +0.024] offsets from the hand plane).
        let finger_names = ["thumb", "index", "middle", "ring", "pinky"];
        let z_offsets = [-0.028, -0.014, 0.0, 0.012, 0.024];
        let y_offsets = [-0.012, -0.004, 0.0, 0.001, -0.004];
        for (f, fname) in finger_names.iter().enumerate() {
            let p1 = Vec3::new(
                sign * 0.52,
                0.898 + y_offsets[f],
                -0.07 + z_offsets[f],
            );
            let p2 = Vec3::new(
                sign * 0.537,
                0.850 + y_offsets[f] * 1.1,
                -0.081 + z_offsets[f] * 1.15,
            );
            set(&mut reference, &format!("{fname}_01_{suffix}"), p1);
            set(&mut reference, &format!("{fname}_02_{suffix}"), p2);
        }
    }

    // Secondary chains stay proportional to the fitted head and chest: keep
    // the template's anchor-relative offsets on top of the fitted anchor.
    let secondary = [
        ("plume_0", "head"),
        ("plume_1", "head"),
        ("plume_2", "head"),
        ("braid_0", "head"),
        ("braid_1", "head"),
        ("braid_2", "head"),
        ("cape_l_0", "chest"),
        ("cape_l_1", "chest"),
        ("cape_r_0", "chest"),
        ("cape_r_1", "chest"),
    ];
    for (name, anchor_name) in secondary {
        let Some(anchor_idx) = template.joint_index(anchor_name) else {
            continue;
        };
        let template_anchor = name_pos(&template, anchor_name);
        let template_pos = name_pos(&template, name);
        let rel = template_pos - template_anchor;
        let anchored = reference[anchor_idx] + rel;
        set(&mut reference, name, anchored);
    }

    let canonical: Vec<Vec3> = reference.iter().map(|&p| map_point(p, scale, y0)).collect();

    let specs = [
        RefineSpec { name: "upperarm_l", radius: 0.075, max_disp: 0.022, side_from_x: true, yz_only: false },
        RefineSpec { name: "upperarm_r", radius: 0.075, max_disp: 0.022, side_from_x: true, yz_only: false },
        RefineSpec { name: "upperarm_twist_l", radius: 0.070, max_disp: 0.022, side_from_x: true, yz_only: false },
        RefineSpec { name: "upperarm_twist_r", radius: 0.070, max_disp: 0.022, side_from_x: true, yz_only: false },
        RefineSpec { name: "forearm_l", radius: 0.070, max_disp: 0.022, side_from_x: true, yz_only: false },
        RefineSpec { name: "forearm_r", radius: 0.070, max_disp: 0.022, side_from_x: true, yz_only: false },
        RefineSpec { name: "forearm_twist_l", radius: 0.065, max_disp: 0.022, side_from_x: true, yz_only: false },
        RefineSpec { name: "forearm_twist_r", radius: 0.065, max_disp: 0.022, side_from_x: true, yz_only: false },
        RefineSpec { name: "hand_l", radius: 0.060, max_disp: 0.025, side_from_x: true, yz_only: false },
        RefineSpec { name: "hand_r", radius: 0.060, max_disp: 0.025, side_from_x: true, yz_only: false },
        RefineSpec { name: "thigh_l", radius: 0.085, max_disp: 0.025, side_from_x: true, yz_only: false },
        RefineSpec { name: "thigh_r", radius: 0.085, max_disp: 0.025, side_from_x: true, yz_only: false },
        RefineSpec { name: "thigh_twist_l", radius: 0.080, max_disp: 0.025, side_from_x: true, yz_only: false },
        RefineSpec { name: "thigh_twist_r", radius: 0.080, max_disp: 0.025, side_from_x: true, yz_only: false },
        RefineSpec { name: "shin_l", radius: 0.080, max_disp: 0.025, side_from_x: true, yz_only: false },
        RefineSpec { name: "shin_r", radius: 0.080, max_disp: 0.025, side_from_x: true, yz_only: false },
        RefineSpec { name: "foot_l", radius: 0.070, max_disp: 0.020, side_from_x: true, yz_only: false },
        RefineSpec { name: "foot_r", radius: 0.070, max_disp: 0.020, side_from_x: true, yz_only: false },
        RefineSpec { name: "toe_l", radius: 0.060, max_disp: 0.020, side_from_x: true, yz_only: false },
        RefineSpec { name: "toe_r", radius: 0.060, max_disp: 0.020, side_from_x: true, yz_only: false },
    ];
    let world = apply_refinements(mesh, &template, &canonical, &specs, scale, &cfg);

    // Sockets rebuilt against the fitted joints; offsets scale with the model.
    let mut socket_world = Vec::with_capacity(template.sockets.len());
    let hand_r = world[template.joint_index("hand_r").unwrap_or(0)];
    let hand_l = world[template.joint_index("hand_l").unwrap_or(0)];
    let head = world[template.joint_index("head").unwrap_or(0)];
    let chest = world[template.joint_index("chest").unwrap_or(0)];
    let hand_r_grip = hand_r + Vec3::new(0.02, -0.03, -0.01) * scale;
    let hand_l_grip = hand_l + Vec3::new(-0.02, -0.03, -0.01) * scale;
    for s in &template.sockets {
        let wp = match s.name.as_str() {
            "hand_r_grip" => hand_r_grip,
            "hand_l_grip" => hand_l_grip,
            "hilt_secondary" => hand_l_grip + Vec3::new(0.0, -0.01, -0.03) * scale,
            "blade_base" => hand_r_grip + Vec3::new(0.0, 0.0, -0.04) * scale,
            "blade_tip" => hand_r_grip + Vec3::new(0.0, 0.0, -1.39) * scale,
            "cape_pin_l" => map_point(Vec3::new(-0.17, 1.44, 0.13), scale, y0),
            "cape_pin_r" => map_point(Vec3::new(0.17, 1.44, 0.13), scale, y0),
            "back_sheath" => chest + Vec3::new(0.0, -0.05, 0.16) * scale,
            "mouth_vfx" => head + Vec3::new(0.0, -0.06, -0.06) * scale,
            _ => world.get(s.parent_joint).copied().unwrap_or(Vec3::ZERO),
        };
        socket_world.push(wp);
    }
    rebuild_with_world(&template, &world, &socket_world)
}


// =====================================================================================
// Mesh-adaptive anatomical fitting helpers
// =====================================================================================

/// Per-vertex surface-area weights (one third of each incident triangle's area).
/// Area weighting stops thin dense spikes or fins from pulling slice centroids
/// away from the volume they belong to.
fn surface_area_weights(mesh: &MeshData) -> Vec<f32> {
    let n = mesh.positions.len();
    let mut w = vec![0.0f32; n];
    let mut any = false;
    for tri in mesh.indices.chunks_exact(3) {
        let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if a >= n || b >= n || c >= n {
            continue;
        }
        let pa = Vec3::from_array(mesh.positions[a]);
        let pb = Vec3::from_array(mesh.positions[b]);
        let pc = Vec3::from_array(mesh.positions[c]);
        if !pa.is_finite() || !pb.is_finite() || !pc.is_finite() {
            continue;
        }
        let area = 0.5 * (pb - pa).cross(pc - pa).length();
        if area.is_finite() && area > 1e-12 {
            let share = area / 3.0;
            w[a] += share;
            w[b] += share;
            w[c] += share;
            any = true;
        }
    }
    if !any {
        for x in &mut w {
            *x = 1.0;
        }
    }
    w
}

/// Deterministic ray-cast inside test used only to settle fitted joints into
/// the mesh volume when a surface landmark sits a few centimetres outside.
fn point_inside_mesh(mesh: &MeshData, p: Vec3) -> bool {
    if !p.is_finite() {
        return false;
    }
    let dir = Vec3::new(0.927, 0.287, 0.241).normalize();
    let n = mesh.positions.len();
    let mut hits = 0usize;
    for tri in mesh.indices.chunks_exact(3) {
        let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if a >= n || b >= n || c >= n {
            continue;
        }
        let v0 = Vec3::from_array(mesh.positions[a]);
        let v1 = Vec3::from_array(mesh.positions[b]);
        let v2 = Vec3::from_array(mesh.positions[c]);
        if !v0.is_finite() || !v1.is_finite() || !v2.is_finite() {
            continue;
        }
        let e1 = v1 - v0;
        let e2 = v2 - v0;
        let h = dir.cross(e2);
        let det = e1.dot(h);
        if det.abs() < 1e-10 {
            continue;
        }
        let inv = 1.0 / det;
        let s = p - v0;
        let u = inv * s.dot(h);
        if !(0.0..=1.0).contains(&u) {
            continue;
        }
        let q = s.cross(e1);
        let v = inv * dir.dot(q);
        if v < 0.0 || u + v > 1.0 {
            continue;
        }
        let t = inv * e2.dot(q);
        if t > 1e-6 {
            hits += 1;
        }
    }
    hits % 2 == 1
}

/// Nudge `p` into the mesh volume if it landed just outside the surface,
/// preferring small moves toward `toward` (an interior anchor) then downward.
fn settle_inside(mesh: &MeshData, p: Vec3, toward: Vec3, step: f32) -> Vec3 {
    if !p.is_finite() {
        return p;
    }
    if point_inside_mesh(mesh, p) {
        return p;
    }
    let to = toward - p;
    let tdir = if to.is_finite() && to.length_squared() > 1e-10 {
        to.normalize()
    } else {
        Vec3::NEG_Y
    };
    let candidates = [tdir, Vec3::NEG_Y, Vec3::NEG_Z, Vec3::Z, Vec3::X, Vec3::NEG_X, Vec3::Y];
    for k in 1..=6 {
        let offset = step * k as f32;
        for &d in &candidates {
            let q = p + d * offset;
            if point_inside_mesh(mesh, q) {
                return q;
            }
        }
    }
    p
}

/// Area-weighted centroid of vertices inside an axis-aligned slab/window.
#[allow(clippy::too_many_arguments)]
fn slab_centroid(
    mesh: &MeshData,
    vw: &[f32],
    z_center: f32,
    z_half: f32,
    x_center: f32,
    x_half: f32,
    y_lo: f32,
    y_hi: f32,
) -> Option<(Vec3, usize, f32)> {
    if !(z_center.is_finite()
        && z_half.is_finite()
        && z_half > 0.0
        && x_center.is_finite()
        && x_half.is_finite()
        && x_half > 0.0
        && y_lo.is_finite()
        && y_hi.is_finite())
    {
        return None;
    }
    let mut sum = Vec3::ZERO;
    let mut wsum = 0.0f32;
    let mut count = 0usize;
    for (i, p) in mesh.positions.iter().enumerate() {
        let v = Vec3::from_array(*p);
        if !v.is_finite() {
            continue;
        }
        if (v.z - z_center).abs() > z_half
            || (v.x - x_center).abs() > x_half
            || v.y < y_lo
            || v.y > y_hi
        {
            continue;
        }
        let w = vw.get(i).copied().unwrap_or(0.0);
        if !w.is_finite() || w <= 0.0 {
            continue;
        }
        sum += v * w;
        wsum += w;
        count += 1;
    }
    if count == 0 || wsum <= 1e-12 {
        None
    } else {
        let c = sum / wsum;
        if c.is_finite() {
            Some((c, count, wsum))
        } else {
            None
        }
    }
}

/// Area-weighted centroid of vertices within a thick plane slice (used by the
/// progressive centerline tracer for curved tails and limbs).
fn weighted_plane_slice(
    mesh: &MeshData,
    vw: &[f32],
    center: Vec3,
    dir: Vec3,
    half: f32,
    radius: f32,
    side: f32,
) -> Option<(Vec3, usize, f32)> {
    let d = dir.normalize_or_zero();
    if d.length_squared() < 0.5 || !center.is_finite() || !(half > 0.0 && radius > 0.0) {
        return None;
    }
    let r2 = radius * radius;
    let mut sum = Vec3::ZERO;
    let mut wsum = 0.0f32;
    let mut count = 0usize;
    for (i, p) in mesh.positions.iter().enumerate() {
        let v = Vec3::from_array(*p);
        if !v.is_finite() {
            continue;
        }
        if side < 0.0 && v.x >= 0.0 {
            continue;
        }
        if side > 0.0 && v.x <= 0.0 {
            continue;
        }
        let rel = v - center;
        let t = rel.dot(d);
        if t.abs() > half {
            continue;
        }
        let perp = rel - d * t;
        if perp.length_squared() > r2 {
            continue;
        }
        let w = vw.get(i).copied().unwrap_or(0.0);
        if !w.is_finite() || w <= 0.0 {
            continue;
        }
        sum += v * w;
        wsum += w;
        count += 1;
    }
    if count == 0 || wsum <= 1e-12 {
        None
    } else {
        let c = sum / wsum;
        if c.is_finite() {
            Some((c, count, wsum))
        } else {
            None
        }
    }
}

/// Progressive centerline tracer: advance along the tangent, recentre on the
/// area-weighted cross-section centroid and follow the finite-difference tangent.
#[allow(clippy::too_many_arguments)]
fn trace_centerline(
    mesh: &MeshData,
    vw: &[f32],
    seed: Vec3,
    dir: Vec3,
    step: f32,
    half: f32,
    radius: f32,
    max_steps: usize,
    min_verts: usize,
    tang_alpha: f32,
) -> Vec<Vec3> {
    let mut path = Vec::new();
    if !seed.is_finite() || !dir.is_finite() || dir.length_squared() < 1e-10 || step <= 0.0 {
        return path;
    }
    path.push(seed);
    let mut p = seed;
    let mut d = dir.normalize();
    for _ in 0..max_steps {
        let mut slice = weighted_plane_slice(mesh, vw, p, d, half, radius, 0.0);
        if slice.is_none() {
            slice = weighted_plane_slice(mesh, vw, p, d, half * 1.5, radius * 1.15, 0.0);
        }
        let Some((c, count, wsum)) = slice else { break };
        if count < min_verts || wsum <= 1e-10 {
            break;
        }
        path.push(c);
        let len = path.len();
        if len >= 3 {
            let dv = path[len - 1] - path[len - 3];
            let dn = dv.length();
            if dn > 1e-6 {
                let dv = dv / dn;
                let blended = d * tang_alpha + dv * (1.0 - tang_alpha);
                d = if blended.length_squared() > 1e-8 {
                    blended.normalize()
                } else {
                    dv
                };
            }
        }
        p = c + d * step;
        if !p.is_finite() {
            break;
        }
    }
    path
}

fn sample_path_y(path: &[Vec3], y: f32) -> Option<Vec3> {
    if path.is_empty() || !y.is_finite() {
        return None;
    }
    for w in path.windows(2) {
        let (a, b) = (w[0], w[1]);
        let dy = b.y - a.y;
        if dy.abs() > 1e-6 && (a.y - y) * (b.y - y) <= 0.0 {
            let t = ((y - a.y) / dy).clamp(0.0, 1.0);
            let p = a.lerp(b, t);
            if p.is_finite() {
                return Some(p);
            }
        }
    }
    path.iter()
        .copied()
        .filter(|p| p.is_finite())
        .min_by(|a, b| {
            (a.y - y)
                .abs()
                .partial_cmp(&(b.y - y).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
}

fn sample_polyline_fraction(poly: &[Vec3], frac: f32) -> Option<Vec3> {
    if poly.is_empty() {
        return None;
    }
    if poly.len() == 1 {
        return poly[0].is_finite().then_some(poly[0]);
    }
    let mut cum = Vec::with_capacity(poly.len());
    let mut total = 0.0f32;
    cum.push(0.0);
    for w in poly.windows(2) {
        let d = w[0].distance(w[1]);
        total += if d.is_finite() { d } else { 0.0 };
        cum.push(total);
    }
    if !(total > 1e-6) {
        return poly.iter().copied().find(|p| p.is_finite());
    }
    let t = frac.clamp(0.0, 1.0) * total;
    for i in 1..poly.len() {
        if cum[i] >= t {
            let span = (cum[i] - cum[i - 1]).max(1e-12);
            let a = ((t - cum[i - 1]) / span).clamp(0.0, 1.0);
            let p = poly[i - 1].lerp(poly[i], a);
            return p.is_finite().then_some(p);
        }
    }
    poly.last().copied().filter(|p| p.is_finite())
}

fn smooth_polyline_in_place(poly: &mut [Vec3], iterations: usize) {
    if poly.len() < 3 {
        return;
    }
    for _ in 0..iterations {
        let prev = poly.to_vec();
        for i in 1..poly.len() - 1 {
            let p = prev[i - 1] * 0.25 + prev[i] * 0.5 + prev[i + 1] * 0.25;
            if p.is_finite() {
                poly[i] = p;
            }
        }
    }
}

/// Apply mesh-adaptive anatomical fitting to the winged quadruped skeleton.
/// Returns the fitted `jaw_tip` socket position when the mesh yielded one.
fn refine_wyvern_anatomy(
    mesh: &MeshData,
    template: &Skeleton,
    world: &mut [Vec3],
    scale: f32,
    y0: f32,
    cfg: &HeroFitConfig,
) -> Option<Vec3> {
    let bounds = mesh_bounds(mesh)?;
    let (mesh_min, mesh_max) = bounds;
    let vw = surface_area_weights(mesh);
    let min_slice = cfg.min_slice_vertices.max(4);
    let joint = |name: &str| template.joint_index(name);

    // --- 1. Axial chain: pelvis -> spine -> chest -> neck ---------------------
    let axial_specs: [(&str, f32, f32, f32, f32); 8] = [
        ("pelvis", 0.40, 1.00, 1.85, 0.75),
        ("spine_0", 0.10, 1.00, 1.85, 0.70),
        ("spine_1", -0.22, 1.00, 1.90, 0.65),
        ("spine_2", -0.58, 1.00, 1.95, 0.60),
        ("chest", -0.95, 1.10, 2.00, 0.55),
        ("neck_0", -1.35, 1.20, 2.00, 0.52),
        ("neck_1", -1.72, 1.20, 2.00, 0.50),
        ("neck_2", -2.00, 1.15, 2.00, 0.48),
    ];
    for &(name, zr, ylo, yhi, xw) in &axial_specs {
        if let Some(i) = joint(name) {
            if i < world.len() {
                if let Some((c, count, wsum)) = slab_centroid(
                    mesh,
                    &vw,
                    zr * scale,
                    0.10 * scale,
                    0.0,
                    xw * scale,
                    y0 + ylo * scale,
                    y0 + yhi * scale,
                ) {
                    if count >= min_slice.max(20) && wsum > 0.0 {
                        world[i] = c;
                    }
                }
            }
        }
    }

    // --- 2. Head (cranium) and jaw (hinge + mandible tip) --------------------
    if let (Some(neck2_i), Some(head_i), Some(jaw_i)) =
        (joint("neck_2"), joint("head"), joint("jaw"))
    {
        let neck2 = world.get(neck2_i).copied().unwrap_or(Vec3::ZERO);
        if let Some((c, count, _)) = slab_centroid(
            mesh,
            &vw,
            neck2.z - 0.185 * scale,
            0.265 * scale,
            neck2.x,
            0.60 * scale,
            neck2.y - 0.05 * scale,
            mesh_max.y + 1.0,
        ) {
            if count >= min_slice.max(30) {
                world[head_i] = c;
            }
        }
        let head = world.get(head_i).copied().unwrap_or(Vec3::ZERO);
        if let Some((c, count, _)) = slab_centroid(
            mesh,
            &vw,
            head.z + 0.05 * scale,
            0.10 * scale,
            head.x,
            0.22 * scale,
            head.y - 0.55 * scale,
            head.y - 0.20 * scale,
        ) {
            if count >= min_slice.max(10) {
                world[jaw_i] = c;
            }
        }
        let jaw = world.get(jaw_i).copied().unwrap_or(Vec3::ZERO);
        let mut jaw_tip = jaw + Vec3::new(0.0, -0.30 * scale, -0.35 * scale);
        if let Some((c, count, _)) = slab_centroid(
            mesh,
            &vw,
            jaw.z - 0.51 * scale,
            0.29 * scale,
            jaw.x + 0.05 * scale,
            0.40 * scale,
            y0,
            jaw.y - 0.20 * scale,
        ) {
            if count >= min_slice.max(8) && c.is_finite() {
                jaw_tip = c;
            }
        }
        // Decorative head children stay on the head/jaw silhouette.
        let horn_base = head;
        for (sign, suffix) in [(-1.0f32, "l"), (1.0f32, "r")] {
            let mut sum = Vec3::ZERO;
            let mut wsum = 0.0f32;
            let mut count = 0usize;
            for (vi, pos) in mesh.positions.iter().enumerate() {
                let v = Vec3::from_array(*pos);
                if !v.is_finite() || v.distance(horn_base) > 0.9 * scale {
                    continue;
                }
                if v.y < head.y + 0.08 * scale {
                    continue;
                }
                if sign < 0.0 && v.x > head.x - 0.02 * scale {
                    continue;
                }
                if sign > 0.0 && v.x < head.x + 0.02 * scale {
                    continue;
                }
                let w = vw.get(vi).copied().unwrap_or(0.0);
                if w > 0.0 && w.is_finite() {
                    sum += v * w;
                    wsum += w;
                    count += 1;
                }
            }
            if count >= min_slice && wsum > 1e-9 {
                let c = sum / wsum;
                if let Some(i) = joint(&format!("horn_0_{suffix}")) {
                    if i < world.len() {
                        world[i] = head.lerp(c, 0.45);
                    }
                }
                if let Some(i) = joint(&format!("horn_1_{suffix}")) {
                    if i < world.len() {
                        world[i] = head.lerp(c, 0.95);
                    }
                }
            }
            if let Some(i) = joint(&format!("ear_{suffix}")) {
                if i < world.len() {
                    world[i] = head + Vec3::new(sign * 0.30 * scale, 0.02 * scale, 0.05 * scale);
                }
            }
            if let Some(i) = joint(&format!("mandible_{suffix}")) {
                if i < world.len() {
                    world[i] = jaw + Vec3::new(sign * 0.24 * scale, 0.05 * scale, -0.20 * scale);
                }
            }
        }
        let neck2_pos = world.get(neck2_i).copied().unwrap_or(neck2);
        for m in 0..4 {
            if let Some(i) = joint(&format!("mane_{m}")) {
                if i < world.len() {
                    world[i] = neck2_pos
                        + Vec3::new(
                            0.0,
                            (0.12 + 0.03 * m as f32) * scale,
                            (0.08 + 0.20 * m as f32) * scale,
                        );
                }
            }
        }
        // fallthrough to tail/legs/wings
        let _ = jaw_tip; // used after the remaining sections below
        return refine_wyvern_tail_legs_wings(
            mesh,
            template,
            world,
            &vw,
            scale,
            y0,
            min_slice,
            mesh_min,
            mesh_max,
            Some(jaw_tip),
        );
    }
    refine_wyvern_tail_legs_wings(
        mesh, template, world, &vw, scale, y0, min_slice, mesh_min, mesh_max, None,
    )
}

#[allow(clippy::too_many_arguments)]
fn refine_wyvern_tail_legs_wings(
    mesh: &MeshData,
    template: &Skeleton,
    world: &mut [Vec3],
    vw: &[f32],
    scale: f32,
    y0: f32,
    min_slice: usize,
    mesh_min: Vec3,
    mesh_max: Vec3,
    jaw_tip_in: Option<Vec3>,
) -> Option<Vec3> {
    let joint = |name: &str| template.joint_index(name);
    let _ = mesh_min;

    // --- 3. Curved 8-bone tail: trace the actual centerline ------------------
    if let (Some(t0_i), Some(t1_i), Some(pelvis_i)) =
        (joint("tail_0"), joint("tail_1"), joint("pelvis"))
    {
        let tail1_ref = world.get(t1_i).copied().unwrap_or(Vec3::ZERO);
        let pelvis = world.get(pelvis_i).copied().unwrap_or(Vec3::ZERO);
        let seed_opt = slab_centroid(
            mesh,
            vw,
            tail1_ref.z,
            0.07 * scale,
            tail1_ref.x,
            0.80 * scale,
            y0 + 0.50 * scale,
            y0 + 1.90 * scale,
        );
        if let Some((seed, count, _)) = seed_opt {
            if count >= min_slice.max(10) {
                let step = 0.15 * scale;
                let half = 0.075 * scale;
                let radius = 0.24 * scale;
                let trace_min = min_slice.max(4);
                let fwd = trace_centerline(
                    mesh,
                    vw,
                    seed,
                    Vec3::Z,
                    step,
                    half,
                    radius,
                    64,
                    trace_min,
                    0.4,
                );
                let bwd = trace_centerline(
                    mesh,
                    vw,
                    seed,
                    Vec3::NEG_Z,
                    step,
                    half,
                    radius,
                    14,
                    trace_min,
                    0.4,
                );
                if fwd.len() >= 3 {
                    let root_z = world.get(t0_i).copied().unwrap_or(Vec3::new(0.0, 0.0, 0.85 * scale)).z;
                    let mut poly: Vec<Vec3> = Vec::new();
                    if bwd.len() > 1 {
                        let idx = bwd
                            .iter()
                            .enumerate()
                            .min_by(|(_, a), (_, b)| {
                                (a.z - root_z)
                                    .abs()
                                    .partial_cmp(&(b.z - root_z).abs())
                                    .unwrap_or(std::cmp::Ordering::Equal)
                            })
                            .map(|(i, _)| i)
                            .unwrap_or(0);
                        poly.extend(bwd[..=idx].iter().rev().copied());
                        if !fwd.is_empty() {
                            poly.extend_from_slice(&fwd[1..]);
                        }
                    } else {
                        poly.extend_from_slice(&fwd);
                    }
                    if poly.len() >= 4 {
                        smooth_polyline_in_place(&mut poly, 2);
                        for k in 0..8usize {
                            if let Some(i) = joint(&format!("tail_{k}")) {
                                if i < world.len() {
                                    let frac = k as f32 / 8.0;
                                    if let Some(mut p) = sample_polyline_fraction(&poly, frac) {
                                        if k == 0 {
                                            p = p.lerp(pelvis, 0.20);
                                        }
                                        world[i] = settle_inside(mesh, p, pelvis, 0.025 * scale);
                                    }
                                }
                            }
                        }
                        let tail7 = joint("tail_7")
                            .and_then(|i| world.get(i).copied())
                            .unwrap_or(pelvis);
                        let fin_base = sample_polyline_fraction(&poly, 0.95).unwrap_or(tail7);
                        for (k, sign) in [(0usize, 1.0f32), (1, -1.0)] {
                            if let Some(i) = joint(&format!("tail_fin_{k}")) {
                                if i < world.len() {
                                    let p = fin_base + Vec3::new(sign * 0.06 * scale, 0.0, 0.0);
                                    world[i] = settle_inside(mesh, p, tail7, 0.025 * scale);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // --- 4. Four digitigrade legs: paw clusters + centerline trace ------------
    let leg_labels = ["front_l", "front_r", "hind_l", "hind_r"];
    let mut leg_claws: [(Vec3, usize); 4] = [(Vec3::ZERO, 0); 4];
    for (li, label) in leg_labels.iter().enumerate() {
        if let Some(i) = joint(&format!("claw_{label}")) {
            leg_claws[li] = (world.get(i).copied().unwrap_or(Vec3::ZERO), i);
        }
    }
    let mut leg_verts: [Vec<usize>; 4] = Default::default();
    let paw_y_max = y0 + 0.42 * scale;
    let paw_x_min = 0.25 * scale;
    for (vi, pos) in mesh.positions.iter().enumerate() {
        let v = Vec3::from_array(*pos);
        if !v.is_finite() || v.y > paw_y_max || v.x.abs() < paw_x_min {
            continue;
        }
        let mut best = 0usize;
        let mut best_d = f32::INFINITY;
        for (li, &(claw_ref, _)) in leg_claws.iter().enumerate() {
            let dx = v.x - claw_ref.x;
            let dz = v.z - claw_ref.z;
            let d = dx * dx + dz * dz;
            if d < best_d {
                best_d = d;
                best = li;
            }
        }
        if best_d.is_finite() {
            leg_verts[best].push(vi);
        }
    }
    let chest_pos = joint("chest")
        .and_then(|i| world.get(i).copied())
        .unwrap_or(Vec3::ZERO);
    let pelvis_pos = joint("pelvis")
        .and_then(|i| world.get(i).copied())
        .unwrap_or(Vec3::ZERO);
    for (li, label) in leg_labels.iter().enumerate() {
        let ids = &leg_verts[li];
        if ids.len() < min_slice.max(12) {
            continue;
        }
        let mut paw_sum = Vec3::ZERO;
        let mut paw_w = 0.0f32;
        let mut zmin = f32::INFINITY;
        let mut zmax = f32::NEG_INFINITY;
        for &vi in ids {
            let v = Vec3::from_array(mesh.positions[vi]);
            let w = vw.get(vi).copied().unwrap_or(0.0);
            if !v.is_finite() || !(w > 0.0) {
                continue;
            }
            paw_sum += v * w;
            paw_w += w;
            zmin = zmin.min(v.z);
            zmax = zmax.max(v.z);
        }
        if !(paw_w > 1e-9) || !zmin.is_finite() || !zmax.is_finite() {
            continue;
        }
        let paw_c = paw_sum / paw_w;
        let front_z = zmin + 0.08 * (zmax - zmin);
        let mut claw_sum = Vec3::ZERO;
        let mut claw_w = 0.0f32;
        for &vi in ids {
            let v = Vec3::from_array(mesh.positions[vi]);
            if v.is_finite() && v.z <= front_z {
                let w = vw.get(vi).copied().unwrap_or(0.0);
                if w > 0.0 {
                    claw_sum += v * w;
                    claw_w += w;
                }
            }
        }
        let claw_pt = if claw_w > 1e-9 {
            claw_sum / claw_w
        } else {
            Vec3::new(paw_c.x, y0 + 0.08 * scale, zmin)
        };
        let seed = Vec3::new(paw_c.x, y0 + 0.18 * scale, paw_c.z);
        let trace = trace_centerline(
            mesh,
            vw,
            seed,
            Vec3::Y,
            0.10 * scale,
            0.055 * scale,
            0.26 * scale,
            32,
            min_slice.max(4),
            0.45,
        );
        if trace.len() < 5 {
            continue;
        }
        let hip_i = joint(&format!("thigh_{label}"));
        let shin_i = joint(&format!("shin_{label}"));
        let foot_i = joint(&format!("foot_{label}"));
        let toe_i = joint(&format!("toe_{label}"));
        let claw_i = joint(&format!("claw_{label}"));
        let hip_y = hip_i.and_then(|i| world.get(i).map(|p| p.y)).unwrap_or(1.55 * scale + y0);
        let hock_y = foot_i.and_then(|i| world.get(i).map(|p| p.y)).unwrap_or(0.52 * scale + y0);
        let ball_y = toe_i.and_then(|i| world.get(i).map(|p| p.y)).unwrap_or(0.145 * scale + y0);
        let Some(mut hip_pt) = sample_path_y(&trace, hip_y) else { continue };
        let Some(mut hock_pt) = sample_path_y(&trace, hock_y) else { continue };
        let Some(mut ball_pt) = sample_path_y(&trace, ball_y) else { continue };
        let parent = if label.starts_with("front") {
            chest_pos
        } else {
            pelvis_pos
        };
        hip_pt = hip_pt.lerp(parent, 0.22);
        let knee_y = hock_pt.y + 0.55 * (hip_pt.y - hock_pt.y);
        let mut knee_pt = sample_path_y(&trace, knee_y).unwrap_or(hock_pt);
        let hip_pt = settle_inside(mesh, hip_pt, parent, 0.02 * scale);
        knee_pt = settle_inside(mesh, knee_pt, hip_pt, 0.02 * scale);
        hock_pt = settle_inside(mesh, hock_pt, knee_pt, 0.02 * scale);
        ball_pt = settle_inside(mesh, ball_pt, hock_pt, 0.02 * scale);
        let claw_pt = settle_inside(mesh, claw_pt, ball_pt, 0.02 * scale);
        for (idx_opt, p) in [
            (hip_i, hip_pt),
            (shin_i, knee_pt),
            (foot_i, hock_pt),
            (toe_i, ball_pt),
            (claw_i, claw_pt),
        ] {
            if let Some(i) = idx_opt {
                if i < world.len() && p.is_finite() {
                    world[i] = p;
                }
            }
        }
    }

    // --- 5. Colossal wings: trace the leading edge to the real wingtips -------
    let height = (mesh_max.y - mesh_min.y).max(1e-4);
    for (side, suffix) in [(-1.0f32, "l"), (1.0f32, "r")] {
        let mut half_span = 0.0f32;
        for p in &mesh.positions {
            let v = Vec3::from_array(*p);
            if v.is_finite() {
                half_span = half_span.max(v.x * side);
            }
        }
        if !(half_span > 1.0 * scale) {
            continue;
        }
        let mask_wing = |v: Vec3| -> bool {
            v.is_finite()
                && v.x * side > 0.07 * half_span
                && (v.y - mesh_min.y) > 0.45 * height
        };
        let bin_w = 0.10 * scale;
        let u_start = 0.30 * scale;
        let mut curve: Vec<Vec3> = Vec::new();
        let mut prev_u = 0.0f32;
        let mut u0 = u_start;
        while u0 < half_span {
            let mut ys: Vec<f32> = Vec::new();
            for p in &mesh.positions {
                let v = Vec3::from_array(*p);
                if !mask_wing(v) {
                    continue;
                }
                let u = v.x * side;
                if u >= u0 && u < u0 + bin_w {
                    if let Some(&prev) = curve.last() {
                        // Keep following the leading-edge ridge; lower finger
                        // tips on a fan membrane must not pull the curve away.
                        if v.y < prev.y - 0.30 * scale || (v.z - prev.z).abs() > 0.55 * scale {
                            continue;
                        }
                    }
                    ys.push(v.y);
                }
            }
            if ys.len() >= min_slice.max(8) {
                ys.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                let take = ((ys.len() as f32 * 0.10).ceil() as usize).clamp(4, ys.len());
                let threshold = ys[ys.len() - take];
                let mut sum = Vec3::ZERO;
                let mut wsum = 0.0f32;
                let mut count = 0usize;
                for (vi, p) in mesh.positions.iter().enumerate() {
                    let v = Vec3::from_array(*p);
                    if !mask_wing(v) || v.y < threshold {
                        continue;
                    }
                    let u = v.x * side;
                    if u < u0 || u >= u0 + bin_w {
                        continue;
                    }
                    if let Some(&prev) = curve.last() {
                        if v.y < prev.y - 0.30 * scale || (v.z - prev.z).abs() > 0.55 * scale {
                            continue;
                        }
                    }
                    let w = vw.get(vi).copied().unwrap_or(0.0);
                    if w > 0.0 && w.is_finite() {
                        sum += v * w;
                        wsum += w;
                        count += 1;
                    }
                }
                if count >= 1 && wsum > 1e-10 {
                    let c = sum / wsum;
                    if c.is_finite() {
                        let mut u = (c.x * side).abs().clamp(0.0, half_span);
                        if u < prev_u + 0.01 * scale {
                            u = (prev_u + 0.01 * scale).min(half_span);
                        }
                        prev_u = u;
                        curve.push(Vec3::new(side * u, c.y, c.z));
                    }
                }
            }
            // Sparse/occluded bins are skipped rather than ending the ridge;
            // secondary fingers past the leading finger are excluded by the
            // continuity filter above and remain covered by the wingtip joint.
            u0 += bin_w;
        }
        if curve.len() >= 3 {
            let kernel = [0.111_111_1f32, 0.222_222_2, 0.333_333_3, 0.222_222_2, 0.111_111_1];
            let src = curve.clone();
            for i in 0..curve.len() {
                let mut y = 0.0f32;
                let mut z = 0.0f32;
                for (k, &kw) in kernel.iter().enumerate() {
                    let off = k as isize - 2;
                    let idx = (i as isize + off).clamp(0, src.len() as isize - 1) as usize;
                    y += src[idx].y * kw;
                    z += src[idx].z * kw;
                }
                curve[i].y = y;
                curve[i].z = z;
            }
            let names = [
                "wing_shoulder",
                "wing_elbow",
                "wing_wrist",
                "wing_tip",
                "wing_claw",
            ];
            let fracs = [0.0f32, 0.25, 0.50, 0.75, 1.0];
            let mut prev_pt = chest_pos;
            let mut fitted_pts: [Option<Vec3>; 5] = [None; 5];
            for (k, &frac) in fracs.iter().enumerate() {
                let Some(pt) = sample_polyline_fraction(&curve, frac) else {
                    continue;
                };
                let target = if k == 0 { chest_pos } else { prev_pt };
                let settled = settle_inside(mesh, pt, target, 0.02 * scale);
                prev_pt = settled;
                fitted_pts[k] = Some(settled);
                if let Some(i) = joint(&format!("{}_{}", names[k], suffix)) {
                    if i < world.len() {
                        world[i] = settled;
                    }
                }
            }
            // Place the outer wingtip joint on the real lateral wing extremity
            // (some fan membranes have a trailing finger reaching further out
            // than the top leading-edge ridge).
            let wing_tip_anchor = fitted_pts[3].unwrap_or(prev_pt);
            let mut ext_sum = Vec3::ZERO;
            let mut ext_w = 0.0f32;
            let u_thresh = half_span - 0.06 * scale;
            for (vi, p) in mesh.positions.iter().enumerate() {
                let v = Vec3::from_array(*p);
                if mask_wing(v) && v.x * side >= u_thresh {
                    let w = vw.get(vi).copied().unwrap_or(0.0);
                    if w > 0.0 && w.is_finite() {
                        ext_sum += v * w;
                        ext_w += w;
                    }
                }
            }
            if ext_w > 1e-9 {
                let c = ext_sum / ext_w;
                if c.is_finite() {
                    let ext = settle_inside(mesh, c, wing_tip_anchor, 0.02 * scale);
                    if let Some(i) = joint(&format!("wing_claw_{suffix}")) {
                        if i < world.len() {
                            world[i] = ext;
                        }
                    }
                    fitted_pts[4] = Some(ext);
                }
            }
            // Two membrane ribs anchored behind the elbow.
            let elbow = fitted_pts[1].unwrap_or(prev_pt);
            for (k, off, rad) in [
                (0usize, Vec3::new(side * 0.22, -0.30, 0.40), 0.25),
                (1, Vec3::new(side * 0.45, -0.55, 0.75), 0.25),
            ] {
                let target = elbow + off * scale;
                let radius = rad * scale;
                let r2 = radius * radius;
                let mut sum = Vec3::ZERO;
                let mut wsum = 0.0f32;
                let mut count = 0usize;
                for (vi, p) in mesh.positions.iter().enumerate() {
                    let v = Vec3::from_array(*p);
                    if !v.is_finite() || v.distance_squared(target) > r2 {
                        continue;
                    }
                    let w = vw.get(vi).copied().unwrap_or(0.0);
                    if w > 0.0 && w.is_finite() {
                        sum += v * w;
                        wsum += w;
                        count += 1;
                    }
                }
                if count >= min_slice && wsum > 1e-9 {
                    let c = sum / wsum;
                    let p = settle_inside(mesh, c, elbow, 0.02 * scale);
                    if let Some(i) = joint(&format!("wing_rib_{}_{suffix}", k + 1)) {
                        if i < world.len() {
                            world[i] = p;
                        }
                    }
                }
            }
        }
    }

    if let Some(i) = joint("head") {
        let _ = i;
    }
    jaw_tip_in
}

/// Fit the 74-joint winged quadruped wyvern skeleton to a sculpted mesh.
///
/// Canonical landmarks are authored for the 5.60 m-long hero creature and
/// scaled by `mesh_length_z / 5.60`; digitigrade legs, spread wings and the
/// curved tail are refined toward local mesh slices so bones sit inside the
/// sculpted volume.
pub fn fit_winged_quadruped_wyvern_to_mesh(mesh: &MeshData) -> Skeleton {
    fit_winged_quadruped_wyvern_with_config(mesh, &HeroFitConfig::default())
}

/// Same as [`fit_winged_quadruped_wyvern_to_mesh`] with explicit tuning.
pub fn fit_winged_quadruped_wyvern_with_config(mesh: &MeshData, config: &HeroFitConfig) -> Skeleton {
    let template = Skeleton::winged_quadruped_wyvern();
    let cfg = config.sanitized();
    let (scale, y0) = scale_params(mesh, 5.60, 2);
    let n = template.joints.len();
    let mut reference = vec![Vec3::ZERO; n];
    let set = |world: &mut Vec<Vec3>, name: &str, pos: Vec3| {
        set_named(world, &template, name, pos);
    };

    set(&mut reference, "pelvis", Vec3::new(0.0, 1.38, 0.40));
    set(&mut reference, "spine_0", Vec3::new(0.0, 1.48, 0.10));
    set(&mut reference, "spine_1", Vec3::new(0.0, 1.56, -0.22));
    set(&mut reference, "spine_2", Vec3::new(0.0, 1.62, -0.58));
    set(&mut reference, "chest", Vec3::new(0.0, 1.66, -0.95));
    set(&mut reference, "neck_0", Vec3::new(0.0, 1.72, -1.35));
    set(&mut reference, "neck_1", Vec3::new(0.0, 1.80, -1.75));
    set(&mut reference, "neck_2", Vec3::new(0.0, 1.88, -2.10));
    set(&mut reference, "head", Vec3::new(0.0, 1.92, -2.42));
    set(&mut reference, "jaw", Vec3::new(0.0, 1.68, -2.56));

    // Four digitigrade legs matching the sculpted asymmetric stance.
    struct LegSpec {
        label: &'static str,
        hip: Vec3,
        knee: Vec3,
        hock: Vec3,
        ball: Vec3,
        claw: Vec3,
    }
    let legs = [
        LegSpec {
            label: "front_l",
            hip: Vec3::new(-0.42, 1.55, -1.05),
            knee: Vec3::new(-0.48, 0.98, -1.05),
            hock: Vec3::new(-0.50, 0.52, -1.25),
            ball: Vec3::new(-0.52, 0.14, -1.38),
            claw: Vec3::new(-0.53, 0.05, -1.55),
        },
        LegSpec {
            label: "front_r",
            hip: Vec3::new(0.42, 1.55, -1.15),
            knee: Vec3::new(0.52, 0.98, -1.25),
            hock: Vec3::new(0.56, 0.52, -1.50),
            ball: Vec3::new(0.60, 0.14, -1.68),
            claw: Vec3::new(0.62, 0.05, -1.88),
        },
        LegSpec {
            label: "hind_l",
            hip: Vec3::new(-0.42, 1.38, 0.30),
            knee: Vec3::new(-0.52, 0.85, 0.18),
            hock: Vec3::new(-0.56, 0.48, 0.52),
            ball: Vec3::new(-0.59, 0.14, 0.44),
            claw: Vec3::new(-0.60, 0.05, 0.26),
        },
        LegSpec {
            label: "hind_r",
            hip: Vec3::new(0.42, 1.38, 0.22),
            knee: Vec3::new(0.52, 0.85, 0.10),
            hock: Vec3::new(0.56, 0.48, 0.42),
            ball: Vec3::new(0.60, 0.14, 0.32),
            claw: Vec3::new(0.62, 0.05, 0.14),
        },
    ];
    for leg in &legs {
        set(&mut reference, &format!("thigh_{}", leg.label), leg.hip);
        set(
            &mut reference,
            &format!("thigh_twist_{}", leg.label),
            leg.hip.lerp(leg.knee, 0.5),
        );
        set(&mut reference, &format!("shin_{}", leg.label), leg.knee);
        set(
            &mut reference,
            &format!("shin_twist_{}", leg.label),
            leg.knee.lerp(leg.hock, 0.5),
        );
        set(&mut reference, &format!("foot_{}", leg.label), leg.hock);
        set(&mut reference, &format!("toe_{}", leg.label), leg.ball);
        set(&mut reference, &format!("claw_{}", leg.label), leg.claw);
    }

    // Stag-antler crown, ears, mandibles and neck mane.
    for (sign, suffix) in [(-1.0f32, "l"), (1.0f32, "r")] {
        set(&mut reference, &format!("horn_0_{suffix}"), Vec3::new(sign * 0.22, 2.22, -2.28));
        set(&mut reference, &format!("horn_1_{suffix}"), Vec3::new(sign * 0.52, 2.75, -1.95));
        set(&mut reference, &format!("ear_{suffix}"), Vec3::new(sign * 0.16, 2.00, -2.32));
        set(&mut reference, &format!("mandible_{suffix}"), Vec3::new(sign * 0.08, 1.70, -2.52));
    }
    let neck2_ref = Vec3::new(0.0, 1.88, -2.10);
    for m in 0..4 {
        set(
            &mut reference,
            &format!("mane_{m}"),
            neck2_ref + Vec3::new(0.0, 0.14 + 0.02 * m as f32, -0.01 + 0.22 * m as f32),
        );
    }

    // Spread tattered wings.
    for (sign, suffix) in [(-1.0f32, "l"), (1.0f32, "r")] {
        set(&mut reference, &format!("wing_shoulder_{suffix}"), Vec3::new(sign * 0.35, 1.88, -0.95));
        set(&mut reference, &format!("wing_elbow_{suffix}"), Vec3::new(sign * 0.78, 2.55, -0.70));
        set(&mut reference, &format!("wing_wrist_{suffix}"), Vec3::new(sign * 1.25, 3.12, -0.25));
        set(&mut reference, &format!("wing_tip_{suffix}"), Vec3::new(sign * 1.68, 3.05, 0.35));
        set(&mut reference, &format!("wing_claw_{suffix}"), Vec3::new(sign * 2.02, 2.72, 0.92));
        set(&mut reference, &format!("wing_rib_1_{suffix}"), Vec3::new(sign * 0.95, 2.25, 0.20));
        set(&mut reference, &format!("wing_rib_2_{suffix}"), Vec3::new(sign * 1.35, 2.30, 0.62));
    }

    // 8-bone curved whip tail.
    let tail_points = [
        Vec3::new(0.0, 1.28, 0.85),
        Vec3::new(0.0, 1.08, 1.15),
        Vec3::new(-0.04, 0.85, 1.42),
        Vec3::new(-0.13, 0.64, 1.65),
        Vec3::new(-0.24, 0.50, 1.88),
        Vec3::new(-0.36, 0.46, 2.10),
        Vec3::new(-0.47, 0.46, 2.32),
        Vec3::new(-0.54, 0.47, 2.55),
    ];
    for (t, p) in tail_points.iter().enumerate() {
        set(&mut reference, &format!("tail_{t}"), *p);
    }
    let tail_fin_base = tail_points[7] + Vec3::new(0.0, -0.02, 0.16);
    set(&mut reference, "tail_fin_0", tail_fin_base + Vec3::new(0.06, 0.0, 0.0));
    set(&mut reference, "tail_fin_1", tail_fin_base + Vec3::new(-0.06, 0.0, 0.0));

    let canonical: Vec<Vec3> = reference.iter().map(|&p| map_point(p, scale, y0)).collect();

    // Refine legs, wing spars and tail toward the sculpted vertex slices.
    let mut specs: Vec<RefineSpec> = Vec::new();
    let leg_joints: [(&'static str, f32); 20] = [
        ("thigh_front_l", 0.18),
        ("shin_front_l", 0.18),
        ("foot_front_l", 0.16),
        ("toe_front_l", 0.15),
        ("claw_front_l", 0.13),
        ("thigh_front_r", 0.18),
        ("shin_front_r", 0.18),
        ("foot_front_r", 0.16),
        ("toe_front_r", 0.15),
        ("claw_front_r", 0.13),
        ("thigh_hind_l", 0.18),
        ("shin_hind_l", 0.18),
        ("foot_hind_l", 0.16),
        ("toe_hind_l", 0.15),
        ("claw_hind_l", 0.13),
        ("thigh_hind_r", 0.18),
        ("shin_hind_r", 0.18),
        ("foot_hind_r", 0.16),
        ("toe_hind_r", 0.15),
        ("claw_hind_r", 0.13),
    ];
    for (name, radius) in leg_joints {
        specs.push(RefineSpec { name, radius, max_disp: 0.05, side_from_x: true, yz_only: false });
    }
    let wing_joints = [
        "wing_shoulder_l", "wing_shoulder_r",
        "wing_elbow_l", "wing_elbow_r",
        "wing_wrist_l", "wing_wrist_r",
        "wing_tip_l", "wing_tip_r",
        "wing_claw_l", "wing_claw_r",
        "wing_rib_1_l", "wing_rib_1_r",
        "wing_rib_2_l", "wing_rib_2_r",
    ];
    for name in wing_joints {
        specs.push(RefineSpec { name, radius: 0.35, max_disp: 0.08, side_from_x: true, yz_only: true });
    }
    let tail_joints = [
        "tail_0", "tail_1", "tail_2", "tail_3", "tail_4", "tail_5", "tail_6", "tail_7",
    ];
    for name in tail_joints {
        specs.push(RefineSpec { name, radius: 0.28, max_disp: 0.06, side_from_x: false, yz_only: false });
    }
    let mut world = apply_refinements(mesh, &template, &canonical, &specs, scale, &cfg);

    // Dense sculpts get full mesh-adaptive anatomical fits (axial chain, curved
    // tail, leg chains and wing leading edge). Sparse landmark-only meshes keep
    // the canonical template positions so schema/scale tests stay deterministic.
    let adaptive_jaw_tip = if cfg.refine_enabled && mesh.positions.len() >= 256 && !mesh.indices.is_empty() {
        refine_wyvern_anatomy(mesh, &template, &mut world, scale, y0, &cfg)
    } else {
        None
    };

    // Keep twist bones at the midpoint of the refined leg segments.
    for leg in &legs {
        if let (Some(hip_i), Some(knee_i)) = (
            template.joint_index(&format!("thigh_{}", leg.label)),
            template.joint_index(&format!("shin_{}", leg.label)),
        ) {
            if let Some(twist_i) = template.joint_index(&format!("thigh_twist_{}", leg.label)) {
                world[twist_i] = world[hip_i].lerp(world[knee_i], 0.5);
            }
        }
        if let (Some(knee_i), Some(hock_i)) = (
            template.joint_index(&format!("shin_{}", leg.label)),
            template.joint_index(&format!("foot_{}", leg.label)),
        ) {
            if let Some(twist_i) = template.joint_index(&format!("shin_twist_{}", leg.label)) {
                world[twist_i] = world[knee_i].lerp(world[hock_i], 0.5);
            }
        }
    }

    // Sockets snapped to the fitted joints.
    let head = world[template.joint_index("head").unwrap_or(0)];
    let chest = world[template.joint_index("chest").unwrap_or(0)];
    let tail7 = world[template.joint_index("tail_7").unwrap_or(0)];
    let tail6 = world[template.joint_index("tail_6").unwrap_or(0)];
    let tail_dir = {
        let d = tail7 - tail6;
        if d.length_squared() > 1e-10 {
            d.normalize()
        } else {
            Vec3::new(0.0, 0.0, 1.0)
        }
    };
    let mut socket_world = Vec::with_capacity(template.sockets.len());
    let jaw_idx = template.joint_index("jaw").unwrap_or(0);
    for s in &template.sockets {
        let wp = match s.name.as_str() {
            "mouth_vfx" => head + Vec3::new(0.0, -0.12, -0.18) * scale,
            "saddle" => chest + Vec3::new(0.0, 0.08, 0.30) * scale,
            "tail_tip" => tail7 + tail_dir * (0.25 * scale),
            "wing_tip_l" => world[template.joint_index("wing_tip_l").unwrap_or(0)],
            "wing_tip_r" => world[template.joint_index("wing_tip_r").unwrap_or(0)],
            "jaw_tip" => adaptive_jaw_tip.unwrap_or_else(|| {
                world.get(jaw_idx).copied().unwrap_or(Vec3::ZERO)
                    + Vec3::new(0.0, -0.30 * scale, -0.35 * scale)
            }),
            _ => world.get(s.parent_joint).copied().unwrap_or(Vec3::ZERO),
        };
        socket_world.push(wp);
    }
    rebuild_with_world(&template, &world, &socket_world)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skeleton::JointRole;
    use nocturne_core::MeshData;

    fn bounds_mesh(min: Vec3, max: Vec3) -> MeshData {
        // A sparse box shell with vertices only at the 8 AABB corners so the
        // slice refinement has no near-joint vertices and canonical landmarks
        // are tested in isolation.
        let mut positions = Vec::new();
        for &sx in &[min.x, max.x] {
            for &sy in &[min.y, max.y] {
                for &sz in &[min.z, max.z] {
                    positions.push([sx, sy, sz]);
                }
            }
        }
        MeshData {
            indices: vec![0, 1, 2, 0, 2, 3],
            uvs: vec![[0.0, 0.0]; positions.len()],
            positions,
            ..Default::default()
        }
    }

    fn assert_metadata_matches(fitted: &Skeleton, template: &Skeleton) {
        assert_eq!(fitted.joints.len(), template.joints.len());
        for (i, (a, b)) in fitted.joints.iter().zip(template.joints.iter()).enumerate() {
            assert_eq!(a.name, b.name, "joint {i} name");
            assert_eq!(a.parent, b.parent, "joint {i} parent");
            assert_eq!(a.role, b.role, "joint {i} role");
            assert_eq!(a.limit, b.limit, "joint {i} limit");
        }
        assert_eq!(fitted.sockets.len(), template.sockets.len());
        for (a, b) in fitted.sockets.iter().zip(template.sockets.iter()) {
            assert_eq!(a.name, b.name);
            assert_eq!(a.parent_joint, b.parent_joint);
        }
    }

    fn assert_bind_consistent(skeleton: &Skeleton) {
        assert!(skeleton.validate().is_ok());
        let positions = skeleton.bind_positions();
        let globals = skeleton.bind_globals();
        for (i, j) in skeleton.joints.iter().enumerate() {
            let m = globals[i] * j.inverse_bind;
            let ident = nocturne_core::Mat4::IDENTITY;
            for k in 0..16 {
                assert!(
                    (m.to_cols_array()[k] - ident.to_cols_array()[k]).abs() < 1e-3,
                    "inverse bind mismatch joint {i} ({}) component {k}",
                    j.name
                );
            }
            let pos = Vec3::from_array([
                j.bind_local.pos.x,
                j.bind_local.pos.y,
                j.bind_local.pos.z,
            ]);
            if let Some(p) = j.parent {
                let expected = positions[i] - positions[p];
                assert!((pos - expected).length() < 1e-4, "bind_local pos joint {i}");
            } else {
                assert!((pos - positions[i]).length() < 1e-4, "root bind_local pos");
            }
        }
    }

    fn pos_of(s: &Skeleton, name: &str) -> Vec3 {
        s.bind_positions()[s.joint_index(name).unwrap_or_else(|| panic!("missing {name}"))]
    }

    fn socket_world(s: &Skeleton, name: &str) -> Vec3 {
        let idx = s
            .sockets
            .iter()
            .position(|x| x.name == name)
            .unwrap_or_else(|| panic!("missing socket {name}"));
        let sk = &s.sockets[idx];
        let globals = s.bind_globals();
        (globals[sk.parent_joint] * sk.local.matrix()).w_axis.truncate()
    }

    #[test]
    fn humanoid_fit_preserves_schema_and_hits_landmarks() {
        let template = Skeleton::humanoid_warrior();
        assert_eq!(template.joints.len(), 58);
        let mesh = bounds_mesh(Vec3::new(-0.553, 0.0, -0.241), Vec3::new(0.553, 1.88, 0.243));
        let fitted = fit_humanoid_warrior_to_mesh(&mesh);
        assert_metadata_matches(&fitted, &template);
        assert_eq!(fitted.joints.len(), 58);
        assert_bind_consistent(&fitted);

        let expected = [
            ("pelvis", Vec3::new(0.0, 1.00, 0.0)),
            ("spine", Vec3::new(0.0, 1.15, 0.0)),
            ("chest", Vec3::new(0.0, 1.33, 0.0)),
            ("neck", Vec3::new(0.0, 1.54, -0.02)),
            ("head", Vec3::new(0.0, 1.67, -0.08)),
            ("jaw", Vec3::new(0.0, 1.61, -0.14)),
            ("clavicle_l", Vec3::new(-0.07, 1.46, 0.01)),
            ("upperarm_l", Vec3::new(-0.22, 1.43, 0.01)),
            ("upperarm_twist_l", Vec3::new(-0.30, 1.31, 0.01)),
            ("forearm_l", Vec3::new(-0.37, 1.21, 0.01)),
            ("forearm_twist_l", Vec3::new(-0.44, 1.09, -0.03)),
            ("hand_l", Vec3::new(-0.50, 0.94, -0.07)),
            ("hand_r", Vec3::new(0.50, 0.94, -0.07)),
            ("thigh_l", Vec3::new(-0.13, 0.92, 0.01)),
            ("thigh_twist_l", Vec3::new(-0.145, 0.70, 0.05)),
            ("shin_l", Vec3::new(-0.157, 0.48, 0.09)),
            ("foot_l", Vec3::new(-0.182, 0.10, 0.11)),
            ("toe_l", Vec3::new(-0.192, 0.03, -0.04)),
        ];
        for (name, want) in expected {
            let got = pos_of(&fitted, name);
            assert!((got - want).length() < 1e-3, "{name}: got {got:?} want {want:?}");
        }
        // Finger joints exist and fan along the forearm-to-hand direction.
        for suffix in ["l", "r"] {
            for finger in ["thumb", "index", "middle", "ring", "pinky"] {
                let p1 = pos_of(&fitted, &format!("{finger}_01_{suffix}"));
                let p2 = pos_of(&fitted, &format!("{finger}_02_{suffix}"));
                assert!(p1.y < 0.95 && p2.y < p1.y, "{finger}_{suffix} should descend");
                assert!(p1.y > 0.86 && p1.y < 0.95);
            }
        }
        // Secondary chains hang off the fitted head/chest proportions.
        assert!((pos_of(&fitted, "plume_0") - Vec3::new(0.0, 1.76, -0.06)).length() < 1e-3);
        assert!((pos_of(&fitted, "plume_2") - Vec3::new(0.0, 1.88, 0.04)).length() < 1e-3);
        assert!((pos_of(&fitted, "cape_l_0") - Vec3::new(-0.14, 1.43, 0.10)).length() < 1e-3);
        assert!((pos_of(&fitted, "braid_2") - Vec3::new(0.0, 1.38, 0.09)).length() < 1e-3);
        // Sockets.
        let hand_r = pos_of(&fitted, "hand_r");
        let hand_l = pos_of(&fitted, "hand_l");
        let grip_r = hand_r + Vec3::new(0.02, -0.03, -0.01);
        let grip_l = hand_l + Vec3::new(-0.02, -0.03, -0.01);
        assert!((socket_world(&fitted, "hand_r_grip") - grip_r).length() < 1e-4);
        assert!((socket_world(&fitted, "hand_l_grip") - grip_l).length() < 1e-4);
        assert!((socket_world(&fitted, "blade_base") - (grip_r + Vec3::new(0.0, 0.0, -0.04))).length() < 1e-4);
        assert!((socket_world(&fitted, "blade_tip") - (grip_r + Vec3::new(0.0, 0.0, -1.39))).length() < 1e-4);
        assert!((socket_world(&fitted, "cape_pin_l") - Vec3::new(-0.17, 1.44, 0.13)).length() < 1e-4);
        assert!((socket_world(&fitted, "cape_pin_r") - Vec3::new(0.17, 1.44, 0.13)).length() < 1e-4);
    }

    #[test]
    fn humanoid_fit_scales_with_mesh_height() {
        let mesh = bounds_mesh(Vec3::new(-0.553, 0.0, -0.241), Vec3::new(0.553, 3.76, 0.243));
        let fitted = fit_humanoid_warrior_to_mesh(&mesh);
        let s = 3.76 / 1.88;
        let pelvis = pos_of(&fitted, "pelvis");
        assert!((pelvis.y - 1.00 * s).abs() < 1e-3);
        let hand_r = pos_of(&fitted, "hand_r");
        assert!((hand_r.x - 0.50 * s).abs() < 1e-3);
        let grip = socket_world(&fitted, "hand_r_grip");
        let want = hand_r + Vec3::new(0.02, -0.03, -0.01) * s;
        assert!((grip - want).length() < 1e-3);
        assert_eq!(fitted.joints.len(), 58);
        assert_bind_consistent(&fitted);
    }

    #[test]
    fn humanoid_fit_handles_empty_and_noise_meshes() {
        let empty = MeshData::default();
        let fitted = fit_humanoid_warrior_to_mesh(&empty);
        assert_eq!(fitted.joints.len(), 58);
        assert!(fitted.validate().is_ok());
        let mesh = MeshData {
            positions: vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [f32::NAN, 0.0, 0.0]],
            indices: vec![],
            ..Default::default()
        };
        let fitted = fit_humanoid_warrior_to_mesh(&mesh);
        assert_eq!(fitted.joints.len(), 58);
        for j in &fitted.joints {
            assert!(j.bind_local.pos.is_finite());
        }
        assert_bind_consistent(&fitted);
    }

    #[test]
    fn wyvern_fit_preserves_schema_and_hits_landmarks() {
        let template = Skeleton::winged_quadruped_wyvern();
        assert_eq!(template.joints.len(), 74);
        let mesh = bounds_mesh(Vec3::new(-2.12, 0.0, -2.80), Vec3::new(2.06, 3.59, 2.80));
        let fitted = fit_winged_quadruped_wyvern_to_mesh(&mesh);
        assert_metadata_matches(&fitted, &template);
        assert_eq!(fitted.joints.len(), 74);
        assert_bind_consistent(&fitted);

        let expected = [
            ("pelvis", Vec3::new(0.0, 1.38, 0.40)),
            ("spine_0", Vec3::new(0.0, 1.48, 0.10)),
            ("spine_1", Vec3::new(0.0, 1.56, -0.22)),
            ("spine_2", Vec3::new(0.0, 1.62, -0.58)),
            ("chest", Vec3::new(0.0, 1.66, -0.95)),
            ("neck_0", Vec3::new(0.0, 1.72, -1.35)),
            ("neck_1", Vec3::new(0.0, 1.80, -1.75)),
            ("neck_2", Vec3::new(0.0, 1.88, -2.10)),
            ("head", Vec3::new(0.0, 1.92, -2.42)),
            ("jaw", Vec3::new(0.0, 1.68, -2.56)),
            ("horn_0_l", Vec3::new(-0.22, 2.22, -2.28)),
            ("horn_1_l", Vec3::new(-0.52, 2.75, -1.95)),
            ("thigh_front_l", Vec3::new(-0.42, 1.55, -1.05)),
            ("shin_front_l", Vec3::new(-0.48, 0.98, -1.05)),
            ("foot_front_l", Vec3::new(-0.50, 0.52, -1.25)),
            ("toe_front_l", Vec3::new(-0.52, 0.14, -1.38)),
            ("claw_front_l", Vec3::new(-0.53, 0.05, -1.55)),
            ("thigh_hind_r", Vec3::new(0.42, 1.38, 0.22)),
            ("wing_shoulder_l", Vec3::new(-0.35, 1.88, -0.95)),
            ("wing_elbow_l", Vec3::new(-0.78, 2.55, -0.70)),
            ("wing_wrist_l", Vec3::new(-1.25, 3.12, -0.25)),
            ("wing_tip_l", Vec3::new(-1.68, 3.05, 0.35)),
            ("wing_claw_l", Vec3::new(-2.02, 2.72, 0.92)),
            ("wing_rib_1_l", Vec3::new(-0.95, 2.25, 0.20)),
            ("wing_rib_2_l", Vec3::new(-1.35, 2.30, 0.62)),
            ("tail_0", Vec3::new(0.0, 1.28, 0.85)),
            ("tail_3", Vec3::new(-0.13, 0.64, 1.65)),
            ("tail_7", Vec3::new(-0.54, 0.47, 2.55)),
        ];
        for (name, want) in expected {
            let got = pos_of(&fitted, name);
            assert!((got - want).length() < 1e-3, "{name}: got {got:?} want {want:?}");
        }
        // Sockets.
        let head = pos_of(&fitted, "head");
        assert!((socket_world(&fitted, "mouth_vfx") - (head + Vec3::new(0.0, -0.12, -0.18))).length() < 1e-4);
        let tip_l = pos_of(&fitted, "wing_tip_l");
        assert!((socket_world(&fitted, "wing_tip_l") - tip_l).length() < 1e-4);
        let tail7 = pos_of(&fitted, "tail_7");
        let tail_tip = socket_world(&fitted, "tail_tip");
        assert!(tail_tip.z > tail7.z && (tail_tip - tail7).length() < 0.4);
    }

    #[test]
    fn wyvern_fit_refines_wings_toward_slices_and_scales() {
        let template = Skeleton::winged_quadruped_wyvern();
        let canonical = fit_winged_quadruped_wyvern_with_config(
            &MeshData::default(),
            &HeroFitConfig { refine_enabled: false, ..Default::default() },
        );
        let pivot = pos_of(&canonical, "wing_wrist_l");
        // Keep the full 5.6 m AABB so the fitter scales by 1, then add a
        // vertex ring whose Y/Z centroid sits 0.10 m below / behind the pivot.
        let mut mesh = bounds_mesh(Vec3::new(-2.12, 0.0, -2.80), Vec3::new(2.06, 3.59, 2.80));
        for k in 0..16 {
            let angle = std::f32::consts::TAU * k as f32 / 16.0;
            mesh.positions.push([
                pivot.x + 0.02 * angle.cos(),
                pivot.y - 0.10 + 0.03 * angle.sin(),
                pivot.z + 0.02 + 0.03 * angle.cos(),
            ]);
        }
        // Also add opposite-side wing geometry to verify side isolation.
        let pivot_r = pos_of(&canonical, "wing_wrist_r");
        for _ in 0..16 {
            mesh.positions.push([
                pivot_r.x + 0.02,
                pivot_r.y + 0.30,
                pivot_r.z - 0.30,
            ]);
        }
        mesh.uvs.resize(mesh.positions.len(), [0.0, 0.0]);
        let config = HeroFitConfig { refine_strength: 0.5, ..Default::default() };
        let fitted = fit_winged_quadruped_wyvern_with_config(&mesh, &config);
        let moved = pos_of(&fitted, "wing_wrist_l");
        assert!((moved.x - pivot.x).abs() < 1e-5, "wing refinement must keep X");
        assert!(moved.y < pivot.y - 0.02 && moved.y > pivot.y - 0.07, "moved {moved:?} from {pivot:?}");
        assert!(moved.z > pivot.z, "z should move toward slice centroid");
        // Symmetric schema intact and scaling by Z length works.
        assert_metadata_matches(&fitted, &template);
        assert_bind_consistent(&fitted);

        let scaled_mesh = bounds_mesh(Vec3::new(-4.24, 0.0, -5.60), Vec3::new(4.12, 7.18, 5.60));
        let scaled = fit_winged_quadruped_wyvern_to_mesh(&scaled_mesh);
        let pelvis = pos_of(&scaled, "pelvis");
        assert!((pelvis.y - 2.76).abs() < 1e-3);
        assert!((pelvis.z - 0.80).abs() < 1e-3);
        assert_eq!(scaled.joints.len(), 74);
        assert_bind_consistent(&scaled);
    }

    #[test]
    fn fit_uses_role_and_limit_contract() {
        let mesh = bounds_mesh(Vec3::new(-0.553, 0.0, -0.241), Vec3::new(0.553, 1.88, 0.243));
        let fitted = fit_humanoid_warrior_to_mesh(&mesh);
        let pelvis = fitted.find_joint(JointRole::Pelvis).unwrap();
        assert_eq!(fitted.joints[pelvis].name, "pelvis");
        assert!(fitted.joints.iter().any(|j| j.role == JointRole::HandR));
        assert!(fitted.joints[pelvis].limit.is_some());
        let wyvern_mesh = bounds_mesh(Vec3::new(-2.12, 0.0, -2.80), Vec3::new(2.06, 3.59, 2.80));
        let wyvern = fit_winged_quadruped_wyvern_to_mesh(&wyvern_mesh);
        assert!(wyvern.joints.iter().any(|j| j.role == JointRole::WingShoulderL));
        assert!(wyvern.joints.iter().any(|j| matches!(j.role, JointRole::Tail(7))));
    }
}
