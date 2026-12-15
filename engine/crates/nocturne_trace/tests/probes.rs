use glam::{Mat4, UVec3, Vec2, Vec3};
use nocturne_core::Rng;
use nocturne_trace::probes::*;
use nocturne_trace::{Instance, MeshBvh, Scene};

fn cube_mesh() -> MeshBvh {
    let p = vec![[-0.5, -0.5, -0.5], [0.5, -0.5, -0.5], [0.5, 0.5, -0.5], [-0.5, 0.5, -0.5], [-0.5, -0.5, 0.5], [0.5, -0.5, 0.5], [0.5, 0.5, 0.5], [-0.5, 0.5, 0.5]];
    let i = vec![4, 5, 6, 4, 6, 7, 1, 0, 3, 1, 3, 2, 5, 1, 2, 5, 2, 6, 0, 4, 7, 0, 7, 3, 7, 6, 2, 7, 2, 3, 0, 1, 5, 0, 5, 4];
    MeshBvh::build(&p, &i)
}

fn slab(center: Vec3, size: Vec3, tag: u32) -> Instance {
    Instance { mesh: 0, world_from_local: Mat4::from_scale_rotation_translation(size, glam::Quat::IDENTITY, center), tag }
}

/// A closed room, inner size 8 x 4 x 6 m centred at the origin, made of six 0.5 m thick slabs. Tags 1..=6:
/// floor, ceiling, -x, +x, -z, +z.
fn room() -> Scene {
    let t = 0.5;
    Scene::build(
        vec![cube_mesh()],
        &[
            slab(Vec3::new(0.0, -2.0 - t / 2.0, 0.0), Vec3::new(9.0, t, 7.0), 1),
            slab(Vec3::new(0.0, 2.0 + t / 2.0, 0.0), Vec3::new(9.0, t, 7.0), 2),
            slab(Vec3::new(-4.0 - t / 2.0, 0.0, 0.0), Vec3::new(t, 5.0, 7.0), 3),
            slab(Vec3::new(4.0 + t / 2.0, 0.0, 0.0), Vec3::new(t, 5.0, 7.0), 4),
            slab(Vec3::new(0.0, 0.0, -3.0 - t / 2.0), Vec3::new(9.0, 5.0, t), 5),
            slab(Vec3::new(0.0, 0.0, 3.0 + t / 2.0), Vec3::new(9.0, 5.0, t), 6),
        ],
    )
}

fn colour(h: &nocturne_trace::Hit) -> [f32; 3] {
    match h.tag {
        3 => [0.8, 0.1, 0.1],
        4 => [0.1, 0.8, 0.1],
        _ => [0.5, 0.5, 0.5],
    }
}

fn one(at: Vec3) -> ProbeGrid {
    ProbeGrid { origin: at, spacing: Vec3::splat(2.0), dims: UVec3::ONE }
}

#[test]
fn direction_set_is_even() {
    let table = direction_table();
    assert_eq!(table.len(), ROTATIONS * DIRS);
    let mut r = Rng::new(4);
    for rot in 0..ROTATIONS {
        let dirs = &table[rot * DIRS..(rot + 1) * DIRS];
        assert!(dirs.iter().all(|d| d.is_normalized()));
        assert!(dirs.iter().copied().sum::<Vec3>().length() < 0.05 * DIRS as f32, "directions are lopsided");
        // Light arriving evenly from everywhere gives irradiance pi on any surface: the sum that the renderer
        // will use (cosine weight x solid angle per direction) must reproduce that closely for any normal.
        for _ in 0..50 {
            let n = r.unit_sphere();
            let e: f32 = dirs.iter().map(|d| d.dot(n).max(0.0)).sum::<f32>() * (4.0 * std::f32::consts::PI / DIRS as f32);
            assert!((e - std::f32::consts::PI).abs() < 0.04 * std::f32::consts::PI, "irradiance {e} for normal {n:?}");
        }
        // No two directions nearly coincide.
        for i in 0..DIRS {
            for j in 0..i {
                assert!(dirs[i].dot(dirs[j]) < 0.985);
            }
        }
    }
    // Different rotations really are different sets.
    assert!(table[0].dot(table[DIRS]) < 0.999 || table[1].dot(table[DIRS + 1]) < 0.999);
}

