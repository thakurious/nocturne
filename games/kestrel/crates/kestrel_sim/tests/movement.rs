use glam::{Vec2, Vec3};
use kestrel_proto::*;
use kestrel_sim::testkit::*;

const FWD: Vec2 = Vec2::new(0.0, 1.0);

fn horiz(v: Vec3) -> f32 {
    Vec2::new(v.x, v.z).length()
}

#[test]
fn walk_speed_and_time_to_top_speed() {
    let mut h = Harness::new();
    h.teleport(Vec3::new(0.0, 0.0, 40.0));
    h.idle(10);
    let mut t99 = None;
    for i in 0..120 {
        h.tick(FWD, 0);
        if t99.is_none() && horiz(h.snap.player.vel) >= 0.99 * 6.0 {
            t99 = Some(i as f32 / 60.0);
        }
    }
    let v = horiz(h.snap.player.vel);
    println!("walk: top speed {v:.3} m/s, 99% after {:?} s", t99);
    assert!((v - 6.0).abs() < 0.05, "walk speed {v}");
    assert!(t99.unwrap() < 0.25);
}

#[test]
fn sprint_is_faster_and_diagonals_are_normalised() {
    let mut h = Harness::new();
    h.teleport(Vec3::new(0.0, 0.0, 40.0));
    h.run(90, FWD, Buttons::SPRINT);
    let v = horiz(h.snap.player.vel);
    println!("sprint speed {v:.3}");
    assert!((v - 7.6).abs() < 0.1);
    let mut h = Harness::new();
    h.teleport(Vec3::new(0.0, 0.0, 40.0));
    h.run(60, Vec2::new(1.0, 1.0), 0);
    let v = horiz(h.snap.player.vel);
    assert!((v - 6.0).abs() < 0.1, "diagonal speed {v}");
}

#[test]
fn stops_quickly_with_friction() {
    let mut h = Harness::new();
    h.teleport(Vec3::new(0.0, 0.0, 40.0));
    h.run(60, FWD, 0);
    let mut stop = None;
    for i in 0..60 {
        h.idle(1);
        if horiz(h.snap.player.vel) < 0.05 {
            stop = Some(i as f32 / 60.0);
            break;
        }
    }
    println!("stop time from 6 m/s: {:?} s", stop);
    let s = stop.expect("never stopped");
    assert!(s < 0.7 && s > 0.2, "stop time {s}");
}

#[test]
fn jump_apex_air_time_and_variable_height() {
    let measure = |hold: bool| {
        let mut h = Harness::new();
        h.teleport(Vec3::new(0.0, 0.0, 40.0));
        h.idle(20);
        let y0 = h.feet().y;
        let mut apex = 0.0f32;
        let mut air = 0usize;
        let mut started = false;
        for i in 0..120 {
            let held = if hold && i < 40 { Buttons::JUMP } else if !hold && i < 4 { Buttons::JUMP } else { 0 };
            h.tick(Vec2::ZERO, held);
            if !h.snap.player.grounded {
                started = true;
                air += 1;
                apex = apex.max(h.feet().y - y0);
            } else if started {
                break;
            }
        }
        (apex, air as f32 / 60.0)
    };
    let (apex, air) = measure(true);
    let (apex_short, air_short) = measure(false);
    println!("jump held: apex {apex:.3} m air {air:.3} s; tap: apex {apex_short:.3} m air {air_short:.3} s");
    assert!(apex > 1.0 && apex < 1.35, "apex {apex}");
    assert!(apex_short < apex * 0.75, "tap {apex_short} vs hold {apex}");
    assert!(air > 0.6 && air < 1.0);
}

#[test]
fn jump_height_is_tick_rate_independent() {
    // half-step gravity: 0.5x time scale gives (nearly) the same apex
    let apex_at = |scale: f32| {
        let mut h = Harness::new();
        h.teleport(Vec3::new(0.0, 0.0, 40.0));
        h.cmd(SandboxCmd::SetTimeScale(scale));
        h.idle(30);
        let y0 = h.feet().y;
        let mut apex = 0.0f32;
        let n = (120.0 / scale) as usize;
        for i in 0..n {
            let held = if (i as f32) * scale < 40.0 { Buttons::JUMP } else { 0 };
            h.tick(Vec2::ZERO, held);
            apex = apex.max(h.feet().y - y0);
        }
        apex
    };
    let a1 = apex_at(1.0);
    let a2 = apex_at(0.5);
    println!("apex at 1x {a1:.3}, at 0.5x {a2:.3}");
    assert!((a1 - a2).abs() < 0.03);
}

