//! Acceptance tests for W6-5: 3D WFC, multi-story enterable buildings, hinged doors and
//! terrain-conforming settlements.

use glam::{Quat, Vec2, Vec3};
use nocturne_procgen::building::{
    build_building, BuildingArchetype, BuildingSpec,
};
use nocturne_procgen::interior::MaterialRole;
use nocturne_procgen::meshkit::MeshExt;
use nocturne_procgen::settlement::{
    generate_settlement, SettlementKind, SettlementSpec,
};
use nocturne_procgen::wfc3d::{
    Dir3D, SocketId, WfcError, WfcGridConfig, WfcSolver3D, WfcTileDesc,
};
use std::time::Instant;

fn tower_tiles() -> Vec<WfcTileDesc> {
    // 12 modular architectural tiles: ground/mid/top/cap layers with horizontal stone sockets.
    let s = SocketId;
    let mut tiles = Vec::new();
    let names: [&'static str; 12] = [
        "foundation", "ground_wall", "ground_arch", "mid_wall", "mid_window", "mid_beam",
        "top_wall", "top_arch", "top_parapet", "cap_roof", "cap_ridge", "cap_chimney",
    ];
    for (i, name) in names.iter().enumerate() {
        let layer = i / 3; // 0 ground, 1 mid, 2 top, 3 cap
        let bottom = match layer {
            0 => 0u16,
            1 | 2 => 1,
            _ => 2,
        };
        let top = match layer {
            0 | 1 => 1u16,
            _ => 2,
        };
        tiles.push(WfcTileDesc {
            id: i as u16,
            name,
            weight: 0.8 + 0.1 * (i % 3) as f32,
            sockets: [
                s(1),
                s(1),
                s(top),
                s(bottom),
                s(1),
                s(1),
            ],
            allow_rotations: i % 4 == 0,
            vertical_symmetric: false,
        });
    }
    tiles
}

fn verify_sockets(tiles: &[WfcTileDesc], sol: &nocturne_procgen::wfc3d::WfcSolution3D) {
    let [nx, ny, nz] = sol.dims;
    let mut pairs = 0usize;
    let mut matching = 0usize;
    for y in 0..ny {
        for z in 0..nz {
            for x in 0..nx {
                let a = sol.get(x, y, z).unwrap().sockets(tiles).unwrap();
                for (dx, dy, dz, dir) in [
                    (1usize, 0usize, 0usize, Dir3D::PosX),
                    (0, 1, 0, Dir3D::PosY),
                    (0, 0, 1, Dir3D::PosZ),
                ] {
                    if let Some(bv) = sol.get(x + dx, y + dy, z + dz) {
                        let b = bv.sockets(tiles).unwrap();
                        pairs += 1;
                        let ok = a[dir.index()] == b[dir.opposite().index()];
                        assert!(
                            ok,
                            "socket mismatch at ({x},{y},{z}) {dir:?}: {:?} vs {:?}",
                            a[dir.index()],
                            b[dir.opposite().index()]
                        );
                        if ok {
                            matching += 1;
                        }
                    }
                }
            }
        }
    }
    assert!(pairs > 0);
    assert_eq!(matching, pairs, "100% of adjacent internal cell pairs must match");
}

#[test]
fn wfc3d_solves_deterministic_modular_tower_with_valid_sockets() {
    let tiles = tower_tiles();
    assert!(tiles.len() >= 12);
    let cfg = WfcGridConfig {
        dims: [8, 6, 8],
        seed: 0xC0DE_5EED,
        max_backtracks: 20_000,
    };
    let mut solver_a = WfcSolver3D::new(&tiles, cfg).expect("solver");
    let t0 = Instant::now();
    let sol_a = solver_a.solve().expect("solve a");
    let elapsed = t0.elapsed();
    let mut solver_b = WfcSolver3D::new(&tiles, cfg).expect("solver");
    let sol_b = solver_b.solve().expect("solve b");
    assert_eq!(sol_a, sol_b, "identical seeds must produce byte-identical solutions");
    assert_eq!(sol_a.cells.len(), 8 * 6 * 8);
    verify_sockets(&tiles, &sol_a);
    assert!(
        elapsed.as_secs_f64() < 0.025,
        "WFC 8x6x8 solve took {:?} (budget 25 ms)",
        elapsed
    );
    eprintln!("WFC 8x6x8 (12 tiles) solve: {:.3} ms", elapsed.as_secs_f64() * 1000.0);
}