#[test]
fn octahedral_mapping_round_trips() {
    let mut r = Rng::new(8);
    for _ in 0..2000 {
        let n = r.unit_sphere();
        let back = oct_decode(oct_encode(n));
        assert!(back.dot(n) > 0.99999, "{n:?} -> {back:?}");
        let uv = oct_encode(n);
        assert!((0.0..=1.0).contains(&uv.x) && (0.0..=1.0).contains(&uv.y));
    }
    for n in [Vec3::X, Vec3::Y, Vec3::Z, -Vec3::X, -Vec3::Y, -Vec3::Z] {
        assert!(oct_decode(oct_encode(n)).dot(n) > 0.99999);
    }
    assert!(oct_decode(Vec2::splat(0.5)).abs_diff_eq(Vec3::Y, 1e-5));
}

#[test]
fn open_sky_sees_nothing() {
    let scene = Scene::build(vec![], &[]);
    let grid = ProbeGrid { origin: Vec3::ZERO, spacing: Vec3::splat(2.0), dims: UVec3::new(3, 2, 2) };
    let d = trace_probes(&scene, grid, &TraceSettings::default(), &colour);
    assert_eq!(d.probes.len(), 12);
    assert_eq!(d.texels.len(), 12 * DIRS);
    assert!(d.texels.iter().all(|t| t.is_sky()));
    assert!(d.probes.iter().all(|p| p.valid));
    assert!(d.depth_moments.iter().all(|m| (m[0] - d.depth_clamp).abs() < 1e-3));
    for (i, p) in d.probes.iter().enumerate() {
        assert_eq!(p.position, grid.rest_position(i));
        assert_eq!(grid.index(grid.coords(i).x, grid.coords(i).y, grid.coords(i).z), i);
    }
}

#[test]
fn sealed_room_is_seen_completely() {
    let scene = room();
    let d = trace_probes(&scene, one(Vec3::new(0.5, -0.3, 0.2)), &TraceSettings::default(), &colour);
    let p = d.probes[0];
    assert!(p.valid);
    let table = direction_table();
    let dirs = &table[p.rotation as usize * DIRS..][..DIRS];
    let (mut red, mut green) = (0, 0);
    for (t, dir) in d.texels.iter().zip(dirs) {
        assert!(!t.is_sky(), "a ray escaped a sealed room");
        assert_eq!(t.albedo_flags & ProbeTexel::BACK_FACE, 0);
        // The hit point lies on the inner surface of the room.
        let hit = p.position + *dir * t.dist;
        let on_wall = (hit.x.abs() - 4.0).abs() < 1e-3 || (hit.y.abs() - 2.0).abs() < 1e-3 || (hit.z.abs() - 3.0).abs() < 1e-3;
        assert!(on_wall, "hit {hit:?} is not on a wall");
        // The stored normal faces the probe and is one of the six axes.
        let n = t.normal();
        assert!(n.dot(*dir) < -0.05 && n.abs().max_element() > 0.999, "normal {n:?}");
        match t.tag {
            3 => { red += 1; assert!(t.albedo().abs_diff_eq(Vec3::new(0.8, 0.1, 0.1), 0.01)); }
            4 => { green += 1; assert!(t.albedo().abs_diff_eq(Vec3::new(0.1, 0.8, 0.1), 0.01)); }
            _ => assert!(t.albedo().abs_diff_eq(Vec3::splat(0.5), 0.01)),
        }
    }
    assert!(red >= 3 && green >= 3, "both coloured walls must be seen: red {red}, green {green}");
    // Distance map: every cell lies between the nearest and farthest wall distances, and variance is not negative.
    for m in &d.depth_moments {
        assert!(m[0] > 1.5 && m[0] <= d.depth_clamp + 1e-3, "mean distance {}", m[0]);
        assert!(m[1] + 1e-3 >= m[0] * m[0]);
    }
}

#[test]
fn probe_inside_a_wall_is_invalid_and_probe_near_a_wall_steps_back() {
    let scene = room();
    // Middle of the 0.5 m thick -x wall.
    let d = trace_probes(&scene, one(Vec3::new(-4.25, 0.0, 0.0)), &TraceSettings::default(), &colour);
    assert!(!d.probes[0].valid);
    // 5 cm from the +x wall, inside the room: spacing 2 m and clearance 0.2 means it must end up 0.4 m away.
    let start = Vec3::new(3.95, 0.3, 0.4);
    let d = trace_probes(&scene, one(start), &TraceSettings::default(), &colour);
    let p = d.probes[0];
    assert!(p.valid);
    assert!(p.position.x < 3.75 && p.position.x > 3.0, "moved to {:?}", p.position);
    assert!((p.position - start).length() < 0.45 * 2.0);
    let nearest = d.texels.iter().filter(|t| !t.is_sky()).map(|t| t.dist).fold(f32::INFINITY, f32::min);
    assert!(nearest > 0.3, "still {nearest} m from a surface");
    // Outside the room, close to its outer face: it steps away outward and never ends up inside.
    let d = trace_probes(&scene, one(Vec3::new(4.55, 0.0, 0.0)), &TraceSettings::default(), &colour);
    assert!(d.probes[0].valid && d.probes[0].position.x > 4.55);
}

