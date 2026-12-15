mod common;
use common::*;
use glam::{Quat, Vec3};
use nocturne_core::{Heightfield, Obb, Ray, SurfaceKind};
use nocturne_physics::*;

fn near(a: f32, b: f32, tol: f32) -> bool {
    (a - b).abs() <= tol
}

fn body(w: &mut PhysicsWorld, shape: Shape, pos: Vec3, rot: Quat) -> BodyHandle {
    let mut d = BodyDesc::new(shape, pos);
    d.rot = rot;
    d.gravity_scale = 0.0;
    d.user = 42;
    w.add_body(d)
}

fn all() -> QueryFilter {
    QueryFilter::default()
}

#[test]
fn raycast_against_each_shape() {
    let mut w = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    let sph = body(&mut w, Shape::Sphere { radius: 1.0 }, Vec3::new(0.0, 1.0, 5.0), Quat::IDENTITY);
    let h = w.raycast(Ray::new(Vec3::new(0.0, 1.0, 0.0), Vec3::Z), 100.0, all()).unwrap();
    assert!(near(h.t, 4.0, 1e-4) && h.collider == ColliderRef::Body(sph) && h.user == 42);
    assert!(near(h.normal.z, -1.0, 1e-4));
    w.remove_body(sph);

    // rotated static box
    let rot = Quat::from_rotation_y(std::f32::consts::FRAC_PI_4);
    let st = w.add_static(Obb::new(Vec3::new(0.0, 1.0, 10.0), Vec3::ONE, rot), SurfaceKind::Metal, 9);
    let h = w.raycast(Ray::new(Vec3::new(0.3, 1.0, 0.0), Vec3::Z), 100.0, all()).unwrap();
    assert!(near(h.t, 10.0 - 2f32.sqrt() + 0.3, 1e-3), "t {}", h.t);
    assert_eq!(h.collider, ColliderRef::Static(st));
    assert_eq!(h.surface, SurfaceKind::Metal);
    assert!(near(h.normal.length(), 1.0, 1e-4));
    assert!(w.raycast(Ray::new(Vec3::new(0.3, 1.0, 0.0), Vec3::Z), 5.0, all()).is_none());
    w.remove_static(st);
    assert!(w.raycast(Ray::new(Vec3::new(0.3, 1.0, 0.0), Vec3::Z), 100.0, all()).is_none());

    // dynamic box and capsule
    let bx = body(&mut w, Shape::Box { half: Vec3::new(0.5, 0.5, 0.5) }, Vec3::new(0.0, 1.0, 7.0), Quat::IDENTITY);
    let h = w.raycast(Ray::new(Vec3::new(0.1, 1.2, 0.0), Vec3::Z), 100.0, all()).unwrap();
    assert!(near(h.t, 6.5, 1e-4));
    w.remove_body(bx);
    let cap = body(&mut w, Shape::Capsule { radius: 0.5, half_height: 1.0 }, Vec3::new(0.0, 1.0, 5.0), Quat::IDENTITY);
    let h = w.raycast(Ray::new(Vec3::new(0.0, 1.0, 0.0), Vec3::Z), 100.0, all()).unwrap();
    assert!(near(h.t, 4.5, 1e-4));
    let h = w.raycast(Ray::new(Vec3::new(0.0, 2.2, 0.0), Vec3::Z), 100.0, all()).unwrap();
    assert!(near(h.t, 5.0 - (0.25f32 - 0.04).sqrt(), 1e-4), "cap t {}", h.t);
    // filter
    assert!(w.raycast(Ray::new(Vec3::new(0.0, 1.0, 0.0), Vec3::Z), 100.0, all().excluding(cap)).is_none());
    assert!(w.raycast(Ray::new(Vec3::new(0.0, 1.0, 0.0), Vec3::Z), 100.0, QueryFilter::statics_only()).is_none());
    let mut f = all();
    f.mask = 0b10;
    assert!(w.raycast(Ray::new(Vec3::new(0.0, 1.0, 0.0), Vec3::Z), 100.0, f).is_none());
}

fn sloped_world() -> PhysicsWorld {
    let mut w = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    let n = 129;
    let mut hf = Heightfield::new_flat(n, n, 1.0, Vec3::new(-64.0, 0.0, -64.0));
    for iz in 0..n {
        for ix in 0..n {
            let x = ix as f32 - 64.0;
            hf.heights[iz * n + ix] = if x > 0.0 { 0.5 * x } else { 0.0 };
        }
    }
    w.set_heightfield(hf, SurfaceKind::Sand);
    w
}

#[test]
fn raycast_heightfield_dda() {
    let w = sloped_world();
    let h = w.raycast(Ray::new(Vec3::new(10.0, 10.0, 3.0), -Vec3::Y), 100.0, all()).unwrap();
    assert!(near(h.t, 5.0, 1e-3) && h.collider == ColliderRef::Terrain && h.surface == SurfaceKind::Sand);
    let h = w.raycast(Ray::new(Vec3::new(0.0, 5.0, 0.0), Vec3::X), 100.0, all()).unwrap();
    assert!(near(h.t, 10.0, 1e-3));
    let n = Vec3::new(-0.5, 1.0, 0.0).normalize();
    assert!((h.normal - n).length() < 1e-3, "{:?}", h.normal);
    // long diagonal ray across many cells
    let d = Vec3::new(1.0, -0.2, 0.7).normalize();
    let h = w.raycast(Ray::new(Vec3::new(-50.0, 8.0, -30.0), d), 300.0, all()).unwrap();
    let p = h.point;
    assert!(near(p.y, w.heightfield().unwrap().height_at(p.x, p.z), 0.02), "p {:?}", p);
    // miss: pointing away / above
    assert!(w.raycast(Ray::new(Vec3::new(0.0, 100.0, 0.0), Vec3::Y), 100.0, all()).is_none());
    assert!(w.raycast(Ray::new(Vec3::new(10.0, 10.0, 3.0), -Vec3::Y), 100.0, QueryFilter::bodies_only()).is_none());
}

