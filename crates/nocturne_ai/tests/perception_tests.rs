use glam::Vec3;
use nocturne_ai::perception::*;
use nocturne_core::Rng;

const DT: f32 = 1.0 / 60.0;
const DEAD_AHEAD: Observer = Observer { eye: Vec3::new(0.0, 1.6, 0.0), forward: Vec3::NEG_Z };

fn perceiver() -> Perceiver {
    Perceiver::new(SightConfig::default(), HearingConfig::default(), AwarenessConfig::default(), 5)
}

fn moving(pos: Vec3) -> SightTarget<'static> {
    SightTarget { velocity: Vec3::new(4.0, 0.0, 0.0), ..SightTarget::at(pos) }
}

#[test]
fn close_front_target_reaches_combat_in_configured_time() {
    let mut p = perceiver();
    let tgt = moving(Vec3::new(0.0, 1.4, -6.0));
    let s = evaluate_sight(&p.sight, &DEAD_AHEAD, &tgt, &mut |_, _| true);
    let expected = p.awareness_cfg.combat_at * p.awareness_cfg.seconds_to_full / s.gain;
    let mut t = 0.0;
    let mut states = vec![];
    while p.state() != AwarenessState::Combat && t < 10.0 {
        p.see(1, &DEAD_AHEAD, &tgt, &mut |_, _| true);
        p.tick(DT);
        t += DT;
        let st = p.state();
        if states.last() != Some(&st) {
            states.push(st);
        }
    }
    println!("gain {:.3}, combat after {t:.2}s (expected {expected:.2}s), states {states:?}", s.gain);
    assert!((t - expected).abs() < 0.1, "t={t} expected={expected}");
    assert_eq!(states, vec![AwarenessState::Unaware, AwarenessState::Suspicious, AwarenessState::Alert, AwarenessState::Combat]);
    let aw = p.awareness(1).unwrap();
    assert!((aw.last_known().unwrap().pos - tgt.pos).length() < 1e-4);
}

#[test]
fn target_behind_is_unseen_until_inside_near_radius() {
    let mut p = perceiver();
    let behind = moving(Vec3::new(0.0, 1.4, 10.0));
    for _ in 0..300 {
        let s = p.see(1, &DEAD_AHEAD, &behind, &mut |_, _| true);
        assert_eq!(s.cone, Cone::Outside);
        p.tick(DT);
    }
    assert_eq!(p.state(), AwarenessState::Unaware);
    assert!(p.awareness(1).is_none() || p.awareness(1).unwrap().last_known().is_none());
    // right behind, inside the near radius: noticed
    let near = moving(Vec3::new(0.0, 1.4, 2.5));
    for _ in 0..120 {
        p.see(1, &DEAD_AHEAD, &near, &mut |_, _| true);
        p.tick(DT);
    }
    assert_eq!(p.state(), AwarenessState::Combat);
    // same near target but behind a wall (LOS blocked): not noticed
    let mut q = perceiver();
    for _ in 0..120 {
        q.see(1, &DEAD_AHEAD, &near, &mut |_, _| false);
        q.tick(DT);
    }
    assert_eq!(q.state(), AwarenessState::Unaware);
}

#[test]
fn peripheral_cone_has_reduced_gain() {
    let cfg = SightConfig::default();
    let focus = evaluate_sight(&cfg, &DEAD_AHEAD, &moving(Vec3::new(0.0, 1.6, -10.0)), &mut |_, _| true);
    // 75 deg to the side: outside focus (55), inside peripheral (95)
    let a = 75f32.to_radians();
    let side = evaluate_sight(&cfg, &DEAD_AHEAD, &moving(Vec3::new(a.sin() * 10.0, 1.6, -a.cos() * 10.0)), &mut |_, _| true);
    assert_eq!(focus.cone, Cone::Focus);
    assert_eq!(side.cone, Cone::Peripheral);
    assert!((side.gain / focus.gain - cfg.peripheral_gain).abs() < 0.02);
}

