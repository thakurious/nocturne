use nocturne::anim::{warrior_skills, Clip};
use nocturne::prelude::*;
use nocturne::rig::Skeleton;

fn build_walk_clip(skeleton: &Skeleton) -> Clip {
    warrior_skills::build_all(skeleton)
        .into_iter()
        .find(|clip| clip.name == "walk_forward")
        .expect("walk_forward clip")
}

#[test]
fn prelude_anim_player_steps_deterministically_with_root_motion_and_notifies() {
    let skeleton = Skeleton::humanoid_warrior();
    let clip = build_walk_clip(&skeleton);

    let run = |seed: f32| -> (World, EntityId, Vec<String>) {
        let mut world = World::new();
        let entity = world.spawn();
        world.insert(entity, Transform::from_pos(Vec3::new(seed, 0.0, 0.0))).then_some(()).unwrap();
        let mut player = AnimPlayer::new("warrior").with_clip("walk_forward");
        player.set_float("speed_layer", 1.0);
        player.set_bool("two_handed_grip", false);
        assert!(world.set_anim_player(entity, player));

        let mut bridge = AnimWorldBridge::new();
        bridge.register_clip("warrior", "walk_forward", skeleton.clone(), clip.clone());
        let mut seen_notifies = Vec::new();
        for _ in 0..90 {
            let stepped = step_world_anim_players(&mut world, &mut bridge, 1.0 / 60.0);
            assert_eq!(stepped, 1);
            let p = world.anim_player(entity).unwrap();
            assert!(p.last_root_delta.is_finite());
            assert!(p.last_yaw_delta.is_finite());
            seen_notifies.extend(p.active_notifies.iter().cloned());
        }
        (world, entity, seen_notifies)
    };

    let (wa, ea, notes_a) = run(1.0);
    let (wb, eb, notes_b) = run(1.0);
    let ta = wa.get::<Transform>(ea).unwrap();
    let tb = wb.get::<Transform>(eb).unwrap();
    assert_eq!(ta.pos.to_array().map(f32::to_bits), tb.pos.to_array().map(f32::to_bits));
    assert_eq!(ta.rot.to_array().map(f32::to_bits), tb.rot.to_array().map(f32::to_bits));
    let pa = wa.anim_player(ea).unwrap();
    let pb = wb.anim_player(eb).unwrap();
    assert_eq!(pa.time.to_bits(), pb.time.to_bits());
    assert_eq!(notes_a, notes_b);

    // 1.5 s of walk_forward root motion must move the entity away from its spawn.
    assert!(ta.pos.distance(Vec3::new(1.0, 0.0, 0.0)) > 0.5, "root motion did not move transform: {:?}", ta.pos);
    assert!(pa.time > 0.0);
    assert!(
        notes_a.iter().any(|n| n == "FootPlant") || notes_a.iter().any(|n| n == "AudioCue"),
        "expected walk clip notifies on AnimPlayer::active_notifies, got {notes_a:?}"
    );

    // Pausing freezes time and root motion; removing/re-adding state stays clean.
    let mut w = World::new();
    let e = w.spawn();
    w.insert(e, Transform::IDENTITY);
    let mut p = AnimPlayer::new("warrior").with_clip("walk_forward");
    p.paused = true;
    w.set_anim_player(e, p);
    let mut bridge = AnimWorldBridge::new();
    bridge.register_clip("warrior", "walk_forward", skeleton.clone(), clip.clone());
    assert_eq!(step_world_anim_players(&mut w, &mut bridge, 1.0 / 60.0), 1);
    assert_eq!(w.anim_player(e).unwrap().time, 0.0);
    assert_eq!(w.get::<Transform>(e).unwrap().pos, Vec3::ZERO);
    w.anim_player_mut(e).unwrap().paused = false;
    for _ in 0..10 {
        step_world_anim_players(&mut w, &mut bridge, 1.0 / 60.0);
    }
    assert!(w.anim_player(e).unwrap().time > 0.0);
    assert!(w.get::<Transform>(e).unwrap().pos.length() > 0.0);
}
