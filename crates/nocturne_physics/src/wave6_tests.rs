//! Wave 6 regression tests for hulls, meshes, compounds, joints, tuned S2 behaviour and determinism.

#![cfg(test)]

use crate::testkit::*;
use crate::*;
use glam::{EulerRot, Quat, Vec3};
use nocturne_core::{Heightfield, Rng, SurfaceKind, SIM_DT};

fn rolling_terrain(amplitude: f32) -> Heightfield {
    let n = 65;
    let mut hf = Heightfield::new_flat(n, n, 1.0, Vec3::new(-32.0, 0.0, -32.0));
    for iz in 0..n {
        for ix in 0..n {
            let x = ix as f32 * 0.5 - 16.0;
            let z = iz as f32 * 0.5 - 16.0;
            let h = amplitude * ((x * 0.35).sin() + (z * 0.31).cos() * 0.7 + (x * 0.9 + z * 0.7).sin() * 0.35);
            hf.heights[iz * n + ix] = h;
        }
    }
    hf
}

fn irregular_hull(rng: &mut Rng, radius: f32) -> Vec<Vec3> {
    let mut pts = Vec::with_capacity(12);
    for i in 0..12 {
        let a = i as f32 * 2.399_963 + rng.range(0.0, 0.4);
        let y = rng.range(-1.0, 1.0);
        let r = radius * rng.range(0.55, 1.0);
        let s = (1.0 - y * y).max(0.0).sqrt();
        pts.push(Vec3::new(a.cos() * s * r, y * radius * 0.8, a.sin() * s * r));
    }
    pts
}

#[test]
fn convex_hull_on_heightfield() {
    let hf = rolling_terrain(0.35);
    let mut w = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    w.set_heightfield(hf, SurfaceKind::Rock);
    let mut rng = Rng::new(77);
    let mut handles = Vec::new();
    let mut hulls_ok = 0usize;
    for i in 0..64 {
        let r = rng.range(0.14, 0.32);
        let pts = irregular_hull(&mut rng, r);
        let h = w.add_convex_hull(&pts).expect("convex hull");
        hulls_ok += 1;
        let x = -10.0 + (i % 8) as f32 * 2.6 + rng.range(-0.4, 0.4);
        let z = -9.0 + (i / 8) as f32 * 2.5 + rng.range(-0.4, 0.4);
        let y = 2.0 + (i % 5) as f32 * 0.7;
        let mut d = BodyDesc::new(Shape::ConvexHull(h), Vec3::new(x, y, z)).with_surface(SurfaceKind::Rock);
        d.rot = Quat::from_euler(EulerRot::XYZ, rng.range(0.0, 6.28), rng.range(0.0, 6.28), rng.range(0.0, 6.28));
        d.restitution = 0.0;
        handles.push(w.add_body(d));
    }
    assert_eq!(hulls_ok, 64);
    let mut finite = true;
    for _ in 0..(7.0 / SIM_DT) as usize {
        w.step(SIM_DT);
    }
    for h in &handles {
        let b = w.body(*h).unwrap();
        if !b.pos.is_finite() || !b.rot.is_finite() || !b.linvel.is_finite() {
            finite = false;
        }
    }
    let pen = w.max_penetration();
    let awake = w.stats().awake;
    println!("hull terrain: pen {pen:.5} awake {awake} finite {finite}");
    assert!(finite, "non-finite hull pose");
    assert!(pen < 0.01, "hull penetration {pen}");
}

