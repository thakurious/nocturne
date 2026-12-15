mod common;
use common::*;
use glam::Vec3;
use nocturne_ai::nav::*;
use nocturne_core::{Obb, Rng};

fn v(x: f32, z: f32) -> Vec3 {
    Vec3::new(x, 0.0, z)
}

fn los_fn(obs: &[Obb]) -> impl FnMut(Vec3, Vec3) -> bool + '_ {
    move |a, b| {
        let d = b - a;
        let n = (d.length() / 0.25).ceil().max(1.0) as i32;
        (0..=n).all(|i| {
            let p = a + d * (i as f32 / n as f32);
            !obs.iter().any(|o| o.contains_point(p))
        })
    }
}

#[test]
fn cover_is_hidden_reachable_and_near() {
    let obs = vec![wall(-4.0, -1.0, 4.0, 1.0, 3.0), wall(10.0, -10.0, 12.0, -6.0, 3.0)];
    let nav = build(&flat(80), &obs, &params(0.4, &[]));
    let threat = Vec3::new(0.0, 1.6, 20.0);
    let me = Vec3::new(0.0, 0.0, 8.0); // in the open, wall between... no: wall is at z=0, threat at z=20, me at z=8 is exposed
    let mut los = los_fn(&obs);
    assert!(los(threat, me + Vec3::Y * 1.2), "premise: I am exposed");
    let cp = CoverParams::default();
    let c = nav.find_cover(threat, me, 15.0, &cp, &mut los).expect("cover exists");
    println!("cover at {:?}, score {:.2}, {} LOS checks", c.pos, c.score, c.los_checks);
    assert!(!los_fn(&obs)(threat, c.pos + Vec3::Y * cp.eye_height), "cover must be hidden");
    assert!(nav.is_walkable(c.pos));
    assert!((c.pos - me).length() <= 15.5);
    assert!(c.los_checks <= cp.max_los_checks);
    // reachable
    let mut p = Vec::new();
    assert!(nav.find_path(me, c.pos, &mut p));
    // deterministic
    let c2 = nav.find_cover(threat, me, 15.0, &cp, &mut los_fn(&obs)).unwrap();
    assert_eq!(c.pos, c2.pos);
    // nothing to hide behind in an empty field
    let open = build(&flat(80), &[], &params(0.4, &[]));
    assert!(open.find_cover(threat, me, 15.0, &cp, &mut |_, _| true).is_none());
}

#[test]
fn random_and_flank_points() {
    let nav = build(&flat(80), &[wall(-3.0, -3.0, 3.0, 3.0, 3.0)], &params(0.4, &[]));
    let mut rng = Rng::new(5);
    for _ in 0..50 {
        let p = nav.random_walkable_near(v(10.0, 10.0), 3.0, 8.0, &mut rng).unwrap();
        assert!(nav.is_walkable(p));
        let d = ((p.x - 10.0).powi(2) + (p.z - 10.0).powi(2)).sqrt();
        assert!(d > 2.5 && d < 8.6, "{d}");
    }
    let (me, target) = (v(-20.0, 0.0), v(10.0, 0.0));
    for side in [1.0, -1.0] {
        let f = nav.flank_point(me, target, 8.0, side, 0.0).unwrap();
        assert!(nav.is_walkable(f));
        assert!(((f - target).length() - 8.0).abs() < 1.0);
        assert!(f.z.abs() > 6.0, "perpendicular to the approach line: {f:?}");
    }
    let l = nav.flank_point(me, target, 8.0, 1.0, 0.0).unwrap();
    let r = nav.flank_point(me, target, 8.0, -1.0, 0.0).unwrap();
    assert!(l.z * r.z < 0.0, "opposite sides");
}

#[test]
fn nav_is_deterministic() {
    let run = || {
        let nav = build(&flat(128), &maze_obstacles(), &params(0.4, &[]));
        let mut rng = Rng::new(77);
        let mut out = Vec::new();
        let mut all = Vec::new();
        for _ in 0..30 {
            let a = nav.random_walkable_near(v(0.0, 0.0), 0.0, 40.0, &mut rng).unwrap();
            let b = nav.random_walkable_near(v(0.0, 0.0), 0.0, 40.0, &mut rng).unwrap();
            if nav.find_path(a, b, &mut out) {
                all.extend(out.iter().copied());
            }
        }
        all
    };
    let (a, b) = (run(), run());
    assert!(a.len() > 30);
    assert_eq!(a, b);
}

#[test]
fn flight_field_ceiling_and_tall_obstacles() {
    let mut hf = flat(128);
    for iz in 0..hf.nz {
        for ix in 0..hf.nx {
            hf.heights[iz * hf.nx + ix] = if ix > 100 { 12.0 } else { 0.0 }; // plateau on the right
        }
    }
    let obs = [Obb::axis_aligned(Vec3::new(0.0, 1.0, 0.0), Vec3::new(3.0, 1.0, 3.0)), Obb::axis_aligned(Vec3::new(-20.0, 10.0, 0.0), Vec3::new(3.0, 10.0, 3.0))];
    let f = FlightField::build(&hf, &obs, 2.0);
    assert!((f.top_at(Vec3::new(0.0, 0.0, 0.0)) - 2.0).abs() < 0.1, "low box top");
    assert!((f.desired_altitude(Vec3::new(0.0, 0.0, 30.0), 4.0) - 4.0).abs() < 0.1, "open ground");
    assert!((f.desired_altitude(Vec3::new(50.0, 0.0, 0.0), 4.0) - 16.0).abs() < 0.2, "plateau: 4 m above 12");
    // looking ahead toward the low box: climb before reaching it, over it
    let y = f.lookahead_altitude(Vec3::new(-8.0, 0.0, 0.0), Vec3::X, 10.0, 3.0, 2.5);
    assert!(y >= 2.0 + 2.5 - 0.1, "{y}");
    // tall obstacle (top 20 m) is detected as one to avoid, the low box is not
    assert!(f.tall_obstacle_ahead(Vec3::new(-8.0, 5.0, 0.0), -Vec3::X, 20.0, 9.0).is_some());
    assert!(f.tall_obstacle_ahead(Vec3::new(-8.0, 5.0, 0.0), Vec3::X, 12.0, 9.0).is_none());
    let push = f.tall_repulsion(Vec3::new(-15.5, 5.0, 0.0), 6.0, 9.0);
    assert!(push.x > 0.3, "pushed away from the tower: {push:?}");
}
