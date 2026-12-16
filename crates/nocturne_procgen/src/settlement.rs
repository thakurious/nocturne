//! Terrain-conforming procedural settlements: organic curved cobblestone roads, central
//! plaza + well, slope-aware grounded buildings with zero floating corners, perimeter walls,
//! gate arches, lantern posts, cloth banners and scatter props.
//!
//! The generator works on ANY height query `Fn(f32, f32) -> f32` and is fully deterministic
//! from `SettlementSpec::seed`.

use crate::arch;
use crate::building::{
    build_building, BuildingArchetype, BuildingSpec, DoorSpec,
};
use crate::interior::{
    self, add_flat_quad, ColliderBox, LightAnchor, MaterialRole, PortalSpec,
    RoleMeshes,
};
use crate::meshkit::prims;
use glam::{Mat4, Vec2, Vec3};
use nocturne_core::{MeshData, Rng};
use std::collections::BTreeMap;

pub use crate::interior::BannerAnchor;

/// Settlement flavour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettlementKind {
    Village,
    Town,
    RuinedKeep,
}

/// Inputs for `generate_settlement`.
#[derive(Clone, Debug, PartialEq)]
pub struct SettlementSpec {
    pub kind: SettlementKind,
    pub center: [f32; 2],
    pub radius_m: f32,
    pub building_count: usize,
    pub seed: u64,
}

impl SettlementSpec {
    pub fn village(center: [f32; 2], radius_m: f32, building_count: usize, seed: u64) -> Self {
        Self {
            kind: SettlementKind::Village,
            center,
            radius_m,
            building_count,
            seed,
        }
    }
    pub fn town(center: [f32; 2], radius_m: f32, building_count: usize, seed: u64) -> Self {
        Self {
            kind: SettlementKind::Town,
            center,
            radius_m,
            building_count,
            seed,
        }
    }
    pub fn ruined_keep(center: [f32; 2], radius_m: f32, building_count: usize, seed: u64) -> Self {
        Self {
            kind: SettlementKind::RuinedKeep,
            center,
            radius_m,
            building_count,
            seed,
        }
    }
}

/// Sampled road strip: centreline points conform to terrain; `half_width` is the paved half width.
#[derive(Clone, Debug)]
pub struct RoadStrip {
    pub centerline: Vec<[f32; 3]>,
    pub half_width: f32,
    pub is_main: bool,
}

/// Placement record for one generated building (used for grounding / overlap verification).
#[derive(Clone, Debug)]
pub struct PlacedBuilding {
    pub archetype: BuildingArchetype,
    pub center: [f32; 2],
    pub base_y: f32,
    pub yaw: f32,
    pub footprint_m: [f32; 2],
    pub stories: u8,
    pub seed: u64,
    pub foundation_depth_m: f32,
    /// Footprint corners in world space; `y` is the sampled terrain height at each corner.
    pub footprint_corners_world: [[f32; 3]; 4],
    /// Sampled terrain heights at the 4 corners (same order as `footprint_corners_world`).
    pub corner_terrain_y: [f32; 4],
    pub lowest_terrain_corner: f32,
    pub foundation_bottom_world: f32,
}

/// Complete generated settlement output (all metadata in world space).
#[derive(Clone, Debug)]
pub struct Settlement {
    pub kind: SettlementKind,
    pub center: [f32; 2],
    pub radius_m: f32,
    pub plaza_center: [f32; 2],
    pub plaza_radius_m: f32,
    pub well_pos: Vec3,
    pub meshes: BTreeMap<MaterialRole, MeshData>,
    pub buildings: Vec<PlacedBuilding>,
    pub doors: Vec<DoorSpec>,
    pub shelter_boxes: Vec<([f32; 3], [f32; 3])>,
    pub acoustic_portals: Vec<PortalSpec>,
    pub collider_boxes: Vec<ColliderBox>,
    pub light_anchors: Vec<LightAnchor>,
    pub banner_anchors: Vec<BannerAnchor>,
    pub road_strips: Vec<RoadStrip>,
}

fn obb_corners(center: Vec2, hx: f32, hz: f32, yaw: f32) -> [Vec2; 4] {
    let (s, c) = yaw.sin_cos();
    let ax = Vec2::new(c, -s);
    let az = Vec2::new(s, c);
    [
        center - ax * hx - az * hz,
        center + ax * hx - az * hz,
        center + ax * hx + az * hz,
        center - ax * hx + az * hz,
    ]
}

fn obb_axes(yaw: f32) -> (Vec2, Vec2) {
    let (s, c) = yaw.sin_cos();
    (Vec2::new(c, -s), Vec2::new(s, c))
}

fn obb_overlap(
    ca: Vec2,
    hax: f32,
    haz: f32,
    yawa: f32,
    cb: Vec2,
    hbx: f32,
    hbz: f32,
    yawb: f32,
) -> bool {
    let corners_a = obb_corners(ca, hax, haz, yawa);
    let corners_b = obb_corners(cb, hbx, hbz, yawb);
    for axis in [
        obb_axes(yawa).0,
        obb_axes(yawa).1,
        obb_axes(yawb).0,
        obb_axes(yawb).1,
    ] {
        let (mut amin, mut amax) = (f32::INFINITY, f32::NEG_INFINITY);
        let (mut bmin, mut bmax) = (f32::INFINITY, f32::NEG_INFINITY);
        for p in &corners_a {
            let d = p.dot(axis);
            amin = amin.min(d);
            amax = amax.max(d);
        }
        for p in &corners_b {
            let d = p.dot(axis);
            bmin = bmin.min(d);
            bmax = bmax.max(d);
        }
        if amax <= bmin + 1e-3 || bmax <= amin + 1e-3 {
            return false;
        }
    }
    true
}

fn point_in_expanded_obb(p: Vec2, b: &PlacedBuilding, pad: f32) -> bool {
    let (ax, az) = obb_axes(b.yaw);
    let d = p - Vec2::new(b.center[0], b.center[1]);
    let lx = d.dot(ax);
    let lz = d.dot(az);
    let hx = b.footprint_m[0] * 0.5 + pad;
    let hz_back = b.footprint_m[1] * 0.5 + pad;
    let hz_front = b.footprint_m[1] * 0.5 + pad + 1.5;
    lx.abs() < hx && lz < hz_front && lz > -hz_back
}