#[test]
fn visibility_factors() {
    let cfg = SightConfig::default();
    let base = Vec3::new(0.0, 1.6, -15.0);
    let g = |t: SightTarget| evaluate_sight(&cfg, &DEAD_AHEAD, &t, &mut |_, _| true).gain;
    let moving_g = g(moving(base));
    let still_g = g(SightTarget::at(base));
    let crouch_g = g(SightTarget { crouching: true, ..moving(base) });
    let dark_g = g(SightTarget { light: 0.0, ..moving(base) });
    let far_g = g(moving(Vec3::new(0.0, 1.6, -35.0)));
    assert!(moving_g > still_g && moving_g > crouch_g && moving_g > dark_g && moving_g > far_g);
    assert!((dark_g / moving_g - cfg.unlit_mult).abs() < 1e-3);
    assert_eq!(g(moving(Vec3::new(0.0, 1.6, -60.0))), 0.0, "beyond range");
    // partial cover: only the head sample visible out of 3
    let pts = [Vec3::new(0.0, 1.8, -15.0), Vec3::new(0.0, 1.0, -15.0), Vec3::new(0.0, 0.2, -15.0)];
    let t = SightTarget { sample_points: &pts, ..moving(base) };
    let part = evaluate_sight(&cfg, &DEAD_AHEAD, &t, &mut |_, to| to.y > 1.5);
    assert!((part.los_fraction - 1.0 / 3.0).abs() < 1e-4);
    assert!((part.gain / moving_g - 1.0 / 3.0).abs() < 0.01);
}

#[test]
fn blocked_los_decays_and_remembers_last_known() {
    let mut p = perceiver();
    let mut tgt = moving(Vec3::new(0.0, 1.4, -8.0));
    for _ in 0..180 {
        p.see(1, &DEAD_AHEAD, &tgt, &mut |_, _| true);
        p.tick(DT);
    }
    assert_eq!(p.state(), AwarenessState::Combat);
    let seen_at = tgt.pos;
    tgt.pos = Vec3::new(30.0, 1.4, -8.0); // target keeps moving, but is hidden
    let level_at_loss = p.awareness(1).unwrap().level;
    let mut last_level = level_at_loss;
    let mut t = 0.0;
    while t < 20.0 {
        let s = p.see(1, &DEAD_AHEAD, &tgt, &mut |_, _| false);
        assert_eq!(s.gain, 0.0);
        p.tick(DT);
        t += DT;
        let l = p.awareness(1).unwrap().level;
        assert!(l <= last_level + 1e-6, "meter must never rise without sight");
        last_level = l;
        if t > 2.0 && t < 2.2 {
            assert_eq!(p.awareness(1).unwrap().level, level_at_loss, "grace period holds the meter for a while: {}", p.awareness(1).unwrap().level);
        }
    }
    let aw = p.awareness(1).unwrap();
    assert!(aw.level < level_at_loss);
    assert_eq!(aw.state(), AwarenessState::Unaware, "eventually forgets");
    let lk = aw.last_known().expect("last known retained");
    assert!((lk.pos - Vec3::new(0.0, 1.4, -8.0)).length() < 1e-3 || (lk.pos - seen_at).length() < 1e-3);
    assert!(aw.time_since_seen() > 19.0);
    assert!(lk.age > 19.0);
    assert!(lk.predicted(1.5).x > lk.pos.x, "predicted search point leads along last velocity");
}

#[test]
fn hysteresis_prevents_flapping() {
    let cfg = AwarenessConfig::default();
    let mut aw = Awareness::new(cfg.clone());
    let mut rng = Rng::new(3);
    aw.level = cfg.alert_at + 0.01;
    aw.refresh_state();
    aw.level = cfg.suspicious_at + 0.01;
    aw.refresh_state();
    // jitter the meter around the alert threshold by +-hysteresis/2: state must not change
    aw.level = cfg.alert_at + 0.001;
    aw.refresh_state();
    let start = aw.state();
    assert_eq!(start, AwarenessState::Alert);
    let mut changes = 0;
    for _ in 0..1000 {
        aw.level = cfg.alert_at + (rng.f32() - 0.5) * cfg.hysteresis;
        let before = aw.state();
        aw.refresh_state();
        if aw.state() != before {
            changes += 1;
        }
    }
    assert_eq!(changes, 0);
    // dropping clearly below leaves the state; coming back to just under the threshold does not re-enter
    aw.level = cfg.alert_at - cfg.hysteresis - 0.01;
    aw.refresh_state();
    assert_eq!(aw.state(), AwarenessState::Suspicious);
    aw.level = cfg.alert_at - 0.01;
    aw.refresh_state();
    assert_eq!(aw.state(), AwarenessState::Suspicious);
    aw.level = cfg.alert_at;
    aw.refresh_state();
    assert_eq!(aw.state(), AwarenessState::Alert);
}