#[test]
fn trimesh_and_compound_colliders() {
    // Degenerate inputs must return None and never panic.
    let mut w = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    assert!(w.add_convex_hull(&[]).is_none());
    assert!(w.add_convex_hull(&[Vec3::ZERO, Vec3::X, Vec3::Z, Vec3::new(1.0, 0.0, 1.0)]).is_none());
    assert!(w.add_trimesh(&[], &[]).is_none());
    assert!(w.add_trimesh(&[Vec3::ZERO, Vec3::X, Vec3::Z], &[]).is_none());
    assert!(w.add_trimesh(&[Vec3::ZERO, Vec3::X, Vec3::Z], &[[0, 1, 3]]).is_none());
    assert!(w.add_compound(&[]).is_none());
    let bogus = Shape::TriMesh(TriMeshHandle(999, 0));
    assert!(w.add_compound(&[(Vec3::ZERO, Quat::IDENTITY, bogus)]).is_none());
    // Invalid handle in add_static_shape / add_body must not panic.
    let _ = w.add_static_shape(bogus, Vec3::ZERO, Quat::IDENTITY, SurfaceKind::Concrete, 0);
    let mut bad_desc = BodyDesc::new(bogus, Vec3::new(0.0, 2.0, 0.0));
    bad_desc.gravity_scale = 0.0;
    let _ = w.add_body(bad_desc);

    // Static trimesh ramp (a tilted quad) + compound L-shape collider.
    let mut w = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    w.set_heightfield(Heightfield::new_flat(65, 65, 1.0, Vec3::new(-32.0, -10.0, -32.0)), SurfaceKind::Sand);
    let a = Vec3::new(-3.0, 3.0, -2.0);
    let b = Vec3::new(3.0, 1.0, -2.0);
    let c = Vec3::new(-3.0, 3.0, 2.0);
    let d = Vec3::new(3.0, 1.0, 2.0);
    let tri = w.add_trimesh(&[a, b, c, d], &[[0, 2, 1], [1, 2, 3]]).expect("trimesh");
    let _ramp = w.add_static_shape(Shape::TriMesh(tri), Vec3::ZERO, Quat::IDENTITY, SurfaceKind::Rock, 11);
    // L-shape compound: floor slab + upright wall.
    let floor = Shape::Box { half: Vec3::new(1.5, 0.2, 1.5) };
    let wall = Shape::Box { half: Vec3::new(0.2, 1.2, 1.5) };
    let comp = w
        .add_compound(&[(Vec3::new(0.0, -0.2, 0.0), Quat::IDENTITY, floor), (Vec3::new(1.3, 1.2, 0.0), Quat::IDENTITY, wall)])
        .expect("compound");
    let _l = w.add_static_shape(Shape::Compound(comp), Vec3::new(12.0, 0.0, 0.0), Quat::IDENTITY, SurfaceKind::Concrete, 12);

    let ball = {
        let mut d = BodyDesc::new(Shape::Sphere { radius: 0.25 }, Vec3::new(-2.5, 3.6, 0.0));
        d.restitution = 0.0;
        w.add_body(d)
    };
    let bx = {
        let mut d = BodyDesc::new(Shape::Box { half: Vec3::splat(0.25) }, Vec3::new(12.2, 2.0, 0.0));
        d.restitution = 0.0;
        d.linvel = Vec3::new(2.0, 0.0, 0.0);
        w.add_body(d)
    };
    let mut ramp_clearance = f32::INFINITY;
    let mut ramp_samples = 0usize;
    for _ in 0..(4.0 / SIM_DT) as usize {
        w.step(SIM_DT);
        let bp = w.body(ball).unwrap().pos;
        // Ramp plane is y = 2 - x/3 over x in [-3,3], z in [-2,2].
        if bp.y > 0.5 && bp.x > -2.9 && bp.x < 2.9 && bp.z > -2.0 && bp.z < 2.0 {
            ramp_clearance = ramp_clearance.min(bp.y - (2.0 - bp.x / 3.0));
            ramp_samples += 1;
        }
    }
    let bpos = w.body(ball).unwrap().pos;
    let xpos = w.body(bx).unwrap().pos;
    println!(
        "trimesh ball {:?} (ramp samples {} clearance {:.3}) compound box {:?}",
        bpos, ramp_samples, ramp_clearance, xpos
    );
    assert!(bpos.is_finite() && xpos.is_finite());
    // Ball rolled down the descending +x ramp without falling through it, then left the ramp.
    assert!(ramp_samples > 30, "ball was not on ramp long enough: {ramp_samples}");
    assert!(ramp_clearance > 0.20, "ball penetrated ramp: clearance {ramp_clearance}");
    assert!(bpos.x > 3.0, "ball did not roll off ramp: {:?}", bpos);
    // Box lands on the compound floor and is stopped by the upright L wall.
    assert!(xpos.y > -0.2, "box fell through compound: {:?}", xpos);
    assert!(xpos.x < 13.1, "box passed through L wall: {:?}", xpos);
    assert!(xpos.x > 10.5, "box fell off compound floor: {:?}", xpos);
}