/// Build a terrain-conforming road ribbon mesh (top + embedded side skirts).
fn add_road_strip(
    rm: &mut RoleMeshes,
    rm_stone: &mut RoleMeshes,
    pts_xz: &[Vec2],
    half_width: f32,
    height_fn: &dyn Fn(f32, f32) -> f32,
    seed: u64,
) {
    if pts_xz.len() < 2 {
        return;
    }
    let cross_n = if half_width > 1.2 { 4usize } else { 2usize };
    let us: Vec<f32> = (0..=cross_n)
        .map(|i| i as f32 / cross_n as f32 * 2.0 - 1.0)
        .collect();
    let n = pts_xz.len();
    let mut sides: Vec<Vec2> = Vec::with_capacity(n);
    let mut p3: Vec<Vec3> = Vec::with_capacity(n);
    for i in 0..n {
        let a = pts_xz[i.saturating_sub(1)];
        let b = pts_xz[(i + 1).min(n - 1)];
        let mut fwd = b - a;
        if fwd.length_squared() < 1e-8 {
            fwd = Vec2::new(1.0, 0.0);
        }
        let fwd = fwd.normalize();
        let side = Vec2::new(fwd.y, -fwd.x);
        sides.push(side);
        p3.push(Vec3::new(pts_xz[i].x, 0.0, pts_xz[i].y));
    }
    let mut cobble = MeshData::default();
    let mut stone = MeshData::default();
    let mut grid: Vec<Vec<Vec3>> = Vec::with_capacity(n);
    for i in 0..n {
        let mut row = Vec::with_capacity(cross_n + 1);
        for (j, &u) in us.iter().enumerate() {
            let q = pts_xz[i] + sides[i] * (u * half_width);
            let edge_drop = 0.025 * u.abs().powi(2);
            // Slight irregularity at the edges so lanes do not look ruler straight.
            let wobble = if j == 0 || j == cross_n {
                ((crate::noise::hash2(
                    (q.x * 13.0) as i32,
                    (q.y * 13.0) as i32,
                    (seed & 0xffff) as u32,
                ) as f32
                    / u32::MAX as f32)
                    - 0.5)
                    * 0.04
            } else {
                0.0
            };
            let y = height_fn(q.x, q.y) + 0.055 - edge_drop + wobble;
            row.push(Vec3::new(q.x, y, q.y));
        }
        grid.push(row);
    }
    for i in 0..n - 1 {
        for j in 0..cross_n {
            let p00 = grid[i][j];
            let p10 = grid[i][j + 1];
            let p11 = grid[i + 1][j + 1];
            let p01 = grid[i + 1][j];
            let mut pts = [p00, p01, p11, p10];
            let nrm = (pts[1] - pts[0]).cross(pts[3] - pts[0]);
            if nrm.y < 0.0 {
                pts.swap(1, 3);
            }
            let nn = (pts[1] - pts[0]).cross(pts[3] - pts[0]).normalize_or_zero();
            add_flat_quad(&mut cobble, pts[0], pts[1], pts[2], pts[3], nn);
        }
        // Side skirts.
        for (j, out_sign) in [(0usize, -1.0f32), (cross_n, 1.0f32)] {
            let a_top = grid[i][j];
            let b_top = grid[i + 1][j];
            let a_bot = Vec3::new(a_top.x, height_fn(a_top.x, a_top.z) - 0.38, a_top.z);
            let b_bot = Vec3::new(b_top.x, height_fn(b_top.x, b_top.z) - 0.38, b_top.z);
            let side3 = Vec3::new(sides[i].x, 0.0, sides[i].y) * out_sign;
            let _ = side3;
            let mut pts = [a_top, a_bot, b_bot, b_top];
            let nrm = (pts[1] - pts[0]).cross(pts[3] - pts[0]).normalize_or_zero();
            // Orient outward relative to centreline.
            let mid = (a_top + b_top) * 0.5;
            let centre = Vec3::new(
                (pts_xz[i].x + pts_xz[i + 1].x) * 0.5,
                0.0,
                (pts_xz[i].y + pts_xz[i + 1].y) * 0.5,
            );
            let outward = Vec3::new(mid.x - centre.x, 0.0, mid.z - centre.z);
            if nrm.dot(outward) < 0.0 {
                pts.swap(1, 3);
            }
            let nn = (pts[1] - pts[0]).cross(pts[3] - pts[0]).normalize_or_zero();
            add_flat_quad(&mut stone, pts[0], pts[1], pts[2], pts[3], nn);
        }
    }
    rm.merge(MaterialRole::Cobble, &cobble, &Mat4::IDENTITY);
    rm_stone.merge(MaterialRole::Stone, &stone, &Mat4::IDENTITY);
}