#[test]
fn wfc3d_backtracks_cleanly_and_respects_pinned_boundaries() {
    let tiles = tower_tiles();
    let dims = [6, 5, 6];
    let cfg = WfcGridConfig {
        dims,
        seed: 42,
        max_backtracks: 4000,
    };
    let mut solver = WfcSolver3D::new(&tiles, cfg).expect("solver");
    // Pin foundation / ground layer, cap roof boundary and a central doorway cell.
    for z in 0..dims[2] {
        for x in 0..dims[0] {
            solver.pin_cell(x, 0, z, &[0, 1, 2]).unwrap();
            solver.pin_cell(x, dims[1] - 1, z, &[9, 10, 11]).unwrap();
        }
    }
    solver.pin_cell(3, 0, 0, &[2]).unwrap();
    solver.pin_cell(2, 2, 2, &[3, 4, 5]).unwrap();
    let sol = solver.solve().expect("pinned tower solves");
    verify_sockets(&tiles, &sol);
    for z in 0..dims[2] {
        for x in 0..dims[0] {
            let base = sol.get(x, 0, z).unwrap();
            assert!((base.tile_id <= 2), "base pin violated: {:?}", base);
            let top = sol.get(x, dims[1] - 1, z).unwrap();
            assert!((9..=11).contains(&top.tile_id), "roof pin violated: {:?}", top);
        }
    }
    assert_eq!(sol.get(3, 0, 0).unwrap().tile_id, 2);
    let mid = sol.get(2, 2, 2).unwrap();
    assert!((3..=5).contains(&mid.tile_id));

    // Contradictory pins must backtrack / fail cleanly without panicking.
    let cfg_bad = WfcGridConfig {
        dims: [2, 2, 2],
        seed: 1,
        max_backtracks: 64,
    };
    let mut bad = WfcSolver3D::new(&tiles, cfg_bad).unwrap();
    bad.pin_cell(0, 0, 0, &[9]).unwrap();
    bad.pin_cell(0, 1, 0, &[0]).unwrap();
    let r = bad.solve();
    assert!(
        matches!(r, Err(WfcError::NoSolution) | Err(WfcError::MaxBacktracks { .. })),
        "contradictory pins should fail cleanly, got {r:?}"
    );
    // Out-of-bounds pin returns a clean error.
    let mut oob = WfcSolver3D::new(&tiles, cfg_bad).unwrap();
    assert_eq!(oob.pin_cell(9, 0, 0, &[0]), Err(WfcError::OutOfBounds));
}

fn check_building_meshes(bm: &nocturne_procgen::building::BuildingMeshes, label: &str) {
    assert!(!bm.meshes.is_empty(), "{label}: no meshes");
    for (role, mesh) in &bm.meshes {
        assert!(
            !mesh.indices.is_empty(),
            "{label}: role {role:?} has an empty mesh"
        );
        assert!(mesh.is_consistent(), "{label}: role {role:?} inconsistent");
        assert!(
            mesh.validate().is_ok(),
            "{label}: role {role:?} validate failed: {:?}",
            mesh.validate()
        );
    }
    for role in [
        MaterialRole::Stone,
        MaterialRole::Plaster,
        MaterialRole::Timber,
        MaterialRole::Roof,
    ] {
        assert!(
            bm.meshes.contains_key(&role),
            "{label}: missing expected role {role:?}"
        );
    }
}