#[test]
fn result_does_not_depend_on_thread_count() {
    let scene = room();
    let grid = ProbeGrid { origin: Vec3::new(-5.0, -2.5, -4.0), spacing: Vec3::new(1.0, 1.0, 1.0), dims: UVec3::new(11, 6, 9) };
    let run = |threads| trace_probes(&scene, grid, &TraceSettings { threads, ..Default::default() }, &colour);
    let (a, b, c) = (run(1), run(3), run(7));
    assert_eq!(a.texels, b.texels);
    assert_eq!(a.texels, c.texels);
    assert_eq!(a.probes, b.probes);
    assert_eq!(a.probes, c.probes);
    assert_eq!(a.depth_moments, b.depth_moments);
    assert_eq!(a.depth_moments, c.depth_moments);
    // Probes outside the room see sky in some directions; probes inside never do; probes in walls are invalid.
    let inside = |p: Vec3| p.x.abs() < 3.9 && p.y.abs() < 1.9 && p.z.abs() < 2.9;
    let mut checked = 0;
    for (i, p) in a.probes.iter().enumerate() {
        let sky = a.texels[i * DIRS..(i + 1) * DIRS].iter().filter(|t| t.is_sky()).count();
        if inside(grid.rest_position(i)) {
            assert!(p.valid && sky == 0);
            checked += 1;
        }
    }
    assert!(checked > 50);
}

// ---------------------------------------------------------------------------------------------- re-lighting