/// Terrain-conforming circular cobblestone plaza with a skirt.
fn add_plaza_disc(
    rm: &mut RoleMeshes,
    center: Vec2,
    radius: f32,
    height_fn: &dyn Fn(f32, f32) -> f32,
) {
    let segs = 36usize;
    let rings = 4usize;
    let mut cobble = MeshData::default();
    let mut stone = MeshData::default();
    let mut ring_pts: Vec<Vec<Vec3>> = Vec::with_capacity(rings + 1);
    for r in 0..=rings {
        let rr = radius * r as f32 / rings as f32;
        let mut row = Vec::with_capacity(segs);
        for s in 0..segs {
            let a = std::f32::consts::TAU * s as f32 / segs as f32;
            let x = center.x + a.cos() * rr;
            let z = center.y + a.sin() * rr;
            let y = height_fn(x, z) + 0.058 - 0.025 * (r as f32 / rings as f32).powi(2);
            row.push(Vec3::new(x, y, z));
        }
        ring_pts.push(row);
    }
    let centre = Vec3::new(center.x, height_fn(center.x, center.y) + 0.062, center.y);
    // Centre fan.
    for s in 0..segs {
        let p0 = centre;
        let p1 = ring_pts[1][s];
        let p2 = ring_pts[1][(s + 1) % segs];
        let mut pts = [p0, p1, p2];
        let nrm = (pts[1] - pts[0]).cross(pts[2] - pts[0]);
        if nrm.y < 0.0 {
            pts.swap(1, 2);
        }
        let nn = (pts[1] - pts[0]).cross(pts[2] - pts[0]).normalize_or_zero();
        let base = cobble.positions.len() as u32;
        for p in pts {
            cobble.positions.push(p.to_array());
            cobble.normals.push(nn.to_array());
            cobble.tangents.push([1.0, 0.0, 0.0, 1.0]);
            cobble.uvs.push([p.x, p.z]);
            cobble.colors.push([1.0; 4]);
        }
        cobble.indices.extend_from_slice(&[base, base + 1, base + 2]);
    }
    for r in 1..rings {
        for s in 0..segs {
            let p00 = ring_pts[r][s];
            let p01 = ring_pts[r][(s + 1) % segs];
            let p11 = ring_pts[r + 1][(s + 1) % segs];
            let p10 = ring_pts[r + 1][s];
            let mut pts = [p00, p01, p11, p10];
            let nrm = (pts[1] - pts[0]).cross(pts[3] - pts[0]);
            if nrm.y < 0.0 {
                pts.swap(1, 3);
            }
            let nn = (pts[1] - pts[0]).cross(pts[3] - pts[0]).normalize_or_zero();
            add_flat_quad(&mut cobble, pts[0], pts[1], pts[2], pts[3], nn);
        }
    }
    // Edge skirt.
    for s in 0..segs {
        let a_top = ring_pts[rings][s];
        let b_top = ring_pts[rings][(s + 1) % segs];
        let a_bot = Vec3::new(
            a_top.x,
            height_fn(a_top.x, a_top.z) - 0.35,
            a_top.z,
        );
        let b_bot = Vec3::new(
            b_top.x,
            height_fn(b_top.x, b_top.z) - 0.35,
            b_top.z,
        );
        let mut pts = [a_top, a_bot, b_bot, b_top];
        let nn = (pts[1] - pts[0]).cross(pts[3] - pts[0]).normalize_or_zero();
        let mid = (a_top + b_top) * 0.5;
        let out = Vec3::new(mid.x - center.x, 0.0, mid.z - center.y);
        if nn.dot(out) < 0.0 {
            pts.swap(1, 3);
        }
        let nn = (pts[1] - pts[0]).cross(pts[3] - pts[0]).normalize_or_zero();
        add_flat_quad(&mut stone, pts[0], pts[1], pts[2], pts[3], nn);
    }
    rm.merge(MaterialRole::Cobble, &cobble, &Mat4::IDENTITY);
    rm.merge(MaterialRole::Stone, &stone, &Mat4::IDENTITY);
}

fn sample_road_curve(
    center: Vec2,
    dir: Vec2,
    perp: Vec2,
    length: f32,
    amp1: f32,
    amp2: f32,
    phase1: f32,
    phase2: f32,
    samples: usize,
) -> Vec<Vec2> {
    let mut out = Vec::with_capacity(samples);
    for i in 0..samples {
        let t = i as f32 / (samples - 1) as f32;
        let s = t * 2.0 - 1.0;
        let lat = amp1 * ((t - 0.5) * std::f32::consts::TAU + phase1).sin()
            + amp2 * ((t - 0.5) * std::f32::consts::TAU * 2.0 + phase2).sin()
            + amp2 * 0.35 * ((t - 0.5) * std::f32::consts::TAU * 0.5).sin();
        let p = center + dir * (s * length * 0.5) + perp * lat;
        out.push(p);
    }
    out
}

fn add_banner_pole(
    rm: &mut RoleMeshes,
    base: Vec3,
    yaw: f32,
    height: f32,
    banner_w: f32,
    banner_h: f32,
    seed: u64,
) -> (BannerAnchor, ColliderBox) {
    let xf = Mat4::from_translation(base) * Mat4::from_rotation_y(yaw);
    // Pole.
    rm.merge(
        MaterialRole::Timber,
        &prims::strut_cyl(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, height, 0.0),
            0.075,
            8,
        ),
        &Mat4::from_translation(base),
    );
    // Crossbar along local X.
    let bar_y = height - 0.32;
    rm.merge(
        MaterialRole::Timber,
        &prims::strut_cyl(
            Vec3::new(-banner_w * 0.5 - 0.15, bar_y, 0.0),
            Vec3::new(banner_w * 0.5 + 0.15, bar_y, 0.0),
            0.045,
            6,
        ),
        &(Mat4::from_translation(base) * Mat4::from_rotation_y(yaw)),
    );
    // Finial.
    rm.merge(
        MaterialRole::Iron,
        &prims::cone(0.10, 0.26, 8),
        &Mat4::from_translation(base + Vec3::Y * (height + 0.12)),
    );
    // Cloth banner hanging from the crossbar with gentle vertical folds.
    let strips = 4usize;
    let strip_w = banner_w / strips as f32;
    for i in 0..strips {
        let u = (i as f32 + 0.5) / strips as f32 - 0.5;
        let fold = (u * std::f32::consts::PI * 3.0 + (seed & 7) as f32 * 0.3).sin() * 0.045;
        let local_c = Vec3::new(u * banner_w, bar_y - banner_h * 0.5 - 0.02, fold);
        let center = xf.transform_point3(local_c);
        let half = Vec3::new(strip_w * 0.5 + 0.004, banner_h * 0.5, 0.014);
        rm.merge(
            MaterialRole::Fabric,
            &prims::box_(half),
            &(Mat4::from_translation(center) * Mat4::from_rotation_y(yaw)),
        );
    }
    // Small cloth pennant strips along the bottom edge.
    for i in 0..3 {
        let u = (i as f32 - 1.0) * banner_w * 0.32;
        let local_c = Vec3::new(u, bar_y - banner_h - 0.11, 0.0);
        let center = xf.transform_point3(local_c);
        rm.merge(
            MaterialRole::Fabric,
            &prims::box_(Vec3::new(banner_w * 0.11, 0.11, 0.012)),
            &(Mat4::from_translation(center) * Mat4::from_rotation_y(yaw)),
        );
    }
    let fwd = Vec3::new(yaw.sin(), 0.0, yaw.cos());
    let anchor = BannerAnchor {
        position: base + Vec3::Y * (height - 0.32),
        normal: fwd,
        height: banner_h,
        width: banner_w,
    };
    let col = ColliderBox::new(
        base + Vec3::Y * (height * 0.5),
        Vec3::new(0.10, height * 0.5, 0.10),
        yaw,
    );
    (anchor, col)
}