fn obb_overlap_2d(a: &[f32; 2], yaw_a: f32, fa: [f32; 2], b: &[f32; 2], yaw_b: f32, fb: [f32; 2]) -> bool {
    let axes = |yaw: f32| {
        let (s, c) = yaw.sin_cos();
        [Vec2::new(c, -s), Vec2::new(s, c)]
    };
    let corners = |c: [f32; 2], yaw: f32, f: [f32; 2]| {
        let (s, co) = yaw.sin_cos();
        let ax = Vec2::new(co, -s);
        let az = Vec2::new(s, co);
        let hx = f[0] * 0.5;
        let hz = f[1] * 0.5;
        let c = Vec2::new(c[0], c[1]);
        [
            c - ax * hx - az * hz,
            c + ax * hx - az * hz,
            c + ax * hx + az * hz,
            c - ax * hx + az * hz,
        ]
    };
    let ca = corners(*a, yaw_a, fa);
    let cb = corners(*b, yaw_b, fb);
    for axis in [axes(yaw_a)[0], axes(yaw_a)[1], axes(yaw_b)[0], axes(yaw_b)[1]] {
        let (mut amin, mut amax) = (f32::INFINITY, f32::NEG_INFINITY);
        let (mut bmin, mut bmax) = (f32::INFINITY, f32::NEG_INFINITY);
        for p in &ca {
            let d = p.dot(axis);
            amin = amin.min(d);
            amax = amax.max(d);
        }
        for p in &cb {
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

fn point_to_obb_distance(p: Vec2, center: [f32; 2], yaw: f32, footprint: [f32; 2]) -> f32 {
    let (s, c) = yaw.sin_cos();
    let ax = Vec2::new(c, -s);
    let az = Vec2::new(s, c);
    let d = p - Vec2::new(center[0], center[1]);
    let lx = d.dot(ax);
    let lz = d.dot(az);
    let hx = footprint[0] * 0.5;
    let hz = footprint[1] * 0.5;
    let cx = lx.abs() - hx;
    let cz = lz.abs() - hz;
    let ox = cx.max(0.0);
    let oz = cz.max(0.0);
    let outside = (ox * ox + oz * oz).sqrt();
    if outside > 0.0 {
        outside
    } else {
        cx.max(cz)
    }
}

#[test]
fn multistory_building_has_open_doorway_walkable_stairs_and_shelter_aabb() {
    for archetype in [BuildingArchetype::TwoStoryHouse, BuildingArchetype::TavernHall] {
        let mut spec = BuildingSpec::for_archetype(archetype, 0xB01D);
        spec.foundation_depth_m = 1.1;
        let bm = build_building(&spec);
        let label = format!("{archetype:?}");
        check_building_meshes(&bm, &label);

        // Door metadata.
        assert_eq!(bm.doors.len(), 1, "{label}: expected a hinged front door");
        let door = &bm.doors[0];
        assert_eq!(door.hinge_axis, Vec3::Y);
        assert!(door.hinge_axis.is_normalized());
        assert!(door.leaf_size.x > 0.7 && door.leaf_size.y > 1.8 && door.leaf_size.z > 0.03);
        assert!(door.open_angle_range[0] >= 0.0 && door.open_angle_range[1] > 1.0);
        assert!(!door.mesh.indices.is_empty());
        assert!(door.mesh.validate().is_ok(), "{label}: door mesh invalid");
        let hx = spec.footprint_m[0] * 0.5;
        let hz = spec.footprint_m[1] * 0.5;
        assert!(door.hinge_pos_local.x.abs() < hx - 0.3, "{label}: hinge x outside frame");
        assert!(
            door.hinge_pos_local.z > hz - spec.wall_thickness_m - 0.12
                && door.hinge_pos_local.z < hz - 0.05,
            "{label}: hinge z not within front doorframe: {:?}",
            door.hinge_pos_local
        );
        assert!(door.hinge_pos_local.y > 0.1 && door.hinge_pos_local.y < 0.6);
        // Door portal matches the hinge aperture.
        let door_portal = bm
            .acoustic_portals_local
            .iter()
            .find(|p| p.is_door)
            .expect("door acoustic portal");
        assert!((door_portal.center.x - door.hinge_pos_local.x).abs() < door_portal.width * 0.5);
        assert!(door_portal.height >= door.leaf_size.y);
        let window_portals = bm
            .acoustic_portals_local
            .iter()
            .filter(|p| !p.is_door)
            .count();
        assert!(window_portals >= 4, "{label}: expected framed window portals");

        // Walkable stair metadata.
        assert!(!bm.stair_steps.is_empty(), "{label}: no stair steps");
        for (i, st) in bm.stair_steps.iter().enumerate() {
            assert!(
                st.riser <= 0.24 && st.riser <= 0.22 + 1e-4,
                "{label}: step {i} riser {} too steep",
                st.riser
            );
            assert!(
                st.tread >= 0.26,
                "{label}: step {i} tread {} too shallow",
                st.tread
            );
            assert!(st.half_extents.x > 0.2 && st.half_extents.y > 0.0 && st.half_extents.z > 0.05);
        }
        let stair_stories: Vec<u8> = bm.stair_steps.iter().map(|s| s.story).collect();
        assert!(stair_stories.contains(&0), "{label}: missing ground-to-first stair");
        if spec.stories >= 3 {
            assert!(stair_stories.contains(&1), "{label}: missing first-to-second stair");
        }

        // Shelter AABBs cover every story interior.
        assert_eq!(bm.shelter_boxes_local.len(), spec.stories.clamp(1, 3) as usize);
        for (k, (mn, mx)) in bm.shelter_boxes_local.iter().enumerate() {
            assert!(mn[1] < mx[1] && mn[0] < mx[0] && mn[2] < mx[2]);
            assert!(mx[0] - mn[0] > 3.0 && mx[2] - mn[2] > 3.0, "{label}: shelter {k} too small");
            assert!(mn[0] > -hx && mx[0] < hx && mn[2] > -hz && mx[2] < hz);
        }

        // Zero furniture intersecting the doorway clearance corridor.
        assert!(!bm.doorway_clearance_local.is_empty());
        assert!(!bm.furniture_colliders_local.is_empty(), "{label}: no furniture colliders");
        for fc in &bm.furniture_colliders_local {
            for dc in &bm.doorway_clearance_local {
                assert!(
                    !fc.intersects(dc),
                    "{label}: furniture collider at {:?} intersects doorway clearance {:?}",
                    fc.center,
                    dc.center
                );
            }
        }
        // Walls leave the doorway aperture free of static colliders at door mid-height.
        let door_center = door_portal.center;
        for cb in &bm.collider_boxes_local {
            if bm.furniture_colliders_local.contains(cb) {
                continue;
            }
            let overlaps_door = (cb.center - door_center).length() < 0.30
                && cb.half_extents.y > 0.4;
            assert!(!overlaps_door, "{label}: static collider blocks doorway at {:?}", cb.center);
        }
        // Light anchors include porch lantern / hearth / interior lights.
        assert!(bm.light_anchors_local.len() >= 3, "{label}: expected warm light anchors");
        assert!(bm.collider_boxes_local.len() > 40, "{label}: expected rich collider set");
    }
}

fn rolling_hills(x: f32, z: f32) -> f32 {
    2.4 * (x * 0.032).sin() * (z * 0.028 + 0.4).cos()
        + 1.15 * (x * 0.068 + z * 0.052).sin()
        + 0.55 * (z * 0.11 - x * 0.04).cos()
        + 7.5
}

fn same_settlement(a: &nocturne_procgen::settlement::Settlement, b: &nocturne_procgen::settlement::Settlement) -> bool {
    if a.buildings.len() != b.buildings.len() || a.doors.len() != b.doors.len() {
        return false;
    }
    for (x, y) in a.buildings.iter().zip(b.buildings.iter()) {
        if x.archetype != y.archetype
            || x.center != y.center
            || x.yaw != y.yaw
            || x.base_y != y.base_y
            || x.footprint_m != y.footprint_m
            || x.seed != y.seed
            || x.foundation_bottom_world != y.foundation_bottom_world
        {
            return false;
        }
    }
    for (x, y) in a.doors.iter().zip(b.doors.iter()) {
        if x.hinge_pos_local != y.hinge_pos_local
            || x.leaf_size != y.leaf_size
            || x.mesh.positions != y.mesh.positions
        {
            return false;
        }
    }
    for (role, ma) in &a.meshes {
        let Some(mb) = b.meshes.get(role) else {
            return false;
        };
        if ma.positions != mb.positions || ma.indices != mb.indices {
            return false;
        }
    }
    a.meshes.len() == b.meshes.len()
        && a.road_strips.len() == b.road_strips.len()
        && a.light_anchors.len() == b.light_anchors.len()
        && a.banner_anchors.len() == b.banner_anchors.len()
}

#[test]
fn settlement_on_sloped_terrain_has_zero_floating_or_overlapping_buildings() {
    let cases = [
        (SettlementSpec::village([0.0, 0.0], 58.0, 9, 0x7111), SettlementKind::Village),
        (SettlementSpec::town([12.0, -8.0], 62.0, 12, 0x7222), SettlementKind::Town),
        (SettlementSpec::ruined_keep([-6.0, 14.0], 46.0, 8, 0x7333), SettlementKind::RuinedKeep),
    ];
    for (spec, kind) in cases {
        assert_eq!(spec.kind, kind);
        let s = generate_settlement(&spec, rolling_hills);
        let s2 = generate_settlement(&spec, rolling_hills);
        assert!(same_settlement(&s, &s2), "{kind:?}: not deterministic from seed");
        assert_eq!(s.buildings.len(), spec.building_count, "{kind:?}: placed only {} of {} buildings", s.buildings.len(), spec.building_count);
        assert!(!s.meshes.is_empty());
        for (role, mesh) in &s.meshes {
            assert!(!mesh.indices.is_empty(), "{kind:?}: role {role:?} empty");
            assert!(mesh.is_consistent());
            assert!(mesh.validate().is_ok(), "{kind:?}: role {role:?} invalid: {:?}", mesh.validate());
        }
        for role in [MaterialRole::Stone, MaterialRole::Timber, MaterialRole::Roof, MaterialRole::Cobble] {
            assert!(s.meshes.contains_key(&role), "{kind:?}: missing role {role:?}");
        }
        assert_eq!(s.doors.len(), s.buildings.len(), "{kind:?}: expected one world door per building");
        assert!(!s.shelter_boxes.is_empty());
        assert!(!s.acoustic_portals.is_empty());
        assert!(!s.light_anchors.is_empty());
        assert!(!s.collider_boxes.is_empty());
        assert!(!s.banner_anchors.is_empty(), "{kind:?}: no banner anchors");
        assert!(s.road_strips.iter().any(|r| r.is_main));
        assert!(s.road_strips.len() >= 2);

        for (i, b) in s.buildings.iter().enumerate() {
            // Foundation skirt extends below the lowest terrain corner.
            let mut min_h = f32::INFINITY;
            let mut max_h = f32::NEG_INFINITY;
            for c in &b.footprint_corners_world {
                let h = rolling_hills(c[0], c[2]);
                min_h = min_h.min(h);
                max_h = max_h.max(h);
            }
            assert!(
                (min_h - b.lowest_terrain_corner).abs() < 1e-3,
                "{kind:?}: building {i} lowest corner mismatch"
            );
            assert!(
                b.foundation_depth_m >= max_h - min_h + 0.45,
                "{kind:?}: building {i} foundation skirt too shallow"
            );
            assert!(
                b.foundation_bottom_world < min_h - 0.2,
                "{kind:?}: building {i} floats: skirt bottom {} vs lowest corner {}",
                b.foundation_bottom_world,
                min_h
            );
            // World door hinge sits inside the building's footprint.
            let d = &s.doors[i];
            let dx = d.hinge_pos_local.x - b.center[0];
            let dz = d.hinge_pos_local.z - b.center[1];
            let (sin_y, cos_y) = b.yaw.sin_cos();
            let lx = dx * cos_y - dz * sin_y;
            let lz = dx * sin_y + dz * cos_y;
            assert!(lx.abs() < b.footprint_m[0] * 0.5 + 1.5);
            assert!(lz.abs() < b.footprint_m[1] * 0.5 + 1.6);
        }

        // Zero building-building footprint overlaps.
        for i in 0..s.buildings.len() {
            for j in i + 1..s.buildings.len() {
                let a = &s.buildings[i];
                let b = &s.buildings[j];
                assert!(
                    !obb_overlap_2d(&a.center, a.yaw, a.footprint_m, &b.center, b.yaw, b.footprint_m),
                    "{kind:?}: building {i} overlaps {j}"
                );
            }
        }
        // Zero road-building collisions: paved corridors stay clear of every footprint.
        for strip in &s.road_strips {
            for p in &strip.centerline {
                let pt = Vec2::new(p[0], p[2]);
                for (i, b) in s.buildings.iter().enumerate() {
                    let dist = point_to_obb_distance(pt, b.center, b.yaw, b.footprint_m);
                    assert!(
                        dist >= strip.half_width - 1e-3,
                        "{kind:?}: road sample {pt:?} overlaps building {i} (dist {dist}, half width {})",
                        strip.half_width
                    );
                }
            }
        }
        // Plaza stays clear too.
        for b in &s.buildings {
            let d = Vec2::new(b.center[0] - s.plaza_center[0], b.center[1] - s.plaza_center[1]).length();
            let circum = (b.footprint_m[0].powi(2) + b.footprint_m[1].powi(2)).sqrt() * 0.5;
            assert!(d > s.plaza_radius_m + circum * 0.5, "{kind:?}: building overlaps plaza");
        }
        eprintln!(
            "[{kind:?}] {} buildings, {} doors, {} portals, {} lights, {} banners, {} tris",
            s.buildings.len(),
            s.doors.len(),
            s.acoustic_portals.len(),
            s.light_anchors.len(),
            s.banner_anchors.len(),
            s.meshes.values().map(|m| m.triangle_count()).sum::<usize>()
        );
    }
}

#[test]
fn hinged_door_opens_smoothly_in_rapier_revolute_joint() {
    let mut spec = BuildingSpec::for_archetype(BuildingArchetype::TwoStoryHouse, 0xD001);
    spec.foundation_depth_m = 1.0;
    let bm = build_building(&spec);
    let door = &bm.doors[0];
    let leaf = door.leaf_size;
    let closed_rot = Quat::from_rotation_y(door.closed_yaw);
    let hinge_world = door.hinge_pos_local;
    let leaf_center_local = Vec3::new(leaf.x * 0.5, leaf.y * 0.5, 0.0);

    let mut world = nocturne_physics::PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    // Fixed hinge body.
    let mut hinge_desc = nocturne_physics::BodyDesc::new(
        nocturne_physics::Shape::Sphere { radius: 0.04 },
        hinge_world,
    );
    hinge_desc.fixed = true;
    hinge_desc.rot = closed_rot;
    let hinge_body = world.add_body(hinge_desc);
    // Dynamic door leaf body.
    let mut door_desc = nocturne_physics::BodyDesc::new(
        nocturne_physics::Shape::Box {
            half: Vec3::new(leaf.x * 0.5, leaf.y * 0.5, leaf.z * 0.5),
        },
        hinge_world + closed_rot * leaf_center_local,
    );
    door_desc.rot = closed_rot;
    door_desc.density = 450.0;
    door_desc.gravity_scale = 0.0;
    door_desc.angular_damping = 0.35;
    door_desc.linear_damping = 0.5;
    door_desc.can_sleep = false;
    let door_body = world.add_body(door_desc);
    let joint = world
        .add_joint(nocturne_physics::JointDesc::Revolute {
            body_a: hinge_body,
            body_b: door_body,
            anchor_a: Vec3::ZERO,
            anchor_b: Vec3::new(-leaf.x * 0.5, -leaf.y * 0.5, 0.0),
            axis: door.hinge_axis,
            limits: Some((door.open_angle_range[0], door.open_angle_range[1])),
            motor: None,
        })
        .expect("revolute joint mounts");

    let door_angle = |world: &nocturne_physics::PhysicsWorld| -> f32 {
        let body = world.body(door_body).unwrap();
        let local_axis = closed_rot.conjugate() * (body.rot * Vec3::X);
        (-local_axis.z).atan2(local_axis.x)
    };
    assert!(door_angle(&world).abs() < 0.05, "door should start closed");

    // Gentle tangential push impulse at the outer leaf edge (local -Z normal of the leaf).
    let push_point = hinge_world + closed_rot * Vec3::new(leaf.x * 0.86, leaf.y * 0.5, 0.0);
    let push_dir = closed_rot * Vec3::new(0.0, 0.0, -1.0);
    world.apply_impulse(door_body, push_dir * 16.0, Some(push_point));

    let dt = 1.0 / 60.0;
    let mut prev_angle = door_angle(&world);
    let mut max_angle = 0.0f32;
    let mut max_ang_speed = 0.0f32;
    let mut monotonic_violations = 0usize;
    let mut angles = Vec::new();
    for _step in 0..240 {
        world.step(dt);
        let body = world.body(door_body).expect("door body exists");
        assert!(body.pos.is_finite() && body.rot.is_finite(), "door exploded to non-finite state");
        assert!(
            body.angvel.length() < 25.0 && body.linvel.length() < 25.0,
            "door velocity exploded: {:?} {:?}",
            body.angvel,
            body.linvel
        );
        let ang = door_angle(&world);
        assert!(ang.is_finite());
        assert!(
            ang >= door.open_angle_range[0] - 0.06 && ang <= door.open_angle_range[1] + 0.06,
            "door left its angle limits: {ang} (range {:?})",
            door.open_angle_range
        );
        if ang < prev_angle - 0.01 {
            monotonic_violations += 1;
        }
        max_ang_speed = max_ang_speed.max(body.angvel.length());
        max_angle = max_angle.max(ang);
        prev_angle = ang;
        angles.push(ang);
    }
    // Swings open smoothly and remains inside the limit stop.
    assert!(max_angle > 0.45, "door barely moved: max angle {max_angle}");
    assert!(angles[angles.len() / 3] > 0.05, "door did not start swinging early");
    assert!(
        monotonic_violations <= 6,
        "door swing was not smooth (reversals: {monotonic_violations})"
    );
    assert!(
        max_ang_speed < 8.0,
        "door swing too violent: max angular speed {max_ang_speed}"
    );
    let final_angle = *angles.last().unwrap();
    assert!(final_angle <= door.open_angle_range[1] + 0.02, "door did not stop at its limit: {final_angle}");
    assert!(final_angle > 0.30, "door did not stay open: {final_angle}");
    if let Some(err) = world.joint_anchor_error(joint) {
        assert!(err < 0.08, "revolute hinge anchor error drifted: {err}");
    }
    // Door body did not wander away from its hinge.
    let body = world.body(door_body).unwrap();
    let hinge_offset = (body.pos - hinge_world).length();
    assert!(hinge_offset < leaf.x + 0.2, "door body drifted from hinge: {hinge_offset}");
    eprintln!("hinged door: final angle {:.3} rad, max {:.3} rad, max angvel {:.2} rad/s", final_angle, max_angle, max_ang_speed);
}
