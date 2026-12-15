use glam::{Mat4, Quat, Vec3};
use nocturne_core::Rng;
use nocturne_trace::{Instance, MeshBvh, Scene};

fn soup(n: usize, seed: u64, extent: f32, size: f32) -> (Vec<[f32; 3]>, Vec<u32>) {
    let mut r = Rng::new(seed);
    let (mut p, mut idx) = (Vec::new(), Vec::new());
    for _ in 0..n {
        let c = Vec3::new(r.range(-extent, extent), r.range(-extent, extent), r.range(-extent, extent));
        for _ in 0..3 {
            idx.push(p.len() as u32);
            p.push((c + r.in_sphere() * size).to_array());
        }
    }
    (p, idx)
}

/// Reference: test every triangle.
fn brute(p: &[[f32; 3]], idx: &[u32], o: Vec3, d: Vec3, tmin: f32, tmax: f32) -> Option<(f32, u32)> {
    let mut best: Option<(f32, u32)> = None;
    for (i, c) in idx.chunks_exact(3).enumerate() {
        let (a, b, cc) = (Vec3::from(p[c[0] as usize]), Vec3::from(p[c[1] as usize]), Vec3::from(p[c[2] as usize]));
        let (e1, e2) = (b - a, cc - a);
        let pv = d.cross(e2);
        let det = e1.dot(pv);
        if det.abs() < 1e-20 { continue; }
        let inv = 1.0 / det;
        let s = o - a;
        let u = s.dot(pv) * inv;
        if !(0.0..=1.0).contains(&u) { continue; }
        let q = s.cross(e1);
        let v = d.dot(q) * inv;
        if v < 0.0 || u + v > 1.0 { continue; }
        let t = e2.dot(q) * inv;
        if t > tmin && t < best.map_or(tmax, |b| b.0) { best = Some((t, i as u32)); }
    }
    best
}

fn cube() -> (Vec<[f32; 3]>, Vec<u32>) {
    // Unit cube centred at the origin, outward-facing (counter-clockwise) triangles.
    let p = vec![[-0.5, -0.5, -0.5], [0.5, -0.5, -0.5], [0.5, 0.5, -0.5], [-0.5, 0.5, -0.5], [-0.5, -0.5, 0.5], [0.5, -0.5, 0.5], [0.5, 0.5, 0.5], [-0.5, 0.5, 0.5]];
    let i = vec![4, 5, 6, 4, 6, 7, 1, 0, 3, 1, 3, 2, 5, 1, 2, 5, 2, 6, 0, 4, 7, 0, 7, 3, 7, 6, 2, 7, 2, 3, 0, 1, 5, 0, 5, 4];
    (p, i)
}

#[test]
fn mesh_matches_brute_force() {
    let (p, idx) = soup(1500, 7, 10.0, 2.0);
    let bvh = MeshBvh::build(&p, &idx);
    assert_eq!(bvh.triangle_count(), 1500);
    let mut r = Rng::new(99);
    let (mut hits, mut misses) = (0, 0);
    for _ in 0..3000 {
        let o = Vec3::new(r.range(-14.0, 14.0), r.range(-14.0, 14.0), r.range(-14.0, 14.0));
        let d = r.unit_sphere() * r.range(0.3, 3.0); // deliberately not unit length
        let a = bvh.intersect(o, d, 1e-4, 1e9).map(|(h, _)| (h.t, h.tri));
        let b = brute(&p, &idx, o, d, 1e-4, 1e9);
        match (a, b) {
            (None, None) => misses += 1,
            (Some((ta, ia)), Some((tb, ib))) => {
                assert!((ta - tb).abs() <= 1e-4 * tb.max(1.0), "t differs: {ta} vs {tb}");
                assert!(ia == ib || (ta - tb).abs() < 1e-6, "different triangle at the same distance is fine, otherwise not");
                hits += 1;
            }
            other => panic!("tree and brute force disagree: {other:?}"),
        }
        assert_eq!(bvh.occluded(o, d, 1e-4, 1e9), b.is_some());
    }
    assert!(hits > 300 && misses > 300, "test is not exercising both cases: {hits} hits, {misses} misses");
}