#[test]
fn joints_spherical_revolute_prismatic_spring() {
    let mut w = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));

    // ---- spherical pendulum chain (4 links attached to a fixed anchor)
    let anchor_pos = Vec3::new(0.0, 10.0, 0.0);
    let mut ad = BodyDesc::new(Shape::Sphere { radius: 0.05 }, anchor_pos);
    ad.fixed = true;
    let anchor = w.add_body(ad);
    let link_half = Vec3::new(0.1, 0.5, 0.1);
    let mut prev = anchor;
    let mut prev_anchor = Vec3::ZERO;
    let mut spherical = Vec::new();
    let theta = 0.35f32;
    let rot = Quat::from_rotation_z(theta);
    let up = rot * Vec3::Y;
    for k in 0..4usize {
        let center = anchor_pos - up * ((k as f32 + 0.5) * 1.0);
        let mut d = BodyDesc::new(Shape::Box { half: link_half }, center).with_surface(SurfaceKind::Metal);
        d.rot = rot;
        let h = w.add_body(d);
        let jh = w
            .add_joint(JointDesc::Spherical {
                body_a: prev,
                body_b: h,
                anchor_a: prev_anchor,
                anchor_b: Vec3::new(0.0, 0.5, 0.0),
            })
            .expect("spherical joint");
        spherical.push(jh);
        prev = h;
        prev_anchor = Vec3::new(0.0, -0.5, 0.0);
    }

    // ---- revolute door with limits [-1.5, 0] rad
    let hinge_pos = Vec3::new(0.0, 1.5, 18.0);
    let mut hd = BodyDesc::new(Shape::Sphere { radius: 0.05 }, hinge_pos);
    hd.fixed = true;
    let hinge = w.add_body(hd);
    let mut door_d = BodyDesc::new(Shape::Box { half: Vec3::new(1.0, 1.0, 0.05) }, hinge_pos + Vec3::X);
    door_d.angvel = Vec3::new(0.0, -2.5, 0.0);
    let door = w.add_body(door_d);
    let rev = w
        .add_joint(JointDesc::Revolute {
            body_a: hinge,
            body_b: door,
            anchor_a: Vec3::ZERO,
            anchor_b: Vec3::new(-1.0, 0.0, 0.0),
            axis: Vec3::Y,
            limits: Some((-1.5, 0.0)),
            motor: None,
        })
        .expect("revolute joint");

    // ---- prismatic rail on X with limits and a position motor
    let rail_pos = Vec3::new(-8.0, 4.0, 6.0);
    let mut rd = BodyDesc::new(Shape::Sphere { radius: 0.05 }, rail_pos);
    rd.fixed = true;
    let rail_base = w.add_body(rd);
    let mut slider_d = BodyDesc::new(Shape::Box { half: Vec3::splat(0.2) }, rail_pos);
    slider_d.gravity_scale = 0.0;
    let slider = w.add_body(slider_d);
    let prism = w
        .add_joint(JointDesc::Prismatic {
            body_a: rail_base,
            body_b: slider,
            anchor_a: Vec3::ZERO,
            anchor_b: Vec3::ZERO,
            axis: Vec3::X,
            limits: Some((-1.5, 1.5)),
            motor: Some(JointMotor {
                target_pos: Some(1.0),
                target_vel: 0.0,
                stiffness: 120.0,
                damping: 120.0,
                max_force: 500.0,
            }),
        })
        .expect("prismatic joint");

    // ---- spring-damper (rest 1.5 m, stretched to 1.8 m)
    let spring_anchor_pos = Vec3::new(8.0, 12.0, 6.0);
    let mut sd = BodyDesc::new(Shape::Sphere { radius: 0.05 }, spring_anchor_pos);
    sd.fixed = true;
    let spring_anchor = w.add_body(sd);
    let mut bob_d = BodyDesc::new(Shape::Box { half: Vec3::new(0.4, 0.25, 0.4) }, Vec3::new(8.0, 10.2, 6.0));
    bob_d.gravity_scale = 0.0;
    bob_d.mass = Some(5.0);
    let bob = w.add_body(bob_d);
    let spring = w
        .add_joint(JointDesc::Spring {
            body_a: spring_anchor,
            body_b: bob,
            anchor_a: Vec3::ZERO,
            anchor_b: Vec3::ZERO,
            rest_length: 1.5,
            stiffness: 400.0,
            damping: 30.0,
        })
        .expect("spring joint");

    let mut max_sph_err = 0.0f32;
    let mut max_rev_err = 0.0f32;
    let mut min_door_ang = f32::INFINITY;
    let mut max_door_ang = f32::NEG_INFINITY;
    let mut spring_min_len = f32::INFINITY;
    let mut spring_max_len = 0.0f32;
    let mut spring_len = 1.8f32;
    let mut slider_pos = rail_pos;
    for step in 0..(5.0 / SIM_DT) as usize {
        w.step(SIM_DT);
        for &j in &spherical {
            max_sph_err = max_sph_err.max(w.joint_anchor_error(j).unwrap());
        }
        max_rev_err = max_rev_err.max(w.joint_anchor_error(rev).unwrap());
        let drot = w.body(door).unwrap().rot;
        let x_axis = drot * Vec3::X;
        let ang = (-x_axis.z).atan2(x_axis.x);
        min_door_ang = min_door_ang.min(ang);
        max_door_ang = max_door_ang.max(ang);
        if step == (5.0 / SIM_DT) as usize - 1 {
            slider_pos = w.body(slider).unwrap().pos;
        }
        let bp = w.body(bob).unwrap().pos;
        let ap = w.body(spring_anchor).unwrap().pos;
        spring_len = (bp - ap).length();
        spring_min_len = spring_min_len.min(spring_len);
        spring_max_len = spring_max_len.max(spring_len);
    }
    let slider_disp = (slider_pos - rail_pos).dot(Vec3::X);
    println!(
        "joints: sph_err {:.5} rev_err {:.5} door [{:.3},{:.3}] slider_dx {:.3} spring [{:.3},{:.3}] final {:.3}",
        max_sph_err, max_rev_err, min_door_ang, max_door_ang, slider_disp, spring_min_len, spring_max_len, spring_len
    );
    assert!(max_sph_err < 0.003, "spherical drift {max_sph_err}");
    assert!(max_rev_err < 0.003, "revolute drift {max_rev_err}");
    let _ = prism;
    assert!(min_door_ang >= -1.55 && max_door_ang <= 0.05, "door limits violated: {min_door_ang}..{max_door_ang}");
    assert!(min_door_ang < -1.2, "door did not swing to limit: {min_door_ang}");
    assert!(slider_disp > 0.7 && slider_disp <= 1.55, "prismatic travel {slider_disp}");
    assert!(spring_max_len - spring_min_len > 0.1, "spring did not oscillate");
    assert!((spring_len - 1.5).abs() < 0.08, "spring did not settle: {spring_len}");
    assert!(w.remove_joint(spring));
    assert!(!w.remove_joint(spring));
    assert!(w.joint_anchor_error(spring).is_none());
}