#[test]
fn sphere_and_capsule_casts() {
    let mut w = flat_world(65, 0.0);
    let st = w.add_static(Obb::axis_aligned(Vec3::new(5.4, 2.0, 0.0), Vec3::new(0.5, 2.0, 5.0)), SurfaceKind::Concrete, 3);
    let h = w.sphere_cast(Vec3::new(0.0, 2.0, 0.0), 0.5, Vec3::X, 20.0, all()).unwrap();
    assert!(near(h.t, 4.4, 1e-3) && h.collider == ColliderRef::Static(st), "t {}", h.t);
    assert!(near(h.normal.x, -1.0, 1e-3));
    // terrain
    let h = w.sphere_cast(Vec3::new(0.0, 5.0, 0.0), 0.5, -Vec3::Y, 20.0, all()).unwrap();
    assert!(near(h.t, 4.5, 1e-3) && h.collider == ColliderRef::Terrain);
    let h = w.capsule_cast(Vec3::new(0.0, 5.0, 0.0), 0.3, 0.5, -Vec3::Y, 20.0, all()).unwrap();
    assert!(near(h.t, 4.2, 1e-3), "t {}", h.t);
    // slanted capsule cast onto flat ground: distance along dir = vertical drop / cos
    let d = Vec3::new(1.0, -1.0, 0.0).normalize();
    let h = w.capsule_cast(Vec3::new(-8.0, 5.0, 0.0), 0.3, 0.5, d, 30.0, all()).unwrap();
    assert!(near(h.t, 4.2 * 2f32.sqrt(), 2e-3), "t {}", h.t);

    // against bodies
    let sb = body(&mut w, Shape::Sphere { radius: 0.5 }, Vec3::new(-5.0, 1.0, 0.0), Quat::IDENTITY);
    let h = w.capsule_cast(Vec3::new(0.0, 1.0, 0.0), 0.3, 0.5, -Vec3::X, 20.0, all()).unwrap();
    assert!(near(h.t, 4.2, 1e-3) && h.collider == ColliderRef::Body(sb), "t {} ", h.t);
    assert!(w.capsule_cast(Vec3::new(0.0, 1.0, 0.0), 0.3, 0.5, -Vec3::X, 20.0, all().excluding(sb)).is_none());
    w.remove_body(sb);
    let bb = body(&mut w, Shape::Box { half: Vec3::splat(0.5) }, Vec3::new(-5.0, 1.0, 0.0), Quat::IDENTITY);
    let h = w.capsule_cast(Vec3::new(0.0, 1.0, 0.0), 0.3, 0.5, -Vec3::X, 20.0, all()).unwrap();
    assert!(near(h.t, 4.2, 1e-3) && h.collider == ColliderRef::Body(bb));
    w.remove_body(bb);
    let cb = body(&mut w, Shape::Capsule { radius: 0.5, half_height: 1.0 }, Vec3::new(-5.0, 1.0, 0.0), Quat::IDENTITY);
    let h = w.capsule_cast(Vec3::new(0.0, 1.0, 0.0), 0.3, 0.5, -Vec3::X, 20.0, all()).unwrap();
    assert!(near(h.t, 4.2, 1e-3) && h.collider == ColliderRef::Body(cb));
    // a rotated box: sphere cast onto a 45-degree-rotated cube's edge ridge
    w.remove_body(cb);
    let rb = body(&mut w, Shape::Box { half: Vec3::splat(0.5) }, Vec3::new(-5.0, 1.0, 0.0), Quat::from_rotation_y(std::f32::consts::FRAC_PI_4));
    let h = w.sphere_cast(Vec3::new(0.0, 1.0, 0.0), 0.2, -Vec3::X, 20.0, all()).unwrap();
    assert!(near(h.t, 5.0 - 0.5 * 2f32.sqrt() - 0.2, 1e-3), "t {}", h.t);
    let _ = rb;
}

#[test]
fn overlap_sphere_finds_everything_in_range() {
    let mut w = flat_world(65, 0.0);
    let st = w.add_static(Obb::axis_aligned(Vec3::new(3.0, 1.0, 0.0), Vec3::splat(0.5)), SurfaceKind::Concrete, 3);
    let b1 = body(&mut w, Shape::Sphere { radius: 0.5 }, Vec3::new(0.0, 1.0, 1.4), Quat::IDENTITY);
    let _b2 = body(&mut w, Shape::Sphere { radius: 0.5 }, Vec3::new(0.0, 1.0, 5.0), Quat::IDENTITY);
    let mut out = vec![];
    w.overlap_sphere(Vec3::new(1.0, 1.0, 0.0), 2.0, all(), &mut out);
    assert!(out.contains(&ColliderRef::Static(st)) && out.contains(&ColliderRef::Body(b1)));
    assert_eq!(out.len(), 3); // + the terrain, 1 m below the query centre
    out.clear();
    w.overlap_sphere(Vec3::new(1.0, 0.5, 0.0), 1.0, all(), &mut out);
    assert!(out.contains(&ColliderRef::Terrain));
    out.clear();
    w.overlap_sphere(Vec3::new(1.0, 1.0, 0.0), 2.0, QueryFilter::statics_only(), &mut out);
    assert_eq!(out, vec![ColliderRef::Terrain, ColliderRef::Static(st)]); // "statics" = terrain + static OBBs
}