#[test]
fn axis_aligned_rays_and_range_limits() {
    let (p, i) = cube();
    let bvh = MeshBvh::build(&p, &i);
    // Straight down an axis (two direction components are exactly zero).
    let (h, n) = bvh.intersect(Vec3::new(0.1, 0.2, 5.0), Vec3::NEG_Z, 0.0, 100.0).unwrap();
    assert!((h.t - 4.5).abs() < 1e-5);
    assert!(n.normalize().abs_diff_eq(Vec3::Z, 1e-5));
    // Range limits are exclusive of everything outside (tmin, tmax).
    assert!(bvh.intersect(Vec3::new(0.0, 0.0, 5.0), Vec3::NEG_Z, 0.0, 4.4).is_none());
    let (h, _) = bvh.intersect(Vec3::new(0.0, 0.0, 5.0), Vec3::NEG_Z, 4.6, 100.0).unwrap();
    assert!((h.t - 5.5).abs() < 1e-5, "with tmin past the front face the back face is hit");
    // Grazing along a face plane must not panic or return NaN.
    if let Some((h, _)) = bvh.intersect(Vec3::new(0.5, 0.0, 5.0), Vec3::NEG_Z, 0.0, 100.0) {
        assert!(h.t.is_finite());
    }
}

#[test]
fn bad_input_is_ignored() {
    let empty = MeshBvh::build(&[], &[]);
    assert!(empty.intersect(Vec3::ZERO, Vec3::X, 0.0, 10.0).is_none());
    // Out-of-range index, NaN vertex, zero-area triangle: none may panic, none can be hit.
    let p = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [f32::NAN, 0.0, 0.0], [2.0, 2.0, 2.0]];
    let i = vec![0, 1, 2, 0, 1, 99, 0, 1, 3, 4, 4, 4];
    let bvh = MeshBvh::build(&p, &i);
    assert_eq!(bvh.triangle_count(), 2);
    let (h, _) = bvh.intersect(Vec3::new(0.2, 0.2, 1.0), Vec3::NEG_Z, 0.0, 10.0).unwrap();
    assert_eq!(h.tri, 0);
    let scene = Scene::build(vec![bvh], &[Instance { mesh: 7, world_from_local: Mat4::IDENTITY, tag: 0 }, Instance { mesh: 0, world_from_local: Mat4::ZERO, tag: 0 }]);
    assert_eq!(scene.instance_count(), 0);
    assert!(scene.intersect(Vec3::ZERO, Vec3::X, 0.0, 10.0).is_none());
    let scene = Scene::build(vec![], &[]);
    assert!(scene.intersect(Vec3::new(f32::NAN, 0.0, 0.0), Vec3::X, 0.0, 10.0).is_none());
}

#[test]
fn instances_transform_rays_and_normals() {
    let (p, i) = cube();
    // A cube stretched to 2 x 4 x 6 m, turned 30 degrees about Y, moved to (10, 1, -3).
    let rot = Quat::from_rotation_y(30f32.to_radians());
    let m = Mat4::from_scale_rotation_translation(Vec3::new(2.0, 4.0, 6.0), rot, Vec3::new(10.0, 1.0, -3.0));
    let scene = Scene::build(vec![MeshBvh::build(&p, &i)], &[Instance { mesh: 0, world_from_local: m, tag: 42 }]);
    // Fire at the +X face (local) from outside, along its world normal.
    let face_n = rot * Vec3::X;
    let face_c = Vec3::new(10.0, 1.0, -3.0) + face_n * 1.0; // half of the 2 m extent
    let o = face_c + face_n * 5.0 + rot * Vec3::new(0.0, 0.7, -1.3);
    let h = scene.intersect(o, -face_n, 0.0, 100.0).unwrap();
    assert!((h.t - 5.0).abs() < 1e-4, "t = {}", h.t);
    assert!(h.normal.abs_diff_eq(face_n, 1e-4), "normal {:?} expected {:?}", h.normal, face_n);
    assert!(!h.back_face);
    assert_eq!(h.tag, 42);
    // From inside the box every hit is a back face and the normal faces the origin.
    let h = scene.intersect(Vec3::new(10.0, 1.0, -3.0), face_n, 0.0, 100.0).unwrap();
    assert!(h.back_face && (h.t - 1.0).abs() < 1e-4 && h.normal.abs_diff_eq(-face_n, 1e-4));
    // A direction of length 2 halves t.
    let h2 = scene.intersect(o, -face_n * 2.0, 0.0, 100.0).unwrap();
    assert!((h2.t - 2.5).abs() < 1e-4);
    // Mirrored instance: the outside is still the front.
    let mm = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    let scene = Scene::build(vec![MeshBvh::build(&p, &i)], &[Instance { mesh: 0, world_from_local: mm, tag: 0 }]);
    let h = scene.intersect(Vec3::new(5.0, 0.0, 0.0), Vec3::NEG_X, 0.0, 100.0).unwrap();
    assert!(!h.back_face && h.normal.abs_diff_eq(Vec3::X, 1e-5));
}