#[test]
fn s2_pile_and_sleeping_field_tuned() {
    let mut w = arena_world();
    let hs = spawn_pile(&mut w, 300, 1234);
    let mut max_pen = 0.0f32;
    for _ in 0..(14.0 / SIM_DT) as usize {
        w.step(SIM_DT);
        max_pen = max_pen.max(w.max_penetration());
    }
    let st = w.stats();
    println!("s2 pile: sleeping {}/{} awake {} pen {:.5}", st.sleeping, st.bodies, st.awake, w.max_penetration());
    assert!(w.max_penetration() < 0.03, "pile final penetration {}", w.max_penetration());
    assert!(st.sleeping * 10 >= st.bodies * 8, "pile sleeping {}/{}", st.sleeping, st.bodies);
    for h in hs {
        let b = w.body(h).unwrap();
        assert!(b.pos.is_finite() && b.pos.x.abs() < 11.0 && b.pos.z.abs() < 11.0);
    }

    let (mut w, awake_handles) = sleeping_field(1000, 50, 5);
    let st0 = w.stats();
    let mut field_pen = 0.0f32;
    for _ in 0..(6.0 / SIM_DT) as usize {
        w.step(SIM_DT);
        field_pen = field_pen.max(w.max_penetration());
    }
    let st1 = w.stats();
    println!(
        "s2 field: sleepers_start {} awake_start {} awake_end {} max_pen {:.4} final_pen {:.4}",
        st0.sleeping,
        st0.awake,
        st1.awake,
        field_pen,
        w.max_penetration()
    );
    assert!(st0.sleeping >= 900, "sleepers did not settle at start: {}", st0.sleeping);
    assert!(st1.awake == 0, "field did not converge to sleep: {}", st1.awake);
    assert!(field_pen < 0.05, "field penetration {field_pen}");
    for h in awake_handles {
        assert!(w.body(h).unwrap().pos.is_finite());
    }
}