fn add_gate_arch(
    rm: &mut RoleMeshes,
    cols: &mut Vec<ColliderBox>,
    lights: &mut Vec<LightAnchor>,
    center: Vec3,
    yaw: f32,
    opening_w: f32,
    height_fn: &dyn Fn(f32, f32) -> f32,
) {
    let xf = Mat4::from_translation(center) * Mat4::from_rotation_y(yaw);
    let pier_w = 0.75f32;
    let half_open = opening_w * 0.5;
    let pier_h = 3.5f32;
    let foundation = 1.6f32;
    for sx in [-1.0f32, 1.0] {
        let lc = Vec3::new(sx * (half_open + pier_w * 0.5), 0.0, 0.0);
        // Sample local pier base into world and keep the pier grounded down into the terrain.
        let world = xf.transform_point3(lc);
        let gy = height_fn(world.x, world.z);
        let bottom = gy - foundation;
        let top = gy + pier_h;
        let c = Vec3::new(world.x, (bottom + top) * 0.5, world.z);
        let half = Vec3::new(pier_w * 0.5, (top - bottom) * 0.5, 0.42);
        rm.merge(
            MaterialRole::Stone,
            &prims::box_(half),
            &(Mat4::from_translation(c) * Mat4::from_rotation_y(yaw)),
        );
        cols.push(ColliderBox::new(c, half, yaw));
        // Stone cap on each pier.
        let cap_c = Vec3::new(world.x, top + 0.12, world.z);
        let cap_half = Vec3::new(pier_w * 0.5 + 0.10, 0.12, 0.50);
        rm.merge(
            MaterialRole::Stone,
            &prims::box_(cap_half),
            &(Mat4::from_translation(cap_c) * Mat4::from_rotation_y(yaw)),
        );
    }
    // Arch ring (extruded along local Z, so rotate into gate plane).
    let a = half_open;
    let hs = (pier_h - a - 0.35).max(1.0);
    let arch_mesh = prims::arch(a, hs, 0.42, 0.84, 9);
    let gy_mid = height_fn(center.x, center.z);
    rm.merge(
        MaterialRole::Stone,
        &arch_mesh,
        &(Mat4::from_translation(Vec3::new(center.x, gy_mid + 0.05, center.z))
            * Mat4::from_rotation_y(yaw)),
    );
    // A warm lantern hung under the arch apex.
    let lamp_pos = Vec3::new(center.x, gy_mid + 2.55, center.z);
    rm.merge(
        MaterialRole::Iron,
        &prims::strut_cyl(
            Vec3::new(lamp_pos.x, gy_mid + 3.1, lamp_pos.z),
            lamp_pos + Vec3::Y * 0.18,
            0.015,
            6,
        ),
        &Mat4::IDENTITY,
    );
    rm.merge(
        MaterialRole::LanternGlass,
        &prims::box_(Vec3::new(0.10, 0.14, 0.10)),
        &Mat4::from_translation(lamp_pos),
    );
    lights.push(LightAnchor {
        position: lamp_pos,
        color: [1.0, 0.70, 0.36],
        intensity: 6.5,
        radius: 8.5,
    });
}