#[test]
fn scene_matches_brute_force_over_instances() {
    let (p, idx) = soup(200, 3, 1.0, 0.3);
    let mut r = Rng::new(5);
    let mut inst = Vec::new();
    let mut world_p: Vec<[f32; 3]> = Vec::new();
    let mut world_i: Vec<u32> = Vec::new();
    for k in 0..300 {
        let m = Mat4::from_scale_rotation_translation(
            Vec3::splat(r.range(0.5, 2.0)),
            Quat::from_axis_angle(r.unit_sphere(), r.range(0.0, 6.0)),
            Vec3::new(r.range(-40.0, 40.0), r.range(-5.0, 5.0), r.range(-40.0, 40.0)),
        );
        inst.push(Instance { mesh: 0, world_from_local: m, tag: k });
        let base = world_p.len() as u32;
        world_p.extend(p.iter().map(|v| m.transform_point3(Vec3::from(*v)).to_array()));
        world_i.extend(idx.iter().map(|i| i + base));
    }
    let scene = Scene::build(vec![MeshBvh::build(&p, &idx)], &inst);
    assert_eq!(scene.triangle_count(), 60_000);
    let (mut hits, mut misses) = (0, 0);
    for _ in 0..600 {
        let o = Vec3::new(r.range(-45.0, 45.0), r.range(-6.0, 6.0), r.range(-45.0, 45.0));
        let d = r.unit_sphere();
        let a = scene.intersect(o, d, 1e-3, 500.0);
        let b = brute(&world_p, &world_i, o, d, 1e-3, 500.0);
        match (a, b) {
            (None, None) => misses += 1,
            (Some(h), Some((tb, ib))) => {
                assert!((h.t - tb).abs() <= 2e-3 * tb.max(1.0), "t differs: {} vs {tb}", h.t);
                if (h.t - tb).abs() < 1e-5 {
                    assert_eq!(h.tag, ib / 200, "wrong instance");
                }
                assert!(h.normal.is_normalized() && h.normal.dot(d) <= 1e-4);
                hits += 1;
            }
            other => panic!("scene and brute force disagree: {other:?}"),
        }
        assert_eq!(scene.occluded(o, d, 1e-3, 500.0), b.is_some());
    }
    assert!(hits > 50 && misses > 50, "{hits} hits, {misses} misses");
}

#[test]
fn build_is_deterministic_and_handles_coincident_triangles() {
    let (p, idx) = soup(800, 11, 6.0, 0.5);
    let (a, b) = (MeshBvh::build(&p, &idx), MeshBvh::build(&p, &idx));
    let mut r = Rng::new(1);
    for _ in 0..500 {
        let (o, d) = (r.in_sphere() * 9.0, r.unit_sphere());
        assert_eq!(a.intersect(o, d, 0.0, 100.0).map(|h| h.0), b.intersect(o, d, 0.0, 100.0).map(|h| h.0));
    }
    // 5,000 copies of the same triangle: centroids all coincide, the builder must still finish and answer.
    let p = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let idx: Vec<u32> = (0..5000).flat_map(|_| [0, 1, 2]).collect();
    let bvh = MeshBvh::build(&p, &idx);
    assert!(bvh.intersect(Vec3::new(0.2, 0.2, 1.0), Vec3::NEG_Z, 0.0, 10.0).is_some());
}