#[test]
fn coyote_time_allows_late_jump_but_not_too_late() {
    let try_jump = |delay_ticks: usize| {
        let mut h = Harness::new();
        // walk off the 1 m ledge edge at (10, 1, -10), half (3,.5,3): top face z in [-13,-7]; walk +z off its edge
        h.teleport(Vec3::new(10.0, 1.0, -9.0));
        h.set_look(std::f32::consts::PI, 0.0); // face +z
        h.idle(10);
        // walk until the player becomes airborne
        let mut left = false;
        for _ in 0..120 {
            h.tick(FWD, 0);
            if !h.snap.player.grounded {
                left = true;
                break;
            }
        }
        assert!(left, "never left the ledge");
        h.run(delay_ticks, Vec2::ZERO, 0);
        let vy_before = h.snap.player.vel.y;
        h.tick(Vec2::ZERO, Buttons::JUMP);
        h.snap.player.vel.y > vy_before + 3.0
    };
    assert!(try_jump(2), "jump 2 ticks after leaving the ledge must work");
    assert!(!try_jump(12), "jump 12 ticks after leaving the ledge must not work");
}

#[test]
fn jump_buffer_fires_on_landing() {
    let mut h = Harness::new();
    h.teleport(Vec3::new(0.0, 1.2, 40.0));
    // drop; press jump 4 ticks before landing and release
    let mut pressed = false;
    let mut jumped = false;
    for _ in 0..90 {
        let near = h.feet().y < 0.5 && !pressed && h.snap.player.vel.y < -3.0;
        let held = if near {
            pressed = true;
            Buttons::JUMP
        } else {
            0
        };
        h.tick(Vec2::ZERO, held);
        if pressed && h.snap.player.vel.y > 3.0 {
            jumped = true;
            break;
        }
    }
    assert!(jumped, "buffered jump press did not fire on landing");
}

#[test]
fn crouch_under_low_beam_and_blocked_when_standing() {
    // beam spans x in [-12,-8], z in [-4,4]; underside at 1.2 m
    let mut h = Harness::new();
    h.teleport(Vec3::new(-10.0, 0.0, 8.0));
    h.run(30, FWD, Buttons::CROUCH);
    // walk towards -z crouched (2.3 m/s): 16 m takes ~7 s
    h.run(420, FWD, Buttons::CROUCH);
    let z = h.snap.player.eye.z;
    println!("crouched walk reached z={z:.2}");
    assert!(z < -5.0, "should pass under the beam, z={z}");
    assert!(h.snap.player.crouch > 0.9);

    let mut h = Harness::new();
    h.teleport(Vec3::new(-10.0, 0.0, 8.0));
    h.run(240, FWD, 0);
    let z = h.snap.player.eye.z;
    println!("standing walk stopped at z={z:.2}");
    assert!(z > 4.0, "standing player must be blocked by the beam, z={z}");
}

#[test]
fn cannot_stand_up_under_beam() {
    let mut h = Harness::new();
    h.teleport(Vec3::new(-10.0, 0.0, 8.0));
    h.run(200, FWD, Buttons::CROUCH);
    // release crouch while under the beam: stays crouched
    h.run(5, Vec2::ZERO, 0);
    assert!(h.w.core.player.crouched, "uncrouch must be refused under the beam");
    // walk out the far side and it stands up
    h.run(150, FWD, 0);
    h.run(60, Vec2::ZERO, 0);
    assert!(!h.w.core.player.crouched);
}

#[test]
fn step_up_a_small_step_but_not_a_ledge() {
    let mut h = Harness::new();
    h.teleport(Vec3::new(0.0, 0.0, 0.0));
    h.run(120, FWD, 0); // towards -z, step top at 0.3 from z=-7
    println!("after step: feet y {:.3} z {:.2}", h.feet().y, h.snap.player.eye.z);
    assert!(h.feet().y > 0.25 && h.feet().z < -8.0);
    let mut h = Harness::new();
    h.teleport(Vec3::new(10.0, 0.0, -2.0));
    h.run(120, FWD, 0); // 1 m ledge: blocked
    println!("ledge: feet y {:.3} z {:.2}", h.feet().y, h.feet().z);
    assert!(h.feet().y < 0.1 && h.feet().z > -6.9);
}

#[test]
fn slide_carries_momentum_and_ends() {
    let mut h = Harness::new();
    h.teleport(Vec3::new(0.0, 0.0, 40.0));
    h.run(90, FWD, Buttons::SPRINT);
    let start = h.feet();
    // press crouch while sprinting
    h.tick(FWD, Buttons::SPRINT | Buttons::CROUCH);
    assert!(h.snap.player.sliding, "slide should start");
    let v0 = horiz(h.snap.player.vel);
    let mut ticks = 1;
    while h.snap.player.sliding && ticks < 400 {
        h.tick(FWD, Buttons::CROUCH);
        ticks += 1;
    }
    let dist = (h.feet() - start).length();
    println!("slide: entry speed {v0:.2} m/s, lasted {:.2} s, distance {dist:.2} m", ticks as f32 / 60.0);
    assert!(v0 > 8.5 && v0 <= 9.1);
    let secs = ticks as f32 / 60.0;
    assert!(secs > 0.6 && secs < 1.6, "slide time {secs}");
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::SlideStart { .. })));
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::SlideEnd)));
}