/// Generate a complete terrain-conforming settlement.
pub fn generate_settlement(
    spec: &SettlementSpec,
    height_fn: impl Fn(f32, f32) -> f32,
) -> Settlement {
    let height = |x: f32, z: f32| height_fn(x, z);
    let mut rng = Rng::new(spec.seed ^ 0x5E77_1E);
    let center = Vec2::new(spec.center[0], spec.center[1]);
    let radius = spec.radius_m.max(18.0);
    let is_town = spec.kind == SettlementKind::Town;
    let is_ruin = spec.kind == SettlementKind::RuinedKeep;
    let plaza_r = if is_town { 8.6f32 } else if is_ruin { 6.8 } else { 6.6 };
    let plaza_center = center + Vec2::new(0.0, 0.0);

    // Road orientation determined by seed.
    let road_angle = rng.range(0.0, std::f32::consts::TAU);
    let main_dir = Vec2::new(road_angle.cos(), road_angle.sin());
    let main_perp = Vec2::new(-main_dir.y, main_dir.x);
    let main_half = if is_town { 1.75f32 } else { 1.55f32 };
    let main_len = radius * 2.05;
    let main_curve = sample_road_curve(
        center,
        main_dir,
        main_perp,
        main_len,
        radius * 0.12,
        radius * 0.055,
        0.4 + rng.range(-0.4, 0.4),
        0.7 + rng.range(-0.5, 0.5),
        64,
    );

    let mut road_strips: Vec<RoadStrip> = Vec::new();
    let mut road_xz_all: Vec<(Vec2, f32)> = Vec::new();
    let mut main_samples: Vec<[f32; 3]> = Vec::new();
    for p in &main_curve {
        let y = height(p.x, p.y);
        main_samples.push([p.x, y, p.y]);
    }
    road_strips.push(RoadStrip {
        centerline: main_samples.clone(),
        half_width: main_half,
        is_main: true,
    });
    for p in &main_curve {
        road_xz_all.push((*p, main_half));
    }

    // Branching footpaths leaving the plaza ring.
    let path_count = if is_town { 3 } else if is_ruin { 1 } else { 2 };
    let mut path_curves: Vec<(Vec<Vec2>, f32)> = Vec::new();
    for k in 0..path_count {
        let ang = road_angle
            + std::f32::consts::FRAC_PI_2
            + if k == 0 { 0.0 } else { (k as f32 - 0.5) * 1.35 }
            + rng.range(-0.25, 0.25);
        let dir = Vec2::new(ang.cos(), ang.sin());
        let perp = Vec2::new(-dir.y, dir.x);
        let start = plaza_center + dir * (plaza_r * 0.82);
        let len = radius * (0.78 + rng.range(0.0, 0.18));
        let samples = 26usize;
        let mut pts = Vec::with_capacity(samples);
        let amp1 = rng.range(2.0, 4.2);
        let amp2 = rng.range(0.8, 1.8);
        let ph1 = rng.range(0.0, 2.0);
        for i in 0..samples {
            let t = i as f32 / (samples - 1) as f32;
            let lat = amp1 * (t * std::f32::consts::TAU * 0.8 + ph1).sin() * t
                + amp2 * (t * std::f32::consts::TAU * 1.7 + ph1).sin() * t;
            pts.push(start + dir * (t * len) + perp * lat);
        }
        let half = 0.78f32;
        let mut line = Vec::with_capacity(samples);
        for p in &pts {
            line.push([p.x, height(p.x, p.y), p.y]);
            road_xz_all.push((*p, half));
        }
        road_strips.push(RoadStrip {
            centerline: line,
            half_width: half,
            is_main: false,
        });
        path_curves.push((pts, half));
    }

    let mut rm = RoleMeshes::new();
    let mut cols: Vec<ColliderBox> = Vec::new();
    let mut portals: Vec<PortalSpec> = Vec::new();
    let mut lights: Vec<LightAnchor> = Vec::new();
    let mut shelter: Vec<([f32; 3], [f32; 3])> = Vec::new();
    let mut doors: Vec<DoorSpec> = Vec::new();
    let mut banner_anchors: Vec<BannerAnchor> = Vec::new();

    // ---- plaza + roads ----
    add_plaza_disc(&mut rm, plaza_center, plaza_r, &height);
    {
        let mut roads = RoleMeshes::new();
        let mut skirts = RoleMeshes::new();
        let mut main_pts = Vec::new();
        for s in &road_strips {
            if s.is_main {
                main_pts = s
                    .centerline
                    .iter()
                    .map(|p| Vec2::new(p[0], p[2]))
                    .collect();
                break;
            }
        }
        add_road_strip(&mut roads, &mut skirts, &main_pts, main_half, &height, spec.seed);
        for (pts, half) in &path_curves {
            add_road_strip(&mut roads, &mut skirts, pts, *half, &height, spec.seed ^ 0x66);
        }
        let road_map = roads.finish();
        for (r, m) in road_map {
            rm.merge(r, &m, &Mat4::IDENTITY);
        }
        let skirt_map = skirts.finish();
        for (r, m) in skirt_map {
            rm.merge(r, &m, &Mat4::IDENTITY);
        }
    }

    // ---- plaza well + foundation apron ----
    let well_base_y = height(plaza_center.x, plaza_center.y) + 0.06;
    let well_pos = Vec3::new(plaza_center.x, well_base_y, plaza_center.y);
    let well_r = 1.25f32;
    // Stone apron extending deep into the plaza so it never floats on a gentle slope.
    rm.merge(
        MaterialRole::Stone,
        &prims::cylinder(well_r * 1.42, 1.6, 20, 0.02),
        &Mat4::from_translation(Vec3::new(
            plaza_center.x,
            well_base_y - 0.80,
            plaza_center.y,
        )),
    );
    let (well_stone, well_timber) = arch::build_stone_well(well_r);
    rm.merge(
        MaterialRole::Stone,
        &well_stone,
        &Mat4::from_translation(Vec3::new(plaza_center.x, well_base_y, plaza_center.y)),
    );
    rm.merge(
        MaterialRole::Timber,
        &well_timber,
        &Mat4::from_translation(Vec3::new(plaza_center.x, well_base_y, plaza_center.y)),
    );
    cols.push(ColliderBox::new(
        Vec3::new(plaza_center.x, well_base_y + 0.55, plaza_center.y),
        Vec3::new(well_r * 1.05, 0.55, well_r * 1.05),
        0.0,
    ));

    // ---- buildings ----
    let mut buildings: Vec<PlacedBuilding> = Vec::new();
    let mut placed_obbs: Vec<(Vec2, f32, f32, f32)> = Vec::new(); // center, hx, hz, yaw (with margin)
    let target = spec.building_count;
    let mut attempts = 0usize;
    let max_attempts = 6000usize;
    let mut archetype_plan: Vec<BuildingArchetype> = Vec::with_capacity(target);
    for i in 0..target {
        let ar = match spec.kind {
            SettlementKind::Village => {
                if i == 0 && target >= 4 {
                    BuildingArchetype::TavernHall
                } else if i == 1 && target >= 6 {
                    BuildingArchetype::Cottage
                } else {
                    let r = rng.f32();
                    if r < 0.58 {
                        BuildingArchetype::Cottage
                    } else if r < 0.95 {
                        BuildingArchetype::TwoStoryHouse
                    } else {
                        BuildingArchetype::Watchtower
                    }
                }
            }
            SettlementKind::Town => {
                if i == 0 {
                    BuildingArchetype::TavernHall
                } else if i == 5 && target >= 8 {
                    BuildingArchetype::Watchtower
                } else if rng.f32() < 0.68 {
                    BuildingArchetype::TwoStoryHouse
                } else {
                    BuildingArchetype::Cottage
                }
            }
            SettlementKind::RuinedKeep => {
                if i == 0 {
                    BuildingArchetype::Watchtower
                } else {
                    let r = rng.f32();
                    if r < 0.62 {
                        BuildingArchetype::RuinedTower
                    } else if r < 0.84 {
                        BuildingArchetype::Watchtower
                    } else {
                        BuildingArchetype::Cottage
                    }
                }
            }
        };
        archetype_plan.push(ar);
    }

    while buildings.len() < target && attempts < max_attempts {
        attempts += 1;
        let idx = buildings.len();
        let archetype = archetype_plan[idx];
        let mut bspec = BuildingSpec::for_archetype(archetype, spec.seed.wrapping_mul(31).wrapping_add(idx as u64 * 977));
        bspec.wall_thickness_m = if archetype == BuildingArchetype::TavernHall {
            0.48
        } else {
            0.42
        };
        let hx = bspec.footprint_m[0] * 0.5;
        let hz = bspec.footprint_m[1] * 0.5;
        let circum = (hx * hx + (hz + 1.45) * (hz + 1.45)).sqrt();

        // Candidate position / yaw: alternate road-side + plaza-ring strategies.
        let strategy = attempts % 3;
        let (cand_center, cand_yaw) = if strategy == 0 || path_curves.is_empty() {
            // Along the main road, facing the street.
            let t = rng.range(0.06, 0.94);
            let fi = (t * (main_curve.len() - 1) as f32).floor() as usize;
            let fi = fi.min(main_curve.len() - 2);
            let frac = t * (main_curve.len() - 1) as f32 - fi as f32;
            let p = main_curve[fi].lerp(main_curve[fi + 1], frac);
            let tan = (main_curve[fi + 1] - main_curve[fi]).normalize_or_zero();
            let perp = Vec2::new(tan.y, -tan.x);
            let side = if rng.chance(0.5) { 1.0f32 } else { -1.0 };
            let off = main_half + 1.15 + hz + rng.range(0.2, 3.4);
            let c = p + perp * (side * off);
            let to_road = p - c;
            let yaw = to_road.x.atan2(to_road.y);
            (c, yaw)
        } else if strategy == 1 {
            // Around the plaza ring, facing the square.
            let ang = rng.range(0.0, std::f32::consts::TAU);
            let radial = Vec2::new(ang.cos(), ang.sin());
            let dist = plaza_r + circum + rng.range(0.4, 4.5);
            let c = plaza_center + radial * dist;
            let to_plaza = -radial;
            let yaw = to_plaza.x.atan2(to_plaza.y);
            (c, yaw)
        } else {
            // Along a branch footpath.
            let (pts, half) = &path_curves[rng.index(path_curves.len())];
            let fi = rng.index(pts.len() - 1);
            let frac = rng.f32();
            let p = pts[fi].lerp(pts[fi + 1], frac);
            let tan = (pts[fi + 1] - pts[fi]).normalize_or_zero();
            let perp = Vec2::new(tan.y, -tan.x);
            let side = if rng.chance(0.5) { 1.0f32 } else { -1.0 };
            let off = *half + 1.0 + hz + rng.range(0.2, 2.2);
            let c = p + perp * (side * off);
            let to_road = p - c;
            let yaw = to_road.x.atan2(to_road.y);
            (c, yaw)
        };

        // Inside settlement radius.
        let d_center = (cand_center - center).length();
        if d_center > radius * 0.97 {
            continue;
        }
        // Road / plaza clearance (conservative circle vs samples).
        let mut blocked = false;
        let min_clear = circum + 0.55;
        for (rp, half) in &road_xz_all {
            if (*rp - cand_center).length() < min_clear + *half {
                blocked = true;
                break;
            }
        }
        if blocked {
            continue;
        }
        if (cand_center - plaza_center).length() < plaza_r + circum + 0.5 {
            continue;
        }
        // Building-building clearance (OBB with margin).
        for &(oc, ohx, ohz, oyaw) in &placed_obbs {
            if obb_overlap(
                cand_center,
                hx + 0.45,
                hz + 0.75,
                cand_yaw,
                oc,
                ohx,
                ohz,
                oyaw,
            ) {
                blocked = true;
                break;
            }
        }
        if blocked {
            continue;
        }
        // Terrain samples at the 4 footprint corners (also include stoop front corners).
        let (s, co) = cand_yaw.sin_cos();
        let ax2 = Vec2::new(co, -s);
        let az2 = Vec2::new(s, co);
        let mut heights = [0.0f32; 4];
        let mut corners = [[0.0f32; 3]; 4];
        let signs = [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
        for (k, (sx, sz)) in signs.iter().enumerate() {
            let wp = cand_center + ax2 * (sx * hx) + az2 * (sz * hz);
            let h = height(wp.x, wp.y);
            heights[k] = h;
            corners[k] = [wp.x, h, wp.y];
        }
        let min_h = heights.iter().cloned().fold(f32::INFINITY, f32::min);
        let max_h = heights.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        let min_dim = bspec.footprint_m[0].min(bspec.footprint_m[1]);
        let slope = (max_h - min_h) / min_dim.max(1.0);
        if slope > 0.35 {
            continue;
        }
        bspec.foundation_depth_m = (max_h - min_h) + 0.50;
        let base_y = max_h - 0.05;
        // Build the building.
        let bm = build_building(&bspec);
        let xf = Mat4::from_translation(Vec3::new(cand_center.x, base_y, cand_center.y))
            * Mat4::from_rotation_y(cand_yaw);
        for (role, mesh) in bm.meshes {
            rm.merge(role, &mesh, &xf);
        }
        for door in bm.doors {
            let mut d = door;
            d.hinge_pos_local = xf.transform_point3(d.hinge_pos_local);
            d.closed_yaw += cand_yaw;
            doors.push(d);
        }
        for (mn, mx) in bm.shelter_boxes_local {
            let (wmin, wmax) = transform_aabb(mn, mx, &xf);
            shelter.push((wmin, wmax));
        }
        for p in bm.acoustic_portals_local {
            let c = xf.transform_point3(p.center);
            let nrm = glam::Quat::from_rotation_y(cand_yaw) * p.normal;
            portals.push(PortalSpec {
                center: c,
                normal: nrm.normalize_or_zero(),
                width: p.width,
                height: p.height,
                is_door: p.is_door,
            });
        }
        for cb in bm.collider_boxes_local {
            let c = xf.transform_point3(cb.center);
            let yaw_w = cb.yaw + cand_yaw;
            cols.push(ColliderBox::new(c, cb.half_extents, yaw_w));
        }
        for la in bm.light_anchors_local {
            lights.push(LightAnchor {
                position: xf.transform_point3(la.position),
                color: la.color,
                intensity: la.intensity,
                radius: la.radius,
            });
        }
        let foundation_bottom_world = base_y - bspec.foundation_depth_m;
        buildings.push(PlacedBuilding {
            archetype,
            center: [cand_center.x, cand_center.y],
            base_y,
            yaw: cand_yaw,
            footprint_m: bspec.footprint_m,
            stories: bspec.stories.clamp(1, 3),
            seed: bspec.seed,
            foundation_depth_m: bspec.foundation_depth_m,
            footprint_corners_world: corners,
            corner_terrain_y: heights,
            lowest_terrain_corner: min_h,
            foundation_bottom_world,
        });
        placed_obbs.push((cand_center, hx + 0.45, hz + 0.75, cand_yaw));
    }

    // ---- perimeter dry-stone wall / ruined battlements ----
    let wall_r = radius * 0.93;
    let wall_segments = ((std::f32::consts::TAU * wall_r) / 2.3).round().max(24.0) as usize;
    let wall_h = if is_ruin { 1.55 } else { 1.18 };
    for i in 0..wall_segments {
        let a0 = i as f32 / wall_segments as f32 * std::f32::consts::TAU;
        let a1 = (i + 1) as f32 / wall_segments as f32 * std::f32::consts::TAU;
        let p0 = center + Vec2::new(a0.cos(), a0.sin()) * wall_r;
        let p1 = center + Vec2::new(a1.cos(), a1.sin()) * wall_r;
        let mid = (p0 + p1) * 0.5;
        // Leave gaps where roads pass or where a building footprint sits near the perimeter.
        let mut gap = false;
        for (rp, half) in &road_xz_all {
            if (*rp - mid).length() < *half + 1.4 {
                gap = true;
                break;
            }
        }
        if !gap {
            for (bc, bhx, bhz, byaw) in &placed_obbs {
                let d = mid - *bc;
                let (s, c) = byaw.sin_cos();
                let lx = d.x * c - d.y * s;
                let lz = d.x * s + d.y * c;
                if lx.abs() < *bhx + 1.4 && lz.abs() < *bhz + 1.4 {
                    gap = true;
                    break;
                }
            }
        }
        if gap {
            continue;
        }
        let hseg = crate::noise::hash2(i as i32, 13, (spec.seed & 0xffff) as u32);
        if is_ruin {
            // Ruined walls: broken, with occasional collapsed gaps.
            let hf = (hseg & 0xffff) as f32 / 65535.0;
            if hf < 0.28 {
                continue;
            }
        }
        let len = (p1 - p0).length();
        let dir = (p1 - p0).normalize_or_zero();
        // Local +X of the wall box must run along the chord.
        let yaw = (-dir.y).atan2(dir.x);
        let h0 = height(p0.x, p0.y);
        let h1 = height(p1.x, p1.y);
        let hm = height(mid.x, mid.y);
        let lowest = h0.min(h1).min(hm);
        let highest = h0.max(h1).max(hm);
        let seg_h = if is_ruin {
            let hf = (hseg.rotate_left(11) & 0xffff) as f32 / 65535.0;
            wall_h * (0.45 + 0.65 * hf)
        } else {
            wall_h
        };
        let bottom = lowest - 1.35;
        let top = highest + seg_h;
        let c = Vec3::new(mid.x, (bottom + top) * 0.5, mid.y);
        let half = Vec3::new(len * 0.5 + 0.06, (top - bottom) * 0.5, 0.26);
        rm.merge(
            MaterialRole::Stone,
            &prims::box_(half),
            &(Mat4::from_translation(c) * Mat4::from_rotation_y(yaw)),
        );
        cols.push(ColliderBox::new(c, half, yaw));
        // Rough coping stones along the top for silhouette.
        if !is_ruin {
            for k in 0..2usize {
                let t = if k == 0 { -0.25 } else { 0.25 };
                let cp = Vec3::new(mid.x + dir.x * len * t, top + 0.09, mid.y + dir.y * len * t);
                rm.merge(
                    MaterialRole::Stone,
                    &prims::box_(Vec3::new(len * 0.22, 0.09, 0.30)),
                    &(Mat4::from_translation(cp) * Mat4::from_rotation_y(yaw)),
                );
            }
        }
    }

    // ---- entrance gate arch on main road ----
    let gate_idx = if is_town { 8usize } else { 6usize };
    let gate_p = main_curve[gate_idx.min(main_curve.len() - 1)];
    let gate_tan = (main_curve[gate_idx.min(main_curve.len() - 2) + 1]
        - main_curve[gate_idx.min(main_curve.len() - 2)])
    .normalize_or_zero();
    let gate_yaw = gate_tan.x.atan2(gate_tan.y);
    let gate_center = Vec3::new(
        gate_p.x,
        height(gate_p.x, gate_p.y),
        gate_p.y,
    );
    add_gate_arch(
        &mut rm,
        &mut cols,
        &mut lights,
        gate_center,
        gate_yaw,
        main_half * 2.0 + 0.30,
        &height,
    );

    // ---- street lantern posts ----
    let post_h = 3.45f32;
    let (post_metal, post_glass, glass_off) = arch::build_lantern_post(post_h);
    let lantern_count = if is_ruin { 4 } else if is_town { 12 } else { 8 };
    let mut placed_lanterns = 0usize;
    for k in 0..lantern_count * 3 {
        if placed_lanterns >= lantern_count {
            break;
        }
        let t = (0.12 + 0.76 * (k as f32 / (lantern_count * 3 - 1) as f32)
            + rng.range(-0.02, 0.02))
            .clamp(0.06, 0.94);
        let fi = ((t * (main_curve.len() - 1) as f32) as usize).min(main_curve.len() - 2);
        let p = main_curve[fi];
        let tan = (main_curve[fi + 1] - main_curve[fi]).normalize_or_zero();
        let perp = Vec2::new(tan.y, -tan.x);
        let side = if k % 2 == 0 { 1.0f32 } else { -1.0 };
        let pos_xz = p + perp * (side * (main_half + 0.62));
        if (pos_xz - plaza_center).length() < plaza_r + 0.4 {
            continue;
        }
        // Avoid placing inside buildings or too close to the well.
        if buildings
            .iter()
            .any(|b| point_in_expanded_obb(pos_xz, b, 0.55))
        {
            continue;
        }
        let gy = height(pos_xz.x, pos_xz.y);
        let prot = Vec2::new(-perp.x * side, -perp.y * side);
        // Rotate post so its local +X hanging arm points over the street.
        let yaw = (-prot.y).atan2(prot.x);
        let xf = Mat4::from_translation(Vec3::new(pos_xz.x, gy - 0.05, pos_xz.y))
            * Mat4::from_rotation_y(yaw);
        rm.merge(MaterialRole::Iron, &post_metal, &xf);
        rm.merge(MaterialRole::LanternGlass, &post_glass, &xf);
        let lp = xf.transform_point3(glass_off);
        lights.push(LightAnchor {
            position: lp,
            color: [1.0, 0.68, 0.34],
            intensity: 7.5,
            radius: 11.0,
        });
        cols.push(ColliderBox::new(
            Vec3::new(pos_xz.x, gy + 0.25, pos_xz.y),
            Vec3::new(0.18, 0.30, 0.18),
            0.0,
        ));
        placed_lanterns += 1;
    }

    // ---- cloth banners on poles near plaza and gate ----
    let banner_count = if is_town { 5 } else if is_ruin { 2 } else { 4 };
    let mut placed_banners = 0usize;
    for k in 0..banner_count * 6 {
        if placed_banners >= banner_count {
            break;
        }
        let ang = k as f32 * 1.7 + rng.range(-0.4, 0.4);
        let dist = plaza_r + 1.6 + rng.range(0.0, 2.8);
        let pos = plaza_center + Vec2::new(ang.cos(), ang.sin()) * dist;
        if buildings
            .iter()
            .any(|b| point_in_expanded_obb(pos, b, 0.9))
        {
            continue;
        }
        let mut too_close_road = false;
        for (rp, half) in &road_xz_all {
            if (*rp - pos).length() < *half + 0.5 {
                too_close_road = true;
                break;
            }
        }
        if too_close_road {
            continue;
        }
        let gy = height(pos.x, pos.y);
        let to_plaza = plaza_center - pos;
        let yaw = to_plaza.x.atan2(to_plaza.y);
        let (anchor, col) = add_banner_pole(
            &mut rm,
            Vec3::new(pos.x, gy - 0.20, pos.y),
            yaw,
            4.5 + rng.range(-0.25, 0.35),
            1.05,
            1.45,
            spec.seed.wrapping_add(k as u64),
        );
        banner_anchors.push(anchor);
        cols.push(col);
        placed_banners += 1;
    }

    // ---- scatter props: cart, crates, barrels near plaza edge / street ----
    let prop_slots = [
        (plaza_center + Vec2::new(plaza_r + 2.3, 1.4), 0.6f32),
        (plaza_center + Vec2::new(-plaza_r - 2.0, -2.2), 2.1f32),
        (plaza_center + Vec2::new(1.8, plaza_r + 2.2), 1.2f32),
    ];
    for (slot_i, (pos, yaw)) in prop_slots.iter().enumerate() {
        if slot_i > 0 && is_ruin && slot_i == 1 {
            continue;
        }
        if buildings
            .iter()
            .any(|b| point_in_expanded_obb(*pos, b, 0.7))
        {
            continue;
        }
        let gy = height(pos.x, pos.y);
        let base = Vec3::new(pos.x, gy, pos.y);
        let mut props = RoleMeshes::new();
        let cart_tan = (center - *pos).normalize_or_zero();
        let cart_yaw = cart_tan.x.atan2(cart_tan.y);
        let pcols = interior::emit_settlement_prop_meshes(
            &mut props,
            base,
            cart_yaw,
            base + Vec3::new(1.9, 0.02, 0.6),
            spec.seed ^ (slot_i as u64 * 131 + 7),
            base + Vec3::new(-1.5, 0.02, 1.1),
            *yaw,
        );
        let map = props.finish();
        for (role, mesh) in map {
            rm.merge(role, &mesh, &Mat4::IDENTITY);
        }
        cols.extend(pcols);
    }

    // ---- ruined keep extra rubble scatter ----
    if is_ruin {
        for i in 0..28u32 {
            let h = crate::noise::hash2(i as i32, 77, spec.seed as u32);
            let ang = (h & 0xffff) as f32 / 65535.0 * std::f32::consts::TAU;
            let rr = plaza_r + 1.0 + ((h >> 16) & 0xffff) as f32 / 65535.0 * radius * 0.7;
            let p = plaza_center + Vec2::new(ang.cos(), ang.sin()) * rr;
            if buildings
                .iter()
                .any(|b| point_in_expanded_obb(p, b, 0.3))
            {
                continue;
            }
            let gy = height(p.x, p.y);
            let s = 0.18 + 0.26 * ((h.rotate_left(9) & 0xff) as f32 / 255.0);
            rm.merge(
                MaterialRole::Stone,
                &prims::box_(Vec3::new(s * 1.4, s * 0.75, s)),
                &(Mat4::from_translation(Vec3::new(p.x, gy + s * 0.35, p.y))
                    * Mat4::from_rotation_y(ang)),
            );
        }
    }

    Settlement {
        kind: spec.kind,
        center: spec.center,
        radius_m: radius,
        plaza_center: [plaza_center.x, plaza_center.y],
        plaza_radius_m: plaza_r,
        well_pos,
        meshes: rm.finish(),
        buildings,
        doors,
        shelter_boxes: shelter,
        acoustic_portals: portals,
        collider_boxes: cols,
        light_anchors: lights,
        banner_anchors,
        road_strips,
    }
}

fn transform_aabb(min: [f32; 3], max: [f32; 3], xf: &Mat4) -> ([f32; 3], [f32; 3]) {
    let mut wmin = Vec3::splat(f32::INFINITY);
    let mut wmax = Vec3::splat(f32::NEG_INFINITY);
    for xi in [min[0], max[0]] {
        for yi in [min[1], max[1]] {
            for zi in [min[2], max[2]] {
                let p = xf.transform_point3(Vec3::new(xi, yi, zi));
                wmin = wmin.min(p);
                wmax = wmax.max(p);
            }
        }
    }
    (wmin.to_array(), wmax.to_array())
}