#[test]
fn gunshot_at_40m_raises_suspicious_to_alert_with_bounded_error() {
    let mut p = perceiver();
    let listener = Vec3::ZERO;
    // make the listener Suspicious first, via a faint glimpse of the general meter
    let faint = NoiseEvent { pos: Vec3::new(0.0, 0.0, 17.0), loudness: 35.0, kind: NoiseKind::Gunshot, time: 0.0 };
    p.hear(listener, &faint, None, None).unwrap();
    p.tick(DT);
    assert_eq!(p.state(), AwarenessState::Suspicious, "level {}", p.general().level);
    let shot_pos = Vec3::new(40.0, 0.0, 0.0);
    let shot = NoiseEvent { pos: shot_pos, loudness: 120.0, kind: NoiseKind::Gunshot, time: 0.1 };
    let h = p.hear(listener, &shot, None, None).expect("audible at 40 m");
    p.tick(DT);
    assert_eq!(p.state(), AwarenessState::Alert, "level {}", p.general().level);
    let err = (h.pos - shot_pos).length();
    println!("heard gunshot at 40 m: error {err:.2} m, uncertainty {:.2} m", h.uncertainty);
    assert!((h.uncertainty - 4.0).abs() < 1e-3, "uncertainty proportional to distance");
    assert!(err <= h.uncertainty + 1e-4);
    let ip = p.investigate_point().unwrap();
    assert!((ip - shot_pos).length() <= 4.0 + 1e-3);
    // beyond audible radius: nothing
    let far = NoiseEvent { pos: Vec3::new(130.0, 0.0, 0.0), ..shot };
    assert!(p.hear(listener, &far, None, None).is_none());
    // a deaf listener (mult 0.3) does not hear the 40 m shot at all
    let mut deaf = Perceiver::new(SightConfig::default(), HearingConfig { radius_mult: 0.3, ..Default::default() }, AwarenessConfig::default(), 1);
    assert!(deaf.hear(listener, &shot, None, None).is_none());
}

#[test]
fn occlusion_shortens_hearing() {
    let mut p = perceiver();
    let ev = NoiseEvent { pos: Vec3::new(40.0, 0.0, 0.0), loudness: 60.0, kind: NoiseKind::Gunshot, time: 0.0 };
    let open = p.hear(Vec3::ZERO, &ev, None, None).unwrap();
    let mut wall = |_: Vec3, _: Vec3| 0.5f32;
    let behind_wall = p.hear(Vec3::ZERO, &ev, None, Some(&mut wall));
    assert!(behind_wall.is_none(), "60 m * 0.5 = 30 m < 40 m");
    let ev2 = NoiseEvent { pos: Vec3::new(20.0, 0.0, 0.0), ..ev };
    let muffled = p.hear(Vec3::ZERO, &ev2, None, Some(&mut wall)).unwrap();
    let clear = p.hear(Vec3::ZERO, &ev2, None, None).unwrap();
    assert!(muffled.intensity < clear.intensity);
    assert!(muffled.uncertainty > clear.uncertainty, "muffled sounds are harder to localise");
    assert!(open.intensity > 0.0);
}

#[test]
fn stimulus_log_picks_most_interesting() {
    let mut log = StimulusLog::new(4);
    let mk = |source, kind, strength, time| Stimulus { source, kind, pos: Vec3::splat(source as f32), vel: Vec3::ZERO, uncertainty: 0.0, strength, time };
    log.add(mk(1, StimulusKind::Sound(NoiseKind::Footstep), 0.4, 0.0));
    log.add(mk(2, StimulusKind::Sound(NoiseKind::Gunshot), 0.5, 0.0));
    assert_eq!(log.most_interesting(0.0, 0.0).unwrap().source, 2);
    log.add(mk(3, StimulusKind::Damage, 0.5, 0.0));
    assert_eq!(log.most_interesting(0.0, 0.0).unwrap().source, 3);
    // recency: an old damage loses to a fresh footstep
    assert_eq!(log.most_interesting(20.0, 0.0).unwrap().source, 3);
    log.add(mk(1, StimulusKind::Sound(NoiseKind::Footstep), 0.8, 20.0));
    assert_eq!(log.len(), 3, "same source+class updates in place");
    assert_eq!(log.most_interesting(20.0, 0.0).unwrap().source, 1);
    assert!(log.most_interesting(20.0, 5.0).is_none());
    log.prune(30.0, 15.0);
    assert_eq!(log.len(), 1);
}

#[test]
fn deterministic_hearing_error() {
    let ev = NoiseEvent { pos: Vec3::new(30.0, 0.0, 5.0), loudness: 100.0, kind: NoiseKind::Gunshot, time: 0.0 };
    let run = || {
        let mut p = perceiver();
        (0..5).map(|_| p.hear(Vec3::ZERO, &ev, None, None).unwrap().pos).collect::<Vec<_>>()
    };
    assert_eq!(run(), run());
}