fn build_deterministic_world() -> PhysicsWorld {
    let mut w = PhysicsWorld::new(Vec3::new(0.0, -9.81, 0.0));
    let hf = Heightfield::new_flat(33, 33, 1.0, Vec3::new(-16.0, 0.0, -16.0));
    w.set_heightfield(hf, SurfaceKind::Concrete);
    let mut rng = Rng::new(909);
    for i in 0..12 {
        let mut d = BodyDesc::new(Shape::Box { half: Vec3::splat(0.4) }, Vec3::new((i % 4) as f32 - 1.5, 0.42 + (i / 4) as f32 * 0.82, 0.0));
        d.rot = Quat::from_euler(EulerRot::XYZ, 0.0, rng.range(-0.1, 0.1), 0.0);
        d.restitution = 0.0;
        w.add_body(d);
    }
    for i in 0..6 {
        let pts = irregular_hull(&mut rng, 0.22);
        let hull = w.add_convex_hull(&pts).unwrap();
        let mut d = BodyDesc::new(Shape::ConvexHull(hull), Vec3::new(-3.0 + i as f32, 2.5 + (i % 2) as f32 * 0.7, 3.0));
        d.rot = Quat::from_euler(EulerRot::XYZ, rng.range(0.0, 6.28), rng.range(0.0, 6.28), rng.range(0.0, 6.28));
        w.add_body(d);
    }
    let anchor_pos = Vec3::new(3.0, 8.0, -3.0);
    let mut ad = BodyDesc::new(Shape::Sphere { radius: 0.05 }, anchor_pos);
    ad.fixed = true;
    let anchor = w.add_body(ad);
    let mut prev = anchor;
    let mut prev_anchor = Vec3::ZERO;
    for k in 0..3 {
        let center = anchor_pos - Vec3::Y * ((k as f32 + 0.5) * 0.9);
        let h = w.add_body(BodyDesc::new(Shape::Box { half: Vec3::new(0.1, 0.4, 0.1) }, center));
        w.add_joint(JointDesc::Spherical { body_a: prev, body_b: h, anchor_a: prev_anchor, anchor_b: Vec3::new(0.0, 0.4, 0.0) }).unwrap();
        prev = h;
        prev_anchor = Vec3::new(0.0, -0.4, 0.0);
    }
    w
}

#[test]
fn deterministic_state_hash() {
    let mut a = build_deterministic_world();
    let mut b = build_deterministic_world();
    let mut samples = Vec::new();
    for i in 0..180 {
        a.step(SIM_DT);
        b.step(SIM_DT);
        if i % 60 == 59 {
            let ha = state_hash(&a);
            let hb = state_hash(&b);
            assert_eq!(ha, hb, "diverged at step {}", i + 1);
            samples.push(ha);
        }
    }
    println!("deterministic hashes {:x?}", samples);
    assert_ne!(state_hash(&a), 0);
}