fn lum(c: Vec3) -> f32 {
    c.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

#[test]
fn open_sky_gives_pi_times_radiance_on_every_normal() {
    let scene = Scene::build(vec![], &[]);
    let grid = ProbeGrid { origin: Vec3::ZERO, spacing: Vec3::splat(2.0), dims: UVec3::new(2, 2, 2) };
    let d = trace_probes(&scene, grid, &TraceSettings::default(), &colour);
    let sky = |_: Vec3| Vec3::new(2.0, 3.0, 4.0);
    let sun = ProbeSun { dir: Vec3::Y, illuminance: Vec3::splat(100.0), sky: &sky };
    let irr = relight(&scene, &d, &sun, &[], None, 3);
    let mut r = Rng::new(3);
    for _ in 0..40 {
        let n = r.unit_sphere();
        let e = irr.sample(Vec3::new(1.0, 1.0, 1.0), n);
        // A uniform sky of radiance L lights any surface with pi * L (the sun adds nothing: nothing to bounce off).
        let want = Vec3::new(2.0, 3.0, 4.0) * std::f32::consts::PI;
        assert!((e - want).abs().max_element() < 0.06 * want.max_element(), "{e:?} vs {want:?} for {n:?}");
    }
}

#[test]
fn sealed_room_stays_black_and_an_opening_lets_coloured_bounce_in() {
    let sky = |d: Vec3| if d.y > 0.0 { Vec3::splat(5.0) } else { Vec3::ZERO };
    let sun_dir = Vec3::new(0.0, 0.5, 1.0).normalize();
    let sun = ProbeSun { dir: sun_dir, illuminance: Vec3::splat(100.0), sky: &sky };
    let grid = ProbeGrid { origin: Vec3::new(-3.0, -1.5, -2.0), spacing: Vec3::splat(1.0), dims: UVec3::new(7, 4, 5) };
    // Sealed: sun and sky outside, nothing may arrive inside (the classic light-leak test).
    let sealed = room();
    let d = trace_probes(&sealed, grid, &TraceSettings::default(), &colour);
    let mut irr = relight(&sealed, &d, &sun, &[], None, 3);
    for _ in 0..3 {
        irr = relight(&sealed, &d, &sun, &[], Some(&irr), 3);
    }
    for (i, e) in irr.e.iter().enumerate() {
        assert!(e.iter().all(|c| c.abs().max_element() < 1e-5), "light leaked into the sealed room at probe {i}: {e:?}");
    }
    // Same room without its +z wall: the low sun shines in through the opening onto the floor and the red wall.
    let t = 0.5;
    let open = Scene::build(
        vec![cube_mesh()],
        &[
            slab(Vec3::new(0.0, -2.0 - t / 2.0, 0.0), Vec3::new(9.0, t, 7.0), 1),
            slab(Vec3::new(0.0, 2.0 + t / 2.0, 0.0), Vec3::new(9.0, t, 7.0), 2),
            slab(Vec3::new(-4.0 - t / 2.0, 0.0, 0.0), Vec3::new(t, 5.0, 7.0), 3),
            slab(Vec3::new(4.0 + t / 2.0, 0.0, 0.0), Vec3::new(t, 5.0, 7.0), 4),
            slab(Vec3::new(0.0, 0.0, -3.0 - t / 2.0), Vec3::new(9.0, 5.0, t), 5),
        ],
    );
    let d = trace_probes(&open, grid, &TraceSettings::default(), &colour);
    let one = relight(&open, &d, &sun, &[], None, 3);
    let two = relight(&open, &d, &sun, &[], Some(&one), 3);
    let three = relight(&open, &d, &sun, &[], Some(&two), 3);
    // The ceiling (facing down) is lit only by light bounced off the floor and walls.
    let ceiling = |p: &ProbeIrradiance| p.sample(Vec3::new(0.0, 1.5, 0.0), Vec3::NEG_Y);
    let (c1, c2, c3) = (ceiling(&one), ceiling(&two), ceiling(&three));
    assert!(lum(c1) > 0.5, "no bounce reached the ceiling: {c1:?}");
    assert!(lum(c2) > lum(c1) * 1.05 && lum(c3) >= lum(c2), "more bounces must add light: {} {} {}", lum(c1), lum(c2), lum(c3));
    assert!(lum(c3) < lum(c2) * 1.5, "bounces must converge, not run away");
    // Next to the red wall, light arriving from that wall is redder than light arriving from the green wall side.
    // (A surface receives light from the side its normal points to: facing -X looks at the red wall at x = -4.)
    let near_red = three.sample(Vec3::new(-3.0, 0.0, 0.0), Vec3::NEG_X);
    let near_green = three.sample(Vec3::new(3.0, 0.0, 0.0), Vec3::X);
    assert!(near_red.x / near_red.y.max(1e-6) > 1.5 * (near_green.x / near_green.y.max(1e-6)), "red {near_red:?} green {near_green:?}");
    // Thread count does not change the result.
    assert_eq!(relight(&open, &d, &sun, &[], Some(&one), 1), two);
}

#[test]
fn a_lamp_lights_what_probes_see_and_walls_block_it() {
    let scene = room();
    let grid = ProbeGrid { origin: Vec3::new(-3.0, -1.5, -2.0), spacing: Vec3::splat(1.0), dims: UVec3::new(7, 4, 5) };
    let d = trace_probes(&scene, grid, &TraceSettings::default(), &colour);
    let dark = |_: Vec3| Vec3::ZERO;
    let sun = ProbeSun { dir: Vec3::Y, illuminance: Vec3::ZERO, sky: &dark };
    let inside = ProbeLamp { pos: Vec3::new(0.0, 1.5, 0.0), intensity: Vec3::new(4.0, 3.0, 2.0), radius: 12.0, spot: None };
    let lamps = lamp_radiance(&scene, &d, &[inside], 3);
    let irr = relight(&scene, &d, &sun, &lamps, None, 3);
    // A warm lamp under the ceiling: light bounced off the floor reaches a surface facing down, warmer than neutral.
    let e = irr.sample(Vec3::new(1.0, 0.5, 0.5), Vec3::NEG_Y);
    assert!(lum(e) > 0.01 && e.x > e.z * 1.3, "{e:?}");
    // The same lamp outside the sealed room adds nothing inside.
    let outside = ProbeLamp { pos: Vec3::new(0.0, 6.0, 0.0), ..inside };
    let lamps = lamp_radiance(&scene, &d, &[outside], 3);
    let irr = relight(&scene, &d, &sun, &lamps, None, 3);
    assert!(irr.e.iter().all(|e| e.iter().all(|c| c.abs().max_element() < 1e-6)), "lamp light passed through the roof");
}