#[test]
fn slide_goes_further_downhill() {
    let dist_for = |downhill: bool| {
        let mut h = Harness::new();
        // ramp: x in [30,41], rising towards +x. Walk +x (uphill) or -x (downhill)
        let (start, yaw) = if downhill { (Vec3::new(44.0, 0.0, 0.0), -std::f32::consts::FRAC_PI_2) } else { (Vec3::new(0.0, 0.0, 40.0), 0.0) };
        // spawn on the plateau/ground, sprint, and slide; downhill starts on the ramp
        h.teleport(if downhill { Vec3::new(40.5, 3.9, 0.0) } else { start });
        h.set_look(yaw, 0.0);
        h.idle(10);
        h.run(40, FWD, Buttons::SPRINT);
        let s = h.feet();
        h.tick(FWD, Buttons::SPRINT | Buttons::CROUCH);
        let mut n = 0;
        while h.snap.player.sliding && n < 400 {
            h.tick(FWD, Buttons::CROUCH);
            n += 1;
        }
        let d = (h.feet() - s).length();
        println!("slide downhill={downhill}: {:.2} m in {:.2} s", d, n as f32 / 60.0);
        d
    };
    let flat = dist_for(false);
    let down = dist_for(true);
    assert!(down > flat * 1.05, "downhill slide {down} should beat flat {flat}");
}

#[test]
fn landing_event_and_view_dip() {
    let mut h = Harness::new();
    h.teleport(Vec3::new(0.0, 2.0, 40.0));
    let mut min_dip: f32 = 0.0;
    let standing_eye = {
        let mut hh = Harness::new();
        hh.teleport(Vec3::new(0.0, 0.0, 40.0));
        hh.idle(10);
        hh.snap.player.eye.y
    };
    for _ in 0..120 {
        h.tick(Vec2::ZERO, 0);
        min_dip = min_dip.min(h.snap.player.eye.y - (h.feet().y + 1.62));
    }
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::Land { speed, .. } if *speed > 5.0)));
    println!("landing eye dip {min_dip:.3} m (standing eye {standing_eye:.3})");
    assert!(min_dip < -0.03, "landing should dip the eye");
}

#[test]
fn fall_damage_curve() {
    let hp_after = |h_drop: f32| {
        let mut h = Harness::new();
        h.teleport(Vec3::new(0.0, h_drop + 0.6, 40.0)); // place_player settles 0.6 m onto the ground first
        h.idle(180);
        let p = &h.snap.player;
        p.health
    };
    assert!((hp_after(2.5) - 100.0).abs() < 0.01);
    let h5 = hp_after(5.0);
    println!("health after 5 m fall: {h5}");
    assert!((h5 - 80.0).abs() < 4.0, "5 m fall should cost ~20, left {h5}");
    // a 20 m fall is lethal (check before the 1.5 s auto-respawn restores health)
    let mut h = Harness::new();
    h.teleport(Vec3::new(0.0, 20.6, 40.0));
    h.idle(110);
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::PlayerDied)));
}

#[test]
fn shield_recharges_after_four_seconds() {
    let mut h = Harness::new();
    h.w.core.hurt_player(30.0, Vec3::new(0.0, 1.0, -5.0), false);
    h.idle(1);
    assert!((h.snap.player.shield - 20.0).abs() < 0.01 && h.snap.player.health == 100.0);
    h.idle(60 * 3);
    assert!(h.snap.player.shield < 21.0, "must not recharge before 4 s");
    h.idle(60 * 2);
    assert!(h.snap.player.shield > 30.0);
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::ShieldRechargeStart)));
    h.idle(120);
    assert!((h.snap.player.shield - 50.0).abs() < 0.01);
}

#[test]
fn death_and_respawn() {
    let mut h = Harness::new();
    h.teleport(Vec3::new(5.0, 0.0, 5.0));
    h.w.core.hurt_player(500.0, Vec3::ZERO, true);
    h.idle(2);
    assert!(!h.snap.player.alive);
    h.idle(100);
    assert!(h.snap.player.alive, "auto-respawn after 1.5 s");
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::PlayerDied)));
    assert!(h.log.iter().any(|e| matches!(e, GameEvent::PlayerRespawned { .. })));
    assert_eq!(h.snap.player.health, 100.0);
}

#[test]
fn footsteps_come_from_stride_distance() {
    let mut h = Harness::new();
    h.teleport(Vec3::new(0.0, 0.0, 40.0));
    h.run(120, FWD, 0);
    let n = h.count(|e| matches!(e, GameEvent::Footstep { .. }));
    // 12 m walked / 1.85 m stride
    println!("{n} footsteps in 12 m");
    assert!((5..=8).contains(&n));
}

#[test]
fn pushes_props_and_rides_nothing_through_walls() {
    let mut h = Harness::new();
    h.teleport(Vec3::new(0.0, 0.0, 40.0));
    h.cmd(SandboxCmd::SpawnProp { kind: BARREL, at: Some(Vec3::new(0.0, 0.5, 37.0)) });
    h.idle(30);
    h.run(60, FWD, 0);
    let barrel = h.snap.entities.iter().find(|e| matches!(e.model, Model::Prop(2))).unwrap();
    println!("barrel pushed to z={:.2}", barrel.pos.z);
    assert!(barrel.pos.z < 36.5, "barrel should have been pushed");
}
